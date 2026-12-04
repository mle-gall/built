// SPDX-License-Identifier: GPL-3.0-or-later
//! Template metadata belongs to the mounted document even when its placement
//! projection contains no occurrences. Retain the source masters it needs.
use super::{component, presets::Preset, *};
use crate::model::links;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(super) struct Reference {
    pub mount_path: Vec<String>,
    pub expected_document_uid: String,
    pub preset_uid: String,
}

impl Reference {
    pub fn key(&self) -> String {
        eid::derived_uid(&serde_json::to_string(self).expect("serializable reference"))
    }
}

#[pyclass(frozen)]
struct Metadata {
    document: String,
    path: String,
    presets: Arc<BTreeMap<String, Preset>>,
    masters: BTreeMap<String, Py<PyAny>>,
}

pub(crate) fn attach(source: &Obj<'_>, definition: &Obj<'_>, path: &Obj<'_>) -> PyResult<()> {
    let Some(document) = source.getattr("doc_id")?.extract::<Option<String>>()? else {
        return Ok(());
    };
    let Some(table) = current(source.py(), root(source)?) else {
        return Ok(());
    };
    if table.presets.is_empty() {
        return Ok(());
    }
    let mut masters = BTreeMap::new();
    for p in table
        .presets
        .values()
        .filter(|p| p.primitive == "component")
    {
        if let Some(master) = component::master_of(source, p)? {
            masters.insert(p.uid.clone(), master.unbind());
        }
    }
    definition.setattr(
        "_linked_templates",
        Py::new(
            source.py(),
            Metadata {
                document,
                path: path.str()?.to_string(),
                presets: table.presets,
                masters,
            },
        )?,
    )
}

fn mounts<'p>(scene: &Obj<'p>) -> PyResult<BTreeMap<Vec<String>, Obj<'p>>> {
    let mut result = BTreeMap::new();
    let mut pending = Vec::new();
    let root = scene.getattr("_root")?;
    if !root.call_method0("_link_configs")?.is_truthy()? {
        return Ok(result);
    }
    let mut groups = root.getattr("children")?.extract::<Vec<Obj>>()?;
    while let Some(group) = groups.pop() {
        if links::is_linked(&group)? {
            if let Some(def) = links::definition_of(&group)? {
                pending.push((
                    vec![group.getattr("uid")?.extract::<String>()?],
                    def.get_item(0)?,
                ));
            }
        } else {
            groups.extend(
                group
                    .getattr("children")?
                    .try_iter()?
                    .collect::<PyResult<Vec<_>>>()?,
            );
        }
    }
    while let Some((path, def)) = pending.pop() {
        if let Some(children) = def.getattr_opt("_dependencies")? {
            for pair in children.try_iter()? {
                let pair = pair?;
                let mut nested = path.clone();
                nested.push(pair.get_item(0)?.extract()?);
                pending.push((nested, pair.get_item(1)?));
            }
        }
        result.insert(path, def);
    }
    Ok(result)
}

pub(super) fn catalogue(scene: &Obj<'_>) -> PyResult<Vec<Value>> {
    let mut rows = Vec::new();
    for (path, def) in mounts(scene)? {
        let Some(meta) = def.getattr_opt("_linked_templates")? else {
            continue;
        };
        let meta = meta.cast::<Metadata>()?.get();
        for p in meta.presets.values().filter(|p| p.primitive == "component") {
            let reference = Reference {
                mount_path: path.clone(),
                expected_document_uid: meta.document.clone(),
                preset_uid: p.uid.clone(),
            };
            let mut item = serde_json::json!(p);
            item["uid"] = reference.key().into();
            item["linked_template"] = serde_json::json!(reference);
            item["linked_file"] = meta.path.clone().into();
            item["linked_source"] = def.getattr("name")?.extract::<String>()?.into();
            rows.push(item);
        }
    }
    Ok(rows)
}

pub(super) fn resolve<'p>(
    scene: &Obj<'p>,
    reference: &Reference,
) -> PyResult<(Preset, Option<Obj<'p>>)> {
    let defs = mounts(scene)?;
    let def = defs
        .get(&reference.mount_path)
        .ok_or_else(|| PyValueError::new_err("source mount is missing"))?;
    let meta = def
        .getattr_opt("_linked_templates")?
        .ok_or_else(|| PyValueError::new_err("source template is missing"))?;
    let meta = meta.cast::<Metadata>()?.get();
    if reference.expected_document_uid != meta.document {
        return Err(PyValueError::new_err("source document was replaced"));
    }
    let mut p = meta
        .presets
        .get(&reference.preset_uid)
        .ok_or_else(|| PyValueError::new_err("source template was removed"))?
        .clone();
    if p.primitive != "component" {
        return Err(PyValueError::new_err("source template changed kind"));
    }
    p.uid = reference.key();
    let master = meta
        .masters
        .get(&reference.preset_uid)
        .map(|m| m.bind(scene.py()).clone());
    Ok((p, master))
}
