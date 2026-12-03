// SPDX-License-Identifier: GPL-3.0-or-later
//! Types on placed members (docs/general-base.md, Types): a sweep's profile
//! keeps the item and type it was picked as; a swap writes another type of
//! the same (or another) item onto one or many members in one History step,
//! and everything that reads them (cuts, junctions) re-evaluates in it.
use super::*;
use built_types::{Table, TypeRef};
use std::collections::{BTreeMap, HashSet};
use glam::{DMat4, DVec3};

/// Write type `id` of `item` onto `profile`. With `keep`, the values the
/// profile had edited on its old type stay on the new one (it stays Custom).
pub(crate) fn apply(profile: &mut profile::Profile, item: &presets::Preset, table: &Table, id: &str, keep: bool) -> Result<(), String> {
    let (_, row) = table.find(id).ok_or_else(|| format!("{} has no type {id}", item.name))?;
    let edits = profile.type_ref.as_ref().map(|r| r.edits(&profile.params)).unwrap_or_default();
    let base: profile::Profile = item
        .values
        .get("profile")
        .and_then(|p| serde_json::from_value(p.clone()).ok())
        .unwrap_or_default();
    let new_ref: TypeRef = table.type_ref(&item.uid, &item.name, row);
    let mut params: BTreeMap<String, f64> = base.params.clone();
    params.extend(table.params(row));
    if keep {
        for e in edits {
            if new_ref.drives.values().any(|p| *p == e.param) {
                params.insert(e.param, e.now);
            }
        }
    }
    let family = if base.family.is_empty() { profile.family.clone() } else { base.family.clone() };
    // The catalogue steps around it (a junction rule's "± 1 size"): the
    // neighbouring types by depth, as the older size rows carried them.
    let depth = table.columns.iter().find(|c| c.drives == "height").map(|c| c.key.clone());
    let order = table.sorted();
    let at = order.iter().position(|&i| table.rows[i].id == row.id).unwrap_or(0);
    let series = depth
        .map(|k| {
            order[at.saturating_sub(2)..(at + 3).min(order.len())]
                .iter()
                .filter_map(|&i| Some((table.rows[i].id.clone(), table.rows[i].values.get(&k).and_then(built_types::number_of)?)))
                .collect()
        })
        .unwrap_or_default();
    *profile = profile::Profile {
        catalogue: Some(profile::CatalogueEntry { name: new_ref.name.clone(), series }),
        sketch: None,
        drawing: None,
        // The type id names the section (meetings and rules read it); it is
        // drawn from its family and parameters, or from a built-in key when
        // the item names no family.
        library: if family.is_empty() && profile::built_in(&base.library) { base.library.clone() } else { row.id.clone() },
        family,
        params,
        type_ref: Some(new_ref),
    };
    Ok(())
}

/// [`apply`] from the JSON forms the tools hold: the item row and a type id.
pub(crate) fn apply_json(profile: &mut profile::Profile, item: &serde_json::Value, id: &str, keep: bool) -> Result<(), String> {
    let item: presets::Preset = serde_json::from_value(item.clone()).map_err(|e| e.to_string())?;
    let table = item.table().ok_or_else(|| format!("{} has no types", item.name))?;
    apply(profile, &item, &table, id, keep)
}

/// The type `delta` steps from `id` in the item's list (↑↓ while placing):
/// hidden types are skipped; None at either end.
pub(crate) fn step(item: &serde_json::Value, id: &str, delta: i64) -> Option<String> {
    let table = Table::from_value(&item["types"]).ok()?;
    let order: Vec<usize> = table.sorted().into_iter().filter(|&i| !table.rows[i].hidden).collect();
    let at = order.iter().position(|&i| table.rows[i].id == id)? as i64 + delta;
    (0..order.len() as i64).contains(&at).then(|| table.rows[order[at as usize]].id.clone())
}

/// Whether a member's preset is only its size (an older file's pack size
/// row, or the item itself): swapping the type then leaves it.
fn size_preset(t: &LiveTable, spec: &sweep::Sweep, item: &str) -> bool {
    let Some(uid) = spec.preset_uid.as_deref() else { return false };
    uid == item
        || presets::lookup(t, uid).is_some_and(|p| {
            p.profile_item || p.source.as_ref().is_some_and(|s| s["profile_size"] == true)
        })
}

/// The sweep rows of `owners` with type `id` of `item` written on them.
pub(crate) fn swapped(t: &LiveTable, owners: &[String], item: &presets::Preset, id: &str, keep: bool) -> PyResult<Vec<Row>> {
    let table = item.table().ok_or_else(|| PyValueError::new_err(format!("{} has no types", item.name)))?;
    let mut rows = Vec::new();
    for owner in owners {
        let row = t
            .owners
            .get(owner)
            .and_then(|uid| t.rows.get(uid))
            .filter(|r| r.kind == "sweep" && r.sweep.is_some())
            .ok_or_else(|| PyValueError::new_err("Not a swept member"))?;
        let mut row = (**row).clone();
        let spec = row.sweep.as_deref_mut().unwrap();
        if spec.profile.drawing.is_some() || spec.profile.sketch.is_some() {
            return Err(PyValueError::new_err("A drawn profile has no types"));
        }
        let drop_preset = size_preset(t, spec, &item.uid);
        apply(&mut spec.profile, item, &table, id, keep).map_err(PyValueError::new_err)?;
        if drop_preset {
            spec.preset_uid = None;
            spec.preset = None;
            spec.preset_rev = 0;
        }
        rows.push(row);
    }
    Ok(rows)
}

/// Swap the type of one or many members: `item` is the Library item (a
/// preset row with `types`), embedded in the model in the same step when
/// it lacks it. `keep` keeps each member's edited values (Custom).
#[pyfunction]
#[pyo3(signature = (history, owners, item, type_id, keep=false))]
fn type_swap<'p>(history: &Obj<'p>, owners: Vec<String>, item: &Obj<'p>, type_id: String, keep: bool) -> PyResult<Bound<'p, PyDict>> {
    if owners.is_empty() {
        return Err(PyValueError::new_err("Nothing to swap"));
    }
    let item: presets::Preset = json(item)?;
    let scene = history.getattr("scene")?;
    let t = current(scene.py(), root(&scene)?).unwrap_or_default();
    let rows = swapped(&t, &owners, &item, &type_id, keep)?;
    let reply = edit(history, Edit::Set(rows, vec![item]))?;
    Ok(reply)
}

/// Revert members to their type as listed (drop their edits).
#[pyfunction]
fn type_revert<'p>(history: &Obj<'p>, owners: Vec<String>) -> PyResult<Bound<'p, PyDict>> {
    let scene = history.getattr("scene")?;
    let t = current(scene.py(), root(&scene)?).unwrap_or_default();
    let mut rows = Vec::new();
    for owner in &owners {
        let Some(row) = t.owners.get(owner).and_then(|uid| t.rows.get(uid)).filter(|r| r.sweep.is_some()) else { continue };
        let mut row = (**row).clone();
        let spec = row.sweep.as_deref_mut().unwrap();
        let Some(r) = spec.profile.type_ref.clone() else { continue };
        r.apply(&mut spec.profile.params);
        rows.push(row);
    }
    if rows.is_empty() {
        return Err(PyValueError::new_err("Nothing to revert"));
    }
    edit(history, Edit::Set(rows, Vec::new()))
}

/// The types in use in the model, per item: `{item uid: {type id: count}}`,
/// and how many of them are Custom (Library › Used in this model).
#[pyfunction]
fn types_used<'p>(scene: &Obj<'p>) -> PyResult<Obj<'p>> {
    let Some(t) = current(scene.py(), root(scene)?) else {
        return to_py(scene.py(), &serde_json::json!({}));
    };
    let mut out: BTreeMap<String, BTreeMap<String, (usize, usize)>> = BTreeMap::new();
    for r in t.rows.values() {
        let Some(s) = r.sweep.as_deref() else { continue };
        let Some(tr) = &s.profile.type_ref else { continue };
        let e = out.entry(tr.item.clone()).or_default().entry(tr.id.clone()).or_default();
        e.0 += 1;
        if tr.custom(&s.profile.params) {
            e.1 += 1;
        }
    }
    to_py(scene.py(), &out)
}

/// The member's type values as role dimensions of its junctions
/// (`joining.b`, `main.tf`): every numeric column, the driven ones read
/// from the member's own parameters (an edited tf is its tf). Geometric
/// dimensions of the same name are not replaced.
pub(crate) fn dims(profile: &profile::Profile, into: &mut BTreeMap<String, f64>) {
    let Some(r) = &profile.type_ref else { return };
    for (key, v) in r.effective(&profile.params) {
        if let Some(n) = v.as_f64() {
            into.entry(key).or_insert(n);
        }
    }
}

// ---- doors and windows in walls ---------------------------------------------------------------

/// The four corners of a member's section at the start of its path, in the
/// member's own coordinates (bottom left, bottom right, top right, top
/// left), with the direction of its path.
fn section_corners(t: &LiveTable, row: &Row) -> Option<([DVec3; 4], DVec3)> {
    let spec = row.sweep.as_deref()?;
    let outline = spec.profile.outline(spec.segments).ok()?;
    let origin = spec.origin(&outline).ok()?;
    let g = t.groups.get(&row.owner)?;
    let _ = g;
    let points: Vec<DVec3> = if spec.path.definition_space {
        spec.path.points.iter().map(|p| DVec3::from(*p)).collect()
    } else {
        // In the parent's frame: brought into the member's own.
        let m = reference::frame(*t.groups.get(&row.owner)?).inverse();
        let parent = doc::lock().node(*t.groups.get(&row.owner)?).and_then(|n| n.owners.first().copied()).map(reference::frame).unwrap_or(DMat4::IDENTITY);
        spec.path.points.iter().map(|p| (m * parent).transform_point3(DVec3::from(*p))).collect()
    };
    let (a, b) = (*points.first()?, *points.get(1)?);
    let dir = (b - a).try_normalize()?;
    let across = DVec3::Z.cross(dir).try_normalize().unwrap_or(DVec3::X);
    let up = dir.cross(across);
    let mx = if spec.mirror { -1. } else { 1. };
    let place = |x: f64, y: f64| {
        let v = glam::DVec2::from_angle(spec.rotation.to_radians()).rotate(glam::DVec2::new(mx * (x - origin.x), y - origin.y) / 1000.);
        a + across * v.x + up * v.y
    };
    Some(([place(0., 0.), place(outline.width, 0.), place(outline.width, outline.height), place(0., outline.height)], dir))
}

/// A member whose preset declares a hosted role (`values.host`, the Door
/// leaf example's) cuts its opening in the host its path crosses, as a
/// placed copy does (hosted_openings.rs): the hosted junction then sizes
/// the frame, lintel and linings from it.
pub(crate) fn host(scene: &Obj<'_>, owner: &str) -> PyResult<()> {
    let py = scene.py();
    let t = current(py, root(scene)?).ok_or_else(|| PyValueError::new_err("No live members"))?;
    let row = t.owners.get(owner).and_then(|u| t.rows.get(u)).ok_or_else(|| PyValueError::new_err("Not a swept member"))?;
    let role = row
        .sweep
        .as_ref()
        .and_then(|s| s.preset_uid.as_deref())
        .and_then(|uid| presets::lookup(&t, uid))
        .and_then(|p| p.values.get("host").and_then(crate::hosted_openings::HostRole::from_json))
        .unwrap_or_else(|| crate::hosted_openings::HostRole::from_json(&serde_json::json!({})).unwrap());
    let g = group(py, &t, owner).ok_or_else(|| PyValueError::new_err("Missing member"))?;
    let (corners, dir) = section_corners(&t, row).ok_or_else(|| PyValueError::new_err("The member has no section to host"))?;
    let pose = reference::frame(t.groups[owner]);
    let world: Vec<DVec3> = corners.iter().map(|c| pose.transform_point3(*c)).collect();
    let centre = world.iter().copied().sum::<DVec3>() / 4.;
    // The host (of a class the role names) whose box holds the section's middle.
    let mut wall = None;
    for w in scene.getattr("groups")?.try_iter()? {
        let w = w?;
        let class = w.getattr("ifc")?.call_method1("get", ("class", ""))?.extract::<String>().unwrap_or_default();
        if !role.takes(&class) {
            continue;
        }
        let Ok(bounds) = crate::tools::host_geometry::ToolBounds::placement_bounds(&w) else { continue };
        let wp = w.getattr("xform")?;
        let m = if wp.is_none() { DMat4::IDENTITY } else { crate::math::mat(&wp)? };
        let local = m.inverse().transform_point3(centre + pose.transform_vector3(dir) * 0.001);
        if bounds.contains(local, 0.002) {
            wall = Some(w);
            break;
        }
    }
    let wall = wall.ok_or_else(|| PyValueError::new_err("The member does not cross its host"))?;
    let n = -pose.transform_vector3(dir).normalize_or_zero();
    let link = pyo3::types::PyDict::new(py);
    link.set_item("uid", wall.getattr("uid")?)?;
    link.set_item("normal", n.to_array())?;
    link.set_item("profile", corners.map(|c| c.to_array()))?;
    link.set_item("facing", pose.inverse().transform_vector3(n).to_array())?;
    link.set_item("anchor", corners[0].to_array())?;
    link.set_item("offset", 0.0)?;
    link.set_item("sill", 0.0)?;
    link.set_item("flipped", false)?;
    link.set_item("symbol", &role.symbol)?;
    let ext = g.getattr("ext")?;
    let ext = if ext.is_none() { pyo3::types::PyDict::new(py).into_any() } else { ext.call_method0("copy")? };
    ext.set_item("wall_host", link)?;
    g.setattr("ext", ext)?;
    crate::hosted_openings::place(scene, &g)
}

/// After a step changed hosted members' sections (a door leaf 830 → 930),
/// their openings are re-cut from the new section. True when one was.
pub(crate) fn refresh_hosted(scene: &Obj<'_>, t: &LiveTable, seeds: &HashSet<String>) -> PyResult<bool> {
    let py = scene.py();
    let mut any = false;
    for uid in seeds {
        let Some(row) = t.rows.get(uid).filter(|r| r.kind == "sweep") else { continue };
        let Some(g) = group(py, t, &row.owner) else { continue };
        let ext = g.getattr("ext")?;
        if ext.is_none() {
            continue;
        }
        let Some(host) = ext.call_method1("get", ("wall_host",))?.extract::<Option<Bound<'_, PyDict>>>()? else { continue };
        let Some((corners, _)) = section_corners(t, row) else { continue };
        let old: Option<[[f64; 3]; 4]> = host.get_item("profile")?.and_then(|p| p.extract().ok());
        if old.is_some_and(|o| o.iter().zip(corners.iter()).all(|(a, b)| DVec3::from(*a).distance(*b) < 1e-7)) {
            continue;
        }
        let link = host.copy()?;
        link.set_item("profile", corners.map(|c| c.to_array()))?;
        let ext = ext.call_method0("copy")?;
        ext.set_item("wall_host", link)?;
        g.setattr("ext", ext)?;
        crate::hosted_openings::place(scene, &g)?;
        any = true;
    }
    Ok(any)
}

/// Host door or window members in the walls they cross, one History step.
#[pyfunction]
fn host_in_wall<'p>(history: &Obj<'p>, owner: String) -> PyResult<Bound<'p, PyDict>> {
    edit(history, Edit::Host(owner))
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(host_in_wall, m)?)?;
    m.add_function(wrap_pyfunction!(type_swap, m)?)?;
    m.add_function(wrap_pyfunction!(type_revert, m)?)?;
    m.add_function(wrap_pyfunction!(types_used, m)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn item() -> presets::Preset {
        serde_json::from_value(json!({
            "uid": "00000000000000a1", "name": "HEA", "pack": "Steel profiles · EN", "primitive": "sweep",
            "values": {"profile": {"library": "en/he200a", "family": "i", "params": {"height": 190.0, "width": 200.0, "web": 6.5, "flange": 10.0, "radius": 18.0}}},
            "record": {}, "locks": {}, "rev": 1, "profile_item": true,
            "types": {"v": 1, "label": "Size", "columns": [
                {"key": "size", "pick": 1}, {"key": "h", "kind": "length", "drives": "height"}, {"key": "b", "kind": "length", "drives": "width"},
                {"key": "tw", "kind": "length", "drives": "web"}, {"key": "tf", "kind": "length", "drives": "flange"}, {"key": "r", "kind": "length", "drives": "radius"},
                {"key": "mass", "kind": "number", "computed": true}],
              "rows": [
                {"id": "en/he200a", "values": {"size": "200", "h": 190, "b": 200, "tw": 6.5, "tf": 10, "r": 18, "mass": 42.3}},
                {"id": "en/he240a", "values": {"size": "240", "h": 230, "b": 240, "tw": 7.5, "tf": 12, "r": 21, "mass": 60.3}}]}
        }))
        .unwrap()
    }

    #[test]
    fn a_swap_writes_the_type_and_keeps_edits_only_when_asked() {
        let item = item();
        let table = item.table().unwrap();
        let mut p = profile::Profile::default();
        apply(&mut p, &item, &table, "en/he200a", false).unwrap();
        assert_eq!(p.params["height"], 190.);
        assert_eq!(p.library, "en/he200a");
        assert_eq!(p.name(), Some("HEA 200"));
        assert!(p.outline(24).is_ok());
        let r = p.type_ref.clone().unwrap();
        assert_eq!((r.item.as_str(), r.id.as_str(), r.label.as_str()), ("00000000000000a1", "en/he200a", "200"));
        // tf edited: Custom, from 200.
        p.params.insert("flange".into(), 11.);
        assert_eq!(p.type_ref.as_ref().unwrap().shown(&p.params), "from 200");
        let mut kept = p.clone();
        apply(&mut kept, &item, &table, "en/he240a", true).unwrap();
        assert_eq!((kept.params["height"], kept.params["flange"]), (230., 11.));
        assert!(kept.type_ref.as_ref().unwrap().custom(&kept.params));
        apply(&mut p, &item, &table, "en/he240a", false).unwrap();
        assert_eq!(p.params["flange"], 12.);
        assert!(!p.type_ref.as_ref().unwrap().custom(&p.params));
        let mut d = BTreeMap::from([("width".to_string(), 240.)]);
        dims(&p, &mut d);
        assert_eq!((d["b"], d["tf"], d["mass"], d["width"]), (240., 12., 60.3, 240.));
        assert!(apply(&mut p, &item, &table, "en/nope", false).is_err());
        // The row round-trips through JSON with its type.
        let back: profile::Profile = serde_json::from_value(serde_json::to_value(&p).unwrap()).unwrap();
        assert_eq!(back.type_ref, p.type_ref);
        assert!(serde_json::to_value(&p).unwrap()["type"]["id"] == "en/he240a");
    }
}
