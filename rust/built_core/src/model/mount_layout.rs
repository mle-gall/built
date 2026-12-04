// SPDX-License-Identifier: GPL-3.0-or-later
//! Immutable mount rows. An occurrence binds its own UIDs and parent handles
//! directly to these rows. Inspection of the detached definition expands a
//! separate set of canonical placement handles only when a caller requests it.
use super::{group_api, links, module};
use crate::doc::{self, py::handle_key, value::Value};
use pyo3::{
    exceptions::PyValueError,
    prelude::*,
    types::{PyDict, PyList, PyString},
};
use std::{collections::HashMap, sync::Arc};

type Obj<'p> = Bound<'p, PyAny>;

struct Row {
    parent: Option<usize>,
    data: Box<doc::PlacementData>,
    attrs: Vec<(u16, Value)>,
}

#[pyclass(frozen, module = "built_core")]
pub(super) struct MountLayout {
    rows: Vec<Row>,
    pub(super) dependencies: Vec<String>,
}

impl MountLayout {
    pub(super) fn prepare<'py>(
        root: &Obj<'py>,
        inputs: &Obj<'py>,
        namespace: &str,
        paint: &Bound<'py, PyDict>,
        include_nested: bool,
        preserve_stamps: bool,
    ) -> PyResult<Self> {
        let py = root.py();
        doc::py::fresh(py)?;
        let layers = module(py, "built_core.layers")?;
        let scope = PyString::new(py, namespace);
        let mut meshes = HashMap::<usize, Arc<doc::DefinitionRef>>::new();
        let mut project = |mesh: &Obj<'py>| -> PyResult<Arc<doc::DefinitionRef>> {
            let key = mesh.as_ptr() as usize;
            if let Some(def) = meshes.get(&key) {
                return Ok(def.clone());
            }
            let copy = links::project_mesh(mesh, &scope, namespace, paint, &layers)?;
            if preserve_stamps {
                if let Some(stamp) = mesh.getattr_opt("_link_geometry")? {
                    if stamp.get_item(1)?.eq(mesh.getattr("revision")?)? {
                        copy.setattr("_link_geometry", (stamp.get_item(0)?, copy.getattr("revision")?))?;
                    }
                }
            }
            let def = doc::DefinitionRef::for_geometry(&copy)?;
            meshes.insert(key, def.clone());
            Ok(def)
        };
        let loose = project(&root.getattr("mesh")?)?;
        root.setattr("mesh", loose.0.get().geometry.bind(py))?;
        let mut rows = Vec::new();
        let mut dependencies = Vec::new();
        let mut stack = inputs
            .try_iter()?
            .map(|g| Ok((None, g?)))
            .collect::<PyResult<Vec<_>>>()?;
        stack.reverse();
        let ext = doc::attr_id("ext").map_err(PyValueError::new_err)?;
        let mut tags = HashMap::<Option<String>, String>::new();
        while let Some((parent, group)) = stack.pop() {
            let key = handle_key(&group)?;
            let (mut data, attrs, children) = {
                let d = doc::lock();
                let node = d.need(key).map_err(PyValueError::new_err)?;
                let doc::Data::Placement(data) = &node.data else {
                    return Err(PyValueError::new_err("Expected a source placement"));
                };
                let children = node
                    .children
                    .iter()
                    .map(|&k| d.handle_ref(py, k).expect("owned placement"))
                    .collect::<Vec<_>>();
                (data.clone(), node.attrs.clone(), children)
            };
            if attrs.iter().any(|(id, _)| *id == ext) {
                if let Some(link) = links::link_of(&group)? {
                    if !include_nested {
                        continue;
                    }
                    dependencies.push(link.get_item("path")?.extract()?);
                }
            }
            let mesh = match &data.definition {
                Some(def) => def.0.get().geometry.bind(py).clone(),
                None => group.getattr("mesh")?,
            };
            data.definition = Some(project(&mesh)?);
            let name = match tags.get(&data.tag) {
                Some(name) => name.clone(),
                None => {
                    let key = data.tag.as_deref().into_pyobject(py)?.into_any();
                    let name = links::tag_label(namespace, &key)?;
                    tags.insert(data.tag.clone(), name.clone());
                    name
                }
            };
            data.tag = Some(name);
            if !paint.is_empty() {
                if let Some(value) = &data.material {
                    let material = value.to_py(py)?;
                    if material.is_truthy()? {
                        data.material =
                            Some(Value::from_py(&links::renamed_paint(&material, paint)?)?);
                    }
                }
            }
            let index = rows.len();
            rows.push(Row {
                parent,
                data,
                attrs,
            });
            stack.extend(
                children
                    .into_iter()
                    .rev()
                    .map(|g| (Some(index), g.into_bound(py))),
            );
        }
        Ok(Self { rows, dependencies })
    }

    pub(super) fn children<'py>(
        &self,
        parent: &Obj<'py>,
        occurrence: bool,
    ) -> PyResult<Bound<'py, PyList>> {
        let py = parent.py();
        let cls = group_api::group_class(py)?;
        let new = cls.getattr("__new__")?;
        let wrapper_uid: String = parent.getattr("uid")?.extract()?;
        let source_key = doc::attr_id("source_uid").map_err(PyValueError::new_err)?;
        let ifc_key = doc::attr_id("ifc").map_err(PyValueError::new_err)?;
        let mut groups = Vec::<Obj<'py>>::with_capacity(self.rows.len());
        let mut kids = vec![Vec::<usize>::new(); self.rows.len()];
        let roots = PyList::empty(py);
        for (i, row) in self.rows.iter().enumerate() {
            let group = new.call1((&cls,))?;
            let key = handle_key(&group)?;
            let mut data = row.data.clone();
            let mut attrs = row.attrs.clone();
            if occurrence {
                let source = data.uid.take().unwrap_or_default();
                data.uid = Some(links::stable_uid_of(&wrapper_uid, &source));
                attrs.retain(|(id, _)| *id != source_key);
                attrs.push((source_key, Value::Str(source)));
            }
            {
                let mut d = doc::lock();
                d.set_handle(key, group.as_ptr());
                let n = d.node_mut(key).expect("new placement");
                if let Some(def) = &data.definition {
                    def.0.get().placements.lock().unwrap().insert(key);
                }
                n.data = doc::Data::Placement(data);
                n.attrs = attrs;
            }
            if occurrence && row.attrs.iter().any(|(id, _)| *id == ifc_key) {
                let ifc = group.getattr("ifc")?;
                if ifc.is_truthy()? {
                    if let Some(openings) = ifc.call_method1("get", ("openings",))?.try_iter().ok()
                    {
                        for opening in openings {
                            let opening = opening?;
                            let target = opening.call_method1("get", ("group_uid",))?;
                            if target.is_truthy()? {
                                opening.set_item(
                                    "group_uid",
                                    links::stable_uid_of(
                                        &wrapper_uid,
                                        &target.extract::<String>()?,
                                    ),
                                )?;
                            }
                        }
                    }
                }
            }
            group.setattr("context", py.None())?;
            if let Some(p) = row.parent {
                group.setattr("owner", &groups[p])?;
                kids[p].push(i);
            } else {
                group.setattr("owner", parent)?;
                roots.append(&group)?;
            }
            groups.push(group);
        }
        for (parent, children) in kids.iter().enumerate().rev().filter(|(_, c)| !c.is_empty()) {
            groups[parent].setattr(
                "children",
                PyList::new(py, children.iter().map(|&i| &groups[i]))?,
            )?;
        }
        Ok(roots)
    }
}

#[pyfunction]
pub(super) fn linked_children<'py>(group: &Obj<'py>) -> PyResult<Obj<'py>> {
    let base = group
        .py()
        .import("built_core")?
        .getattr("Placement")?
        .getattr("children")?;
    if let Some(layout) = group.getattr_opt("_projection_layout")? {
        if !group.hasattr("_expanded")? {
            let children = layout.cast::<MountLayout>()?.get().children(group, false)?;
            base.call_method1("__set__", (group, children))?;
            group.setattr("_expanded", true)?;
        }
    }
    base.call_method1("__get__", (group,))
}

#[pyfunction]
pub(super) fn set_linked_children(group: &Obj<'_>, value: &Obj<'_>) -> PyResult<()> {
    group
        .py()
        .import("built_core")?
        .getattr("Placement")?
        .getattr("children")?
        .call_method1("__set__", (group, value))?;
    Ok(())
}
