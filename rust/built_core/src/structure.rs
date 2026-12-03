// SPDX-License-Identifier: GPL-3.0-or-later
//! Structure membership and filing are planned against the live placement tree.
//! Registry lookup and IFC patch construction remain with the records adapter.
use pyo3::{
    exceptions::PyValueError,
    prelude::*,
    types::{PyDict, PyList, PySet, PyString, PyTuple},
};
use std::collections::HashSet;
type Obj<'py> = Bound<'py, PyAny>;
fn empty<'py>(py: Python<'py>) -> Obj<'py> {
    PyDict::new(py).into_any()
}
fn get<'py>(map: &Obj<'py>, key: &str) -> PyResult<Obj<'py>> {
    map.call_method1("get", (key,))
}
fn none<'py>(py: Python<'py>) -> Obj<'py> {
    py.None().into_bound(py)
}
fn items<'py>(map: &Obj<'py>) -> PyResult<Vec<(Obj<'py>, Obj<'py>)>> {
    map.call_method0("items")?
        .try_iter()?
        .map(|p| {
            let p = p?;
            Ok((p.get_item(0)?, p.get_item(1)?))
        })
        .collect()
}
fn list<'py>(value: &Obj<'py>) -> PyResult<Vec<Obj<'py>>> {
    value.try_iter()?.collect()
}
fn text(value: &Obj<'_>) -> PyResult<String> {
    Ok(value.str()?.to_string())
}
fn node(group: &Obj<'_>) -> PyResult<Option<String>> {
    let ext = group.getattr("ext")?;
    if !ext.is_truthy()? {
        return Ok(None);
    }
    let member = get(&ext, "structure")?;
    if member.is_truthy()? {
        get(&member, "node")?.extract()
    } else {
        Ok(None)
    }
}

#[pyfunction]
pub(crate) fn structure_lineage(nodes: &Obj<'_>, key: &Obj<'_>) -> PyResult<Vec<String>> {
    if !key.is_instance_of::<PyString>() || !nodes.contains(key)? {
        return Err(PyValueError::new_err(format!(
            "Unknown structure node: {}",
            text(key)?
        )));
    }
    let mut path = Vec::new();
    let mut seen = HashSet::new();
    let mut current = Some(key.extract::<String>()?);
    while let Some(k) = current {
        if !seen.insert(k.clone()) || !nodes.contains(&k)? {
            return Err(PyValueError::new_err(format!(
                "Unknown or cyclic structure node: {k}"
            )));
        }
        current = nodes.get_item(&k)?.get_item("parent")?.extract()?;
        path.push(k);
    }
    path.reverse();
    Ok(path)
}

/// Choice labels must still identify one node when siblings have the same name.
#[pyfunction]
pub(crate) fn filing_choices(
    nodes: &Obj<'_>,
) -> PyResult<std::collections::BTreeMap<String, String>> {
    let mut choices = std::collections::BTreeMap::<String, String>::new();
    let mut paths = Vec::new();
    let mut duplicate = HashSet::new();
    let mut seen = HashSet::new();
    for (key, _) in items(nodes)? {
        let path = structure_lineage(nodes, &key)?;
        let mut labels = Vec::new();
        for ancestor in path {
            let node = nodes.get_item(ancestor)?;
            if node.contains("source")? {
                labels.clear();
                break;
            }
            labels.push(node.get_item("name")?.extract::<String>()?);
        }
        if !labels.is_empty() {
            let label = labels.join(" › ");
            if !seen.insert(label.clone()) {
                duplicate.insert(label.clone());
            }
            paths.push((label, key.extract::<String>()?));
        }
    }
    for (label, key) in paths {
        let label = if duplicate.contains(&label) {
            let mut qualified = format!("{label} ({key})");
            while seen.contains(&qualified) || choices.contains_key(&qualified) {
                qualified.push('·');
            }
            qualified
        } else {
            label
        };
        choices.insert(label, key);
    }
    Ok(choices)
}

type Entry = (Py<PyAny>, Option<String>, bool);
#[pyclass(module = "built_core")]
pub(crate) struct StructurePlacements {
    stack: Vec<Entry>,
    pending: Option<(Py<PyAny>, Option<String>)>,
    seen: HashSet<usize>,
    link: Py<PyAny>,
}
#[pymethods]
impl StructurePlacements {
    #[new]
    fn new(scene: &Obj<'_>) -> PyResult<Self> {
        let groups = list(&scene.getattr("groups")?)?;
        Ok(Self {
            stack: groups
                .into_iter()
                .rev()
                .map(|g| (g.unbind(), None, true))
                .collect(),
            pending: None,
            seen: HashSet::new(),
            link: crate::model::module(scene.py(), "built_core")?.getattr("link_of")?.unbind(),
        })
    }
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }
    fn __next__(&mut self, py: Python<'_>) -> PyResult<Option<Entry>> {
        if let Some((parent, source)) = self.pending.take() {
            let children = parent.bind(py).getattr("children")?;
            if children.is_truthy()? {
                self.stack.extend(
                    list(&children)?
                        .into_iter()
                        .rev()
                        .map(|g| (g.unbind(), source.clone(), false)),
                );
            }
        }
        while let Some((group, mut source, root)) = self.stack.pop() {
            if !self.seen.insert(group.as_ptr() as usize) {
                continue;
            }
            let link = self.link.bind(py).call1((group.bind(py),))?;
            if link.is_truthy()? {
                source = link.get_item("path")?.extract()?;
            }
            self.pending = Some((group.clone_ref(py), source.clone()));
            return Ok(Some((group, source, root)));
        }
        Ok(None)
    }
}

#[pyfunction]
pub(crate) fn structure_targets<'py>(scene: &Obj<'py>, uids: &Obj<'py>) -> PyResult<Vec<Obj<'py>>> {
    let py = scene.py();
    let sequence = |v: &Obj<'_>| v.is_instance_of::<PyTuple>() || v.is_instance_of::<PyList>();
    let invalid = || PyValueError::new_err("uids must be a nonempty list of strings or UID paths");
    if !sequence(uids) || uids.is_empty()? {
        return Err(invalid());
    }
    let paths = PyDict::new(py);
    let mut addresses = Vec::new();
    for uid in uids.try_iter()? {
        let mut uid = uid?;
        if sequence(&uid) {
            let keys = list(&uid)?;
            if keys.is_empty() || !keys.iter().all(|k| k.is_instance_of::<PyString>()) {
                return Err(invalid());
            }
            uid = PyTuple::new(py, keys)?.into_any();
            let target = scene.call_method1("resolve_occurrence", (&uid,))?;
            if target.is_none() {
                return Err(PyValueError::new_err(format!(
                    "Unknown occurrence path {}",
                    uid.repr()?
                )));
            }
            paths
                .call_method1("setdefault", (target, PyList::empty(py)))?
                .call_method1("append", (&uid,))?;
        } else if !uid.is_instance_of::<PyString>() {
            return Err(invalid());
        }
        addresses.push(uid);
    }
    let wanted = PySet::new(py, &addresses)?;
    let targets = PyDict::new(py);
    let mut walk = StructurePlacements::new(scene)?;
    while let Some((group, source, _)) = walk.__next__(py)? {
        let group = group.into_bound(py);
        let uid = group.getattr("uid")?;
        let keys = paths.get_item(&group)?;
        if wanted.contains(&uid)? || keys.is_some() {
            if let Some(src) = source.filter(|s| !s.is_empty()) {
                return Err(PyValueError::new_err(format!(
                    "Linked placement is read-only: {} ({src})",
                    text(&uid)?
                )));
            }
            if wanted.contains(&uid)? {
                targets.set_item(&uid, &group)?;
            }
            if let Some(keys) = keys {
                for key in keys.try_iter()? {
                    targets.set_item(key?, &group)?;
                }
            }
        }
    }
    let mut missing = Vec::new();
    for uid in wanted.iter() {
        if !targets.contains(&uid)? {
            missing.push(text(&uid)?);
        }
    }
    if !missing.is_empty() {
        missing.sort();
        return Err(PyValueError::new_err(format!(
            "Unknown uids: {}",
            missing.join(", ")
        )));
    }
    let seen = PySet::empty(py)?;
    let mut out = Vec::new();
    for uid in addresses {
        let group = targets.as_any().get_item(uid)?;
        if !seen.contains(&group)? {
            seen.add(&group)?;
            out.push(group);
        }
    }
    Ok(out)
}

type Prior<'py> = (bool, bool, Obj<'py>);
#[pyfunction]
pub(crate) fn set_structure_nodes<'py>(
    targets: &Obj<'py>,
    key: &Obj<'py>,
) -> PyResult<Vec<Prior<'py>>> {
    let py = targets.py();
    let copy = py.import("copy")?.getattr("deepcopy")?;
    let mut prior = Vec::new();
    for group in targets.try_iter()? {
        let group = group?;
        let old = group.getattr("ext")?;
        let ext = if old.is_truthy()? {
            py.get_type::<PyDict>().call1((&old,))?
        } else {
            empty(py)
        };
        prior.push((
            old.is_none(),
            ext.contains("structure")?,
            copy.call1((get(&ext, "structure")?,))?,
        ));
        if key.is_none() {
            ext.call_method1("pop", ("structure", py.None()))?;
        } else {
            let member = PyDict::new(py);
            member.set_item("node", key)?;
            ext.set_item("structure", member)?;
        }
        group.setattr("ext", if ext.is_truthy()? { ext } else { none(py) })?;
    }
    Ok(prior)
}
#[pyfunction]
pub(crate) fn plan_filing<'py>(
    scene: &Obj<'py>,
    groups: Vec<Obj<'py>>,
    registry: &Obj<'py>,
    key: &Obj<'py>,
    changes: &Obj<'py>,
) -> PyResult<Vec<Obj<'py>>> {
    let py = scene.py();
    let api = py.import("built_core.structure")?;
    let recipe = api.call_method1("resolve", (registry, key))?;
    let nodes = api.call_method1("_nodes", (registry,))?;
    for k in structure_lineage(&nodes, key)? {
        if nodes.get_item(k)?.contains("source")? {
            return Err(PyValueError::new_err("Linked structure is read-only"));
        }
    }
    let tag = recipe.get_item("tag")?;
    let folders = recipe.get_item("folder")?;
    let existing = scene.getattr("layer_folders")?;
    let old_parents = scene.getattr("folder_parents")?;
    let parents = PyDict::new(py);
    let mut folder = none(py);
    let mut changed = false;
    for name in folders.try_iter()? {
        let name = name?;
        if parents.contains(&name)? {
            return Err(PyValueError::new_err(format!(
                "Folder names must identify a single path: {}",
                text(&PyString::new(py, "/").call_method1("join", (&folders,))?)?
            )));
        }
        parents.set_item(&name, &folder)?;
        changed |= !existing.contains(&name)?
            || !old_parents.call_method1("get", (&name,))?.eq(&folder)?;
        folder = name;
    }
    if tag.eq(api.getattr("DEFAULT_LAYER")?)? && folder.is_truthy()? {
        return Err(PyValueError::new_err(
            "The default layer cannot be moved into a folder",
        ));
    }
    let layer = scene.call_method1("layer", (&tag,))?;
    let move_layer = layer.is_truthy()? && !layer.getattr("folder")?.eq(&folder)?;
    changed |= !layer.is_truthy()? || move_layer;
    let mut commands = Vec::new();
    let mut moved = Vec::new();
    let mut filed = Vec::new();
    if !groups.is_empty() && changed {
        let new_uid = api.getattr("new_uid")?;
        let entry = PyDict::new(py);
        entry.set_item("name", &tag)?;
        entry.set_item("folder", &folder)?;
        entry.set_item("uid", new_uid.call0()?)?;
        let uids = PyDict::new(py);
        for f in folders.try_iter()? {
            let f = f?;
            if !existing.contains(&f)? {
                uids.set_item(f, new_uid.call0()?)?;
            }
        }
        let template = PyDict::new(py);
        template.set_item("layers", vec![entry])?;
        template.set_item("folders", folders)?;
        template.set_item("folder_parents", parents)?;
        template.set_item("folder_uids", uids)?;
        commands.push(api.call_method1("_EnsureStructureLayers", (template,))?);
        if move_layer {
            commands.push(api.call_method1("_MoveTag", (layer, folder))?);
        }
    }
    for group in groups {
        let fields = PyList::empty(py);
        if !api.call_method1("node_of", (&group,))?.eq(key)? {
            filed.push(group.clone());
            fields.append("node")?;
        }
        if !api.call_method1("layer_of", (&group,))?.eq(&tag)? {
            moved.push(group.clone());
            fields.append("tag")?;
        }
        if changed {
            fields.append("folder")?;
        }
        let patch = api.call_method1("_patch", (&group, &recipe, registry))?;
        if patch.is_truthy()? {
            let kwargs = PyDict::new(py);
            kwargs.set_item("normalize_values", false)?;
            commands.push(
                api.getattr("SetRecordCommand")?
                    .call((vec![group.clone()], &patch), Some(&kwargs))?,
            );
            fields.call_method1("extend", (patch,))?;
        }
        if !fields.is_empty() {
            changes.set_item(group.getattr("uid")?, fields)?;
        }
    }
    if !moved.is_empty() {
        commands.push(api.call_method1("AssignLayerCommand", (moved, tag))?);
    }
    if !filed.is_empty() {
        commands.push(api.call_method1("SetStructureNodeCommand", (filed, key))?);
    }
    Ok(commands)
}

#[pyfunction]
pub(crate) fn check_filing_paths(
    scene: &Obj<'_>,
    registry: &Obj<'_>,
    batches: &Obj<'_>,
) -> PyResult<()> {
    let py = scene.py();
    let api = py.import("built_core.structure")?;
    let nodes = api.call_method1("_nodes", (registry,))?;
    // Error order follows the interpreter's occupied-node set.
    let pending = PySet::empty(py)?;
    let occupied = PySet::empty(py)?;
    for (key, groups) in items(batches)? {
        if groups.is_truthy()? {
            occupied.add(key)?;
        }
        for g in groups.try_iter()? {
            pending.add(g?.getattr("uid")?)?;
        }
    }
    let mut walk = StructurePlacements::new(scene)?;
    while let Some((g, src, _)) = walk.__next__(py)? {
        if src.is_some_and(|s| !s.is_empty()) || pending.contains(g.bind(py).getattr("uid")?)? {
            continue;
        }
        if let Some(k) = node(g.bind(py))? {
            if nodes.contains(&k)? {
                occupied.add(k)?;
            }
        }
    }
    let tags = PyDict::new(py);
    let parents = PyDict::new(py);
    for key in occupied.iter() {
        let recipe = api.call_method1("resolve", (registry, key))?;
        let folders = recipe.get_item("folder")?;
        let tag = recipe.get_item("tag")?;
        if !tags
            .call_method1("setdefault", (&tag, &folders))?
            .eq(&folders)?
        {
            return Err(PyValueError::new_err(format!(
                "Conflicting folder paths for tag: {}",
                text(&tag)?
            )));
        }
        let mut parent = none(py);
        for name in folders.try_iter()? {
            let name = name?;
            if !parents
                .call_method1("setdefault", (&name, &parent))?
                .eq(&parent)?
            {
                return Err(PyValueError::new_err(format!(
                    "Conflicting parents for folder: {}",
                    text(&name)?
                )));
            }
            parent = name;
        }
    }
    Ok(())
}

#[pyfunction]
pub(crate) fn resync_filing<'py>(
    scene: &Obj<'py>,
    registry: &Obj<'py>,
    keys: &Obj<'py>,
) -> PyResult<(Obj<'py>, Bound<'py, PyDict>)> {
    let py = scene.py();
    let api = py.import("built_core.structure")?;
    let nodes = api.call_method1("_nodes", (registry,))?;
    let chosen = PySet::new(py, list(if keys.is_none() { &nodes } else { keys })?)?;
    for key in chosen.iter() {
        if !nodes.contains(key)? {
            return Err(PyValueError::new_err("Unknown resync node"));
        }
    }
    let batches = PyDict::new(py);
    for row in api
        .call_method1("_memberships", (scene, registry))?
        .try_iter()?
    {
        let row = row?;
        let src = row.get_item(1)?;
        let key = row.get_item(3)?;
        if !src.is_truthy()? && nodes.contains(&key)? {
            batches
                .call_method1("setdefault", (key, PyList::empty(py)))?
                .call_method1("append", (row.get_item(0)?,))?;
        }
    }
    check_filing_paths(scene, registry, batches.as_any())?;
    let report = PyDict::new(py);
    let mut commands = Vec::new();
    for (key, groups) in batches {
        let lineage = structure_lineage(&nodes, &key)?;
        if !chosen.call_method1("isdisjoint", (lineage,))?.is_truthy()? {
            commands.extend(plan_filing(
                scene,
                list(&groups)?,
                registry,
                &key,
                report.as_any(),
            )?);
        }
    }
    Ok((api.call_method1("CompoundCommand", (commands,))?, report))
}

/// Apply the active node's recipe to a newly placed occurrence, in the same
/// history transaction as creation. Return the inverse for direct replay.
#[pyfunction]
pub(crate) fn file_created_placement<'py>(
    scene: &Obj<'py>,
    group: &Obj<'py>,
) -> PyResult<Option<Obj<'py>>> {
    let py = scene.py();
    let data = scene.getattr("plugin_data")?;
    if !data.contains("bim_registry")? && !data.contains("project")? {
        return Ok(None);
    }
    let api = py.import("built_core.structure")?;
    let registry = api.getattr("bim_registry")?.call_method1("get", (scene,))?;
    let section = get(&registry, "structure")?;
    if !section.is_truthy()? {
        return Ok(None);
    }
    let key = get(&section, "active")?;
    if !key.is_truthy()? {
        return Ok(None);
    }
    let groups = PyList::new(py, [group])?;
    let batches = PyDict::new(py);
    batches.set_item(&key, groups)?;
    check_filing_paths(scene, &registry, batches.as_any())?;
    let steps = plan_filing(scene, vec![group.clone()], &registry, &key, &empty(py))?;
    let command = api.call_method1("CompoundCommand", (steps,))?;
    command.call_method1("do", (scene,))?;
    Ok(Some(command))
}

/// Classes a recipe gives the parts and assemblies it makes (a plate, a
/// bolt, a lining, a junction's assembly). The active drawing node files the
/// members a user draws; it must not turn these into its own class.
pub(crate) const OWN_CLASSES: &[&str] = &[
    "IfcPlate",
    "IfcFastener",
    "IfcMechanicalFastener",
    "IfcDiscreteAccessory",
    "IfcBuildingElementPart",
    "IfcElementAssembly",
];

/// A part's or assembly's own class, when it is one of `OWN_CLASSES`.
fn own_class(g: &Obj<'_>) -> PyResult<Option<String>> {
    let record = g.getattr("ifc")?;
    if record.is_none() {
        return Ok(None);
    }
    let class: Option<String> = record.call_method1("get", ("class",))?.extract().unwrap_or(None);
    Ok(class.filter(|c| OWN_CLASSES.contains(&c.as_str())))
}

/// The node whose recipe gives `class`, when the active node gives another:
/// `Some(key)` files there, `Some("")` leaves the item unfiled with its
/// class, `None` lets the active node file it as usual.
fn node_for_class(scene: &Obj<'_>, class: &str) -> PyResult<Option<String>> {
    let api = scene.py().import("built_core.structure")?;
    let registry = api.getattr("bim_registry")?.call_method1("get", (scene,))?;
    let section = get(&registry, "structure")?;
    if !section.is_truthy()? {
        return Ok(None);
    }
    let active: Option<String> = get(&section, "active")?.extract().unwrap_or(None);
    let Some(active) = active.filter(|a| !a.is_empty()) else { return Ok(None) };
    let nodes = api.call_method1("_nodes", (&registry,))?;
    let class_of = |node: &Obj<'_>| -> Option<String> {
        node.call_method1("get", ("recipe",)).ok()?.call_method1("get", ("class",)).ok()?.extract().ok()
    };
    if nodes.call_method1("get", (&active,)).ok().filter(|n| !n.is_none()).and_then(|n| class_of(&n)).as_deref() == Some(class) {
        return Ok(None);
    }
    for item in nodes.call_method0("items")?.try_iter()? {
        let (key, node): (String, Obj<'_>) = item?.extract()?;
        if node.contains("source")? || key.starts_with("link:") {
            continue;
        }
        if class_of(&node).as_deref() == Some(class) {
            return Ok(Some(key));
        }
    }
    Ok(Some(String::new()))
}

/// File under the preset's named node when there is no active drawing node.
/// A part or assembly (`OWN_CLASSES`) keeps its class: it goes to the node of
/// that class, or stays unfiled rather than becoming the active node's kind.
pub(crate) fn file_sweep(scene:&Obj<'_>,g:&Obj<'_>,destination:&str,keep_class:bool)->PyResult<()>{
    let py=scene.py();
    // A preset that fixes its class (Steel column) files like a part: under
    // the node of that class, never as the active node's kind.
    let kept=if keep_class {
        let record=g.getattr("ifc")?;
        if record.is_none() {None} else {record.call_method1("get",("class",))?.extract::<Option<String>>().unwrap_or(None)}
    } else {None};
    if let Some(class)=own_class(g)?.or(kept) {
        match node_for_class(scene,&class)? {
            Some(key) if key.is_empty() => return Ok(()),
            Some(key) => {
                let api=py.import("built_core.structure")?;
                let registry=api.getattr("bim_registry")?.call_method1("get",(scene,))?;
                let key=PyString::new(py,&key);
                let steps=plan_filing(scene,vec![g.clone()],&registry,key.as_any(),&empty(py))?;
                api.call_method1("CompoundCommand",(steps,))?.call_method1("do",(scene,))?;
                return Ok(());
            }
            None => {}
        }
    }
    if destination.is_empty() {file_created_placement(scene,g)?;return Ok(());}
    let api=py.import("built_core.structure")?;
    let registry=api.getattr("bim_registry")?.call_method1("get",(scene,))?;
    let section=registry.call_method1("setdefault",("structure",PyDict::new(py)))?;
    if get(&section,"active")?.is_truthy()?{file_created_placement(scene,g)?;return Ok(());}
    let nodes=section.call_method1("setdefault",("nodes",PyDict::new(py)))?;
    // A preset names its node by its label ("Slabs"): a node with that key,
    // else one of this model with that name (any key: a template's, one
    // made or renamed by hand), before a new one is made.
    let found=node_named(&nodes,destination)?;
    let destination=found.as_deref().unwrap_or(destination);
    if !nodes.contains(destination)?{
        let node=PyDict::new(py);
        node.set_item("name",destination)?;
        node.set_item("order",nodes.len()?)?;
        node.set_item("parent",py.None())?;
        // A preset's node gives the class its elements have (Slabs: IfcSlab),
        // so they file as building elements, not drawing only; each keeps
        // its own predefined type (core_bulk/structure.rs `_patch`).
        let recipe=PyDict::new(py);
        let record=g.getattr("ifc")?;
        if !record.is_none() {
            if let Some(class)=record.call_method1("get",("class",))?.extract::<Option<String>>().unwrap_or(None) {
                recipe.set_item("class",class)?;
            }
        }
        node.set_item("recipe",recipe)?;
        nodes.set_item(destination,node)?;
        api.call_method1("SetRegistryCommand",(&registry,))?.call_method1("do",(scene,))?;
    }
    let key=PyString::new(py,destination);
    let steps=plan_filing(scene,vec![g.clone()],&registry,key.as_any(),&empty(py))?;
    api.call_method1("CompoundCommand",(steps,))?.call_method1("do",(scene,))?;
    Ok(())
}
/// The key of the node a preset's `node` names: the key itself when there
/// is one, else the first node of this model (not linked, not a source's)
/// whose name is the same, ignoring case and spacing.
fn node_named(nodes:&Obj<'_>,name:&str)->PyResult<Option<String>>{
    if nodes.contains(name)? {return Ok(Some(name.to_owned()));}
    let fold=|t:&str|t.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let wanted=fold(name);
    if wanted.is_empty() {return Ok(None);}
    for item in nodes.call_method0("items")?.try_iter()? {
        let (key,node):(String,Obj<'_>)=item?.extract()?;
        if key.starts_with("link:") || !node.is_instance_of::<PyDict>() || node.contains("source")? {continue;}
        let label:Option<String>=node.call_method1("get",("name",))?.extract().unwrap_or(None);
        if label.is_some_and(|l|fold(&l)==wanted) {return Ok(Some(key));}
    }
    Ok(None)
}
pub(crate) fn sweep_default(scene:&Obj<'_>,set:Option<&str>)->PyResult<Option<String>>{
    let data=scene.getattr("plugin_data")?;
    if !data.contains("bim_registry")? && !data.contains("project")? {return Ok(None);}
    let api=scene.py().import("built_core.structure")?;
    let registry=api.getattr("bim_registry")?.call_method1("get",(scene,))?;
    let section=get(&registry,"structure")?;
    if !section.is_truthy()? {return Ok(None);}
    let key=get(&section,"active")?;
    if !key.is_truthy()? {return Ok(None);}
    let nodes=api.call_method1("_nodes",(&registry,))?;
    let Some(node)=nodes.call_method1("get",(&key,)).ok().filter(|n|!n.is_none()) else{return Ok(None)};
    let recipe=node.call_method1("setdefault",("recipe",PyDict::new(scene.py())))?;
    let current:Option<String>=get(&recipe,"default_preset")?.extract()?;
    if let Some(id)=set.filter(|id|Some(*id)!=current.as_deref() && !node.contains("source").unwrap_or(true)){
        recipe.set_item("default_preset",id)?;
        api.call_method1("SetRegistryCommand",(&registry,))?.call_method1("do",(scene,))?;
    }
    Ok(current)
}
/// Plan a change to the authored tree and rederive every affected placement
/// against the same detached registry before entering History.
#[pyfunction]
pub(crate) fn plan_node_edit<'py>(
    scene: &Obj<'py>,
    key: &str,
    field: &str,
    value: &str,
) -> PyResult<Obj<'py>> {
    let py = scene.py();
    let api = py.import("built_core.structure")?;
    let registry = api.getattr("bim_registry")?.call_method1("get", (scene,))?;
    let nodes = api.call_method1("_nodes", (&registry,))?;
    let node = nodes.get_item(key)?;
    if key.starts_with("link:") || node.contains("source")? {
        return Err(PyValueError::new_err("Linked structure is read-only"));
    }
    if field == "active" {
        registry.get_item("structure")?.set_item("active", key)?;
        return api.call_method1("SetRegistryCommand", (&registry,));
    }
    match field {
        "name" if !value.trim().is_empty() => node.set_item("name", value.trim())?,
        "parent" if value.is_empty() => node.set_item("parent", py.None())?,
        "parent" => {
            let target = nodes.get_item(value)?;
            let lineage = structure_lineage(&nodes, PyString::new(py, value).as_any())?;
            if value.starts_with("link:")
                || target.contains("source")?
                || lineage.iter().any(|ancestor| ancestor == key)
            {
                return Err(PyValueError::new_err(
                    "Choose an editable parent outside this branch",
                ));
            }
            node.set_item("parent", value)?;
        }
        _ => return Err(PyValueError::new_err("Invalid node edit")),
    }
    let keys = PyList::new(py, [key])?;
    let (sync, _) = resync_filing(scene, &registry, keys.as_any())?;
    let mut steps = vec![api.call_method1("SetRegistryCommand", (&registry,))?];
    steps.extend(list(&sync.getattr("commands")?)?);
    api.call_method1("CompoundCommand", (steps,))
}

#[pyfunction]
pub(crate) fn apply_structure_bootstrap<'py>(
    scene: &Obj<'py>,
    proposal: &Obj<'py>,
) -> PyResult<Obj<'py>> {
    let py = scene.py();
    let api = py.import("built_core.structure")?;
    let registry = api.getattr("bim_registry")?.call_method1("get", (scene,))?;
    registry.set_item(
        "structure",
        api.call_method1("deepcopy", (proposal.get_item("structure")?,))?,
    )?;
    let filing = proposal.get_item("filing")?;
    let mut uids = Vec::new();
    for (_, targets) in items(&filing)? {
        uids.extend(list(&targets)?);
    }
    let wanted = PySet::new(py, &uids)?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("refiled_uids", &uids)?;
    let mut commands = vec![api
        .getattr("SetRegistryCommand")?
        .call((&registry,), Some(&kwargs))?];
    if uids.len() != wanted.len() {
        return Err(PyValueError::new_err("A placement can only be filed once"));
    }
    let groups = PyDict::new(py);
    if !uids.is_empty() {
        for g in structure_targets(scene, PyList::new(py, uids)?.as_any())? {
            groups.set_item(g.getattr("uid")?, g)?;
        }
    }
    let nodes = api.call_method1("_nodes", (&registry,))?;
    let mut walk = StructurePlacements::new(scene)?;
    while let Some((g, src, _)) = walk.__next__(py)? {
        let g = g.bind(py);
        if src.is_some_and(|s| !s.is_empty()) || groups.contains(g.getattr("uid")?)? {
            continue;
        }
        if let Some(k) = node(g)? {
            if !k.is_empty() && !nodes.contains(&k)? {
                return Err(PyValueError::new_err(format!(
                    "Cannot delete occupied node: {k}"
                )));
            }
        }
    }
    let batches = PyDict::new(py);
    for (k, targets) in items(&filing)? {
        let batch = list(&targets)?
            .into_iter()
            .map(|uid| groups.as_any().get_item(uid))
            .collect::<PyResult<Vec<_>>>()?;
        batches.set_item(k, batch)?;
    }
    check_filing_paths(scene, &registry, batches.as_any())?;
    for (k, targets) in batches {
        commands.extend(plan_filing(
            scene,
            list(&targets)?,
            &registry,
            &k,
            &empty(py),
        )?);
    }
    api.call_method1("CompoundCommand", (commands,))
}

type LayerUids<'py> = (Vec<Obj<'py>>, Vec<Obj<'py>>);

/// Remember identities across a rename between a paste/filing edit and its undo.
#[pyfunction]
pub(crate) fn add_template_layers<'py>(
    scene: &Obj<'py>,
    template: &Obj<'py>,
) -> PyResult<LayerUids<'py>> {
    let api = scene.py().import("built_core.layers")?;
    let added = crate::model::module(api.py(), "built_core")?.getattr("tag_edits")?.call_method1("add_missing", (scene, template))?;
    let mut layers = Vec::new();
    for name in added.get_item(0)?.try_iter()? {
        layers.push(
            scene
                .call_method1("layer_by_key", (name?,))?
                .getattr("uid")?,
        );
    }
    let mut folders = Vec::new();
    for name in added.get_item(1)?.try_iter()? {
        folders.push(scene.getattr("layer_folder_uids")?.get_item(name?)?);
    }
    Ok((layers, folders))
}

#[pyfunction]
pub(crate) fn apply_folder_parents(scene: &Obj<'_>, template: &Obj<'_>) -> PyResult<()> {
    for (folder, parent) in items(&template.get_item("folder_parents")?)? {
        let parents = scene.getattr("folder_parents")?;
        if parent.is_none() {
            parents.call_method1("pop", (folder, parent))?;
        } else {
            parents.set_item(folder, parent)?;
        }
    }
    Ok(())
}

/// File assembly members by their rule's role. Roles sharing an IFC class
/// remain separate destinations. A model without a structure stays unfiled.
/// Where an assembly's role nodes go (council G4): the filing node its rule
/// names by key, else the one node whose recipe gives the assembly's
/// class. Several such nodes and no key: ambiguous, never picked by order.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum AssemblyParent {
    /// The node (None: no node gives the class; the roles file at the top).
    Found(Option<String>),
    /// The rule names a node the model does not have.
    Missing(String),
    /// Several nodes give the class: (key, name) each.
    Ambiguous(Vec<(String, String)>),
}

/// The filing nodes whose recipe gives `class` (never a link, role or
/// imported node): (key, name), by key.
pub(crate) fn assembly_parent_candidates(nodes: &Obj<'_>, class: &str) -> PyResult<Vec<(String, String)>> {
    let mut found = Vec::new();
    if !nodes.is_truthy()? {
        return Ok(found);
    }
    for (key, node) in items(nodes)? {
        let key: String = key.extract()?;
        if key.starts_with("link:") || key.starts_with("role:") || node.contains("source")? { continue }
        let recipe = get(&node, "recipe")?;
        if recipe.is_truthy()? && get(&recipe, "class")?.eq(class)? {
            let name = get(&node, "name")?.extract::<String>().unwrap_or_else(|_| key.clone());
            found.push((key, name));
        }
    }
    found.sort();
    Ok(found)
}

pub(crate) fn assembly_parent(nodes: &Obj<'_>, class: &str, named: Option<&str>) -> PyResult<AssemblyParent> {
    if let Some(key) = named.filter(|k| !k.is_empty()) {
        let known = nodes.is_truthy()? && !nodes.call_method1("get", (key,))?.is_none();
        return Ok(if known { AssemblyParent::Found(Some(key.to_owned())) } else { AssemblyParent::Missing(key.to_owned()) });
    }
    let mut found = assembly_parent_candidates(nodes, class)?;
    Ok(match found.len() {
        0 => AssemblyParent::Found(None),
        1 => AssemblyParent::Found(Some(found.remove(0).0)),
        _ => AssemblyParent::Ambiguous(found),
    })
}

/// The filing nodes for an inspector (`assembly_roles`): where a rule's
/// roles file, and the nodes a rule may name.
pub(crate) fn assembly_filing(scene: &Obj<'_>, class: &str, named: Option<&str>) -> PyResult<serde_json::Value> {
    let py = scene.py();
    let registry = py.import("built_core.structure")?.getattr("bim_registry")?.call_method1("get", (scene,))?;
    let section = get(&registry, "structure")?;
    let nodes = if section.is_truthy()? { get(&section, "nodes")? } else { py.None().into_bound(py) };
    let mut all = Vec::new();
    if nodes.is_truthy()? {
        for (key, node) in items(&nodes)? {
            let key: String = key.extract()?;
            if key.starts_with("link:") || key.starts_with("role:") || node.contains("source")? { continue }
            let recipe = get(&node, "recipe")?;
            let class = if recipe.is_truthy()? { get(&recipe, "class")?.extract::<String>().unwrap_or_default() } else { String::new() };
            let name = get(&node, "name")?.extract::<String>().unwrap_or_else(|_| key.clone());
            all.push(serde_json::json!([key, name, class]));
        }
    }
    let parent = assembly_parent(&nodes, class, named)?;
    Ok(match parent {
        AssemblyParent::Found(key) => serde_json::json!({"node": key, "nodes": all}),
        AssemblyParent::Missing(key) => serde_json::json!({"missing": key, "nodes": all}),
        AssemblyParent::Ambiguous(found) => serde_json::json!({"ambiguous": found, "nodes": all}),
    })
}

pub(crate) fn file_assembly_roles(scene: &Obj<'_>, moves: &[(Obj<'_>, String, String, Option<String>, Option<crate::live::roles::Role>)]) -> PyResult<()> {
    if moves.is_empty() { return Ok(()) }
    let py = scene.py();
    let api = py.import("built_core.structure")?;
    let registry = api.getattr("bim_registry")?.call_method1("get", (scene,))?;
    let section = get(&registry, "structure")?;
    if !section.is_truthy()? { return Ok(()) }
    let nodes = get(&section, "nodes")?;
    if !nodes.is_truthy()? { return Ok(()) }
    let mut batches = std::collections::BTreeMap::<String, Vec<Obj<'_>>>::new();
    let mut targets = std::collections::HashMap::new();
    let mut edited = false;
    for (group, assembly, class, named, role) in moves {
        let Some(role) = role else {
            // An unassigned member keeps its record. Only change its filing pointer.
            if let AssemblyParent::Found(parent) = assembly_parent(&nodes, class, named.as_deref())? {
                if node(group)? != parent {
                    let one = PyList::new(py, [group])?;
                    set_structure_nodes(one.as_any(), &parent.into_pyobject(py)?)?;
                }
            }
            continue;
        };
        let identity = (assembly, &role.key);
        let key = if let Some(key) = targets.get(&identity) {
            String::clone(key)
        } else {
            // Ambiguous or missing: nothing is filed; the inspector says why.
            let AssemblyParent::Found(parent) = assembly_parent(&nodes, class, named.as_deref())? else { continue };
            let parent = parent.as_ref();
            let key = format!("role:{}", crate::element_ids::derived_uid(&serde_json::to_string(&identity).unwrap()));
            let entry = nodes.call_method1("get", (&key,))?;
            if entry.is_none() || !get(&entry, "name")?.eq(&role.label)? ||
                !get(&get(&entry, "recipe")?, "class")?.eq(&role.class)? {
                let entry = if entry.is_none() {
                    let entry = PyDict::new(py);
                    entry.set_item("order", nodes.len()?)?;
                    entry.set_item("parent", parent)?;
                    nodes.set_item(&key, &entry)?;
                    entry.into_any()
                } else { entry };
                entry.set_item("name", &role.label)?;
                let recipe = entry.call_method1("setdefault", ("recipe", PyDict::new(py)))?;
                recipe.set_item("class", &role.class)?;
                edited = true;
            }
            targets.insert(identity, key.clone());
            key
        };
        if node(group)?.as_ref() != Some(&key) {
            batches.entry(key).or_default().push(group.clone());
        }
    }
    if edited {
        api.call_method1("SetRegistryCommand", (&registry,))?.call_method1("do", (scene,))?;
    }
    for (key, groups) in batches {
        let key = PyString::new(py, &key);
        let steps = plan_filing(scene, groups, &registry, key.as_any(), &empty(py))?;
        api.call_method1("CompoundCommand", (steps,))?.call_method1("do", (scene,))?;
    }
    Ok(())
}

/// Members whose role gave them another class (live/roles.rs): each moves
/// to the node whose recipe gives that class, a sibling of its current node
/// first, when its current node files member classes (`classes`). Members
/// not filed, or filed under a node that gives no member class, stay.
pub(crate) fn file_roles(scene: &Obj<'_>, moves: &[(Obj<'_>, String)], classes: &[String]) -> PyResult<()> {
    let py = scene.py();
    let data = scene.getattr("plugin_data")?;
    if !data.contains("bim_registry")? && !data.contains("project")? {
        return Ok(());
    }
    let api = py.import("built_core.structure")?;
    let registry = api.getattr("bim_registry")?.call_method1("get", (scene,))?;
    let section = get(&registry, "structure")?;
    if !section.is_truthy()? {
        return Ok(());
    }
    let nodes = api.call_method1("_nodes", (&registry,))?;
    let mut class_of: std::collections::HashMap<String, (Option<String>, Option<String>)> = Default::default();
    for item in nodes.call_method0("items")?.try_iter()? {
        let (key, n): (String, Obj<'_>) = item?.extract()?;
        if n.contains("source")? || key.starts_with("link:") {
            continue;
        }
        let class: Option<String> = api
            .call_method1("resolve", (&registry, &key))
            .ok()
            .and_then(|r| r.call_method1("get", ("class",)).ok())
            .and_then(|c| c.extract().ok());
        let parent: Option<String> = n.call_method1("get", ("parent",))?.extract().unwrap_or(None);
        class_of.insert(key, (class, parent));
    }
    let mut batches: Vec<(String, Vec<Obj<'_>>)> = Vec::new();
    for (g, class) in moves {
        let Some(current) = node(g)? else { continue };
        let Some((Some(now), parent)) = class_of.get(&current).cloned() else { continue };
        if !current.starts_with("role:") && (now == *class || !classes.contains(&now)) {
            continue;
        }
        let mut found: Vec<(&String, bool)> = class_of
            .iter()
            .filter(|(k, (c, _))| !k.starts_with("role:") && c.as_deref() == Some(class.as_str()))
            .map(|(k, (_, p))| (k, *p == parent))
            .collect();
        found.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        let Some((key, _)) = found.first() else { continue };
        match batches.iter_mut().find(|(k, _)| k == *key) {
            Some((_, groups)) => groups.push(g.clone()),
            None => batches.push(((*key).clone(), vec![g.clone()])),
        }
    }
    for (key, groups) in batches {
        let key = PyString::new(py, &key);
        let steps = plan_filing(scene, groups, &registry, key.as_any(), &empty(py))?;
        api.call_method1("CompoundCommand", (steps,))?.call_method1("do", (scene,))?;
    }
    Ok(())
}
