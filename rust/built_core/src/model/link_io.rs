// SPDX-License-Identifier: GPL-3.0-or-later
//! Read source revisions, bind a host namespace and publish linked placements.
//! The ancestry stack guards nested reads, including filesystem aliases.

use std::cell::RefCell;

use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PySet, PyString, PyTuple};

use super::links::{self, LINK_KEY};
use super::module;

type Obj<'py> = Bound<'py, PyAny>;

thread_local! {
    /// The sources being read on this thread, normalised (cycle guard).
    static LOADING: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static MOUNT_HOST: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn same_document(a: &str, b: &str) -> bool {
    if a == b { return true; }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(a), Ok(b)) = (std::fs::metadata(a), std::fs::metadata(b)) {
            return (a.dev(), a.ino()) == (b.dev(), b.ino());
        }
    }
    std::fs::canonicalize(a).is_ok_and(|a| std::fs::canonicalize(b).is_ok_and(|b| a == b))
}

fn with_host<T>(host: Option<&Obj<'_>>, action: impl FnOnce() -> PyResult<T>) -> PyResult<T> {
    let Some(host) = host else { return action(); };
    let path = links::norm(host)?;
    let previous = MOUNT_HOST.with(|h| h.replace(Some(path)));
    let result = action();
    MOUNT_HOST.with(|h| h.replace(previous));
    result
}

fn back_to_host(path: &str) -> bool {
    MOUNT_HOST.with(|h| h.borrow().as_ref().is_some_and(|host| same_document(host, path)))
}

fn none(py: Python<'_>) -> Obj<'_> {
    py.None().into_bound(py)
}

fn get<'py>(d: &Obj<'py>, key: &str) -> PyResult<Obj<'py>> {
    d.call_method1(pyo3::intern!(d.py(), "get"), (key,))
}

fn path_of<'py>(py: Python<'py>, p: &Obj<'py>) -> PyResult<Obj<'py>> {
    module(py, "pathlib")?.call_method1("Path", (p,))
}

fn name_of(py: Python<'_>, p: &Obj<'_>) -> PyResult<String> {
    path_of(py, p)?.getattr("name")?.extract()
}

fn link_error(py: Python<'_>, msg: String) -> PyResult<PyErr> {
    Ok(PyErr::from_value(module(py, "built_core.links")?.getattr("LinkError")?.call1((msg,))?))
}

fn is_link_error(py: Python<'_>, e: &PyErr) -> PyResult<bool> {
    e.value(py).is_instance(&module(py, "built_core.links")?.getattr("LinkError")?)
}

/// Where the source is: next to the host as last saved (`rel`), then the
/// absolute path. None when neither exists.
#[pyfunction]
#[pyo3(name = "link_locate", signature = (link, host_path=None))]
pub fn locate<'py>(link: &Obj<'py>, host_path: Option<&Obj<'py>>) -> PyResult<Option<Obj<'py>>> {
    let py = link.py();
    let rel = get(link, "rel")?;
    if let Some(host) = host_path.filter(|h| !h.is_none()) {
        if rel.is_truthy()? {
            let cand = path_of(py, host)?.getattr("parent")?.call_method1("__truediv__", (&rel,))?;
            if cand.call_method0("is_file")?.is_truthy()? {
                return Ok(Some(cand.call_method0("resolve")?));
            }
        }
    }
    let p = path_of(py, &link.get_item("path")?)?;
    Ok(p.call_method0("is_file")?.is_truthy()?.then_some(p))
}

/// Keep the host-owned settings and the expected source location together
/// when opening a moved project, even if its source is temporarily offline.
pub(crate) fn follow_locator(scene: &Obj<'_>, link: &Obj<'_>, host: Option<&Obj<'_>>) -> PyResult<()> {
    let found = match locate(link, host)? {
        Some(found) => found,
        None => {
            let Some(host) = host else { return Ok(()); };
            let relative = get(link, "rel")?;
            if !relative.is_truthy()? { return Ok(()); }
            path_of(link.py(), host)?.getattr("parent")?.call_method1("__truediv__", (relative,))?
                .call_method0("resolve")?
        }
    };
    let old = links::norm(&link.get_item("path")?)?;
    let new = links::norm(&found)?;
    if old != new {
        let reg = links::registry(scene)?;
        if reg.contains(&old)? {
            let settings = reg.call_method1("pop", (&old,))?;
            reg.call_method1("setdefault", (&new, settings))?;
        }
        link.set_item("path", found.str()?)?;
    }
    Ok(())
}

/// `{"path": absolute, "rel": relative to the host's folder}` (no `rel`
/// across drives).
#[pyfunction]
#[pyo3(name = "link_record", signature = (path, host_path=None))]
pub fn link_record<'py>(path: &Obj<'py>, host_path: Option<&Obj<'py>>) -> PyResult<Bound<'py, PyDict>> {
    let py = path.py();
    let rec = PyDict::new(py);
    let resolved = path_of(py, path)?.call_method0("resolve")?;
    rec.set_item("path", resolved.str()?)?;
    if let Some(host) = host_path.filter(|h| !h.is_none()) {
        let parent = path_of(py, host)?.call_method0("resolve")?.getattr("parent")?;
        match module(py, "os")?.getattr("path")?.call_method1("relpath", (&resolved, parent)) {
            Ok(rel) => rec.set_item("rel", rel)?,
            Err(e) if e.is_instance_of::<pyo3::exceptions::PyValueError>(py) => {} // another drive
            Err(e) => return Err(e),
        }
    }
    Ok(rec)
}

/// The groups of a subset of `src`: the placements `select` names (uids
/// or occurrence paths, or a Navigator filter), each detached with its
/// subtree and placed where it was in the source.
fn subset<'py>(py: Python<'py>, src: &Obj<'py>, path: &Obj<'py>, select: &Obj<'py>, groups: Vec<Obj<'py>>, include_nested: bool)
               -> PyResult<(Vec<Obj<'py>>, Obj<'py>)> {
    let m4 = module(py, "built_core")?.getattr("Matrix4")?;
    let refs = get(select, "uids")?;
    let wanted = PySet::empty(py)?;
    let targets = PySet::empty(py)?;
    if refs.is_truthy()? {
        for r in refs.try_iter()? {
            let r = r?;
            if r.is_instance_of::<PyString>() {
                wanted.add(&r)?;
            } else if r.is_instance_of::<PyList>() {
                targets.add(src.call_method1("resolve_occurrence", (&r,))?)?;
            }
        }
    }
    let requested = targets.call_method0("copy")?;
    if refs.is_none() {
        let facets = module(py, "built_core.facets")?;
        let index = facets.call_method1("build", (src,))?;
        let found = index.getattr("groups")?;
        for k in facets.call_method1("evaluate", (&index, select.get_item("filter")?))?.try_iter()? {
            targets.add(found.get_item(k?)?)?;
        }
    }
    let mut selected: Vec<(Obj<'py>, Obj<'py>)> = Vec::new();
    fn visit<'py>(items: Vec<Obj<'py>>, parent: &Obj<'py>, m4: &Obj<'py>, wanted: &Bound<'py, PySet>,
                  targets: &Bound<'py, PySet>, out: &mut Vec<(Obj<'py>, Obj<'py>)>, include_nested: bool) -> PyResult<()> {
        for group in items {
            if !include_nested && links::is_linked(&group)? { continue; }
            let xf = group.getattr("xform")?;
            let own = if xf.is_truthy()? { xf } else { m4.call0()? };
            let world = parent.mul(own)?;
            if wanted.contains(group.getattr("uid")?)? || targets.contains(&group)? {
                out.push((group, world));
            } else {
                let kids = group.getattr("children")?;
                let kids: Vec<Obj<'py>> = if kids.is_truthy()? { kids.try_iter()?.collect::<PyResult<_>>()? } else { Vec::new() };
                visit(kids, &world, m4, wanted, targets, out, include_nested)?;
            }
        }
        Ok(())
    }
    visit(groups, &m4.call0()?, &m4, &wanted, &targets, &mut selected, include_nested)?;
    fn detached<'py>(group: &Obj<'py>, include_nested: bool) -> PyResult<Obj<'py>> {
        let copy = links::clone_shell_of(group)?;
        let mut kids = Vec::new();
        for c in group.getattr("children")?.try_iter()? {
            let c = c?;
            if include_nested || !links::is_linked(&c)? { kids.push(detached(&c, include_nested)?); }
        }
        copy.setattr("children", PyList::new(group.py(), kids)?)?;
        Ok(copy)
    }
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (g, _) in &selected {
        *counts.entry(g.getattr("uid")?.extract()?).or_default() += 1;
    }
    let repeated = if requested.is_truthy()? { src.call_method0("repeated_uids")? } else { PySet::empty(py)?.into_any() };
    let row_id = module(py, "built_core.link_structure")?.getattr("row_id")?;
    let mut out = Vec::new();
    for (group, world) in selected {
        let part = detached(&group, include_nested)?;
        let uid: String = group.getattr("uid")?.extract()?;
        if counts[&uid] > 1 || (requested.contains(&group)? && repeated.contains(&uid)?) {
            // Two equal leaf uids can become siblings in a flat subset.
            part.setattr("uid", row_id.call1((src.call_method1("occurrence_path", (&group,))?,))?)?;
        }
        part.setattr("xform", world)?;
        out.push(part);
    }
    let mesh = module(py, "built_core.mesh")?.getattr("Mesh")?.call0()?;
    let stamp = PyTuple::new(py, [PyTuple::new(py, [path.str()?.into_any(), PyString::new(py, "subset-root").into_any()])?.into_any(), mesh.getattr("revision")?])?;
    mesh.getattr("__dict__")?.set_item("_link_geometry", stamp)?;
    Ok((out, mesh))
}

/// `(definition, source tags, source materials)` for the .igz at `path`:
/// the whole document as one component definition, its own links resolved
/// first. Raises `LinkError`.
#[pyfunction]
#[pyo3(name = "link_load_source", signature = (path, select=None, *, include_nested=true, link_meshes=None, progress=None))]
pub fn load_source<'py>(path: &Obj<'py>, select: Option<&Obj<'py>>, include_nested: bool, link_meshes: Option<&Obj<'py>>,
                        progress: Option<&Obj<'py>>) -> PyResult<Bound<'py, PyTuple>> {
    load_source_inner(path, select, include_nested, link_meshes, progress, false, false)
}

fn load_source_inner<'py>(path: &Obj<'py>, select: Option<&Obj<'py>>, include_nested: bool,
    link_meshes: Option<&Obj<'py>>, progress: Option<&Obj<'py>>, project: bool, share_model: bool) -> PyResult<Bound<'py, PyTuple>> {
    let py = path.py();
    let key = links::norm(path)?;
    let chain: Option<Vec<String>> = LOADING.with(|s| {
        let s = s.borrow();
        (back_to_host(&key) || s.iter().any(|ancestor| same_document(ancestor, &key))).then(|| s.clone())
    });
    if let Some(chain) = chain {
        let names = chain.iter().map(|p| name_of(py, &PyString::new(py, p))).collect::<PyResult<Vec<_>>>()?;
        return Err(link_error(py, format!("{} links itself (through {})", name_of(py, path)?, names.join(" → ")))?);
    }
    if !path_of(py, path)?.call_method0("is_file")?.is_truthy()? {
        return Err(link_error(py, format!("{} was not found", path.str()?))?);
    }
    LOADING.with(|s| s.borrow_mut().push(key.clone()));
    let read = (|| -> PyResult<(Obj<'py>, Obj<'py>, Obj<'py>)> {
        let revision = crate::document_registry::DocumentRead::begin(&path.extract::<std::path::PathBuf>()?)?;
        let editor = revision.editor(py)?.map(|s| s.into_bound(py));
        let editor = if let Some(editor) = editor {
            let nested = if include_nested { links::linked_groups(&editor, None)? } else { Vec::new() };
            // A top-level mount can use the editor's nested projections while their
            // locators still have the revision currently displayed in the editor.
            let mut current = true;
            for group in nested {
                let rec = links::link_of(&group)?.expect("linked group");
                let path = rec.get_item("path")?;
                let key = links::norm(&path)?;
                if back_to_host(&key) || LOADING.with(|s| s.borrow().iter().any(|p| same_document(p, &key))) {
                    current = false;
                    break;
                }
                if links::is_packed(&editor, &path)? { continue; }
                let table = links::registry_view(&editor)?;
                let settings = get(&table, &links::norm(&path)?)?;
                current = !settings.is_none() && path_of(py, &path)?.call_method0("is_file")?.is_truthy()?
                    && get(&settings, "loaded_mtime_ns")?.eq(mtime(&path_of(py, &path)?)?)?;
                if !current { break; }
            }
            current.then_some(editor)
        } else { None };
        let live = editor.is_some();
        // The alternate host palettes of a mounted-only leaf all project from
        // the same unqualified placement model. Composite inputs still traverse
        // their dependency chain so a new root cannot inherit a cyclic mount.
        let model_key = ("source placements", include_nested);
        let cached = if share_model && !live {
            revision.projections(py)?.call_method1("get", (model_key,))?
        } else { none(py) };
        let mut staged = !cached.is_none();
        let src = if let Some(editor) = editor { editor } else if staged { cached } else {
            let src = module(py, "built_core.scene")?.getattr("Scene")?.call0()?;
            let kw = PyDict::new(py);
            kw.set_item("progress", progress.map_or_else(|| none(py), |p| p.clone()))?;
            kw.set_item("include_links", include_nested)?;
            kw.set_item("link_meshes", link_meshes.map_or_else(|| none(py), |p| p.clone()))?;
            module(py, "built_core.formats.igz")?.getattr("load_into")?.call((&src, path_of(py, path)?), Some(&kw))?;
            staged = share_model && select.is_none_or(|s| s.is_none()) && links::linked_groups(&src, None)?.is_empty();
            if !include_nested {
                for group in links::linked_groups(&src, None)? {
                    group.call_method0("_detach")?;
                }
            }
            src
        };
        // Pin the position before reading the projection. An edit arriving
        // during preparation must still be visible to its first subscriber.
        let lease = src.getattr_opt("_document_lease")?;
        let baseline = lease.as_ref().map(|lease| -> PyResult<_> {
            Ok(lease.extract::<Py<crate::document_registry::DocumentLease>>()?.get().journal().1.position())
        }).transpose()?;
        // The source's tag table outlives the component (which consumes
        // the scene's meshes, not its tags).
        let dict_of = |name: &str| -> PyResult<Bound<'py, PyDict>> {
            let out = PyDict::new(py);
            if let Some(v) = src.getattr_opt(name)?.filter(|v| v.is_truthy().unwrap_or(false)) {
                out.call_method1("update", (v,))?;
            }
            Ok(out)
        };
        let tags = PyDict::new(py);
        if let Some(errors) = src.getattr_opt("link_errors")?.filter(|e| e.is_truthy().unwrap_or(false)) {
            tags.set_item("_link_errors", errors)?;
        }
        let layers = PyList::empty(py);
        for ly in src.getattr("layers")?.try_iter()? {
            layers.append(ly?.call_method0("to_dict")?)?;
        }
        let repairs = src.getattr("load_repairs")?.extract::<usize>()?;
        if repairs > 0 { tags.set_item("_load_repairs", repairs)?; }
        tags.set_item("layers", layers)?;
        let folders = PyList::empty(py);
        if let Some(f) = src.getattr_opt("layer_folders")?.filter(|f| f.is_truthy().unwrap_or(false)) {
            for x in f.try_iter()? {
                folders.append(x?)?;
            }
        }
        tags.set_item("folders", folders)?;
        tags.set_item("folder_visibility", dict_of("folder_visibility")?)?;
        tags.set_item("folder_names", dict_of("layer_folder_names")?)?;
        tags.set_item("parents", dict_of("folder_parents")?)?;
        let vocabulary = module(py, "core.bim_registry")?.call_method1("get", (&src,))?;
        let nodes = vocabulary.call_method1("get", ("structure", PyDict::new(py)))?.call_method1("get", ("nodes", PyDict::new(py)))?;
        if nodes.is_truthy()? {
            let resolve = module(py, "built_core.structure")?.getattr("resolve")?;
            let structure = PyDict::new(py);
            for item in nodes.call_method0("items")?.try_iter()? {
                let (k, node): (Obj<'py>, Obj<'py>) = item?.extract()?;
                let entry = PyDict::new(py);
                entry.call_method1("update", (&node,))?;
                entry.set_item("recipe", resolve.call1((&vocabulary, &k))?)?;
                structure.set_item(k, entry)?;
            }
            tags.set_item("structure", structure)?;
        }
        let materials = dict_of("materials")?;
        if live && !project {
            for (name, mat) in materials.copy()?.iter() {
                materials.set_item(name, copy_material(&mat)?)?;
            }
        }
        let select = select.filter(|s| !s.is_none());
        links::validate_select(&select.map_or_else(|| none(py), |s| s.clone()))?;
        let figure = module(py, "built_core.document_insert")?.getattr("is_scale_figure")?;
        let mut groups = Vec::new();
        for g in src.getattr("_root")?.getattr("children")?.try_iter()? {
            let g = g?;
            if (include_nested || !links::is_linked(&g)?) && !figure.call1((&g,))?.is_truthy()? {
                groups.push(g);
            }
        }
        let (groups, mesh) = match select {
            Some(sel) => subset(py, &src, path, sel, groups, include_nested)?,
            None => (groups, src.getattr("loose_mesh")?),
        };
        let indexed = staged || (live && project && select.is_none());
        let (groups, mesh) = if live && !indexed {
            let mut meshes = std::collections::HashMap::new();
            fn detached_mesh<'py>(mesh: &Obj<'py>, meshes: &mut std::collections::HashMap<usize, Obj<'py>>) -> PyResult<Obj<'py>> {
                let key = mesh.as_ptr() as usize;
                if let Some(copy) = meshes.get(&key) { return Ok(copy.clone()); }
                let copy = links::own_mesh(mesh)?;
                copy.setattr("_mount_source_definition", crate::element_ids::definition_uid(mesh)?)?;
                meshes.insert(key, copy.clone());
                Ok(copy)
            }
            fn project<'py>(group: &Obj<'py>, cls: &Obj<'py>, fields: &[Bound<'py, PyString>], include_nested: bool, meshes: &mut std::collections::HashMap<usize, Obj<'py>>) -> PyResult<Obj<'py>> {
                let copy = links::clone_shell(group, cls, fields)?;
                copy.setattr("mesh", detached_mesh(&group.getattr("mesh")?, meshes)?)?;
                let mut children = Vec::new();
                for child in group.getattr("children")?.try_iter()? {
                    let child = child?;
                    if include_nested || !links::is_linked(&child)? {
                        children.push(project(&child, cls, fields, include_nested, meshes)?);
                    }
                }
                copy.setattr("children", PyList::new(group.py(), children)?)?;
                Ok(copy)
            }
            let (cls, fields) = links::group_fields(py)?;
            let projected = groups.iter().map(|g| project(g, &cls, &fields, include_nested, &mut meshes)).collect::<PyResult<_>>()?;
            (projected, detached_mesh(&mesh, &mut meshes)?)
        } else { (groups, mesh) };
        let kw = PyDict::new(py);
        kw.set_item("name", path_of(py, path)?.getattr("stem")?)?;
        let comp = module(py, "built_core.group")?.getattr("LinkedDefinition")?.call((mesh,), Some(&kw))?;
        crate::live::linked_templates::attach(&src, &comp, path)?;
        if live {
            comp.setattr("_document_lease", Py::new(py, revision.mount_editor(py, &src)?)?)?;
        } else if let Some(lease) = lease { comp.setattr("_document_lease", lease)?; }
        if let Some(position) = baseline { comp.setattr("_mount_position", position)?; }
        if include_nested {
            let root = src.getattr("_root")?;
            let configs = root.call_method0("_link_configs")?;
            if configs.is_truthy()? {
                let mounts = PyList::empty(py);
                let mut pending = groups.clone();
                while let Some(group) = pending.pop() {
                    if let Some(record) = links::link_of(&group)? {
                        let config = links::definition_key(&record.get_item("path")?, &get(&record, "select")?,
                            &record.call_method1("get", ("include_nested", true))?)?;
                        let def = root.call_method1("_link_definition", (&config,))?;
                        if !def.is_none() {
                            let child = def.get_item(0)?;
                            mounts.append((group.getattr("uid")?, &child))?;
                        }
                    } else {
                        pending.extend(group.getattr("children")?.try_iter()?.collect::<PyResult<Vec<_>>>()?);
                    }
                }
                comp.setattr("_dependencies", mounts)?;
            }
        }
        if staged {
            comp.setattr("_source_placements", &src)?;
            revision.projections(py)?.set_item(model_key, &src)?;
        }
        if indexed {
            comp.setattr("_projection_inputs", PyList::new(py, groups)?)?;
        } else {
            comp.call_method1("adopt", (PyList::new(py, groups)?,))?;
        }
        Ok((comp, tags.into_any(), materials.into_any()))
    })();
    LOADING.with(|s| {
        let mut s = s.borrow_mut();
        if let Some(i) = s.iter().rposition(|k| *k == key) {
            s.remove(i);
        }
    });
    let (comp, tags, materials) = match read {
        Ok(r) => r,
        Err(e) if is_link_error(py, &e)? => return Err(e),
        Err(e) if e.is_instance_of::<pyo3::exceptions::PyException>(py) => {
            // Any reader failure.
            let wrapped = link_error(py, format!("{}: {}", name_of(py, path)?, e.value(py).str()?))?;
            wrapped.set_cause(py, Some(e));
            return Err(wrapped);
        }
        Err(e) => return Err(e),
    };
    if comp.getattr("xform")?.is_none() {
        comp.setattr("xform", module(py, "built_core")?.getattr("Matrix4")?.call0()?)?;
    }
    comp.setattr("component", true)?;
    PyTuple::new(py, [comp, tags, materials])
}

/// The source at `path` read into a definition renamed into the host: its
/// materials registered in `registry` (renamed where a name is the host's
/// already), its tags and paint on the host's names. `(definition, tags)`.
#[pyfunction]
#[pyo3(name = "link_read_definition", signature = (registry, path, select, include_nested, previous=None, *, progress=None))]
pub fn read_definition<'py>(registry: &Obj<'py>, path: &Obj<'py>, select: &Obj<'py>, include_nested: &Obj<'py>,
                            previous: Option<&Obj<'py>>, progress: Option<&Obj<'py>>) -> PyResult<Bound<'py, PyTuple>> {
    read_for_host(None, registry, path, select, include_nested, previous, progress)
}

fn dependency_stamps<'py>(paths: &Obj<'py>) -> PyResult<Bound<'py, PyDict>> {
    let py = paths.py();
    let stamps = PyDict::new(py);
    for path in paths.try_iter()? {
        let path = path?;
        match path_of(py, &path)?.call_method0("stat") {
            Ok(st) => stamps.set_item(path, (st.getattr("st_dev")?, st.getattr("st_ino")?, st.getattr("st_mtime_ns")?, st.getattr("st_size")?))?,
            Err(e) if e.is_instance_of::<pyo3::exceptions::PyOSError>(py) => stamps.set_item(path, py.None())?,
            Err(e) => return Err(e),
        }
    }
    Ok(stamps)
}

fn copy_material<'py>(mat: &Obj<'py>) -> PyResult<Obj<'py>> {
    let py = mat.py();
    let ty = mat.get_type();
    if ty.is(module(py, "built_core.materials")?.getattr("Material")?) {
        use crate::doc::{self, py::handle_key, Data};
        let out = ty.call_method1("__new__", (&ty,))?;
        let (from, to) = (handle_key(mat)?, handle_key(&out)?);
        let mut d = doc::lock();
        let Data::Material(data) = &d.need(from).map_err(pyo3::exceptions::PyValueError::new_err)?.data else {
            return Err(pyo3::exceptions::PyTypeError::new_err("Expected a material"));
        };
        let data = data.clone();
        d.node_mut(to).expect("new material").data = Data::Material(data);
        return Ok(out);
    }
    module(py, "copy")?.call_method1("deepcopy", (mat,))
}

/// Resolve source paint names through persistent material identities. Only the
/// adapter exposes names to face and placement consumers.
pub(crate) fn bind_materials<'py>(registry: &Obj<'py>, materials: &Obj<'py>, prior: &Obj<'py>)
    -> PyResult<(Bound<'py, PyDict>, Bound<'py, PyDict>)> {
    let py = registry.py();
    let register = module(py, "built_core.materials")?.getattr("register")?;
    let renamed = PyDict::new(py);
    let bindings = PyDict::new(py);
    if !prior.is_none() { bindings.call_method1("update", (prior,))?; }
    let mut by_uid = None;
    for (old, mat) in materials.cast::<PyDict>()?.iter() {
        let uid = crate::element_ids::material_uid(&mat)?;
        let mut alias = None;
        let mut owned = false;
        let mut saved_alias = None;
        if let Some(binding) = bindings.get_item(&uid)? {
            let name = binding.get_item("name")?;
            let id = binding.get_item("uid")?;
            owned = binding.call_method1("get", ("projected", false))?.is_truthy()?;
            if !registry.contains(&name)? {
                if by_uid.is_none() {
                    let names = PyDict::new(py);
                    for pair in registry.call_method0("items")?.try_iter()? {
                        let pair = pair?;
                        if let Some(key) = pair.get_item(1)?.getattr_opt("uid")?.filter(|v| !v.is_none()) {
                            names.set_item(key, pair.get_item(0)?)?;
                        }
                    }
                    by_uid = Some(names);
                }
                alias = by_uid.as_ref().unwrap().get_item(&id)?;
                if alias.is_none() && owned && binding.call_method1("get", ("alias", false))?.is_truthy()? {
                    saved_alias = Some(name);
                }
            } else if binding.call_method1("get", ("alias", false))?.is_truthy()?
                && registry.get_item(&name)?.getattr("uid")?.eq(&id)? {
                alias = Some(name);
            }
        }
        let explicit = alias.is_some() || saved_alias.is_some();
        let size = registry.len()?;
        let fin = if let Some(alias) = alias { alias } else if let Some(alias) = saved_alias {
            let copy = copy_material(&mat)?;
            copy.setattr("name", &alias)?;
            registry.set_item(&alias, copy)?;
            alias
        } else {
            // The common case installs an independently owned palette slot.
            if !registry.contains(&old)? && mat.getattr("name")?.eq(&old)? {
                registry.set_item(&old, copy_material(&mat)?)?;
                old.clone()
            } else {
                let name = register.call1((registry, &mat))?;
                if registry.get_item(&name)?.is(&mat) {
                    registry.set_item(&name, copy_material(&mat)?)?;
                }
                name
            }
        };
        let row = PyDict::new(py);
        row.set_item("uid", crate::element_ids::material_uid(&registry.get_item(&fin)?)?)?;
        row.set_item("name", &fin)?;
        if owned || registry.len()? > size { row.set_item("projected", true)?; }
        if explicit { row.set_item("alias", true)?; }
        bindings.set_item(uid, row)?;
        if !fin.eq(&old)? { renamed.set_item(old, fin)?; }
    }
    Ok((renamed, bindings))
}

pub(crate) fn read_for_host<'py>(host: Option<&Obj<'py>>, registry: &Obj<'py>, path: &Obj<'py>, select: &Obj<'py>,
    include_nested: &Obj<'py>, previous: Option<&Obj<'py>>, progress: Option<&Obj<'py>>) -> PyResult<Bound<'py, PyTuple>> {
    let py = path.py();
    let scope = match host { Some(scene) => links::namespace(scene, path)?, None => links::stem(path)? };
    // Definitions can be shared across hosts when their source revision, selector,
    // nesting policy and palette mapping agree. Reconciliation has its own mesh
    // reuse rules and must still evaluate the source.
    let cache = if host.is_some() && previous.is_none() && LOADING.with(|s| s.borrow().is_empty()) {
        crate::document_registry::DocumentRead::begin(&path.extract::<std::path::PathBuf>()?).ok()
    } else { None };
    let prior = if let Some(scene) = host {
        let entry = get(&links::registry_view(scene)?, &links::norm(path)?)?;
        if entry.is_none() { none(py) } else { get(&entry, "material_bindings")? }
    } else { none(py) };
    let config = (links::definition_key(path, select, include_nested)?, &scope);
    let version = match cache.as_ref().map(|r| r.editor(py)).transpose()?.flatten() {
        Some(editor) => {
            let editor = editor.bind(py);
            crate::doc::py::fresh(py)?;
            let root = crate::doc::py::handle_key(&editor.getattr("_root")?)?;
            let epoch = *crate::doc::lock().reader_epochs.entry(root).or_default();
            (root, epoch, editor.getattr("display_version")?).into_pyobject(py)?.into_any()
        },
        None => none(py),
    };
    if let Some(read) = &cache {
        let comp = read.projections(py)?.call_method1("get", (&config,))?;
        if !comp.is_none() {
            let tables = comp.getattr("_mount_tables")?;
            let deps = tables.get_item(3)?;
            if tables.get_item(4)?.eq(&version)? && dependency_stamps(&deps)?.eq(tables.get_item(5)?)?
                && !deps.try_iter()?.map(|p| p?.extract::<String>()).collect::<PyResult<Vec<_>>>()?.iter().any(|p| back_to_host(p)) {
                let staged = PyDict::new(py);
                staged.call_method1("update", (registry,))?;
                let (renamed, bindings) = bind_materials(staged.as_any(), &tables.get_item(1)?, &prior)?;
                if renamed.eq(tables.get_item(2)?)? {
                    read.verify()?;
                    registry.call_method1("update", (staged,))?;
                    let tags = tables.get_item(0)?.cast_into::<PyDict>()?.copy()?;
                    if !bindings.is_empty() { tags.set_item("_material_bindings", bindings)?; }
                    return PyTuple::new(py, [comp, tags.into_any()]);
                }
            }
        }
    }
    let filtered = !select.is_none() && select.contains("filter")?;
    let kw = PyDict::new(py);
    kw.set_item("filtered", filtered)?;
    kw.set_item("bindings", &prior)?;
    if filtered { kw.set_item("filter", select.get_item("filter")?)?; }
    if let Ok(ids) = select.get_item("uids").and_then(|v| v.extract::<Vec<String>>()) {
        kw.set_item("selected_uids", ids)?;
    }
    let reader = module(py, "built_core.link_meshes")?.getattr("LinkMeshes")?
        .call((path, registry, previous.map_or_else(|| none(py), |p| p.clone())), Some(&kw))?;
    let read = load_source_inner(path, Some(select), include_nested.is_truthy()?, Some(&reader), progress, host.is_some(), host.is_some() && previous.is_none())?;
    let (comp, tags, materials) = (read.get_item(0)?, read.get_item(1)?, read.get_item(2)?);
    let (renamed, bindings) = bind_materials(registry, &materials, &prior)?;
    if comp.hasattr("_document_lease")? {
        comp.setattr("_mount_style", (&scope, &renamed))?;
    }
    let layout = if let Some(inputs) = comp.getattr_opt("_projection_inputs")? {
        let preserve_stamps = if let Some(model) = comp.getattr_opt("_source_placements")? {
            match model.getattr_opt("_link_stamp_palette")? {
                Some(first) => first.eq(&renamed)?,
                None => { model.setattr("_link_stamp_palette", &renamed)?; true }
            }
        } else { false };
        let layout = super::mount_layout::MountLayout::prepare(&comp, &inputs, &scope, &renamed, include_nested.is_truthy()?, preserve_stamps)?;
        let layout = Py::new(py, layout)?;
        comp.setattr("_projection_layout", &layout)?;
        comp.delattr("_projection_inputs")?;
        Some(layout)
    } else {
        links::install_in_namespace(&comp, path, &reader.getattr("reused")?, &renamed, &scope)?;
        None
    };
    if !bindings.is_empty() { tags.set_item("_material_bindings", bindings)?; }
    if scope != links::stem(path)? { tags.set_item("_namespace", &scope)?; }
    if let Some(read) = cache {
        let deps = PySet::empty(py)?;
        if let Some(layout) = layout {
            for path in &layout.get().dependencies { deps.add(path)?; }
        } else {
            for group in module(py, "built_core")?.call_method1("purge_iter_groups", (PyList::new(py, [&comp])?,))?.try_iter()? {
                if let Some(rec) = links::link_of(&group?)? { deps.add(rec.get_item("path")?)?; }
            }
        }
        let stamps = dependency_stamps(deps.as_any())?;
        comp.setattr("_mount_tables", (&tags, materials, &renamed, &deps, version, stamps))?;
        read.verify()?;
        if !get(&tags, "_link_errors")?.is_truthy()? { read.projections(py)?.set_item(&config, &comp)?; }
    }
    PyTuple::new(py, [comp, tags])
}

/// Keep `comp` (a definition as read) as the layout the placements of
/// this configuration are projected from: the scene root holds one per
/// (path, subset, nested-link policy), and no placement owns it.
#[pyfunction]
#[pyo3(name = "link_hold")]
pub fn hold<'py>(scene: &Obj<'py>, path: &Obj<'py>, select: &Obj<'py>, include_nested: &Obj<'py>,
                 comp: &Obj<'py>, tags: &Obj<'py>) -> PyResult<()> {
    let py = scene.py();
    if let Some(root) = scene.getattr_opt("_root")?.filter(|r| !r.is_none()) {
        let key = links::definition_key(path, select, include_nested)?;
        root.call_method1("_set_link_definition", (key, PyTuple::new(py, [comp, tags])?))?;
    }
    Ok(())
}

fn mtime<'py>(path: &Obj<'py>) -> PyResult<Obj<'py>> {
    path.call_method0("stat")?.getattr("st_mtime_ns")
}

/// A copy of the .igz at `path` ready to place in `scene` (by the
/// placement tool, like an imported component), its tags brought in.
/// Raises `LinkError`.
#[pyfunction]
#[pyo3(name = "link_make", signature = (scene, path, host_path=None, select=None, *, include_nested=true))]
pub fn make_link<'py>(scene: &Obj<'py>, path: &Obj<'py>, host_path: Option<&Obj<'py>>, select: Option<&Obj<'py>>,
                      include_nested: bool) -> PyResult<Obj<'py>> {
    let py = scene.py();
    let path = path_of(py, path)?.call_method0("resolve")?;
    let host = host_path.filter(|h| !h.is_none());
    if let Some(h) = host {
        if same_document(&links::norm(&path)?, &links::norm(h)?) {
            return Err(link_error(py, "a document cannot link itself".into())?);
        }
    }
    let select = select.map_or_else(|| none(py), |s| s.clone());
    let nested = pyo3::types::PyBool::new(py, include_nested).to_owned().into_any();
    let palette = scene.getattr("materials")?;
    let staged = PyDict::new(py);
    staged.call_method1("update", (&palette,))?;
    let read = with_host(host, || read_for_host(Some(scene), staged.as_any(), &path, &select, &nested, None, None))?;
    palette.call_method1("update", (staged,))?;
    let (comp, tags) = (read.get_item(0)?, read.get_item(1)?);
    links::sync_tags(scene, &path, &tags)?;
    // The definition stays as read, held by the document's root; the
    // placement is projected from it.
    let kw = PyDict::new(py);
    kw.set_item("name", path.getattr("stem")?)?;
    let link = module(py, "built_core.group")?.getattr("Group")?.call((comp.getattr("mesh")?,), Some(&kw))?;
    link.setattr("xform", module(py, "built_core")?.getattr("Matrix4")?.call0()?)?;
    link.setattr("component", true)?;
    let ext = PyDict::new(py);
    ext.set_item(LINK_KEY, link_record(&path, host)?)?;
    link.setattr("ext", ext)?;
    let rec = link.getattr("ext")?.get_item(LINK_KEY)?;
    if !include_nested {
        rec.set_item("include_nested", false)?;
    }
    if !select.is_none() {
        rec.set_item("select", module(py, "copy")?.call_method1("deepcopy", (&select,))?)?;
    }
    links::populate(&link, &comp, false, None)?;
    hold(scene, &path, &select, &nested, &comp, &tags)?;
    links::entry(scene, &path)?.set_item("loaded_mtime_ns", mtime(&path)?)?;
    Ok(link)
}

/// Refresh one placement from disk with the chosen nested-link policy.
#[pyfunction]
#[pyo3(name = "link_set_include_nested")]
pub fn set_include_nested<'py>(scene: &Obj<'py>, group: &Obj<'py>, enabled: &Obj<'py>) -> PyResult<()> {
    let py = scene.py();
    let rec = links::link_of(group)?.ok_or_else(|| pyo3::exceptions::PyTypeError::new_err("not a link"))?;
    let path = rec.get_item("path")?;
    let select = get(&rec, "select")?;
    let read = read_for_host(Some(scene), &scene.getattr("materials")?, &path, &select, enabled, Some(group), None)?;
    let (comp, tags) = (read.get_item(0)?, read.get_item(1)?);
    links::sync_tags(scene, &path, &tags)?;
    links::populate(group, &comp, true, Some(&scene.getattr("selection")?))?;
    hold(scene, &path, &select, enabled, &comp, &tags)?;
    rec.set_item("include_nested", enabled)?;
    bump(scene)?;
    let _ = py;
    Ok(())
}

fn bump(scene: &Obj<'_>) -> PyResult<()> {
    let v = scene.getattr("version")?;
    scene.setattr("version", v.add(1)?)
}

/// Read `path` again and show it in every copy. Raises `LinkError` (the
/// copies keep what they showed).
#[pyfunction]
#[pyo3(name = "link_reload", signature = (scene, path, host_path=None, *, progress=None))]
pub fn reload<'py>(scene: &Obj<'py>, path: &Obj<'py>, host_path: Option<&Obj<'py>>, progress: Option<&Obj<'py>>) -> PyResult<()> {
    let path = path_of(scene.py(), path)?.call_method0("resolve")?;
    if links::is_packed(scene, &path)? { return Ok(()); }
    with_host(host_path.filter(|h| !h.is_none()), || reload_unpacked(scene, &path, progress))
}

pub(crate) fn reload_unpacked<'py>(scene: &Obj<'py>, path: &Obj<'py>, progress: Option<&Obj<'py>>) -> PyResult<()> {
    reload_if_current(scene, path, progress, false, || true).map(|_| ())
}

pub(super) fn reload_if_current<'py>(scene: &Obj<'py>, path: &Obj<'py>, progress: Option<&Obj<'py>>,
                                     placement_only: bool, current: impl FnOnce() -> bool) -> PyResult<bool> {
    let py = scene.py();
    // Prepare every subset before changing any placement or host material.
    let path = path_of(py, path)?.call_method0("resolve")?;
    let materials = PyDict::new(py);
    materials.call_method1("update", (scene.getattr("materials")?,))?;
    let mut roots: Vec<(Obj<'py>, Obj<'py>)> = Vec::new();
    for found in links::linked_groups(scene, Some(&path))? {
        let mut group = found.clone();
        // A nested copy wears every enclosing source's tag namespace and
        // uid mapping. Its outer definition also owns the packed policy.
        while let Some(parent) = links::linked_ancestor(&group.getattr("owner")?)? {
            group = parent;
        }
        let source = path_of(py, &links::link_of(&group)?.expect("a link").get_item("path")?)?.call_method0("resolve")?;
        if (group.is(&found) || !links::is_packed(scene, &source)?) && !roots.iter().any(|(g, _)| g.is(&group)) {
            roots.push((group, source));
        }
    }
    let mut definitions: Vec<(String, Obj<'py>, Obj<'py>)> = Vec::new();
    let mut prepared: Vec<(Obj<'py>, Obj<'py>)> = Vec::new();
    let mut held: Vec<(Obj<'py>, Obj<'py>, Obj<'py>, Obj<'py>, Obj<'py>)> = Vec::new();
    let mut tags_by_path: Vec<(Obj<'py>, Obj<'py>)> = Vec::new();
    for (group, source) in &roots {
        let rec = links::link_of(group)?.expect("a link");
        let nested = rec.call_method1("get", ("include_nested", true))?;
        let select = get(&rec, "select")?;
        let config = format!("{}\0{}\0{}", source.str()?, select.repr()?, nested.repr()?);
        let (comp, tags) = match definitions.iter().find(|(c, _, _)| *c == config) {
            Some((_, comp, tags)) => (comp.clone(), tags.clone()),
            None => {
                let read = read_for_host(Some(scene), &materials, source, &select, &nested, Some(group), progress)?;
                let (comp, tags) = (read.get_item(0)?, read.get_item(1)?);
                definitions.push((config, comp.clone(), tags.clone()));
                (comp, tags)
            }
        };
        prepared.push((group.clone(), comp.clone()));
        match tags_by_path.iter_mut().find(|(p, _)| p.eq(source).unwrap_or(false)) {
            Some(slot) => slot.1 = tags.clone(),
            None => tags_by_path.push((source.clone(), tags.clone())),
        }
        held.push((source.clone(), select, nested, comp, tags));
    }
    if prepared.is_empty() || !current() {
        return Ok(false);
    }
    let before = scene.getattr("display_version")?;
    let mut swaps: Option<Vec<(Obj<'py>, usize)>> = Some(Vec::new());
    scene.getattr("materials")?.call_method1("update", (&materials,))?;
    let selection = scene.getattr("selection")?;
    for (group, comp) in &prepared {
        match links::populate_revision(group, comp, true, Some(&selection), placement_only)? {
            None => swaps = None,
            Some(changed) => {
                if let Some(s) = swaps.as_mut() {
                    s.extend(changed);
                }
            }
        }
    }
    // The definitions swap: each configuration read is the one held now.
    for (source, select, nested, comp, tags) in &held {
        hold(scene, source, select, nested, comp, tags)?;
    }
    for (source, tags) in &tags_by_path {
        if links::sync_tags(scene, source, tags)? {
            swaps = None;
        }
        links::entry(scene, source)?.set_item("loaded_mtime_ns", mtime(source)?)?;
    }
    bump(scene)?;
    // A view that has exactly the previous revision can retain every
    // matrix, paint and pick id. A missed revision or a tree or tag change
    // uses its diff.
    let swaps = match swaps {
        None => none(py),
        Some(s) => {
            let l = PyList::empty(py);
            for (g, id) in s {
                l.append((g, id))?;
            }
            l.into_any()
        }
    };
    scene.setattr("_link_mesh_changes", (before, scene.getattr("display_version")?, swaps))?;
    Ok(true)
}

/// A progress callback for one source of several.
#[pyclass(module = "built_core")]
struct SourceProgress {
    progress: Py<PyAny>,
    index: usize,
    count: usize,
    name: String,
}

#[pymethods]
impl SourceProgress {
    fn __call__(&self, py: Python<'_>, fraction: f64, phase: &Bound<'_, PyAny>) -> PyResult<()> {
        let at = (self.index as f64 + fraction) / self.count as f64;
        self.progress.call1(py, (at, format!("{} ({}/{}) · {}", self.name, self.index + 1, self.count, phase.str()?)))?;
        Ok(())
    }

    fn __traverse__(&self, visit: pyo3::PyVisit<'_>) -> Result<(), pyo3::PyTraverseError> {
        visit.call(&self.progress)
    }
}

/// Fill the linked copies of a document just opened from their sources
/// (packed ones keep what the file holds). `{path: error}` for the
/// sources that could not be read: their copies stay empty placements,
/// kept, so a later save does not lose the link.
#[pyfunction]
#[pyo3(name = "link_resolve", signature = (scene, host_path=None, *, progress=None))]
pub fn resolve<'py>(scene: &Obj<'py>, host_path: Option<&Obj<'py>>, progress: Option<&Obj<'py>>) -> PyResult<Bound<'py, PyDict>> {
    let py = scene.py();
    let host = host_path.filter(|h| !h.is_none());
    if let Some(h) = host {
        let key = links::norm(h)?;
        if !LOADING.with(|s| s.borrow().contains(&key)) {
            // The document being opened is part of the chain: a source
            // that links back to it is a cycle.
            LOADING.with(|s| s.borrow_mut().push(key.clone()));
            let out = resolve(scene, host_path, progress);
            LOADING.with(|s| {
                let mut s = s.borrow_mut();
                if let Some(i) = s.iter().rposition(|k| *k == key) {
                    s.remove(i);
                }
            });
            return out;
        }
    }
    let errors = PyDict::new(py);
    for g in links::linked_groups(scene, None)? {
        // A packed copy keeps what the file holds, and is not read again:
        // its parts read-only all the same.
        links::adopt_parts(&g)?;
        let link = links::link_of(&g)?.expect("a link");
        follow_locator(scene, &link, host)?;
    }
    let mut paths = Vec::new();
    for p in links::sources(scene)? {
        let p = PyString::new(py, &p).into_any();
        if !links::is_packed(scene, &p)? {
            paths.push(p);
        }
    }
    let count = paths.len();
    let progress = progress.filter(|p| p.is_truthy().unwrap_or(false));
    for (index, path) in paths.iter().enumerate() {
        let report = match progress {
            Some(p) => {
                let r = Py::new(py, SourceProgress { progress: p.clone().unbind(), index, count, name: name_of(py, path)? })?;
                r.call1(py, (0.0, "Reading linked document…"))?;
                Some(r.into_any().into_bound(py))
            }
            None => None,
        };
        match reload(scene, path, host, report.as_ref()) {
            Ok(()) => {
                for group in links::linked_groups(scene, Some(path))? {
                    if let Some(def) = links::definition_of(&group)? {
                        let nested = get(&def.get_item(1)?, "_link_errors")?;
                        if !nested.is_none() { errors.call_method1("update", (nested,))?; }
                    }
                }
            }
            Err(e) if is_link_error(py, &e)? => errors.set_item(path, e.value(py).str()?)?,
            Err(e) => return Err(e),
        }
    }
    scene.setattr("link_errors", &errors)?;
    Ok(errors)
}

/// Show `path`'s tags as the source has them again.
#[pyfunction]
#[pyo3(name = "link_clear_overrides", signature = (scene, path, host_path=None))]
pub fn clear_overrides<'py>(scene: &Obj<'py>, path: &Obj<'py>, host_path: Option<&Obj<'py>>) -> PyResult<()> {
    let py = scene.py();
    let entry = links::entry(scene, path)?;
    entry.set_item("overrides", PyDict::new(py))?;
    entry.call_method1("pop", ("folder_overrides", py.None()))?;
    let folders = get(&entry, "source_folder_visible")?;
    if !folders.is_none() {
        scene.getattr("folder_visibility")?.call_method1("update", (folders,))?;
    }
    // Back to what the source said, so the reload does not read the old
    // override as a new one.
    let last = get(&entry, "source_visible")?;
    if last.is_truthy()? {
        for item in last.call_method0("items")?.try_iter()? {
            let (name, vis): (Obj<'py>, Obj<'py>) = item?.extract()?;
            let ly = scene.call_method1("layer", (name,))?;
            if !ly.is_none() {
                ly.setattr("visible", vis.is_truthy()?)?;
            }
        }
    }
    reload(scene, path, host_path, None)
}

/// Rewrite each link's `rel` for the host's new location (Save As).
#[pyfunction]
#[pyo3(name = "link_refresh_paths")]
pub fn refresh_paths<'py>(scene: &Obj<'py>, host_path: &Obj<'py>) -> PyResult<()> {
    for g in links::linked_groups(scene, None)? {
        let rec = links::link_of(&g)?.expect("a link");
        let fresh = link_record(&rec.get_item("path")?, Some(host_path))?;
        g.getattr("ext")?.get_item(LINK_KEY)?.call_method1("update", (fresh,))?;
    }
    Ok(())
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(locate, m)?)?;
    m.add_function(wrap_pyfunction!(link_record, m)?)?;
    m.add_function(wrap_pyfunction!(load_source, m)?)?;
    m.add_function(wrap_pyfunction!(read_definition, m)?)?;
    m.add_function(wrap_pyfunction!(hold, m)?)?;
    m.add_function(wrap_pyfunction!(make_link, m)?)?;
    m.add_function(wrap_pyfunction!(set_include_nested, m)?)?;
    m.add_function(wrap_pyfunction!(reload, m)?)?;
    m.add_function(wrap_pyfunction!(resolve, m)?)?;
    m.add_function(wrap_pyfunction!(clear_overrides, m)?)?;
    m.add_function(wrap_pyfunction!(refresh_paths, m)?)?;
    m.add_class::<SourceProgress>()?;
    Ok(())
}
