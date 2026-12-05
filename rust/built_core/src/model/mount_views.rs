// SPDX-License-Identifier: GPL-3.0-or-later
//! Apply source transactions to a host projection before drawing or picking.
//! Keep cursors with the host, including while its viewport is suspended.
use super::{link_io, links, module};
use crate::{document_registry::DocumentLease, mount_changes};
use pyo3::{
    prelude::*,
    types::{PyDict, PyList, PyString},
};
use std::collections::{BTreeSet, HashMap};

type Obj<'p> = Bound<'p, PyAny>;

// Reuse a subscription across unrelated host changes. A different definition
// (reload, subset, pack/undo) carries the baseline of its own projection.
fn subscriptions<'p>(scene: &Obj<'p>) -> PyResult<Bound<'p, PyDict>> {
    let py = scene.py();
    let version = scene.getattr("display_version")?;
    let old = scene.getattr_opt("_resident_mounts")?;
    if let Some(old) = &old {
        if old.get_item(0)?.eq(&version)? {
            return Ok(old.get_item(1)?.cast_into()?);
        }
    }
    let mounts = PyDict::new(py);
    if scene
        .getattr("_root")?
        .call_method0("_link_configs")?
        .is_truthy()?
    {
        for wrapper in links::linked_groups(scene, None)? {
            if links::linked_ancestor(&wrapper.getattr("owner")?)?.is_some() {
                continue;
            }
            let Some(def) = links::definition_of(&wrapper)? else {
                continue;
            };
            let def = def.get_item(0)?;
            if let Some(old) = &old {
                if let Some(entry) = old.get_item(1)?.cast::<PyDict>()?.get_item(&wrapper)? {
                    if entry.get_item(0)?.is(&def) {
                        mounts.set_item(&wrapper, entry)?;
                        continue;
                    }
                }
            }
            let cursors = PyList::empty(py);
            for cursor in mount_changes::subscribe_at(&wrapper, true)? {
                cursors.append(Py::new(py, cursor)?)?;
            }
            let by_uid = PyDict::new(py);
            let walk = module(py, "built_core")?.getattr("purge_iter_groups")?;
            if cursors.len() > 1 {
                for group in walk.call1(((&wrapper,),))?.try_iter()? {
                    let group = group?;
                    by_uid.set_item(group.getattr("uid")?, group)?;
                }
            }
            let projections = PyList::empty(py);
            let picks = PyDict::new(py);
            for cursor in cursors.iter() {
                let path: Vec<String> = cursor.getattr("mount_path")?.extract()?;
                let mut chain = vec![def.clone()];
                for nested in &path[1..] {
                    let parent = chain.last().unwrap();
                    for dep in parent.getattr("_dependencies")?.try_iter()? {
                        let dep = dep?;
                        if dep.get_item(0)?.eq(nested)? {
                            chain.push(dep.get_item(1)?);
                            break;
                        }
                    }
                }
                let leaf = chain.last().unwrap();
                let lease = leaf.getattr("_document_lease")?;
                let occurrence = |uid: &str, ancestors: &[String]| {
                    ancestors.iter().rev().fold(uid.to_owned(), |id, parent| {
                        links::stable_uid_of(parent, &id)
                    })
                };
                let root_uid = occurrence(path.last().unwrap(), &path[..path.len() - 1]);
                let index = PyDict::new(py);
                let direct = path.len() == 1;
                // The top-level occurrence already has the source placement
                // keys. Avoid expanding the detached layout a second time.
                let root = if direct {
                    wrapper.clone()
                } else {
                    leaf.clone()
                };
                let mut pending = vec![(root, Vec::<String>::new(), root_uid)];
                while let Some((part, local_path, uid)) = pending.pop() {
                    let group = if direct {
                        part.clone()
                    } else {
                        let Some(group) = by_uid.get_item(uid)? else {
                            continue;
                        };
                        group
                    };
                    // linked_groups already flushed the source records for this walk.
                    if !local_path.is_empty() && links::is_linked_as_stored(&part)? {
                        continue;
                    }
                    let mesh = part.getattr("mesh")?;
                    let key = match mesh.getattr_opt("_mount_source_definition")? {
                        Some(key) => Some(key),
                        None => crate::element_ids::known_definition_uid(&mesh)?
                            .map(|s| PyString::new(py, &s).into_any()),
                    };
                    if let Some(key) = key {
                        index
                            .call_method1("setdefault", (&key, PyList::empty(py)))?
                            .call_method1("append", (&group,))?;
                        picks.set_item(
                            &group,
                            (&lease, &path, &local_path, key),
                        )?;
                    }
                    for child in part.getattr("children")?.try_iter()? {
                        let child = child?;
                        let id = child
                            .getattr(if direct { "source_uid" } else { "uid" })?
                            .extract::<String>()?;
                        let uid = if direct {
                            String::new()
                        } else {
                            occurrence(&id, &path)
                        };
                        let mut local = local_path.clone();
                        local.push(id);
                        pending.push((child, local, uid));
                    }
                }
                projections.append((chain, index))?;
            }
            mounts.set_item(wrapper, (def, cursors, projections, picks))?;
        }
    }
    scene.setattr("_resident_mounts", (version, &mounts))?;
    Ok(mounts)
}

#[pyfunction]
pub(super) fn poll_mounted_sources(scene: &Obj<'_>) -> PyResult<bool> {
    let mounted = poll_geometry(scene)?;
    if !scene.hasattr("_has_linked_templates")? { return Ok(mounted); }
    let before = scene.getattr("display_version")?;
    let updated = crate::live::component::refresh_linked(scene)?;
    if updated { mark_display_change(scene, &before)?; }
    Ok(mounted || updated)
}

fn poll_geometry(scene: &Obj<'_>) -> PyResult<bool> {
    let py = scene.py();
    if !scene.hasattr("_root")? {
        return Ok(false);
    }
    let mounts = subscriptions(scene)?;
    if mounts.is_empty() {
        return Ok(false);
    }
    let swaps = PyList::empty(py);
    let reload = PyDict::new(py);
    let mut pending = Vec::new();
    let mut checkpoints = Vec::new();
    let mut projections = HashMap::<(Vec<usize>, String), Obj>::new();
    for (wrapper, entry) in mounts.iter() {
        let projections_by_cursor = entry.get_item(2)?;
        let cursors = entry.get_item(1)?.cast_into::<PyList>()?;
        for (slot, cursor) in cursors.iter().enumerate() {
            let Some((next, batch)) = cursor
                .cast::<mount_changes::MountCursor>()?
                .borrow()
                .preview(py)?
            else {
                continue;
            };
            let projection = projections_by_cursor.get_item(slot)?;
            let chain = projection.get_item(0)?.cast_into::<PyList>()?;
            let def = chain.get_item(chain.len() - 1)?;
            let index = projection.get_item(1)?;
            let epoch = batch.get_item("epoch")?.unwrap().extract()?;
            let seq = batch.get_item("seq")?.unwrap().extract()?;
            checkpoints.push((cursors.clone(), slot, next, epoch, seq));
            let Some(record) = links::link_of(&wrapper)? else {
                continue;
            };
            let path = record.get_item("path")?;
            let changes: Vec<(String, String, String)> =
                batch.get_item("changes")?.unwrap().extract()?;
            let gap = batch.get_item("reload")?.unwrap().is_truthy()?;
            if gap
                || changes.iter().any(|(domain, _, _)| {
                    !matches!(domain.as_str(), "definition" | "vertex" | "edge" | "face")
                })
            {
                let placements =
                    !gap && changes.iter().all(|(domain, _, _)| domain == "placements");
                let previous = reload
                    .get_item(&path)?
                    .map(|v| v.is_truthy())
                    .transpose()?
                    .unwrap_or(true);
                reload.set_item(&path, placements && previous)?;
                continue;
            }
            let lease: Py<DocumentLease> = def.getattr("_document_lease")?.extract()?;
            let Some(editor) = lease.get().current_editor(py)? else {
                reload.set_item(&path, false)?;
                continue;
            };
            let editor = editor.bind(py);
            for uid in changes
                .into_iter()
                .filter(|(k, _, _)| k == "definition")
                .map(|(_, _, id)| id)
                .collect::<BTreeSet<_>>()
            {
                let Some(groups) = index.cast::<PyDict>()?.get_item(&uid)? else {
                    continue;
                };
                let active = editor.getattr("mesh")?;
                let loose = editor.getattr("loose_mesh")?;
                let source = if crate::element_ids::known_definition_uid(&active)?.as_ref()
                    == Some(&uid)
                {
                    active
                } else if crate::element_ids::known_definition_uid(&loose)?.as_ref() == Some(&uid) {
                    loose
                } else {
                    // A suspended editor can be inside an unrelated component.
                    // Its public groups then expose only that edit context.
                    let mut found = None;
                    for part in module(py, "built_core")?
                        .call_method1(
                            "purge_iter_groups",
                            (editor.getattr("_root")?.getattr("children")?,),
                        )?
                        .try_iter()?
                    {
                        let mesh = part?.getattr("mesh")?;
                        if crate::element_ids::known_definition_uid(&mesh)?.as_ref() == Some(&uid) {
                            found = Some(mesh);
                            break;
                        }
                    }
                    let Some(mesh) = found else {
                        reload.set_item(&path, false)?;
                        continue;
                    };
                    mesh
                };
                let source = source
                    .getattr_opt("_instance_definition")?
                    .unwrap_or(source);
                let key = (
                    chain
                        .iter()
                        .map(|d| d.as_ptr() as usize)
                        .collect::<Vec<_>>(),
                    uid,
                );
                let mesh = match projections.entry(key) {
                    std::collections::hash_map::Entry::Occupied(e) => e.get().clone(),
                    std::collections::hash_map::Entry::Vacant(e) => {
                        let mut mesh = source;
                        for level in (0..chain.len()).rev() {
                            let style = chain.get_item(level)?.getattr("_mount_style")?;
                            let name = style.get_item(0)?.cast_into::<PyString>()?;
                            let palette = style.get_item(1)?.cast_into::<PyDict>()?;
                            mesh = links::project_mesh(
                                &mesh,
                                &name,
                                name.to_str()?,
                                &palette,
                                &module(py, "built_core.layers")?,
                            )?;
                        }
                        e.insert(mesh).clone()
                    }
                };
                for group in groups.try_iter()? {
                    pending.push((path.clone(), group?, mesh.clone()));
                }
            }
        }
    }
    let current = || {
        checkpoints
            .iter()
            .all(|(_, _, cursor, epoch, seq)| cursor.current(*epoch, *seq))
    };
    if checkpoints.is_empty() || !current() {
        return Ok(false);
    }
    let before = scene.getattr("display_version")?;
    let mut refreshed = false;
    for (path, placements) in reload.iter() {
        let start = scene.getattr("display_version")?;
        if link_io::reload_if_current(scene, &path, None, placements.is_truthy()?, current)? {
            mark_display_change(scene, &start)?;
            refreshed = true;
        }
    }
    if !current() {
        return Ok(refreshed);
    }
    for (path, group, mesh) in pending {
        if !reload.contains(path)? {
            swaps.append((&group, group.getattr("mesh")?.as_ptr() as usize))?;
            group.setattr("mesh", mesh)?;
        }
    }
    for (cursors, slot, cursor, _, _) in checkpoints {
        cursors.set_item(slot, Py::new(py, cursor)?)?;
    }
    if !swaps.is_empty() {
        let start = scene.getattr("display_version")?;
        scene.setattr("version", scene.getattr("version")?.add(1)?)?;
        mark_display_change(scene, &start)?;
    }
    if !swaps.is_empty() {
        if reload.is_empty() {
            let version = scene.getattr("display_version")?;
            scene.setattr("_resident_mounts", (&version, &mounts))?;
            scene.setattr("_mounted_geometry_version", version)?;
        }
        scene.setattr(
            "_link_mesh_changes",
            (
                before,
                scene.getattr("display_version")?,
                if reload.is_empty() {
                    swaps.into_any()
                } else {
                    py.None().into_bound(py)
                },
            ),
        )?;
        return Ok(true);
    }
    Ok(refreshed)
}

fn mark_display_change(scene: &Obj<'_>, before: &Obj<'_>) -> PyResult<()> {
    let bumps = scene.getattr("display_version")?.sub(before)?;
    let total = match scene.getattr_opt("_mounted_view_bumps")? {
        Some(old) => old.add(bumps)?,
        None => bumps,
    };
    scene.setattr("_mounted_view_bumps", total)
}

/// A batched lookup of the same source lease and local definition used by
/// picking, including through nested mounts. Leave host occurrence state in
/// the subscription; the draw cache only needs the source identity.
#[cfg(any(unix, windows))]
pub(crate) fn draw_sources<'p>(scene: &Obj<'p>) -> PyResult<Bound<'p, PyDict>> {
    let sources = PyDict::new(scene.py());
    if let Some(root) = scene.getattr_opt("_root")? {
        if root.call_method0("_link_configs")?.is_truthy()? {
            for entry in subscriptions(scene)?.values().iter() {
                sources.update(entry.get_item(3)?.cast::<PyDict>()?.as_mapping())?;
            }
        }
    }
    Ok(sources)
}

/// Address an element through the placement that supplied its pick row.
#[pyfunction]
pub(super) fn mounted_element<'p>(
    scene: &Obj<'p>,
    group: &Obj<'p>,
    kind: &str,
    key: &Obj<'p>,
) -> PyResult<Option<Bound<'p, PyDict>>> {
    if crate::element_ids::kind_letter(kind).is_none() {
        return Ok(None);
    }
    let py = scene.py();
    for entry in subscriptions(scene)?.values().iter() {
        let Some(address) = entry.get_item(3)?.cast::<PyDict>()?.get_item(group)? else {
            continue;
        };
        let Some(id) = crate::protocol::keys::id_text_of(&group.getattr("mesh")?, kind, key)?
        else {
            return Ok(None);
        };
        let result = PyDict::new(py);
        result.set_item("host_id", crate::file_ids::ensure_doc_id(scene)?)?;
        result.set_item("mount_path", address.get_item(1)?)?;
        result.set_item("document_id", address.get_item(0)?.getattr("document_id")?)?;
        result.set_item("placement_path", address.get_item(2)?)?;
        result.set_item("definition", address.get_item(3)?)?;
        result.set_item("kind", kind)?;
        result.set_item("element", id)?;
        return Ok(Some(result));
    }
    Ok(None)
}
