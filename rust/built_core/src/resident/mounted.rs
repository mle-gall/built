// SPDX-License-Identifier: GPL-3.0-or-later
//! Retain prototype codes when a source revision replaces every use of a
//! mounted mesh. Paint variants and placement-specific wide frames keep
//! their resident slots. Mixed ownership falls back to ordinary row swaps.
use numpy::PyArray1;
use pyo3::{
    prelude::*,
    types::{PyDict, PyList, PySet},
    IntoPyObjectExt,
};
use std::collections::{HashMap, HashSet};
type Obj<'p> = Bound<'p, PyAny>;

pub(super) fn replacement<'p>(tracker: &Obj<'p>, scene: &Obj<'p>) -> PyResult<Option<Obj<'p>>> {
    let py = scene.py();
    let Some(stamp) = scene.getattr_opt("_mounted_geometry_version")? else {
        return Ok(None);
    };
    if !stamp.eq(scene.getattr("display_version")?)? {
        return Ok(None);
    }
    let swaps = tracker.call_method0("_link_swaps")?;
    if swaps.is_none() || swaps.len()? == 0 {
        return Ok(None);
    }
    let entries = scene.getattr("_link_mesh_changes")?.get_item(2)?;
    let packed = tracker.getattr("packed")?;
    let resident = tracker.getattr("resident")?;
    let variants = tracker.getattr("variants")?.cast_into::<PyDict>()?;
    let mut replacements = HashMap::<usize, (Obj, HashSet<usize>)>::new();
    for (entry, swap) in entries.try_iter()?.zip(swaps.try_iter()?) {
        let entry = entry?;
        let mesh = entry.get_item(0)?.getattr("mesh")?;
        let (first, rows) = replacements
            .entry(entry.get_item(1)?.extract()?)
            .or_insert_with(|| (mesh.clone(), HashSet::new()));
        if !first.is(&mesh) {
            return Ok(None);
        }
        rows.insert(swap?.get_item(0)?.extract()?);
    }
    for (old, (_, rows)) in &replacements {
        for code in variants.get_item(old)?.unwrap().try_iter()? {
            for member in resident.call_method1("members", (code?,))?.try_iter()? {
                if !rows.contains(&member?.extract::<usize>()?) {
                    return Ok(None);
                }
            }
        }
    }
    let lookup = packed.getattr("prototype_lookup")?.cast_into::<PyDict>()?;
    let keys_by_mesh = tracker.getattr("lookup_keys")?;
    let changed = PyList::empty(py);
    let meshes = tracker.getattr("meshes")?;
    let revisions = tracker.getattr("mesh_revisions")?;
    let retired = replacements.keys().copied().collect::<HashSet<_>>();
    for (old, (mesh, _)) in replacements {
        let new = mesh.as_ptr() as usize;
        let paints = variants.call_method1("pop", (old,))?;
        variants.set_item(new, &paints)?;
        let serial = mesh.getattr("_mut_serial")?;
        let old_entry = meshes.call_method1("pop", (old,))?;
        let first = old_entry.get_item(2)?;
        meshes.set_item(new, (&mesh, &serial, &first))?;
        let codes = packed.getattr("mesh_codes")?;
        codes.call_method1("pop", (old, py.None()))?;
        codes.set_item(new, (&mesh, first))?;
        revisions.call_method1("pop", (old, py.None()))?;
        revisions.set_item(new, mesh.getattr("revision")?)?;
        let new_keys = PySet::empty(py)?;
        for key in keys_by_mesh.call_method1("pop", (old,))?.try_iter()? {
            let key = key?;
            let code = lookup.call_method1("pop", (&key,))?;
            let next = (new, key.get_item(1)?, key.get_item(2)?).into_bound_py_any(py)?;
            lookup.set_item(&next, code)?;
            new_keys.add(next)?;
        }
        keys_by_mesh.set_item(new, new_keys)?;
        for code in paints.try_iter()? {
            changed.append((&mesh, &serial, code?))?;
        }
    }
    tracker.setattr("mounted_retired", retired)?;
    tracker.setattr("changed", changed)?;
    for field in ["removed", "spatial_rows", "remote"] {
        tracker.setattr(field, PyList::empty(py))?;
    }
    tracker.setattr("changed_records", PyDict::new(py))?;
    tracker.setattr("last_local", true)?;
    tracker.setattr("mounted_replacement", true)?;
    tracker.setattr("added", 0)?;
    let ids = PyArray1::<i64>::from_vec(py, Vec::new());
    let rows = packed.getattr("instances")?.get_item(&ids)?;
    Ok(Some((ids, rows).into_bound_py_any(py)?))
}
