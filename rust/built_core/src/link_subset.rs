// SPDX-License-Identifier: GPL-3.0-or-later
//! A host edit remembers its two selectors. Replay projects the current source.
use pyo3::{exceptions::PyValueError, prelude::*, types::PyDict};
use crate::model::{link_io, links};

#[pyclass]
pub(crate) struct LinkSubset {
    placement: Py<PyAny>,
    before: Py<PyAny>,
    after: Py<PyAny>,
}

#[pymethods]
impl LinkSubset {
    #[staticmethod]
    fn prepare(group: &Bound<'_, PyAny>, _scene: &Bound<'_, PyAny>, text: &str) -> PyResult<Option<Self>> {
        let py = group.py();
        let Some(record) = links::link_of(group)? else {
            return Err(PyValueError::new_err("Choose a linked placement in this document"));
        };
        if links::linked_ancestor(&group.getattr("owner")?)?.is_some() {
            return Err(PyValueError::new_err("Choose a linked placement in this document"));
        }
        let subset = py.import("json")?.call_method1("loads", (text,))?;
        links::validate_select(&subset)?;
        let previous = record.call_method1("get", ("select",))?;
        if previous.eq(&subset)? {
            return Ok(None);
        }
        Ok(Some(Self {
            placement: group.clone().unbind(),
            before: previous.unbind(),
            after: subset.unbind(),
        }))
    }

    fn apply(&self, scene: &Bound<'_, PyAny>, forward: bool) -> PyResult<()> {
        let py = scene.py();
        let group = self.placement.bind(py);
        let record = links::link_of(group)?.ok_or_else(|| PyValueError::new_err("Placement is no longer linked"))?;
        let select = if forward { self.after.bind(py) } else { self.before.bind(py) };
        let path = record.get_item("path")?;
        let nested = record.call_method1("get", ("include_nested", true))?;
        let materials = PyDict::new(py);
        materials.call_method1("update", (scene.getattr("materials")?,))?;
        let definition = if path.extract::<std::path::PathBuf>()?.is_file() {
            link_io::read_for_host(Some(scene), materials.as_any(), &path, select, &nested, Some(group), None)?.into_any()
        } else {
            let key = links::definition_key(&path, select, &nested)?;
            let cached = scene.getattr("_root")?.call_method1("_link_definition", (key,))?;
            if cached.is_none() {
                return Err(PyValueError::new_err("Source for this subset is unavailable"));
            }
            cached
        };
        let comp = definition.get_item(0)?;
        let tags = definition.get_item(1)?;
        scene.getattr("materials")?.call_method1("update", (materials,))?;
        links::sync_tags(scene, &path, &tags)?;
        links::populate(group, &comp, true, Some(&scene.getattr("selection")?))?;
        link_io::hold(scene, &path, select, &nested, &comp, &tags)?;
        if select.is_none() {
            record.call_method1("pop", ("select", py.None()))?;
        } else {
            record.set_item("select", select)?;
        }
        Ok(())
    }
}

#[pyfunction]
pub(crate) fn link_selection_sources(
    window: &Bound<'_, PyAny>,
) -> PyResult<std::collections::BTreeMap<String, Vec<Vec<String>>>> {
    let scene = window.getattr("viewport")?.getattr("scene")?;
    let ty = window.py().import("built_core.group")?.getattr("Group")?;
    let mut sources = std::collections::BTreeMap::new();
    for doc in window.call_method0("documents")?.try_iter()? {
        let doc = doc?;
        let path = doc.getattr("path")?;
        let source = doc.getattr("viewport")?.getattr("scene")?;
        if path.is_none() || source.is(&scene) {
            continue;
        }
        let mut uids = Vec::new();
        for group in source.getattr("selection")?.try_iter()? {
            let group = group?;
            if group.is_instance(&ty)? {
                let path: Vec<String> = source
                    .call_method1("occurrence_path", (&group,))?
                    .extract()?;
                // The linked subset accepts an occurrence address for repeated UIDs.
                uids.push(path);
            }
        }
        if !uids.is_empty() {
            sources.insert(path.str()?.to_string(), uids);
        }
    }
    Ok(sources)
}

#[pyfunction]
pub(crate) fn link_subset_rows(group: &Bound<'_, PyAny>) -> PyResult<Vec<(String, String)>> {
    let py = group.py();
    let record = crate::model::links::link_of(group)?.unwrap_or_else(|| py.None().into_bound(py));
    let subset = record.call_method1("get", ("select",))?;
    let summary = if subset.is_none() {
        "Full document".to_owned()
    } else if subset.contains("uids")? {
        let n = subset.get_item("uids")?.len()?;
        built_types::words::counted(n as usize, "item")
    } else {
        "Filtered".to_owned()
    };
    let id = group.getattr("_doc_key")?.extract()?;
    let doc = crate::doc::lock();
    let mut pending = vec![id];
    let mut count = 0;
    while let Some(id) = pending.pop() {
        let children = &doc.need(id).map_err(PyValueError::new_err)?.children;
        pending.extend_from_slice(children);
        count += children.len();
    }
    Ok(vec![
        ("Subset".into(), summary),
        ("Stable UIDs".into(), count.to_string()),
    ])
}
