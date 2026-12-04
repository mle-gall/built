// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::live::linked_templates;

/// Reconcile the host-owned occurrences after a mount or host history step.
pub(crate) fn refresh_linked(scene: &Obj<'_>) -> PyResult<bool> {
    let py = scene.py();
    if !scene.hasattr("_has_linked_templates")? {
        return Ok(false);
    }
    let version = scene.getattr("display_version")?;
    if scene
        .getattr_opt("_linked_template_version")?
        .is_some_and(|v| v.eq(&version).unwrap_or(false))
    {
        return Ok(false);
    }
    let mut pending = scene
        .getattr("_root")?
        .getattr("children")?
        .extract::<Vec<Obj>>()?;
    let mut copies = BTreeMap::<linked_templates::Reference, Vec<Obj>>::new();
    while let Some(group) = pending.pop() {
        if crate::model::links::is_linked(&group)? {
            continue;
        }
        if let Some(raw) = copy_state(&group)?.and_then(|s| s.get("linked_template").cloned()) {
            copies
                .entry(serde_json::from_value(raw).map_err(err)?)
                .or_default()
                .push(group);
        } else {
            pending.extend(
                group
                    .getattr("children")?
                    .try_iter()?
                    .collect::<PyResult<Vec<_>>>()?,
            );
        }
    }
    let mut registry = None;
    let mut changes = Vec::new();
    let problems = PyDict::new(py);
    for (reference, groups) in copies {
        let target = linked_templates::resolve(scene, &reference);
        let stamp = target.as_ref().ok().map(|(p, _)| json!(linked_stamp(p)));
        let table = target.as_ref().ok().and_then(|(p, _)| p.table());
        let mut affected = Vec::new();
        for group in groups {
            let state = copy_state(&group)?.expect("indexed component");
            let id = state.get("type").and_then(Value::as_str);
            let name = state
                .get("source_name")
                .and_then(Value::as_str)
                .unwrap_or(&reference.preset_uid);
            let reason = match &target {
                Err(e) => Some(e.value(py).str()?.to_string()),
                Ok(_) => id
                    .filter(|id| table.as_ref().is_none_or(|t| t.find(id).is_none()))
                    .map(|id| format!("type {id} was removed")),
            };
            if let Some(reason) = reason {
                problems
                    .call_method1(
                        "setdefault",
                        (format!("{name} · {reason}"), pyo3::types::PyList::empty(py)),
                    )?
                    .call_method1("append", (&group,))?;
            } else if let Ok((p, _)) = &target {
                if state.get("rev").and_then(Value::as_u64) != Some(p.rev)
                    || state.get("source_stamp") != stamp.as_ref()
                {
                    affected.push(group);
                }
            }
        }
        if affected.is_empty() {
            continue;
        }
        let (p, master) = target?;
        if registry.is_none() {
            registry = Some(
                py.import("core.bim_registry")?
                    .call_method1("get", (scene,))?,
            );
        }
        let updates = plan(
            scene,
            &affected,
            &p,
            None,
            None,
            &Map::new(),
            true,
            registry.as_ref().unwrap(),
            master.as_ref(),
            true,
        )?;
        changes.extend(updates);
    }
    let old = scene.getattr_opt("_linked_template_problems")?;
    let mut changed = old.map_or(!problems.is_empty(), |old| {
        !old.eq(&problems).unwrap_or(false)
    });
    scene.setattr("_linked_template_problems", problems)?;
    if !changes.is_empty() {
        change_command(py, changes, registry.as_ref().unwrap(), None, None)?
            .call_method1("do", (scene,))?;
        changed = true;
    }
    if changed {
        scene.setattr("version", scene.getattr("version")?.add(1)?)?;
    }
    scene.setattr(
        "_linked_template_version",
        scene.getattr("display_version")?,
    )?;
    Ok(changed)
}

pub(super) fn linked_stamp(p: &presets::Preset) -> String {
    eid::derived_uid(&json!(p).to_string())
}

#[pyfunction]
pub(super) fn component_source_mount<'p>(
    scene: &Obj<'p>,
    group: &Obj<'p>,
) -> PyResult<Option<Obj<'p>>> {
    let Some(value) = copy_state(group)?.and_then(|s| s.get("linked_template").cloned()) else {
        return Ok(None);
    };
    let reference: linked_templates::Reference = serde_json::from_value(value).map_err(err)?;
    linked_templates::resolve(scene, &reference)?;
    let Some((leaf, ancestors)) = reference.mount_path.split_last() else {
        return Ok(None);
    };
    let uid = ancestors.iter().rev().fold(leaf.clone(), |child, wrapper| {
        crate::model::links::stable_uid_of(wrapper, &child)
    });
    for mount in crate::model::links::linked_groups(scene, None)? {
        if mount.getattr("uid")?.eq(&uid)? {
            return Ok(Some(mount));
        }
    }
    Ok(None)
}

#[pyfunction]
pub(super) fn component_duplicate_locally<'p>(
    history: &Obj<'p>,
    placements: &Obj<'p>,
) -> PyResult<Bound<'p, PyDict>> {
    let scene = history.getattr("scene")?;
    let groups = groups_of(history, placements)?;
    let mut reference = None;
    for g in &groups {
        let value = copy_state(g)?
            .and_then(|s| s.get("linked_template").cloned())
            .ok_or_else(|| err("Select linked template copies"))?;
        let value: linked_templates::Reference = serde_json::from_value(value).map_err(err)?;
        if reference.as_ref().is_some_and(|r| r != &value) {
            return Err(err("Select copies of one linked template"));
        }
        reference = Some(value);
    }
    let reference = reference.ok_or_else(|| err("Select a linked copy"))?;
    let (mut p, master) = linked_templates::resolve(&scene, &reference)?;
    p.uid = eid::new_uid();
    p.rev = 1;
    let master = if let Some(m) = master {
        let copy = scene
            .py()
            .import("built_core.group")?
            .call_method1("copy_group", (m,))?;
        copy.call_method0("make_unique")?;
        p.values.insert(
            "master".into(),
            json!(copy.getattr("uid")?.extract::<String>()?),
        );
        Some(copy)
    } else {
        None
    };
    let registry = scene
        .py()
        .import("core.bim_registry")?
        .call_method1("get", (&scene,))?;
    let changes = plan(
        &scene,
        &groups,
        &p,
        None,
        None,
        &Map::new(),
        true,
        &registry,
        master.as_ref(),
        false,
    )?;
    run_step(history, changes, &registry, Some(&p), master.as_ref())
}
