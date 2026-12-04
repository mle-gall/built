// SPDX-License-Identifier: GPL-3.0-or-later
//! Keep host identities and local use of linked styles in a Built archive.
//! A live source supplies its own tag definitions and folder hierarchy.
use super::links::{self, SEP};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PySet};
use std::collections::{HashMap, HashSet};

type Row<'py> = Bound<'py, PyDict>;

pub(crate) fn projected_styles<'py>(
    mounts: &Row<'py>,
    scene: &Row<'py>,
    local: &Bound<'py, PySet>,
) -> PyResult<()> {
    let py = scene.py();
    if let Some(active) = scene.get_item("active_layer")? {
        local.add(active)?;
    }
    // Packed binary geometry reported its small tag tables while spooling.
    // These are the remaining local placements and inline geometry records.
    let mut pending = Vec::new();
    for field in ["groups", "kept_components", "protos", "edges", "faces"] {
        if let Some(rows) = scene.get_item(field)?.filter(|v| v.is_instance_of::<PyList>()) {
            pending.extend(rows.try_iter()?.collect::<PyResult<Vec<_>>>()?);
        }
    }
    while let Some(item) = pending.pop() {
        let Ok(row) = item.cast::<PyDict>() else {
            continue;
        };
        if let Some(layer) = row.get_item("layer")? {
            local.add(layer)?;
        }
        for field in ["children", "edges", "faces"] {
            if let Some(rows) = row
                .get_item(field)?
                .filter(|v| v.is_instance_of::<PyList>())
            {
                pending.extend(rows.try_iter()?.collect::<PyResult<Vec<_>>>()?);
            }
        }
    }

    let mut mirrored = HashMap::new();
    let mut folder_owners = HashMap::new();
    for (path, entry) in mounts {
        let row = entry.cast_into::<PyDict>()?;
        if row
            .get_item("packed")?
            .is_some_and(|v| v.is_truthy().unwrap_or(false))
        {
            continue;
        }
        let namespace = match row.get_item("namespace")? {
            Some(scope) => scope.extract()?,
            None => links::stem(&path)?,
        };
        let prefix = format!("{namespace}{SEP}");
        if let Some(tags) = row.get_item("tags")? {
            for tag in tags.try_iter()? {
                let key: String = tag?.extract()?;
                if let Some(source) = key.strip_prefix(&prefix) {
                    mirrored.insert(
                        key.clone(),
                        (row.clone(), links::source_tag_key(source).to_owned()),
                    );
                }
            }
        }
        if let Some(ids) = row.get_item("folder_uids")? {
            for id in ids.try_iter()? {
                folder_owners.insert(id?.extract::<String>()?, (row.clone(), prefix.clone()));
            }
        }
        for key in [
            "tags",
            "folder_uids",
            "source_visible",
            "source_tag_names",
            "source_folder_visible",
            "source_folder_names",
            "structure",
        ] {
            row.call_method1("pop", (key, py.None()))?;
        }
    }
    let keep = PyList::empty(py);
    let mut occupied = HashSet::new();
    if let Some(rows) = scene.get_item("layers")? {
        for layer in rows.try_iter()? {
            let layer = layer?.cast_into::<PyDict>()?;
            let key = layer
                .get_item("key")?
                .unwrap_or(layer.get_item("name")?.expect("layer name"));
            if let Some((mount, source)) = mirrored.get(&key.extract::<String>()?) {
                mount
                    .call_method1("setdefault", ("tag_bindings", PyDict::new(py)))?
                    .set_item(source, layer.get_item("uid")?)?;
                // Printing, hatches and locks are independent host controls.
                let local_style = layer.keys().iter().any(|k| {
                    !matches!(
                        k.extract::<String>().unwrap_or_default().as_str(),
                        "uid"
                            | "key"
                            | "name"
                            | "folder"
                            | "visible"
                            | "color"
                            | "linetype"
                            | "lineweight"
                            | "opacity"
                    )
                });
                if !local.contains(&key)? && !local_style {
                    continue;
                }
            }
            if let Some(folder) = layer.get_item("folder")? {
                occupied.insert(folder.extract::<String>()?);
            }
            keep.append(layer)?;
        }
        scene.set_item("layers", keep)?;
    }

    let Some(folders) = scene.get_item("layer_folders")? else {
        return Ok(());
    };
    let Some(ids) = scene.get_item("layer_folder_uids")? else {
        return Ok(());
    };
    let ids = ids.cast::<PyDict>()?;
    let mut candidates = HashSet::new();
    for (key, id) in ids {
        let key: String = key.extract()?;
        if let Some((mount, prefix)) = folder_owners.get(&id.extract::<String>()?) {
            if let Some(source) = key.strip_prefix(prefix) {
                mount
                    .call_method1("setdefault", ("folder_bindings", PyDict::new(py)))?
                    .set_item(source, id)?;
                candidates.insert(key);
                continue;
            }
        }
        occupied.insert(key);
    }
    let parents: HashMap<String, String> = scene
        .get_item("layer_folder_parents")?
        .map(|v| v.extract())
        .transpose()?
        .unwrap_or_default();
    let mut walk: Vec<_> = occupied.iter().cloned().collect();
    while let Some(child) = walk.pop() {
        if let Some(parent) = parents.get(&child) {
            if occupied.insert(parent.clone()) {
                walk.push(parent.clone());
            }
        }
    }
    candidates.retain(|key| !occupied.contains(key));
    if candidates.is_empty() {
        return Ok(());
    }
    let keys: Vec<String> = folders.extract()?;
    scene.set_item(
        "layer_folders",
        keys.into_iter()
            .filter(|k| !candidates.contains(k))
            .collect::<Vec<_>>(),
    )?;
    for field in [
        "layer_folder_uids",
        "layer_folder_parents",
        "layer_folder_visibility",
        "layer_folder_names",
    ] {
        if let Some(table) = scene.get_item(field)? {
            for key in &candidates {
                table.call_method1("pop", (key, py.None()))?;
            }
        }
    }
    Ok(())
}
