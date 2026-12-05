// SPDX-License-Identifier: GPL-3.0-or-later
//! The root's journalled attribute holds a frozen, structurally shared table.
//! Definition replacements and placement markers are ordinary document ops.
pub(crate) mod along;
mod driven;
mod cut;
pub(crate) mod cut_display;
pub(crate) mod cut_fit;
pub(crate) mod component;
pub(crate) use cut::{assign_cut_roles, hosted, migrate_wall, pushed_row, solid_axis};
pub(crate) use cut_display::live_cut_display;
mod drawn_profile;
pub(crate) mod expr;
mod file;
pub(crate) mod fit;
mod geometry;
mod hole;
mod joints;
pub(crate) mod junction;
pub(crate) mod kind;
pub(crate) use junction::hosting::{applied_interaction, placement_interactions, cut_for, hosted_choices, hosted_cut, hosted_link, linked_detail, opening_conflict, recess_depth, wall_faces_changed, HostedCut};
mod meetings;
mod pack;
mod presets;
pub(crate) mod plan_symbols;
pub(crate) mod linked_templates;
pub(crate) mod template;
pub(crate) mod profile;
mod profile_faces;
mod reference;
pub(crate) use reference::frame as occurrence_frame;
mod repeat;
pub(crate) mod roles;
pub mod sketch;
mod sketch_scene;
pub(crate) use sketch_scene::face_axes;
mod sweep;
pub(crate) use file::{load, save, FileLive};
pub(crate) use repeat::copies::picked as copy_reference;
mod table;
pub(crate) mod types;
use crate::{
    doc::{self, Data, Field, Op},
    element_ids as eid,
    store::{keys::Kind, py::PyMeshStore},
};
use glam::{DMat4, DVec3};
use pyo3::{
    exceptions::PyValueError,
    prelude::*,
    types::{PyDict, PyModule},
};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, OnceLock},
};
pub(crate) use table::LiveTable;
use table::{Key, Reference, Row};
type Obj<'p> = Bound<'p, PyAny>;
const EXT: &str = "built.live";
const TABLE: &str = "_live_table";
fn table_attr() -> u16 {
    static ID: OnceLock<u16> = OnceLock::new();
    *ID.get_or_init(|| doc::attr_id(TABLE).expect("registered live table attribute"))
}
fn current(py: Python<'_>, root: doc::Key) -> Option<LiveTable> {
    let value = {
        let d = doc::lock();
        let doc::value::Value::Opaque(obj) = d.node(root)?.attr(table_attr())? else {
            return None;
        };
        obj.0.clone_ref(py)
    };
    let mut t = value.bind(py).cast::<LiveTable>().ok()?.get().clone();
    // Rows an after-open check found stale read stale from every snapshot.
    let stale = t.verify.lock().map(|v| v.stale.clone()).unwrap_or_default();
    for (uid, stamp) in stale {
        let Some(owner) = t.rows.get(&uid).filter(|r| r.state == "ok").map(|r| r.owner.clone()) else { continue };
        let marked = group(py, &t, &owner)
            .and_then(|g| metadata(&g).ok()?.get_item(EXT).ok()??.get_item("stamp").ok()?.extract::<String>().ok());
        if marked.as_deref() == Some(stamp.as_str()) {
            t.set_state(&uid, "stale");
        }
    }
    Some(t)
}
pub(crate) fn detail_parts<'p>(scene: &Obj<'p>) -> PyResult<HashMap<usize, Obj<'p>>> {
    let py = scene.py();
    let mut parts = HashMap::new();
    if let Some(t) = root(scene).ok().and_then(|k| current(py,k)) {
        for j in t.junctions.iter().filter_map(|id| t.rows.get(id)).filter(|r| r.joint.parent.is_none()) {
            let Some(owner) = group(py,&t,&j.owner) else { continue };
            let mut queue = vec![owner.clone()];
            while let Some(parent) = queue.pop() {
                for child in parent.getattr("children")?.try_iter()? {
                    let child = child?;
                    if parts.insert(child.as_ptr() as usize, owner.clone()).is_none() {
                        queue.push(child);
                    }
                }
            }
        }
    }
    Ok(parts)
}

fn put(scene: &Obj<'_>, table: LiveTable) -> PyResult<()> {
    let py = scene.py();
    let value = if table.rows.is_empty() && table.presets.is_empty() && table.prefs.is_empty() {
        py.None()
    } else {
        Py::new(py, table)?.into_any()
    };
    scene
        .getattr("_root")?
        .call_method1("_set_attr", (TABLE, value))?;
    Ok(())
}
fn root(scene: &Obj<'_>) -> PyResult<doc::Key> {
    scene.getattr("_root")?.getattr("_doc_key")?.extract()
}
fn index(root: doc::Key) -> HashMap<String, doc::Key> {
    let d = doc::lock();
    let mut result = HashMap::new();
    let mut ambiguous = HashSet::new();
    let mut todo = vec![root];
    while let Some(k) = todo.pop() {
        let Some(node) = d.node(k) else { continue };
        if let Data::Placement(p) = &node.data {
            if let Some(uid) = &p.uid {
                if result.insert(uid.clone(), k).is_some() {
                    ambiguous.insert(uid.clone());
                }
            }
        }
        todo.extend(node.children.iter().copied());
    }
    for uid in ambiguous {
        result.remove(&uid);
    }
    result
}
fn group<'p>(py: Python<'p>, table: &LiveTable, uid: &str) -> Option<Obj<'p>> {
    doc::lock()
        .handle_ref(py, *table.groups.get(uid)?)
        .map(|g| g.into_bound(py))
}
/// The live table indexes cut targets and unambiguous placement UIDs throughout the occurrence tree.
pub(crate) fn opening_targets<'p>(scene: &Obj<'p>) -> PyResult<Vec<Obj<'p>>> {
    let Some(table) = current(scene.py(), root(scene)?) else { return Ok(Vec::new()) };
    Ok(table.cut_targets.iter().filter_map(|id| group(scene.py(), &table, &table.rows[id].owner)).collect())
}

pub(crate) fn linked_occurrence<'p>(scene: &Obj<'p>, uid: &str) -> PyResult<Option<Obj<'p>>> {
    let key = root(scene)?;
    if let Some(table) = current(scene.py(), key) {
        return Ok(group(scene.py(), &table, uid));
    }
    let placements = index(key);
    Ok(placements.get(uid).and_then(|k| doc::lock().handle_ref(scene.py(), *k)).map(|g| g.into_bound(scene.py())))
}
fn loose_mesh<'p>(scene: &Obj<'p>) -> PyResult<Obj<'p>> {
    match scene
        .getattr_opt("_loose_mesh")?
        .filter(|mesh| !mesh.is_none())
    {
        Some(mesh) => Ok(mesh),
        None => scene.getattr("mesh"),
    }
}
fn metadata<'p>(g: &Obj<'p>) -> PyResult<Bound<'p, PyDict>> {
    let ext = g.getattr("ext")?;
    if ext.is_none() {
        Ok(PyDict::new(g.py()))
    } else {
        ext.cast::<PyDict>()?.copy()
    }
}
fn evaluate(
    scene: &Obj<'_>,
    t: &LiveTable,
    row: &Row,
    active: &mut Option<String>,
    skipped: &mut Vec<(String, &'static str)>,
    stamps: &mut repeat::MeshStamps,
) -> PyResult<&'static str> {
    let py = scene.py();
    if row.kind == "repeat" {
        return repeat::evaluate(scene, t, row, stamps);
    }
    if row.kind == "cut" {
        return Ok("ok");
    }
    if row.kind == "sketch" {
        // Open ends and crossings first (the Sketch workspace shows them);
        // then what a sweep needs from the drawing (one region).
        if let Some(state) = sketch::evaluate(row) {
            return Ok(state);
        }
        return Ok(drawn_profile::outline(&serde_json::json!(row), 24)
            .err()
            .unwrap_or("ok"));
    }
    let Some(g) = group(py, t, &row.owner) else {
        return Ok("ref_lost");
    };
    evaluate_geometry(scene, t, row, active, skipped, stamps, &g, false)
}

/// Evaluate in the source frame. A projection only takes the resulting mesh.
fn evaluate_geometry(
    scene: &Obj<'_>, t: &LiveTable, row: &Row, active: &mut Option<String>,
    skipped: &mut Vec<(String, &'static str)>, stamps: &mut repeat::MeshStamps,
    g: &Obj<'_>, projection: bool,
) -> PyResult<&'static str> {
    let py = scene.py();
    if !matches!(
        row.kind.as_str(),
        "test_box" | "sweep" | "sketch" | "cut" | "cut_stack"
    ) || row.v != 1
    {
        return Ok("unsupported");
    }
    // Bound to a copy its Repeat no longer has: said so (audit M16).
    if let Some(state) = reference::gone(t, row) {
        return Ok(state);
    }
    let mut origin = DVec3::ZERO;
    for r in &row.inputs {
        let Some(point) = reference::origin(scene, t, r, row)? else {
            return Ok("ref_lost");
        };
        origin += point;
    }
    let mesh = if row.kind == "cut_stack" {
        let Some(mesh) = cut::stack_source(scene, t, row)? else {
            return Ok("ref_lost");
        };
        mesh
    } else {
        py.import("built_core.mesh")?.call_method0("Mesh")?
    };
    let store = mesh.getattr("_store")?.cast_into::<PyMeshStore>()?;
    let mut resolved_path = None;
    let mut span_geometry = None;
    {
        let mut s = store.try_borrow_mut()?;
        let result = if row.kind == "cut_stack" {
            Ok(())
        } else if row.kind == "sweep" {
            let Some(spec) = &row.sweep else {
                return Ok("invalid_profile");
            };
            let Some(points) = reference::sweep_path(scene, t, row, &spec.path)? else {
                return Ok("end_unresolved");
            };
            let mut spec = (**spec).clone();
            if let Some(uid) = &spec.profile.sketch {
                let Some(source) = t.rows.get(uid).filter(|r| r.kind == "sketch") else {
                    return Ok("profile_missing");
                };
                if source.state != "ok" {
                    return Ok("unchanged");
                }
                spec.profile.drawing = Some(serde_json::json!(source));
            }
            let planes = match cut::end_planes(scene, t, row, &points, active)? {
                Ok(planes) => planes,
                Err(state) => return Ok(state),
            };
            let result = sweep::generate(&mut s.inner, &spec, &points, &planes)
                .map(|geometry| span_geometry = Some(geometry));
            resolved_path = Some(points);
            result
        } else {
            geometry::generate(&mut s.inner, row, origin.to_array())
        };
        if let Err(state) = result {
            return Ok(state);
        }
    }
    let body_cut = row.cuts.iter().any(|id| {
        t.rows.get(id).is_some_and(|r| {
            r.on != Some(false)
                && ((row.kind == "cut_stack" && matches!(r.cutter, Some(cut::Cutter::Plane(_) | cut::Cutter::Bisector(_))))
                    || matches!(
                        r.cutter,
                        Some(
                            cut::Cutter::Body(_)
                                | cut::Cutter::Repeat(_)
                                | cut::Cutter::Section(_)
                                | cut::Cutter::Hole(_)
                                | cut::Cutter::Opening(_)
                                | cut::Cutter::Block(_)
                        )
                    ))
        })
    });
    let mesh = if body_cut {
        match cut::bodies(scene, t, row, mesh, active, skipped)? {
            Ok(mesh) => mesh,
            Err(state) => return Ok(state),
        }
    } else {
        mesh
    };
    if projection {
        g.setattr("mesh", mesh)?;
        return Ok("ok");
    }
    let marker = PyDict::new(py);
    let mesh = junction::interaction::pieces(t,row,g,mesh,&marker,active.as_deref())?;
    let result_store = mesh.getattr("_store")?.cast_into::<PyMeshStore>()?;
    let stamp = geometry::stamp(&result_store.try_borrow()?.inner);
    if row.junction.is_some() {
        stamps.insert(
            mesh.as_ptr() as usize,
            (mesh.clone().unbind(), stamp.clone()),
        );
    }
    marker.set_item("row", &row.uid)?;
    if body_cut {
        marker.set_item("body_cut", true)?;
    }
    if let Some(points) = resolved_path {
        marker.set_item("path", points)?;
    }
    if let Some(geometry) = span_geometry {
        marker.set_item("zones", geometry.zones)?;
        if !geometry.butt_planes.is_empty() {
            marker.set_item("butt_planes", geometry.butt_planes)?;
        }
    }
    marker.set_item("key", &stamp)?;
    marker.set_item("stamp", &stamp)?;
    let ext = metadata(&g)?;
    ext.set_item(EXT, marker)?;
    if row.kind != "cut_stack" || body_cut {
        eid::set_definition_uid(
            &mesh,
            &eid::derived_uid(&format!("built:live:v1:{}", row.uid)),
        )?;
    }
    g.setattr("mesh", mesh)?;
    g.setattr("ext", ext)?;
    // A Repeat copy cut on its own: the Repeat's stamp covers its copies,
    // so it is taken again with this copy's cut geometry.
    if let Some(table::Reference::Row { row: rid }) = row.slots.get("repeat").filter(|_| row.kind == "cut_stack") {
        if let Some(rep) = t.rows.get(rid) {
            if let Some(owner) = group(py, t, &rep.owner) {
                let ext = metadata(&owner)?;
                if let Some(marker) = ext.get_item(EXT)?.filter(|m| m.get_item("row").is_ok_and(|r| r.eq(rid).unwrap_or(false))) {
                    let stamp = if rep.junction.is_some() {
                        repeat::stamp_shared(&owner, &mut repeat::MeshStamps::new())?
                    } else {
                        repeat::stamp(&owner)?
                    };
                    let marker = marker.cast_into::<PyDict>()?.copy()?;
                    marker.set_item("stamp", stamp)?;
                    ext.set_item(EXT, marker)?;
                    owner.setattr("ext", ext)?;
                }
            }
        }
    }
    Ok("ok")
}
/// Keep the failing leaf's term when it passes through nested detail uses.
fn child_failure(t: &LiveTable, child: &Row) -> serde_json::Value {
    let mut leaf = child;
    let mut visited = HashSet::new();
    while let Some(next) = leaf.joint.reason["child"].as_str().and_then(|id| t.rows.get(id)) {
        if !visited.insert(next.uid.as_str()) { break; }
        leaf = next;
    }
    let mut reason = leaf.joint.reason.clone();
    if !reason.is_object() { reason = serde_json::json!({}); }
    if reason["criterion"].is_null() { reason["criterion"] = serde_json::json!(leaf.state); }
    if reason["words"].is_null() {
        let label = leaf.key.as_deref().unwrap_or(&leaf.kind).replace('_', " ");
        let term = reason["message"].as_str().map(str::to_owned).unwrap_or_else(|| {
            if leaf.state == "cut_misses" { "cut misses its target".into() } else { leaf.state.replace('_', " ") }
        });
        reason["words"] = serde_json::json!(format!("{label}: {term}"));
    }
    reason["child"] = serde_json::json!(child.uid);
    reason["state"] = serde_json::json!(child.state);
    reason
}

fn run(scene: &Obj<'_>, t: &mut LiveTable, seeds: HashSet<String>) -> PyResult<()> {
    static TIMING: OnceLock<bool> = OnceLock::new();
    let timer = (!t.junctions.is_empty()
        && *TIMING.get_or_init(|| std::env::var_os("BUILT_PERF").is_some()))
    .then(std::time::Instant::now);
    let plan = t
        .plan(seeds.iter().cloned())
        .map_err(PyValueError::new_err)?;
    let mut dirty: HashSet<_> = seeds
        .iter()
        .filter(|s| t.rows.contains_key(*s))
        .flat_map(|id| [t.entry(id), Key::Row(id.clone())])
        .collect();
    let mut checked = HashSet::new();
    let mut stamps = repeat::MeshStamps::new();
    for node in plan {
        if !dirty.contains(&node) {
            continue;
        }
        let uid = match &node {
            Key::Stock(id) => {
                if matches!(t.rows[id].state.as_str(), "stale" | "cycle") {
                    continue;
                }
                fit::apply(scene, t, id)?;
                along::apply(scene, t, id)?;
                let downstream = t.next_nodes(&node);
                if t.rows[id].kind != "repeat" && downstream.len() == 1 {
                    t.stock.remove(id);
                    dirty.extend(downstream);
                    continue;
                }
                let stock = junction::stock(scene, t, &t.rows[id])?;
                if t.stock.get(id).is_none_or(|old| **old != stock) {
                    t.stock.insert(id.clone(), Arc::new(stock));
                    dirty.extend(downstream);
                }
                continue;
            }
            Key::Row(id) => id.clone(),
            _ => unreachable!(),
        };
        if matches!(t.rows[&uid].state.as_str(), "cycle" | "stale") {
            continue;
        }
        if t.rows[&uid]
            .junction
            .as_deref()
            .and_then(|p| t.rows.get(p))
            .is_some_and(|p| p.state == "lost")
        {
            continue;
        }
        if let Some(owner) = t.rows[&uid].junction.as_ref().or(t.rows[&uid].joint.parent.as_ref()) {
            checked.insert(owner.clone());
        }
        reference::bind_frames(t, &uid);
        fit::apply(scene, t, &uid)?;
        along::apply(scene, t, &uid)?;
        if t.rows[&uid].kind == "junction" {
            if junction::evaluate(scene, t, &uid)? {
                dirty.extend(t.next_nodes(&node));
            }
            checked.insert(uid);
            continue;
        }
        if t.rows[&uid].kind == "repeat" && !t.stock.contains_key(&uid) {
            t.stock.insert(
                uid.clone(),
                Arc::new(junction::stock(scene, t, &t.rows[&uid])?),
            );
        }
        driven::check_stations(t, &uid);
        let downstream = t.next_nodes(&node);
        let marker_stamp = |t: &LiveTable, id: &str| -> Option<String> {
            let r = t.rows.get(id)?;
            let g = group(scene.py(), t, &r.owner)?;
            metadata(&g)
                .ok()?
                .get_item(EXT)
                .ok()??
                .get_item("stamp")
                .ok()?
                .extract()
                .ok()
        };
        let old_stamp = if !downstream.is_empty()
            && matches!(t.rows[&uid].kind.as_str(), "sweep" | "repeat" | "test_box")
        {
            marker_stamp(t, &uid)
        } else {
            None
        };
        let old_state = t.rows[&uid].state.clone();
        let row = &t.rows[&uid];
        let mut active = None;
        let mut skipped = Vec::new();
        let state = evaluate(scene, t, row, &mut active, &mut skipped, &mut stamps)?;
        let repeat = row.kind == "repeat";
        let cut_ids = row.cuts.clone();
        let initial = row.state.is_empty();
        for id in &cut_ids {
            if let Some(parent) = t.rows.get(id).and_then(|r| r.junction.as_ref()) {
                checked.insert(parent.clone());
            }
        }
        if repeat && state == "ok" {
            t.interactions_dirty.extend(t.interactions.iter().cloned());
            t.groups = Arc::new(index(root(scene)?));
        }
        if state == "ok" {
            for id in cut_ids {
                if t.rows.contains_key(&id) {
                    t.set_state(&id, "ok");
                }
            }
        }
        for (id, state) in skipped {
            t.set_state(&id, state);
        }
        if let Some(id) = active.filter(|_| state != "ok") {
            t.set_state(&id, state);
        }
        if state == "ok" && t.rows[&uid].manual.values().any(|m| m.review) {
            t.set_state(&uid, "edit_needs_review");
        } else if state != sketch::UNCHANGED {
            t.set_state(&uid, state);
        } else if initial {
            // A user of an open sketch with nothing good to keep yet.
            t.set_state(&uid, "profile_open");
        }
        if old_stamp.is_none()
            || old_state != t.rows[&uid].state
            || old_stamp != marker_stamp(t, &uid)
        {
            dirty.extend(downstream);
        }
    }
    // Check leaves before their owning assemblies. A part change affects every
    // enclosing assembly stamp even when the detail's frames did not move.
    let mut owners = Vec::new();
    let mut seen = HashSet::new();
    for id in checked {
        let mut chain = Vec::new();
        let mut next = Some(id);
        while let Some(id) = next.filter(|id| seen.insert(id.clone())) {
            next = t.rows.get(&id).and_then(|r| r.joint.parent.as_ref().or(r.junction.as_ref())).cloned();
            chain.push(id);
        }
        owners.extend(chain.into_iter().rev());
    }
    for id in owners.into_iter().rev() {
        let Some(row) = t.rows.get(&id) else { continue };
        if let Some(g) = group(scene.py(), t, &row.owner) {
            let stamp = repeat::stamp_shared(&g, &mut stamps)?;
            let ext = metadata(&g)?;
            if !ext
                .get_item(EXT)?
                .and_then(|m| m.get_item("stamp").ok())
                .is_some_and(|v| v.eq(&stamp).unwrap_or(false))
            {
                ext.set_item(
                    EXT,
                    to_py(scene.py(), &serde_json::json!({"row":id,"stamp":stamp}))?,
                )?;
                g.setattr("ext", ext)?;
            }
        }
        if row.state == "ok" || (row.state == "failed" && row.joint.reason.get("child").is_some()) {
            let failure = t
                .owned
                .get(&id)
                .into_iter()
                .flatten()
                .filter_map(|c| t.rows.get(c))
                .find(|r| r.state != "ok")
                .map(|r| child_failure(t, r));
            let row = Arc::make_mut(t.rows.get_mut(&id).unwrap());
            row.state = if failure.is_some() { "failed" } else { "ok" }.into();
            row.joint.reason = failure.unwrap_or_default();
        }
    }
    if let Some(start) = timer {
        eprintln!(
            "Junction live evaluation {:.3} ms",
            start.elapsed().as_secs_f64() * 1000.
        );
    }
    Ok(())
}

/// The placements this step's evaluation moved ride on the command, so the
/// viewport re-reads them when the step is undone or redone as well.
fn keep_moved(scene: &Obj<'_>, command: &Obj<'_>) -> PyResult<()> {
    if let Some(moved) = scene.getattr_opt("_live_moved")?.filter(|m| !m.is_none()) {
        match command.getattr_opt("_live_moved")?.filter(|m| !m.is_none()) {
            Some(kept) => {
                kept.call_method1("update", (moved,))?;
            }
            None => {
                if command.setattr("_live_moved", moved.call_method0("copy")?).is_err() {
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn finish(
    scene: &Obj<'_>,
    document: doc::Key,
    command: &Obj<'_>,
    journalled: bool,
) -> PyResult<()> {
    let py = scene.py();
    // What the evaluator moves is this step's alone (the viewport reads it
    // after the step; a model without a viewport keeps nothing).
    if scene.getattr_opt("_live_moved")?.is_some_and(|m| !m.is_none()) {
        scene.setattr("_live_moved", py.None())?;
    }
    let Some(mut t) = current(py, document) else {
        return Ok(());
    };
    let mut moved = HashSet::new();
    let mut translated = HashSet::new();
    let mut seeds: HashSet<_> = std::mem::take(&mut t.pending).into_iter().collect();
    // Rows made or re-set by this step: their record is the step's own, not
    // a hand edit (roles.rs `adopt_manual`).
    let created = seeds.clone();
    // Adoption writes existing GUIDs into the records while reparenting.
    // These edits do not express a manual role choice.
    let adopting = command.cast::<Mutation>().is_ok_and(|cmd| matches!(cmd.borrow().0, Edit::AdoptAssembly(..)));
    let mut record_owners = Vec::new();
    let mut structure = false;
    let mut records = HashSet::new();
    // Groups put somewhere new or retagged: their members may now be in an
    // assembly (a stair) or out of one (roles.rs).
    let mut regrouped = HashSet::new();
    let ifc = doc::attr_id("ifc").map_err(PyValueError::new_err)?;
    {
        let d = doc::lock();
        let mut add = |k| {
            if let Some(Data::Placement(p)) = d.node(k).map(|n| &n.data) {
                if let Some(uid) = &p.uid {
                    seeds.extend(t.users(&Key::Placement(uid.clone())).cloned());
                }
            }
        };
        for op in d.open.iter().flat_map(|o| o.ops.iter()) {
            match op {
                Op::Set {
                    k,
                    f: Field::Definition,
                    ..
                } => add(*k),
                Op::SetMany {
                    keys,
                    f: Field::Definition,
                    ..
                } => keys.iter().copied().for_each(&mut add),
                Op::Set {
                    k,
                    f: Field::Xform,
                    old,
                    new,
                } if old != new => {
                    moved.insert(*k);
                    if !t.repeats.is_empty() && driven::translation_changed(old, new) {
                        translated.insert(*k);
                    }
                }
                Op::Set { k, f: Field::Axes, old, new } if old != new => {
                    // Mesh-backed groups carry their axes with the vertices.
                    moved.insert(*k);
                }
                Op::SetMany { keys, f: Field::Xform, old, new } => {
                    moved.extend(keys.iter().copied());
                    if !t.repeats.is_empty() {
                        translated.extend(keys.iter().zip(old).filter(|(_, v)| driven::translation_changed(v, new)).map(|(k, _)| *k));
                    }
                }
                Op::Ins {
                    k,
                    list: doc::ListId::Children,
                    ..
                } => {
                    add(*k);
                    regrouped.insert(*k);
                    structure = true;
                }
                Op::Rem { owner, k, list: doc::ListId::Children, .. } => {
                    add(*k);
                    if matches!(d.node(*owner).map(|n| &n.data), Some(Data::Placement(_))) {
                        regrouped.insert(*owner);
                    }
                    structure = true;
                }
                Op::Set { k, f: Field::Tag, old, new } if old != new => {
                    regrouped.insert(*k);
                }
                Op::SetMany { keys, f: Field::Tag, .. } => regrouped.extend(keys.iter().copied()),
                Op::Rep {
                    list: doc::ListId::Children,
                    old,
                    new,
                    ..
                } => {
                    old.iter().chain(new).copied().for_each(&mut add);
                    structure = true;
                }
                Op::Set {
                    k,
                    f: Field::Attr(a),
                    ..
                }
                | Op::Patch { k, a, .. }
                    if *a == ifc =>
                {
                    records.insert(*k);
                }
                Op::SetMany {
                    keys,
                    f: Field::Attr(a),
                    ..
                } if *a == ifc => records.extend(keys.iter().copied()),
                _ => (),
            }
        }
        for key in &moved {
            seeds.extend(t.frames.get(key).into_iter().flatten().cloned());
        }
    }
    // A group's record changed (classed IfcStair): its members may be in
    // an assembly now.
    {
        let d = doc::lock();
        for k in &records {
            if let Some(Data::Placement(p)) = d.node(*k).map(|n| &n.data) {
                if p.uid.as_ref().is_some_and(|u| !t.owners.contains_key(u)) {
                    regrouped.insert(*k);
                }
            }
        }
    }
    for k in translated {
        if let Some(uid) = driven::moved_copy(scene, &mut t, k)? {
            seeds.insert(uid);
        }
    }
    // Members whose direction may have changed: made or re-drawn in this
    // step, or moved with what holds them; or regrouped (roles.rs).
    let mut walked = moved.clone();
    walked.extend(regrouped.iter().copied());
    walked.extend(records.iter().copied());
    let role_owners = role_candidates(&t, &walked, &created);
    // A hosted door or window whose type changed its size: the opening it
    // cuts follows in the same step (docs/general-base.md, Types).
    if types::refresh_hosted(scene, &t, &seeds)? {
        t = current(py, document).unwrap_or(t);
        seeds.extend(std::mem::take(&mut t.pending));
    }
    if !moved.is_empty() && !t.junctions.is_empty() {
        // The complete transform transaction is visible here, including a
        // selection containing both the host and its fill in either order.
        if junction::hosting::sync_poses(scene, &t, &moved)? {
            t = current(py, document).unwrap_or(t);
            seeds.extend(std::mem::take(&mut t.pending));
        }
    }
    if structure {
        seeds.extend(t.interactions.iter().cloned());
        let next = index(document);
        // A copied placement inherits its marker and baked definition. Give
        // its recipe a fresh identity before another edit can write either.
        let added: Vec<_> = next
            .iter()
            .filter(|(uid, k)| t.groups.get(*uid) != Some(*k))
            .map(|(uid, _)| uid.clone())
            .collect();
        let removed: Vec<_> = t
            .groups
            .keys()
            .filter(|uid| !next.contains_key(*uid))
            .cloned()
            .collect();
        if !t.junctions.is_empty() {
            junction::forget_removed_parts(py, &mut t, &removed, &mut seeds)?;
        }
        t.groups = Arc::new(next);
        // Copies made in one step that copied a member together with the
        // member it is anchored to (a frame copied as column and beam): each
        // copy follows its own copied partner, not the original. Partners are
        // paired by the same move (the copy's frame relative to its source).
        let mut copied: HashMap<String, Vec<(String, DMat4)>> = HashMap::new();
        for uid in &added {
            let g = group(py, &t, uid).expect("indexed placement");
            if let Some(source) = metadata(&g)?
                .get_item(EXT)?
                .and_then(|m| m.get_item("row").ok())
                .and_then(|id| id.extract::<String>().ok())
                .and_then(|id| t.rows.get(&id).map(|r| r.owner.clone()))
                .filter(|owner| owner != uid && t.groups.contains_key(owner))
            {
                let delta = reference::frame(t.groups[uid]) * reference::frame(t.groups[&source]).inverse();
                copied.entry(source).or_default().push((uid.clone(), delta));
            }
        }
        for uid in added {
            let g = group(py, &t, &uid).expect("indexed placement");
            let ext = metadata(&g)?;
            let marker = ext.get_item(EXT)?;
            if let Some(source) = marker
                .and_then(|m| m.get_item("row").ok())
                .and_then(|id| id.extract::<String>().ok())
                .and_then(|id| t.rows.get(&id).cloned())
            {
                // A source whose placement is gone in this step (a
                // definition kept as a component's master) has no frame to
                // copy from: the copy keeps its baked geometry.
                if source.owner != uid && !t.owners.contains_key(&uid) && t.groups.contains_key(&source.owner) {
                    let mut copy = (*source).clone();
                    copy.uid = eid::new_uid();
                    copy.owner = uid.clone();
                    let delta = reference::frame(t.groups[&uid]) * reference::frame(t.groups[&source.owner]).inverse();
                    let partners: HashMap<String, String> = copied
                        .iter()
                        .filter(|(from, _)| **from != source.owner)
                        .filter_map(|(from, copies)| {
                            copies.iter().find(|(_, d)| d.abs_diff_eq(delta, 1e-9)).map(|(to, _)| (from.clone(), to.clone()))
                        })
                        .collect();
                    remap_copy(&mut copy, &partners)?;
                    for cut_id in &mut copy.cuts {
                        let mut cut = (*t
                            .rows
                            .get(cut_id)
                            .ok_or_else(|| PyValueError::new_err("Missing cut"))?)
                        .as_ref()
                        .clone();
                        cut.uid = eid::new_uid();
                        cut.owner = uid.clone();
                        remap_copy(&mut cut, &partners)?;
                        cut.junction = None;
                        cut.key = None;
                        *cut_id = cut.uid.clone();
                        seeds.insert(cut.uid.clone());
                        t.insert(cut).map_err(PyValueError::new_err)?;
                    }
                    let marker = ext.get_item(EXT)?.unwrap().cast_into::<PyDict>()?.copy()?;
                    marker.set_item("row", &copy.uid)?;
                    ext.set_item(EXT, marker)?;
                    g.setattr("ext", ext)?;
                    t.insert(copy).map_err(PyValueError::new_err)?;
                }
            }
            seeds.extend(t.users(&Key::Placement(uid)).cloned());
        }
        for uid in removed {
            seeds.extend(t.users(&Key::Placement(uid.clone())).cloned());
            if let Some(id) = t.owners.get(&uid).cloned() {
                if let Some(row) = t.remove(&id) {
                    if let Some(parent) = row.joint.parent.as_ref().or(row.junction.as_ref()) {
                        seeds.insert(parent.clone());
                    }
                    junction::forget_content(&mut t, &row);
                    if row.kind == "repeat" {
                        junction::detach_holes(scene, &mut t, &row, false)?;
                    }
                    if row.kind == "junction" {
                        // The marker row is already off the table. Its recipe
                        // still identifies members filed in another assembly.
                        for child in t.owned.get(&id).cloned().unwrap_or_default() {
                            junction::interaction::remove_member(scene, &mut t, &row, &child)?;
                        }
                        junction::remove_descendants(scene, &mut t, &id)?;
                        seeds.extend(std::mem::take(&mut t.pending));
                    }
                    for cut in &row.cuts {
                        t.remove(cut);
                    }
                }
                seeds.extend(t.users(&Key::Stock(id.clone())).cloned());
                seeds.extend(t.users(&Key::Row(id)).cloned());
            }
        }
    }
    if structure {
        for uid in t.rows.keys().cloned().collect::<Vec<_>>() {
            if reference::bind_frames(&mut t, &uid) {
                seeds.insert(uid);
            }
        }
    }
    for mesh in doc::geometry::touched_meshes(py) {
        let root = scene.getattr("_root")?;
        if mesh.bind(py).is(&loose_mesh(scene)?) {
            seeds.extend(t.users(&Key::Root).cloned());
        }
        for uid in root
            .call_method1("_definition_uids", (mesh,))?
            .extract::<Vec<String>>()?
        {
            seeds.extend(t.users(&Key::Placement(uid)).cloned());
        }
    }
    let mut detached = false;
    for k in records {
        let owner = doc::lock().node(k).and_then(|node| match &node.data {
            Data::Placement(p) => p.uid.clone(),
            _ => None,
        });
        if let Some(owner) = &owner {
            seeds.extend(
                t.users(&Key::Placement(owner.clone()))
                    .filter(|id| t.junctions.contains(*id))
                    .cloned(),
            );
            if let Some(id) = t.owners.get(owner) {
                seeds.extend(
                    t.users(&Key::Stock(id.clone()))
                        .filter(|id| t.junctions.contains(*id))
                        .cloned(),
                );
            }
        }
        let Some(uid) = owner.as_ref().and_then(|id| t.owners.get(id)).cloned() else {
            continue;
        };
        if !adopting && !created.contains(&uid) {
            record_owners.extend(owner.clone());
        }
        let row = &t.rows[&uid];
        let Some(p) = presets::follower(row)
            .and_then(|id| t.presets.get(id))
        else {
            continue;
        };
        let Some(g) = group(py, &t, &row.owner) else {
            continue;
        };
        let record = g.getattr("ifc")?;
        for (key, expected) in &p.record {
            if p.locks.get(key).is_none_or(|v| v != "fixed") {
                continue;
            }
            if !record
                .get_item(key)
                .is_ok_and(|v| to_py(py, expected).and_then(|e| v.eq(e)).unwrap_or(false))
            {
                let note = format!("Detached from {}: {key}", p.name);
                let row = Arc::make_mut(t.rows.get_mut(&uid).unwrap());
                if let Some(sweep) = &mut row.sweep {
                    sweep.preset = None;
                    sweep.preset_uid = None;
                    sweep.preset_rev = 0;
                }
                row.repeat.repeat_preset = None;
                let record = if record.is_none() {
                    PyDict::new(py)
                } else {
                    record.cast::<PyDict>()?.copy()?
                };
                record.set_item("preset_note", note)?;
                g.setattr("ifc", record)?;
                detached = true;
                break;
            }
        }
    }
    if seeds.is_empty() && !structure && !detached && role_owners.is_empty() && record_owners.is_empty() {
        return Ok(());
    }
    if journalled {
        roles::adopt_manual(scene, &t, &record_owners)?;
        run(scene, &mut t, seeds)?;
        along_sync(scene, &mut t)?;
        follow_roles(scene, &mut t, &role_owners)?;
        if let Some(uid) = command.getattr_opt("_repeat_selection_row")? {
            // What the window offers next (tools/junction_host.rs,
            // `junction_repeat_offer`): the source's details (FL3).
            scene.setattr("_repeat_made", &uid)?;
            if let Some(row) = t.rows.get(&uid.extract::<String>()?) {
                if let Some(owner) = group(py, &t, &row.owner) {
                    let before = pyo3::types::PyList::new(
                        py,
                        scene
                            .getattr("selection")?
                            .try_iter()?
                            .collect::<PyResult<Vec<_>>>()?,
                    )?;
                    let copies = owner.getattr("children")?;
                    command.setattr("_repeat_selection_before", before)?;
                    command.setattr("_repeat_selection_after", &copies)?;
                    command.setattr("_repeat_edit_context", scene.getattr("edit_group")?)?;
                    scene.call_method1("select", (copies,))?;
                }
            }
        }
        keep_moved(scene, command)?;
        return put(scene, t);
    }
    // Opaque commands own their inverse. Only the evaluator's writes must
    // accompany it on replay. A savepoint prevents coalescing with the input.
    let api = py.import("built_core.doc_model")?;
    api.call_method1("begin", (document,))?;
    let result = roles::adopt_manual(scene, &t, &record_owners)
        .and_then(|()| run(scene, &mut t, seeds))
        .and_then(|()| along_sync(scene, &mut t))
        .and_then(|()| follow_roles(scene, &mut t, &role_owners))
        .and_then(|()| put(scene, t));
    if let Err(error) = result {
        api.call_method0("rollback")?;
        return Err(error);
    }
    keep_moved(scene, command)?;
    let (ops, pins) = {
        let d = doc::lock();
        let open = d.open.as_ref().expect("live savepoint");
        (
            open.ops[*open.marks.last().unwrap()..].to_vec(),
            open.pins.iter().map(|p| p.clone_ref(py)).collect(),
        )
    };
    api.call_method0("commit")?;
    command.setattr(
        "_live_txn",
        Py::new(py, doc::py::PyTransaction::from_parts(ops, pins))?,
    )
}

/// The members a step may have turned: sweeps made or re-set in it, and
/// every swept member at or under a moved placement.
fn role_candidates(t: &LiveTable, moved: &HashSet<doc::Key>, created: &HashSet<String>) -> Vec<String> {
    let mut out: Vec<String> = created
        .iter()
        .filter_map(|id| t.rows.get(id))
        .filter(|r| r.kind == "sweep")
        .map(|r| r.owner.clone())
        .collect();
    if moved.is_empty() || t.owners.is_empty() {
        return out;
    }
    let d = doc::lock();
    let mut seen = HashSet::new();
    let mut todo: Vec<doc::Key> = moved.iter().copied().collect();
    while let Some(k) = todo.pop() {
        if !seen.insert(k) {
            continue;
        }
        let Some(n) = d.node(k) else { continue };
        if let Data::Placement(p) = &n.data {
            if let Some(uid) = p.uid.as_ref().filter(|u| t.owners.contains_key(*u)) {
                out.push(uid.clone());
            }
        }
        todo.extend(n.children.iter().copied());
    }
    out.sort_unstable();
    out.dedup();
    out
}
/// Members whose role changed class: the record and filing follow, and so
/// do the junctions that read their class, in the same step.
fn follow_roles(scene: &Obj<'_>, t: &mut LiveTable, owners: &[String]) -> PyResult<()> {
    let changed = roles::follow(scene, t, owners)?;
    if changed.is_empty() || t.junctions.is_empty() {
        return Ok(());
    }
    let mut seeds = HashSet::new();
    for owner in &changed {
        seeds.extend(t.users(&Key::Placement(owner.clone())).filter(|id| t.junctions.contains(*id)).cloned());
        if let Some(id) = t.owners.get(owner) {
            seeds.extend(t.users(&Key::Stock(id.clone())).filter(|id| t.junctions.contains(*id)).cloned());
        }
    }
    if !seeds.is_empty() {
        run(scene, t, seeds)?;
    }
    Ok(())
}
/// A Repeat's copies changed: junctions applied along it follow in the same
/// step (docs/junctions.md §2.8).
fn along_sync(scene: &Obj<'_>, t: &mut LiveTable) -> PyResult<()> {
    junction::interaction::sync(scene, t)?;
    if t.junctions.iter().any(|id| t.rows.get(id).is_some_and(|r| !r.joint.along.is_null()))
        && junction::along::sync(scene, t)?
    {
        let more: HashSet<String> = std::mem::take(&mut t.pending).into_iter().collect();
        run(scene, t, more)?;
    }
    Ok(())
}
#[derive(Clone)]
enum Edit {
    /// Host a door or window member in the wall it crosses (types.rs).
    Host(String),
    Presets(Vec<presets::Preset>),
    DeletePreset(String),
    Create(Vec<sweep::Sweep>, bool),
    /// Rows to set, after embedding the presets they need that the
    /// model does not hold yet (a Library detail applied in one step).
    Set(Vec<Row>, Vec<presets::Preset>),
    /// Done in the Sketch workspace: the sketch row, and the sweeps whose
    /// profile becomes it (a catalogue size edited as a drawing). Released
    /// (the flag): the same step then gives each user its own frozen copy
    /// and removes the shared row.
    Commit(Row, Vec<String>, bool),
    Release(String),
    ReleaseTree(String),
    Reevaluate(String),
    /// Skip (or un-skip) meetings for a detail.
    Skip(String, Vec<String>, bool),
    InteractionDefault(String,String,Option<String>),
    /// Follow a detail: new matching meetings are listed, never applied.
    Follow(String, bool),
    /// Capture a meeting's items as a detail and its first use (§5).
    Capture(serde_json::Value, serde_json::Value),
    /// Adopt rows or parts into a junction: this use only, or its detail.
    Adopt(String, Vec<String>, bool),
    /// A use's overrides pushed into its detail.
    Upgrade(String),
    /// Members' role chosen by hand, or (None) given back to their
    /// direction (roles.rs).
    Role(Vec<String>, Option<String>),
    /// The model's role rule replaced; members without a manual role
    /// re-derive.
    RoleRule(roles::Rule),
    AssemblyRule(roles::Assembly),
    AdoptAssembly(String, presets::Preset, Vec<String>),
    TemplateAssembly(roles::Assembly,presets::Preset),
}
#[pyclass(frozen, dict, name = "LiveCommand")]
struct Mutation(Edit);
#[pymethods]
#[allow(non_upper_case_globals)]
impl Mutation {
    #[classattr]
    const doc_undo: bool = true;
    #[classattr]
    const keeps_rows: bool = true;
    #[classattr]
    const history_name: &'static str = "Live recipe";
    fn bind_transaction(slf: &Bound<'_, Self>, txn: &Obj<'_>) -> PyResult<()> {
        slf.as_any().setattr("_doc_txn", txn)
    }
    fn doc_after(slf: &Bound<'_, Self>, scene: &Obj<'_>, phase: &str) -> PyResult<()> {
        let cmd = slf.as_any();
        if cmd
            .getattr_opt("_repeat_edit_context")?
            .is_some_and(|c| scene.getattr("edit_group").is_ok_and(|open| c.is(&open)))
        {
            let key = if phase == "undo" {
                "_repeat_selection_before"
            } else {
                "_repeat_selection_after"
            };
            if let Some(items) = cmd.getattr_opt(key)? {
                scene.call_method1("select", (items,))?;
            }
        }
        scene.setattr("version", scene.getattr("version")?.add(1)?)
    }
    #[pyo3(name = "do")]
    fn apply(&self, scene: &Obj<'_>) -> PyResult<()> {
        let py = scene.py();
        match self.apply_edit(scene) {
            Err(e) if e.is_instance_of::<PyValueError>(py) => {
                let rejection = py
                    .import("built_core.history")?
                    .getattr("CommandRejected")?
                    .call1((e.value(py).str()?,))?;
                Err(PyErr::from_value(rejection))
            }
            result => result,
        }
    }
}

fn bind_drawing(t: &mut LiveTable, profile: &mut profile::Profile) -> PyResult<()> {
    if let Some(mut drawing) = profile.drawing.take() {
        if profile.sketch.is_none() {
            let uid = eid::new_uid();
            drawing["uid"] = serde_json::json!(uid);
            drawing["kind"] = serde_json::json!("sketch");
            let source = serde_json::from_value(drawing)
                .map_err(|e| PyValueError::new_err(e.to_string()))?;
            t.insert(source).map_err(PyValueError::new_err)?;
            t.pending.insert(uid.clone());
            profile.sketch = Some(uid);
        }
    }
    Ok(())
}
/// Point a copied row's references at the copies of the placements they
/// named (`partners`: original uid → its copy made in the same step).
fn remap_copy(row: &mut Row, partners: &HashMap<String, String>) -> PyResult<()> {
    if partners.is_empty() {
        return Ok(());
    }
    fn walk(v: &mut serde_json::Value, partners: &HashMap<String, String>) {
        match v {
            serde_json::Value::Object(m) => {
                for (k, x) in m.iter_mut() {
                    if let (true, serde_json::Value::Array(path)) = (k == "path" || k == "rests_on", &mut *x) {
                        for e in path.iter_mut() {
                            if let Some(to) = e.as_str().and_then(|s| partners.get(s)) {
                                *e = serde_json::json!(to);
                            }
                        }
                    } else if let (true, Some(to)) = (k == "rests_on", x.as_str().and_then(|s| partners.get(s))) {
                        *x = serde_json::json!(to);
                    } else {
                        walk(x, partners);
                    }
                }
            }
            serde_json::Value::Array(a) => a.iter_mut().for_each(|x| walk(x, partners)),
            _ => {}
        }
    }
    let mut v = serde_json::to_value(&*row).map_err(|e| PyValueError::new_err(e.to_string()))?;
    walk(&mut v, partners);
    *row = serde_json::from_value(v).map_err(|e| PyValueError::new_err(e.to_string()))?;
    Ok(())
}
impl Mutation {
    fn apply_edit(&self, scene: &Obj<'_>) -> PyResult<()> {
        let py = scene.py();
        let document = root(scene)?;
        if let Edit::Host(owner) = &self.0 {
            // The opening machinery keeps its own rows (hosted_openings.rs).
            return types::host(scene, owner);
        }
        if scene
            .getattr_opt("doc_ext")?
            .filter(|ext| !ext.is_none())
            .is_some_and(|ext| ext.contains(EXT).unwrap_or(false))
        {
            return Err(PyValueError::new_err("unsupported live extension version"));
        }
        let mut t = current(py, document).unwrap_or_else(|| LiveTable {
            groups: Arc::new(index(document)),
            ..Default::default()
        });
        if scene
            .getattr_opt("doc_ext")?
            .filter(|ext| !ext.is_none())
            .is_some_and(|ext| ext.contains("built.presets").unwrap_or(false))
            && matches!(
                self.0,
                Edit::Presets(_) | Edit::DeletePreset(_) | Edit::Create(..)
            )
        {
            return Err(PyValueError::new_err("Unrecognised preset extension"));
        }
        match &self.0 {
            Edit::Host(_) => {}
            Edit::Presets(rows) => {
                presets::update(scene, &mut t, rows)?;
                // The view offers a review of similar meetings after the step
                // (never inside it: the search is not part of the History).
                let saved: Vec<(String, String)> = rows
                    .iter()
                    .filter(|p| p.primitive == "junction")
                    .filter(|p| p.values.get("meeting").and_then(|m| m.as_str()) != Some("parts"))
                    .map(|p| (p.uid.clone(), p.name.clone()))
                    .collect();
                if !saved.is_empty() {
                    scene.setattr("_junction_saved", saved)?;
                }
            }
            Edit::DeletePreset(id) => {
                if t.rows.values().any(|r| {
                    presets::follower(r) == Some(id.as_str())
                }) {
                    return Err(PyValueError::new_err("Preset is in use"));
                }
                Arc::make_mut(&mut t.presets)
                    .remove(id)
                    .ok_or_else(|| PyValueError::new_err("Unknown project preset"))?;
            }
            Edit::Create(sweeps, wall_junctions) => {
                for spec in sweeps {
                    let key = &spec.profile.library;
                    // A drawn member is named after its drawing.
                    let drawn = spec
                        .profile
                        .sketch
                        .as_ref()
                        .and_then(|uid| t.rows.get(uid))
                        .and_then(|r| r.sketch_fields.name.as_str().map(str::to_owned))
                        .or_else(|| spec.profile.drawing.as_ref().and_then(|d| d["name"].as_str().map(str::to_owned)))
                        .filter(|n| !n.is_empty());
                    let name = spec.profile.name().map(str::to_owned).or(drawn).unwrap_or_else(|| "Drawn profile".into());
                    let name = name.as_str();
                    let g = py.import("built_core.group")?.getattr("Group")?.call0()?;
                    g.setattr("name", name)?;
                    g.setattr("xform", py.import("built_core")?.call_method0("Matrix4")?)?;
                    let record = PyDict::new(py);
                    record.set_item(
                        "class",
                        if key == "basic/wall" {
                            "IfcWall"
                        } else {
                            "IfcBeam"
                        },
                    )?;
                    record.set_item("name", name)?;
                    g.setattr("ifc", record)?;
                    let parent = scene.getattr("edit_group")?;
                    let mut spec = spec.clone();
                    let mut destination = String::new();
                    let mut keep_class = false;
                    if let Some(item) = spec.type_item.take() {
                        // Placed as a type with no preset: the item's record
                        // (a door leaf is an IfcDoor) and its naming.
                        if spec.preset_uid.is_none() {
                            item.record(&g, false)?;
                        }
                        presets::embed(&mut t, &[item])?;
                    }
                    if let Some(p) = presets::link(&mut t, &mut spec)? {
                        if spec.cut_definitions.is_empty() {
                            spec.cut_definitions = p
                                .values
                                .get("cut_definitions")
                                .and_then(|cuts| cuts.as_array())
                                .cloned()
                                .unwrap_or_default();
                        }
                        destination = p.node.clone();
                        // A fixed class outside the member roles (a plate, a
                        // railing) files by that class; a member's role is
                        // never the preset's (roles.rs).
                        let class = p.record.get("class").and_then(|c| c.as_str()).unwrap_or("");
                        keep_class = p.locks.get("class").is_some_and(|l| l == "fixed")
                            && !p.values.contains_key("roles")
                            && !roles::model_rule(scene)?.has_class(class);
                        crate::structure::sweep_default(scene, Some(&p.uid))?;
                        p.record(&g, false)?;
                        let expected = p.apply_values(serde_json::json!(spec), true)?;
                        if let Some(note) = presets::detach(&expected, &mut spec, &p) {
                            g.getattr("ifc")?.set_item("preset_note", note)?;
                        }

                        let name = if p.naming.contains("{n}") {
                            // The next number of this pattern in the model
                            // (SL-1, SL-2…), whatever else was made between.
                            let (head, tail) = p.naming.split_once("{n}").unwrap_or((p.naming.as_str(), ""));
                            let mut next = 1u64;
                            {
                                // Names read from the document, not through
                                // Python: a model may hold thousands of members.
                                let d = doc::lock();
                                for row in t.rows.values().filter(|r| r.kind == "sweep") {
                                    let Some(Data::Placement(other)) = t.groups.get(&row.owner).and_then(|k| d.node(*k)).map(|n| &n.data) else { continue };
                                    let Some(other) = other.name.as_deref() else { continue };
                                    if let Some(n) = other.strip_prefix(head).and_then(|r| r.strip_suffix(tail)).and_then(|n| n.parse::<u64>().ok()) {
                                        next = next.max(n.saturating_add(1));
                                    }
                                }
                            }
                            p.naming.replace("{n}", &next.to_string())
                        } else if !p.values.contains_key("profile") {
                            // A preset on the profile in hand (Column on HEA
                            // 200) names the member by its profile.
                            name.to_owned()
                        } else {
                            p.name.clone()
                        };
                        g.setattr("name", &name)?;
                        g.getattr("ifc")?.set_item("name", name)?;
                    }
                    bind_drawing(&mut t, &mut spec.profile)?;
                    if parent.is_none() {
                        scene.getattr("groups")?.call_method1("append", (&g,))?;
                    } else {
                        let inverse =
                            reference::frame(parent.getattr("_doc_key")?.extract()?).inverse();
                        for point in &mut spec.path.points {
                            *point = inverse.transform_point3((*point).into()).to_array();
                        }
                        for end in spec.path.ends.iter_mut().flatten() {
                            if let sweep::End::Point(p) = end {
                                *p = inverse.transform_point3((*p).into()).to_array();
                            }
                        }
                        if let Some(dir) = &mut spec.path.dir {
                            *dir = inverse.transform_vector3((*dir).into()).normalize_or_zero().to_array();
                        }
                        parent.getattr("children")?.call_method1("append", (&g,))?;
                    }
                    // The member's origin and axes follow its profile, so its
                    // box, axes and Move/Rotate grips sit on the member.
                    if !spec.path.definition_space && spec.path.chain.is_empty() {
                        if let Some(frame) = sweep::member_frame(&spec.path.points) {
                            let inverse = frame.inverse();
                            for point in &mut spec.path.points {
                                *point = inverse.transform_point3((*point).into()).to_array();
                            }
                            for end in spec.path.ends.iter_mut().flatten() {
                                if let sweep::End::Point(p) = end {
                                    *p = inverse.transform_point3((*p).into()).to_array();
                                }
                            }
                            spec.path.definition_space = true;
                            g.setattr("xform", Py::new(py, crate::math::Matrix4::from(frame))?)?;
                        }
                    }
                    crate::structure::file_sweep(scene, &g, &destination, keep_class)?;
                    let owner: String = g.getattr("uid")?.extract()?;
                    let uid = eid::new_uid();
                    Arc::make_mut(&mut t.groups)
                        .insert(owner.clone(), g.getattr("_doc_key")?.extract()?);
                    let definitions = std::mem::take(&mut spec.cut_definitions);
                    let target_uid = owner.clone();
                    t.insert(Row {
                        manual: Default::default(),
                        driven_edit: None,
                        frames: Default::default(),
                        joint: Default::default(),
                        junction: None,
                        key: None,
                        repeat: Default::default(),
                        kind: "sweep".into(),
                        uid: uid.clone(),
                        owner,
                        v: 1,
                        size: [1.; 3],
                        inputs: vec![],
                        slots: Default::default(),
                        open_top: false,
                        state: String::new(),
                        curves: None,
                        sketch_fields: Default::default(),
                        cuts: vec![],
                        source: None,
                        clearance: None,
                        cutter: None,
                        anchor: None,
                        operation: None,
                        end: None,
                        span: None,
                        offset: None,
                        on: None,
                        sweep: Some(Box::new(spec)),
                    })
                    .map_err(PyValueError::new_err)?;
                    for mut definition in definitions {
                        definition["uid"] = serde_json::json!(eid::new_uid());
                        definition["owner"] = serde_json::json!(target_uid);
                        let mut cut: Row = serde_json::from_value(definition)
                            .map_err(|e| PyValueError::new_err(e.to_string()))?;
                        cut::attach(scene, &mut t, &mut cut)?;
                        t.pending.insert(cut.uid.clone());
                        t.insert(cut).map_err(PyValueError::new_err)?;
                    }
                    if *wall_junctions {
                        junction::walls::apply_ends(scene, &mut t, &uid)?;
                    }
                    t.pending.insert(uid);
                }
            }
            Edit::Set(requests, definitions) => {
                presets::embed(&mut t, definitions)?;
                for request in requests {
                    // A detail applied along a Repeat in place of the one
                    // its source had at one meeting: that use goes in the
                    // same step (the along use covers the source too).
                    // One use or several (the detail at more than one of the source's meetings).
                    let replaced: Vec<String> = match &request.joint.along["replaces"] {
                        serde_json::Value::String(old) => vec![old.clone()],
                        serde_json::Value::Array(all) => all.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
                        _ => Vec::new(),
                    };
                    if request.kind == "junction" && !replaced.is_empty() {
                        for old in &replaced {
                            if t.rows.get(old).is_some_and(|r| r.kind == "junction") {
                                junction::hosting::remove_junction(scene, &mut t, old)?;
                            }
                        }
                        let mut request = request.clone();
                        if let Some(along) = request.joint.along.as_object_mut() {
                            along.remove("replaces");
                        }
                        set_row(scene, &mut t, &request)?;
                        continue;
                    }
                    set_row(scene, &mut t, request)?;
                }
            }
            Edit::Commit(row, adopt, release) => {
                set_row(scene, &mut t, row)?;
                for id in adopt {
                    let mut user = t
                        .rows
                        .get(id)
                        .filter(|r| r.sweep.is_some())
                        .map(|r| (**r).clone())
                        .ok_or_else(|| PyValueError::new_err("not a swept member"))?;
                    let spec = user.sweep.as_mut().unwrap();
                    spec.profile = profile::Profile {
                        catalogue: None,
                        sketch: Some(row.uid.clone()),
                        drawing: None,
                        library: String::new(),
                        family: String::new(),
                        params: Default::default(),
                        type_ref: None,
                    };
                    user.state.clear();
                    t.insert(user).map_err(PyValueError::new_err)?;
                    t.pending.insert(id.clone());
                }
                if *release {
                    // Release from the workspace: the drawing as it is now
                    // goes to each user as its own; nothing is shared after.
                    if sketch::evaluate(&t.rows[&row.uid]).is_some() {
                        return Err(PyValueError::new_err("Close the drawing before releasing it"));
                    }
                    let shared = t.remove(&row.uid).ok_or_else(|| PyValueError::new_err("unknown recipe"))?;
                    let users: Vec<_> = t.users(&Key::Row(row.uid.clone())).cloned().collect();
                    let frozen = freeze_users(&mut t, &shared)?;
                    if frozen.is_empty() {
                        return Err(PyValueError::new_err("Nothing uses this sketch"));
                    }
                    scene.setattr("_sketch_released", frozen.len())?;
                    t.pending.extend(frozen);
                    t.pending.extend(users);
                }
            }
            Edit::ReleaseTree(id) => {
                let mut nodes = vec![id.clone()];
                let mut seen = HashSet::new();
                let mut order = Vec::new();
                while let Some(uid) = nodes.pop() {
                    if !seen.insert(uid.clone()) {
                        return Err(PyValueError::new_err("ownership cycle"));
                    }
                    nodes.extend(t.owned.get(&uid).into_iter().flatten().cloned());
                    order.push(uid);
                }
                for uid in order {
                    if current(py, document).is_some_and(|t| t.rows.contains_key(&uid)) {
                        Mutation(Edit::Release(uid)).apply_edit(scene)?;
                    }
                }
                return Ok(());
            }
            Edit::Release(id) => {
                if let Some(repeat) = t.rows.get(id).filter(|r| r.kind == "repeat").cloned() {
                    junction::detach_holes(scene, &mut t, &repeat, true)?;
                    if repeat.source.as_ref().is_some_and(|s| t.owners.get(s).and_then(|u| t.rows.get(u)).is_some_and(|r| r.kind == "junction")) {
                        if let Some(g) = group(py, &t, &repeat.owner) {
                            let record = g.getattr("ifc")?.call_method0("copy")?;
                            record.set_item("junction_source", repeat.source.as_deref())?;
                            g.setattr("ifc", record)?;
                        }
                    }
                }
                if let Some(j) = t.rows.get(id).filter(|r| r.kind == "junction").cloned() {
                    junction::release(scene, &mut t, &j)?;
                }
                let mut row = t
                    .remove(id)
                    .ok_or_else(|| PyValueError::new_err("unknown recipe"))?;
                junction::forget_content(&mut t, &row);
                if row.kind == "cut" {
                    let target_uid = t.owners[&row.owner].clone();
                    let mut target = (*t.rows[&target_uid]).clone();
                    let at = target
                        .cuts
                        .iter()
                        .position(|u| u == id)
                        .ok_or_else(|| PyValueError::new_err("Detached cut"))?;
                    // Bake the prefix through the selected cut. Later operations
                    // continue to use the baked result as their editable source.
                    t.insert((*row).clone()).map_err(PyValueError::new_err)?;
                    let later = target.cuts.split_off(at + 1);
                    let state = evaluate(
                        scene, &t, &target, &mut None, &mut Vec::new(), &mut repeat::MeshStamps::new(),
                    )?;
                    if state != "ok" {
                        return Err(PyValueError::new_err("Could not bake the cut"));
                    }
                    for uid in &target.cuts {
                        t.remove(uid);
                    }
                    if !later.is_empty() {
                        let g = group(py, &t, &target.owner).unwrap();
                        let source = cut::keep_source(scene, &g.getattr("mesh")?)?;
                        target.kind = "cut_stack".into();
                        target.source = Some(source);
                        target.cuts = later;
                        target.sweep = None;
                        target.inputs.clear();
                        target.slots.clear();
                        t.remove(&target_uid);
                        t.insert(target).map_err(PyValueError::new_err)?;
                        t.pending.insert(target_uid);
                        return put(scene, t);
                    }
                    row = t.remove(&target_uid).unwrap();
                }
                if row.kind == "repeat" {
                    if let Some(g) = group(py, &t, &row.owner) {
                        for copy in g.getattr("children")?.try_iter()? {
                            let copy = copy?;
                            let ext = metadata(&copy)?;
                            for key in ["built.repeat", "built.repeat_state"] {
                                if ext.contains(key)? {
                                    ext.del_item(key)?;
                                }
                            }
                            copy.setattr("ext", ext)?;
                        }
                    }
                }
                if let Some(uid) = row.source.as_ref().filter(|_| row.kind == "cut_stack") {
                    if !t.rows.values().any(|r| r.source.as_ref() == Some(uid)) {
                        if let Some(source) = cut::source(scene, uid)? {
                            scene
                                .getattr("kept_components")?
                                .call_method1("remove", (source,))?;
                        }
                    }
                }
                for uid in &row.cuts {
                    t.remove(uid);
                }
                if let Some(g) = group(py, &t, &row.owner) {
                    let ext = metadata(&g)?;
                    if ext.contains(EXT)? {
                        ext.del_item(EXT)?;
                        g.setattr("ext", ext)?;
                    }
                }
                let users: Vec<_> = t.users(&Key::Row(id.clone())).cloned().collect();
                if row.kind == "sketch" {
                    let frozen = freeze_users(&mut t, &row)?;
                    t.pending.extend(frozen);
                }
                t.pending.extend(users);
            }
            Edit::Skip(detail, keys, skip) => {
                if presets::lookup(&t, detail).is_none_or(|p| p.primitive != "junction") {
                    return Err(PyValueError::new_err("Unknown junction detail"));
                }
                if keys.iter().any(|k| k.len() != 16 || !k.bytes().all(|c| c.is_ascii_hexdigit())) {
                    return Err(PyValueError::new_err("expected 16-hex meeting keys"));
                }
                let before = t.prefs.clone();
                Arc::make_mut(&mut t.prefs).skip(detail, keys, *skip);
                if t.prefs == before {
                    return Err(PyValueError::new_err("Nothing to change"));
                }
            }
            Edit::InteractionDefault(fill,host,choice) => {
                if let Some(uid) = choice {
                    let allowed = presets::lookup(&t,uid).is_some_and(|p| junction::hosting::hosted_roles(&p).is_some());
                    if !allowed {return Err(PyValueError::new_err("Choose an applicable interaction"));}
                }
                let defaults = &mut Arc::make_mut(&mut t.prefs).interactions;
                if let Some(uid) = choice {
                    defaults.entry(fill.clone()).or_default().insert(host.clone(),uid.clone());
                } else if let Some(hosts) = defaults.get_mut(fill) {
                    hosts.remove(host);
                    if hosts.is_empty() { defaults.remove(fill); }
                }
            }
            Edit::Follow(detail, on) => {
                if presets::lookup(&t, detail).is_none_or(|p| p.primitive != "junction") {
                    return Err(PyValueError::new_err("Unknown junction detail"));
                }
                let prefs = Arc::make_mut(&mut t.prefs);
                let changed = if *on {
                    prefs.follow.insert(detail.clone())
                } else {
                    prefs.follow.remove(detail)
                };
                if !changed {
                    return Err(PyValueError::new_err("Nothing to change"));
                }
            }
            Edit::Capture(seed, options) => {
                let opts: junction::capture::Options = serde_json::from_value(options.clone())
                    .map_err(|e| PyValueError::new_err(e.to_string()))?;
                let draft = junction::capture::draft(scene, &t, seed, &opts)?;
                let uid = junction::capture::convert(scene, &mut t, &draft)?;
                scene.setattr("_junction_saved", vec![(draft.detail.uid.clone(), draft.detail.name.clone())])?;
                scene.setattr("_junction_captured", (uid, draft.detail.uid.clone()))?;
            }
            Edit::Adopt(junction_uid, items, to_detail) => {
                junction::capture::adopt(scene, &mut t, junction_uid, items, *to_detail)?;
            }
            Edit::Upgrade(uid) => {
                let j = t.rows.get(uid).filter(|r| r.kind == "junction").cloned()
                    .ok_or_else(|| PyValueError::new_err("Unknown junction"))?;
                let overrides = j.joint.overrides.as_object().cloned().unwrap_or_default();
                if overrides.is_empty() {
                    return Err(PyValueError::new_err("This use has no overrides"));
                }
                let mut p = junction::detail(&t, &j)?;
                if p.uid.is_empty() {
                    return Err(PyValueError::new_err("A custom junction has no detail"));
                }
                if let Some(defs) = p.values.get_mut("params").and_then(|v| v.as_array_mut()) {
                    for d in defs {
                        if let Some(v) = d["key"].as_str().and_then(|k| overrides.get(k)) {
                            d["expr"] = v.clone();
                        }
                    }
                }
                let mut row = (*j).clone();
                row.joint.overrides = serde_json::Value::Null;
                t.insert(row).map_err(PyValueError::new_err)?;
                presets::update(scene, &mut t, &[p])?;
            }
            Edit::Role(owners, key) => {
                roles::set_manual(scene, &t, owners, key.as_deref())?;
            }
            Edit::RoleRule(rule) => {
                roles::store_rule(scene, rule)?;
                let owners: Vec<String> = t.rows.values().filter(|r| r.kind == "sweep").map(|r| r.owner.clone()).collect();
                roles::follow(scene, &t, &owners)?;
            }
            Edit::AdoptAssembly(uid, preset, members) => {
                template::adopt(scene, &mut t, uid, preset, members)?;
            }
            Edit::AssemblyRule(assembly) | Edit::TemplateAssembly(assembly,_) => {
                let p=if let Edit::TemplateAssembly(_,p)=&self.0{p.clone()}else{
                    let mut p=template::from_assembly(assembly);
                    if let Some(old)=t.presets.get(&p.uid){p.rev=old.rev+1;}
                    p
                };
                Arc::make_mut(&mut t.presets).insert(p.uid.clone(),p);
                let owners: Vec<String> = t.rows.values().filter(|r| r.kind == "sweep").map(|r| r.owner.clone()).collect();
                roles::follow(scene, &t, &owners)?;
            }
            Edit::Reevaluate(id) => {
                if !t.rows.contains_key(id) {
                    return Err(PyValueError::new_err("unknown recipe"));
                }
                t.set_state(id, "");
                t.pending.insert(id.clone());
            }
        }
        put(scene, t)?;
        scene.setattr("version", scene.getattr("version")?.add(1)?)
    }
}
/// A released sketch's users each keep its drawing as their own frozen
/// copy: a document-local sketch row per member (a sweep's profile, a
/// section cut's cutter), so none of them loses its profile
/// (`profile_missing`) and none follows another's later edits.
fn freeze_users(t: &mut LiveTable, sketch: &Row) -> PyResult<Vec<String>> {
    let users: Vec<String> = t
        .by_creation()
        .into_iter()
        .filter(|r| {
            r.sweep.as_ref().is_some_and(|s| s.profile.sketch.as_deref() == Some(sketch.uid.as_str()))
                || matches!(&r.cutter, Some(cut::Cutter::Section(uid)) if *uid == sketch.uid)
        })
        .map(|r| r.uid.clone())
        .collect();
    for id in &users {
        let mut user = (*t.rows[id]).clone();
        let mut copy = sketch.clone();
        copy.uid = eid::new_uid();
        copy.sketch_fields.frozen = serde_json::json!(true);
        // A frozen copy is the member's profile, not a picked plane's.
        copy.sketch_fields.plane = serde_json::Value::Null;
        if let Some(spec) = user.sweep.as_mut() {
            spec.profile.sketch = Some(copy.uid.clone());
        } else {
            user.cutter = Some(cut::Cutter::Section(copy.uid.clone()));
        }
        t.insert(copy).map_err(PyValueError::new_err)?;
        t.insert(user).map_err(PyValueError::new_err)?;
    }
    Ok(users)
}
fn set_row(scene: &Obj<'_>, t: &mut LiveTable, request: &Row) -> PyResult<()> {
    let mut row = request.clone();
    let py = scene.py();
    if matches!(&row.driven_edit, Some(driven::Edit::Follow(key)) if key == "outline") {
        if let Some(along) = row.sweep.as_ref().and_then(|s| s.path.along.as_ref()) {
            if !along::available(scene, t, along)? {
                return Err(PyValueError::new_err("Restore the source before following it"));
            }
        }
    }
    if let Some(driven::Edit::SetValues { copy, .. } | driven::Edit::SetPosition { copy, .. } | driven::Edit::UseSavedPosition(copy)) = &row.driven_edit {
        let marker = group(py, t, copy).and_then(|g| g.getattr("ext").ok()?.get_item("built.repeat").ok());
        if !marker.is_some_and(|m| m.get_item("row").is_ok_and(|r| r.eq(&row.uid).unwrap_or(false))) {
            return Err(PyValueError::new_err("The copy no longer belongs to this Repeat"));
        }
    }
    driven::edited(scene, t, &mut row);
    junction::validate_ownership(t, &row)?;
    junction::place_owned_sweep(scene, t, &row)?;
    if row.kind == "junction" {
        let preset = junction::detail(t, &row)?;
        junction::prepare(scene, t, &mut row, &preset)?;
    }
    if row.kind == "repeat" {
        repeat::prepare(scene, t, &mut row)?;
        presets::bind_repeat(scene, t, &mut row)?;
    }
    if row.kind != "sketch" && group(py, t, &row.owner).is_none() {
        return Err(PyValueError::new_err("unknown recipe owner"));
    }
    if t.rows.get(&row.uid).is_some_and(|r| r.state == "stale") {
        return Err(PyValueError::new_err(
            "stale recipe requires re-evaluation or release",
        ));
    }
    if let (Some(old), Some(new)) = (
        t.rows.get(&row.uid).and_then(|r| r.sweep.as_deref()),
        row.sweep.as_deref_mut(),
    ) {
        if let Some(g) = group(py, t, &row.owner) {
            // A member still named after its type follows a swap (HEA 200 →
            // HEA 240); a name the user gave stays.
            let (was, now) = (old.profile.name().map(str::to_owned), new.profile.name().map(str::to_owned));
            if let (Some(was), Some(now)) = (was, now) {
                if was != now && (old.profile.type_ref.is_some() || new.profile.type_ref.is_some()) && g.getattr("name")?.extract::<String>().ok().as_deref() == Some(was.as_str()) {
                    g.setattr("name", &now)?;
                    let record = g.getattr("ifc")?;
                    if !record.is_none() && record.get_item("name").ok().and_then(|n| n.extract::<String>().ok()).as_deref() == Some(was.as_str()) {
                        let record = record.call_method0("copy")?;
                        record.set_item("name", &now)?;
                        g.setattr("ifc", record)?;
                    }
                }
            }
            if old.preset_uid != new.preset_uid {
                if let Some(p) = presets::link(t, new)? {
                    p.record(&g, false)?;
                }
            } else if let Some(p) = old
                .preset_uid
                .as_deref()
                .and_then(|id| presets::lookup(t, id))
            {
                if let Some(note) = presets::detach(old, new, &p) {
                    g.getattr("ifc")?.set_item("preset_note", note)?;
                }
            }
        }
    }
    if let Some(new) = row.sweep.as_deref_mut() {
        if let Some(old) = t.rows.get(&row.uid).and_then(|r| r.sweep.as_deref()) {
            fit::release_edited(old, new);
        }
        if let Some(f) = &new.fit {
            fit::validate(f).map_err(PyValueError::new_err)?;
        }
    }
    if row.kind == "cut" {
        cut::attach(scene, t, &mut row)?;
    } else if let Some(old) = t.rows.get(&row.uid) {
        row.cuts.clone_from(&old.cuts);
    } else {
        row.cuts.clear();
    }
    if let Some(spec) = row.sweep.as_mut() {
        spec.preset_definition = None;
        if let Some(item) = spec.type_item.take() {
            presets::embed(t, &[item])?;
        }
        bind_drawing(t, &mut spec.profile)?;
    }
    // Editing a member's frozen copy keeps it that member's.
    if row.kind == "sketch" && row.sketch_fields.frozen.is_null() {
        if let Some(old) = t.rows.get(&row.uid) {
            row.sketch_fields.frozen = old.sketch_fields.frozen.clone();
        }
    }
    row.state = t
        .rows
        .get(&row.uid)
        .filter(|r| r.state != "cycle")
        .map(|r| r.state.clone())
        .unwrap_or_default();
    let new_repeat = row.kind == "repeat" && !t.rows.contains_key(&row.uid);
    t.insert(row.clone()).map_err(PyValueError::new_err)?;
    if new_repeat {
        let source = row.source.as_ref().unwrap();
        if let Some(junction) = t.owners.get(source)
            .filter(|id| t.junctions.contains(*id)).cloned()
        {
            junction::attach_holes(scene, t, &junction, &row.uid)?;
        }
        let users: Vec<_> = t.users(&Key::Placement(source.clone())).cloned().collect();
        for uid in users {
            let Some(mut cut) = t.rows.get(&uid).map(|r| (**r).clone()) else {
                continue;
            };
            if matches!(&cut.cutter, Some(cut::Cutter::Body(id)) if id == source) {
                cut.cutter = Some(cut::Cutter::Repeat(row.uid.clone()));
                cut::attach(scene, t, &mut cut)?;
                t.insert(cut).map_err(PyValueError::new_err)?;
            }
        }
    }
    t.schedule([row.uid.clone()])
        .map_err(PyValueError::new_err)?;
    t.pending.insert(row.uid);
    Ok(())
}
fn edit<'p>(history: &Obj<'p>, action: Edit) -> PyResult<Bound<'p, PyDict>> {
    let py = history.py();
    let cmd = Bound::new(py, Mutation(action))?;
    crate::protocol::execute(history, cmd.as_any())
}
fn json<T: serde::de::DeserializeOwned>(v: &Obj<'_>) -> PyResult<T> {
    let raw = v
        .py()
        .import("json")?
        .call_method1("dumps", (v,))?
        .extract::<String>()?;
    serde_json::from_str(&raw).map_err(|e| PyValueError::new_err(e.to_string()))
}
fn to_py<'p>(py: Python<'p>, v: &impl serde::Serialize) -> PyResult<Obj<'p>> {
    let raw = serde_json::to_string(v).map_err(|e| PyValueError::new_err(e.to_string()))?;
    py.import("json")?.call_method1("loads", (raw,))
}
#[pyfunction]
fn live_repeat<'p>(scene: &Obj<'p>, owner: &str) -> PyResult<Obj<'p>> {
    if let Some(t) = current(scene.py(), root(scene)?) {
        let copy_row = group(scene.py(), &t, owner).and_then(|g| {
            g.getattr("ext")
                .ok()?
                .get_item("built.repeat")
                .ok()?
                .get_item("row")
                .ok()?
                .extract::<String>()
                .ok()
        });
        if let Some(row) = t
            .owners
            .get(owner)
            .or(copy_row.as_ref())
            .and_then(|uid| t.rows.get(uid))
            .filter(|r| r.kind == "repeat")
        {
            let result = to_py(scene.py(), row)?;
            if copy_row.is_some() {
                result.set_item("selected_copy", owner)?;
                if let Some(k) = t.groups.get(owner) {
                    let frame = reference::frame(t.groups[&row.owner]).inverse() * reference::frame(*k);
                    result.set_item("copy_position", frame.w_axis.truncate().to_array())?;
                }
            }
            if !row.manual.is_empty() {
                let present: Vec<_> = row.manual.keys().filter(|uid| t.groups.contains_key(*uid)).collect();
                result.set_item("present_edits", present)?;
                // Each hand-placed copy by its station, so the Repeat lists
                // them by name and a copy shows only its own (council E15).
                let edits: Vec<_> = row.manual.iter().map(|(uid, edit)| serde_json::json!({
                    "copy": uid, "station": driven::station(&row.uid, uid, edit),
                    "review": edit.review, "position": edit.position, "values": edit.values,
                    "present": t.groups.contains_key(uid),
                })).collect();
                result.set_item("edits", to_py(scene.py(), &edits)?)?;
            }
            if let Some(g) = row.source.as_ref().and_then(|s| group(scene.py(), &t, s)) {
                result.set_item("source_name", g.getattr("name")?)?;
            }
            if let Some(extent) = repeat::shown_extent(&t, row) {
                result.set_item("extent", extent)?;
            }
            // Details its source has at one meeting, not on the copies (FL3).
            result.set_item("source_details", repeat_source_details(scene, &row.uid)?)?;
            let owner = &row.owner;
            let mut breadcrumb = Vec::new();
            let mut next = Some(row.as_ref());
            let mut seen = HashSet::new();
            while let Some(r) = next.filter(|r| seen.insert(r.uid.clone())) {
                if let Some(g) = group(scene.py(), &t, &r.owner) {
                    breadcrumb.push(g.getattr("name")?.extract::<String>()?);
                }
                next = r
                    .source
                    .as_ref()
                    .and_then(|s| t.owners.get(s))
                    .and_then(|id| t.rows.get(id))
                    .filter(|r| r.kind == "repeat")
                    .map(Arc::as_ref);
            }
            breadcrumb.reverse();
            result.set_item("breadcrumb", breadcrumb)?;
            let mut hosts = Vec::new();
            let blocked: HashSet<_> = t
                .schedule([row.uid.clone()])
                .unwrap_or_default()
                .into_iter()
                .collect();
            for id in t.repeats.iter().filter(|id| !blocked.contains(*id)) {
                if let Some(g) = group(scene.py(), &t, &t.rows[id].owner) {
                    hosts.push((id.clone(), g.getattr("name")?.extract::<String>()?));
                }
            }
            result.set_item("between_options", hosts)?;
            if let Some(source) = row.source.as_ref() {
                if let Some(g) = group(scene.py(), &t, source) {
                    result.set_item("source_path", scene.call_method1("occurrence_path", (g,))?)?;
                }
                result.set_item(
                    "can_adapt",
                    t.owners
                        .get(source)
                        .and_then(|id| t.rows.get(id))
                        .is_some_and(|r| r.kind == "sweep"),
                )?;
            }
            if let Some(g) = group(scene.py(), &t, owner) {
                if let Some(marker) = metadata(&g)?.get_item(EXT)? {
                    result.set_item(
                        "owner_frame",
                        reference::frame(t.groups[owner]).to_cols_array(),
                    )?;
                    if let (Some(source), Ok(last)) = (
                        row.source
                            .as_deref()
                            .and_then(|uid| group(scene.py(), &t, uid)),
                        g.getattr("children")?.get_item(-1),
                    ) {
                        let inverse = reference::frame(t.groups[owner]).inverse();
                        result.set_item(
                            "grips",
                            [
                                repeat::grip(&source, inverse)?,
                                repeat::grip(&last, inverse)?,
                            ],
                        )?;
                    }
                    for field in ["copies", "distinct", "stations"] {
                        if let Ok(value) = marker.get_item(field) {
                            result.set_item(field, value)?;
                        }
                    }
                }
            }
            return Ok(result);
        }
    }
    Ok(scene.py().None().into_bound(scene.py()))
}
/// The details a Repeat's source has at single meetings with members
/// outside it (council FL3), which the Repeat step offers to apply along
/// it: `[{junction, detail, name, roles, copies, uses}]`, one per detail;
/// `uses` lists each meeting that has it (`{junction, end}`), `junction`
/// and `roles` are the first one's.
#[pyfunction]
fn repeat_source_details<'p>(scene: &Obj<'p>, repeat: &str) -> PyResult<Obj<'p>> {
    let py = scene.py();
    let mut out = Vec::new();
    let t = current(py, root(scene)?).unwrap_or_default();
    if let Some(r) = t.rows.get(repeat).filter(|r| r.kind == "repeat") {
        // The source and every placement inside it (a group source).
        let inside: HashSet<&str> = r.inputs.iter().filter_map(|i| match i {
            Reference::Placement { placement } => Some(placement.as_str()),
            _ => None,
        }).chain(r.source.as_deref()).collect();
        let copies = group(py, &t, &r.owner).and_then(|g| g.getattr("children").ok()?.len().ok()).unwrap_or(0);
        let on = |b: &serde_json::Value| match &b["placement"] {
            serde_json::Value::String(p) => Some(inside.contains(p.as_str())),
            serde_json::Value::Array(path) => Some(path.iter().any(|p| p.as_str().is_some_and(|p| inside.contains(p)))),
            _ => None,
        };
        for j in t.rows.values().filter(|j| j.kind == "junction" && j.junction.is_none() && j.joint.parent.is_none() && j.joint.along.is_null()) {
            let Some(roles) = j.joint.roles.as_object() else { continue };
            let sides: Vec<Option<bool>> = roles.values().map(on).collect();
            if !(sides.contains(&Some(true)) && sides.contains(&Some(false))) {
                continue;
            }
            let uid = j.joint.detail["uid"].as_str().unwrap_or_default().to_owned();
            let used = serde_json::json!({"junction": j.uid, "end": roles.get("joining").and_then(|b| b["end"].as_str()).unwrap_or("end")});
            // One entry per detail: the same detail at several meetings (a
            // beam seated on two column caps) is one line and one offer.
            if let Some(entry) = out.iter_mut().find(|e: &&mut serde_json::Value| e["detail"] == uid.as_str()) {
                entry["uses"].as_array_mut().expect("uses").push(used);
                continue;
            }
            let name = presets::lookup(&t, &uid).map(|p| p.name.clone()).unwrap_or_else(|| "Detail".into());
            out.push(serde_json::json!({"junction": j.uid, "detail": uid, "name": name, "roles": j.joint.roles, "copies": copies, "uses": [used]}));
        }
    }
    to_py(py, &out)
}
/// Resolve the editable source for a double-click on a Repeat occurrence.
pub(crate) fn repeat_source<'p>(scene: &Obj<'p>, picked: &Obj<'p>) -> PyResult<Option<Obj<'p>>> {
    let Some(ext) = picked.getattr_opt("ext")?.filter(|ext| !ext.is_none()) else {
        return Ok(None);
    };
    let Some(marker) = ext
        .get_item("built.repeat")
        .ok()
        .or_else(|| ext.get_item(EXT).ok())
    else {
        return Ok(None);
    };
    let Some(id) = marker
        .get_item("row")
        .ok()
        .and_then(|id| id.extract::<String>().ok())
    else {
        return Ok(None);
    };
    let Some(t) = current(scene.py(), root(scene)?) else {
        return Ok(None);
    };
    Ok(t.rows
        .get(&id)
        .filter(|r| r.kind == "repeat")
        .and_then(|r| r.source.as_deref())
        .and_then(|uid| group(scene.py(), &t, uid)))
}

pub(crate) fn repeat_command<'p>(
    py: Python<'p>,
    source: &Obj<'p>,
    run: serde_json::Value,
    rule: serde_json::Value,
    uid: String,
) -> PyResult<Obj<'p>> {
    let source = source.getattr("uid")?.extract::<String>()?;
    let row = serde_json::from_value(serde_json::json!({
        "uid": uid, "kind":"repeat", "source":source, "run":run, "rule":rule
    }))
    .map_err(|e| PyValueError::new_err(e.to_string()))?;
    let command = Bound::new(py, Mutation(Edit::Set(vec![row], Vec::new())))?.into_any();
    command.setattr("_repeat_selection_row", uid)?;
    Ok(command)
}
#[pyfunction]
fn live_sweep<'p>(scene: &Obj<'p>, owner: &str) -> PyResult<Obj<'p>> {
    let Some(t) = current(scene.py(), root(scene)?) else {
        return Ok(scene.py().None().into_bound(scene.py()));
    };
    let Some(row) = t
        .owners
        .get(owner)
        .and_then(|uid| t.rows.get(uid))
        .filter(|r| r.kind == "sweep")
    else {
        return Ok(scene.py().None().into_bound(scene.py()));
    };
    let value = to_py(scene.py(), row)?;
    let cuts: Vec<_> = row.cuts.iter().filter_map(|id| t.rows.get(id)).collect();
    value.set_item("cut_rows", to_py(scene.py(), &cuts)?)?;
    let k = t.groups[owner];
    let parent = doc::lock().node(k).and_then(|n| n.owners.first().copied());
    // The frame the path's points are written in: the member's own when the
    // path is in definition space (new members: their axes follow the
    // profile), else its parent's.
    let path_frame = if row.sweep.as_ref().is_some_and(|s| s.path.definition_space) {
        reference::frame(k)
    } else {
        parent.map(reference::frame).unwrap_or(DMat4::IDENTITY)
    };
    value.set_item("parent_frame", path_frame.to_cols_array())?;
    if let Some(spec) = &row.sweep {
        if let Some(along) = &spec.path.along {
            let mut names = Vec::new();
            for member in &along.members {
                if let Reference::Axis { sweep, .. } = member {
                    if let Some(g) = t.rows.get(sweep).and_then(|r| group(scene.py(), &t, &r.owner)) {
                        names.push(g.getattr("name")?.extract::<String>()?);
                    }
                }
            }
            value.set_item("outline_sources", names)?;
        }
        let name = spec
            .profile
            .sketch
            .as_ref()
            .and_then(|uid| t.rows.get(uid))
            .and_then(|r| r.sketch_fields.name.as_str())
            .or_else(|| spec.profile.name())
            .unwrap_or("Drawn profile");
        // A size the element re-dimensions (a flat bar, a wall's outline)
        // reads by its own width and height; a catalogue size keeps its
        // designation ("HE 200 A", not "HE 200 × 190").
        let resized = spec.profile.family_key() == "rectangle";
        let name = match (spec.profile.sketch.is_none() && resized, spec.profile.params.get("width"), spec.profile.params.get("height")) {
            (true, Some(w), Some(h)) => {
                let stem = name.find(|c: char| c.is_ascii_digit()).map_or(name, |at| name[..at].trim_end());
                format!("{stem} {w:.0} × {h:.0}")
            }
            _ => name.to_owned(),
        };
        value.set_item("profile_name", name)?;
        if let Some(g) = group(scene.py(), &t, owner) {
            if let Ok(path) = g.getattr("ext")?.get_item(EXT)?.get_item("path") {
                value.set_item("resolved_points", path)?;
                value.set_item("owner_frame", reference::frame(k).to_cols_array())?;
            }
        }
    }
    Ok(value)
}
#[pyfunction]
fn sweep_thumbnail<'p>(
    py: Python<'p>,
    key: String,
    pixels: u32,
) -> PyResult<Bound<'p, pyo3::types::PyBytes>> {
    if !(1..=512).contains(&pixels) {
        return Err(PyValueError::new_err("invalid thumbnail size"));
    }
    let profile = if key.starts_with('{') {
        serde_json::from_str(&key).map_err(|e| PyValueError::new_err(format!("Invalid profile: {e}")))?
    } else {
        profile::Profile { library: key, ..Default::default() }
    };
    let outline = profile.outline(48).map_err(PyValueError::new_err)?;
    let scale = pixels as f64 * 0.8 / outline.height.max(outline.width);
    let mut paths = tiny_skia::PathBuilder::new();
    for ring in outline.rings {
        for (i, n) in ring.iter().enumerate() {
            let x = (pixels as f64 / 2. + (n.p.x - outline.width / 2.) * scale) as f32;
            let y = (pixels as f64 / 2. - (n.p.y - outline.height / 2.) * scale) as f32;
            if i == 0 {
                paths.move_to(x, y)
            } else {
                paths.line_to(x, y)
            }
        }
        paths.close();
    }
    let path = paths
        .finish()
        .ok_or_else(|| PyValueError::new_err("invalid profile"))?;
    let mut pix = tiny_skia::Pixmap::new(pixels, pixels).unwrap();
    let mut paint = tiny_skia::Paint::default();
    paint.set_color_rgba8(196, 200, 203, 255);
    paint.anti_alias = true;
    pix.fill_path(
        &path,
        &paint,
        tiny_skia::FillRule::EvenOdd,
        tiny_skia::Transform::identity(),
        None,
    );
    Ok(pyo3::types::PyBytes::new(py, pix.data()))
}
#[pyfunction]
fn sweep_profile<'p>(row: &Obj<'p>) -> PyResult<Obj<'p>> {
    let spec: sweep::Sweep = json(row)?;
    let outline = spec
        .profile
        .outline(spec.segments)
        .map_err(PyValueError::new_err)?;
    let rings: Vec<Vec<_>> = outline
        .rings
        .iter()
        .map(|ring| {
            ring.iter()
                .map(|n| serde_json::json!([n.p, n.arc]))
                .collect()
        })
        .collect();
    to_py(
        row.py(),
        &serde_json::json!({"family":outline.family,"web":outline.web,"flange":outline.flange,"radius":outline.radius,"width":outline.width,"height":outline.height,"rings":rings,"offset":spec.origin(&outline).map_err(PyValueError::new_err)?,"name":spec.profile.name()}),
    )
}
#[pyfunction(signature = (history, sweeps, wall_junctions=false))]
fn create_sweeps<'p>(
    history: &Obj<'p>,
    sweeps: &Obj<'p>,
    wall_junctions: bool,
) -> PyResult<Bound<'p, PyDict>> {
    let raw: Vec<serde_json::Value> = json(sweeps)?;
    let mut specs = Vec::with_capacity(raw.len());
    // Loose faces whose outline an extrusion took (a slab from a drawn
    // rectangle): they go in the same step, as Push/Pull's face does,
    // instead of staying as a stray face on the slab.
    let mut consumed: Vec<String> = Vec::new();
    let mut consumed_edges: Vec<String> = Vec::new();
    for mut value in raw {
        if let Some(c) = value.as_object_mut().and_then(|o| o.remove("consume")) {
            consumed.extend(c["face"].as_str().map(str::to_owned));
            consumed_edges.extend(c["edges"].as_array().into_iter().flatten().filter_map(|e| e.as_str().map(str::to_owned)));
        }
        if let Some(uid) = value["preset_uid"].as_str() {
            let scene = history.getattr("scene")?;
            let t = current(scene.py(), root(&scene)?).unwrap_or_default();
            let p = presets::lookup(&t, uid)
                .or_else(|| serde_json::from_value(value["preset_definition"].clone()).ok())
                .ok_or_else(|| PyValueError::new_err("Unknown preset"))?;
            let obj = value
                .as_object_mut()
                .ok_or_else(|| PyValueError::new_err("Expected sweep fields"))?;
            for (k, v) in p.values {
                match k.as_str() {
                    // The preset's thickness, unless the tool gave one.
                    "depth" => {
                        if let Some(path) = obj.get_mut("path").and_then(|p| p.as_object_mut()) {
                            path.entry("depth").or_insert(v);
                        }
                    }
                    // The preset's sizes with the element's own host.
                    "fit" => {
                        if let Some(fit) = obj.get_mut("fit").and_then(|f| f.as_object_mut()) {
                            fit.entry("values").or_insert(v["values"].clone());
                        }
                    }
                    "roles" | "direction" => {}
                    _ => {
                        obj.entry(k).or_insert(v);
                    }
                }
            }
        }
        specs.push(
            serde_json::from_value::<sweep::Sweep>(value)
                .map_err(|e| PyValueError::new_err(e.to_string()))?,
        );
    }
    if specs.is_empty() {
        return Err(PyValueError::new_err("expected a sweep"));
    }
    for spec in &specs {
        if let Some(f) = &spec.fit {
            fit::validate(f).map_err(PyValueError::new_err)?;
        }
        if spec.profile.sketch.is_none() {
            spec.profile
                .outline(spec.segments)
                .map_err(PyValueError::new_err)?;
        }
        let extruded = spec.path.depth.is_some_and(|d| d > 0.)
            && (spec.path.dir.is_some() || spec.path.points.len() == 2)
            && (!spec.path.points.is_empty() || spec.path.ends.is_some());
        if (spec.path.chain.is_empty() && spec.path.ends.is_none() && spec.path.points.len() < 2 && !extruded)
            || (spec.path.depth.is_some() && !extruded)
            || spec
                .path
                .points
                .windows(2)
                .any(|ab| DVec3::from(ab[0]).distance(DVec3::from(ab[1])) < 1e-9)
        {
            return Err(PyValueError::new_err("invalid_path"));
        }
    }
    if consumed.is_empty() && consumed_edges.is_empty() {
        return edit(history, Edit::Create(specs, wall_junctions));
    }
    let py = history.py();
    let create = Bound::new(py, Mutation(Edit::Create(specs, wall_junctions)))?.into_any();
    let erase = consume_faces(history, &consumed, &consumed_edges)?;
    let steps = pyo3::types::PyList::new(py, [create].into_iter().chain(erase))?;
    let compound = py.import("built_core.history")?.call_method1("CompoundCommand", (steps,))?;
    crate::protocol::execute(history, &compound)
}

/// The erase of loose faces (decimal store keys) and of their edges no
/// other face uses, as a History command; None when none is live.
fn consume_faces<'p>(history: &Obj<'p>, keys: &[String], lines: &[String]) -> PyResult<Option<Obj<'p>>> {
    let py = history.py();
    let mesh = history.getattr("scene")?.getattr("mesh")?;
    let store = mesh.getattr("_store")?;
    let views = py.import("built_core.store_mesh")?;
    let (faces, edges) = (pyo3::types::PyList::empty(py), pyo3::types::PyList::empty(py));
    let mut seen = HashSet::new();
    for text in keys {
        let Ok(key) = text.parse::<u128>() else { continue };
        if !store.call_method1("is_live", (key,))?.is_truthy()? {
            continue;
        }
        let face = views.getattr("FaceView")?.call1((&mesh, key))?;
        // Its boundary, holes included: the edges only it uses go with it.
        for ring in store.call_method1("face_rings", (key,))?.extract::<Vec<Vec<u128>>>()? {
            for (i, a) in ring.iter().enumerate() {
                let b = ring[(i + 1) % ring.len()];
                let Some(e) = store.call_method1("find_edge", (*a, b, py.None()))?.extract::<Option<u128>>()? else { continue };
                let users: Vec<u128> = store.call_method1("edge_faces", (e,))?.extract()?;
                if users == [key] && seen.insert(e) {
                    edges.append(views.getattr("EdgeView")?.call1((&mesh, e))?)?;
                }
            }
        }
        faces.append(face)?;
    }
    // Loose lines a member was drawn along.
    for text in lines {
        let Ok(e) = text.parse::<u128>() else { continue };
        if store.call_method1("is_live", (e,))?.is_truthy()? && seen.insert(e) {
            edges.append(views.getattr("EdgeView")?.call1((&mesh, e))?)?;
        }
    }
    if faces.is_empty() && edges.is_empty() {
        return Ok(None);
    }
    Ok(Some(py.import("built_core.history")?.call_method1("EraseSelectionCommand", (edges, faces))?))
}
#[pyfunction]
fn live_set<'p>(history: &Obj<'p>, row: &Obj<'p>) -> PyResult<Bound<'p, PyDict>> {
    let mut rows: Vec<Row> = if row.is_instance_of::<pyo3::types::PyList>() {
        json(row)?
    } else {
        vec![json(row)?]
    };
    if rows.is_empty() {
        return Err(PyValueError::new_err("Expected live rows"));
    }
    for row in &mut rows {
        if row.kind == "junction" && row.joint.parent.is_none() {
            row.joint.parent.clone_from(&row.junction);
        }
        if let (Some(owner), Some(key)) = (
            row.junction.as_ref().or(row.joint.parent.as_ref()), &row.key,
        ) {
            if row.uid.is_empty() {
                row.uid = junction::id(owner, key);
            }
            if row.kind == "sweep" && row.owner.is_empty() {
                row.owner = junction::id(owner, &format!("{key}:owner"));
            }
        }
        for uid in std::iter::once(&row.uid).chain(
            (!matches!(row.kind.as_str(), "sketch" | "repeat" | "junction")
                || !row.owner.is_empty())
            .then_some(&row.owner),
        ) {
            if uid.len() != 16 || !uid.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err(PyValueError::new_err("expected 16-hex uid"));
            }
        }
        if !matches!(
            row.kind.as_str(),
            "test_box" | "sweep" | "sketch" | "cut" | "repeat" | "junction"
        ) || row.v != 1
        {
            return Err(PyValueError::new_err("unsupported recipe"));
        }
        if row.kind == "sketch" {
            sketch::validate(&row).map_err(PyValueError::new_err)?;
        }
    }
    edit(history, Edit::Set(rows, Vec::new()))
}
/// Done in the Sketch workspace: the sketch row and every user of it
/// re-evaluated, one History step. A new sketch gets a fresh uid.
///
/// `adopt`: sweep row uids whose profile becomes this sketch in the same
/// step (a member's catalogue size opened as a drawing).
///
/// `release`: leave the sketch and keep the result (general-base §4.4): in
/// the same step every user gets this drawing as its own frozen copy and
/// the shared row goes. The reply's `released` counts them.
#[pyfunction]
#[pyo3(signature = (history, row, adopt=None, release=false))]
fn sketch_commit<'p>(history: &Obj<'p>, row: &Obj<'p>, adopt: Option<Vec<String>>, release: bool) -> PyResult<Bound<'p, PyDict>> {
    let row = row.call_method0("copy")?.cast_into::<PyDict>()?;
    row.set_item("kind", "sketch")?;
    if row.get_item("uid")?.is_none_or(|u| u.is_none()) {
        row.set_item("uid", eid::new_uid())?;
    }
    let _ = row.del_item("state");
    let adopt = adopt.unwrap_or_default();
    let reply = if adopt.is_empty() && !release {
        live_set(history, row.as_any())?
    } else {
        let parsed: Row = json(row.as_any())?;
        if parsed.uid.len() != 16 || !parsed.uid.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(PyValueError::new_err("expected 16-hex uid"));
        }
        sketch::validate(&parsed).map_err(PyValueError::new_err)?;
        edit(history, Edit::Commit(parsed, adopt, release))?
    };
    if release {
        let scene = history.getattr("scene")?;
        if let Some(n) = scene.getattr_opt("_sketch_released")?.filter(|n| !n.is_none()) {
            reply.set_item("released", n)?;
            scene.setattr("_sketch_released", scene.py().None())?;
        }
    }
    reply.set_item("uid", row.get_item("uid")?)?;
    Ok(reply)
}
/// The regions, area and problems of a sketch row, and its attachment
/// points: what a user of the sketch reads.
#[pyfunction]
fn sketch_profile<'p>(scene: &Obj<'p>, uid: &str) -> PyResult<Obj<'p>> {
    let py = scene.py();
    let t = current(py, root(scene)?).unwrap_or_default();
    let Some(row) = t.rows.get(uid).filter(|r| r.kind == "sketch") else {
        return Ok(py.None().into_bound(py));
    };
    let s = sketch::body(row).map_err(PyValueError::new_err)?;
    let p = built_draft2d::profile(&s);
    let names: Vec<String> = built_draft2d::sketch::ATTACH
        .iter()
        .map(|n| n.to_string())
        .chain(s.points.iter().map(|p| p.name.clone()))
        .collect();
    let attach: serde_json::Map<String, serde_json::Value> = names
        .iter()
        .filter_map(|n| {
            s.attachment(n)
                .map(|at| (n.clone(), serde_json::json!([at.x, at.y])))
        })
        .collect();
    to_py(
        py,
        &serde_json::json!({
            "state": row.state, "ok": p.ok(), "area": p.area,
            "regions": p.regions.len(),
            "holes": p.regions.iter().map(|r| r.holes.len()).sum::<usize>(),
            "problems": p.problems, "attach": attach, "default": s.attach,
            "curves": s.curves.iter().map(|c| c.id).collect::<Vec<_>>(),
        }),
    )
}
/// A catalogue size as a drawing (Sketch workspace JSON), or None.
#[pyfunction]
fn profile_sketch<'p>(py: Python<'p>, key: &Obj<'p>) -> PyResult<Obj<'p>> {
    let sketch = if let Ok(key) = key.extract::<String>() {
        profile::catalogue_sketch(&key)
    } else {
        profile::sketch_of(&json(key)?)
    };
    match sketch {
        Some(sketch) => to_py(py, &sketch),
        None => Ok(py.None().into_bound(py)),
    }
}
/// The section properties (mm, mm², mm⁴, mm³) of a parametric profile,
/// `{"family", "params"}` or a catalogue `{"library"}` key, drawn with
/// `segments` facets per full turn: what the profile packs' generator and
/// validation compute instead of copying tabulated values.
#[pyfunction(signature = (profile, segments=512))]
fn profile_properties<'p>(profile: &Obj<'p>, segments: usize) -> PyResult<Obj<'p>> {
    let p: profile::Profile = json(profile)?;
    let outline = p.outline(segments).map_err(PyValueError::new_err)?;
    let props = outline.properties();
    to_py(profile.py(), &serde_json::to_value(props).map_err(|e| PyValueError::new_err(e.to_string()))?)
}
#[pyfunction]
fn live_release<'p>(history: &Obj<'p>, uid: String) -> PyResult<Bound<'p, PyDict>> {
    edit(history, Edit::Release(uid))
}
#[pyfunction]
fn live_reevaluate<'p>(history: &Obj<'p>, uid: String) -> PyResult<Bound<'p, PyDict>> {
    edit(history, Edit::Reevaluate(uid))
}
pub(crate) fn has_sketch(scene: &Obj<'_>, uid: &str) -> PyResult<bool> {
    Ok(current(scene.py(), root(scene)?).is_some_and(|t| t.rows.get(uid).is_some_and(|r| r.kind == "sketch")))
}
pub(crate) fn cut_feedback(scene: &Obj<'_>, ids: &[String]) -> PyResult<Option<&'static str>> {
    let Some(table) = current(scene.py(), root(scene)?) else { return Ok(None); };
    Ok(ids.iter().filter_map(|id| table.rows.get(id)).find_map(|row| match row.state.as_str() {
        "ok" => None,
        "cut_misses" => Some("Live cut saved · the solids do not overlap"),
        "empty_cut" => Some("Live cut saved · the cutter removes the entire solid"),
        "end_unresolved" => Some("Cannot resolve the member ends for this cut"),
        _ => Some("Live cut needs attention · check the cut in the project tree"),
    }))
}

#[pyfunction]
fn live_rows<'p>(scene: &Obj<'p>) -> PyResult<Obj<'p>> {
    file::verify(scene, None, None)?;
    let t = current(scene.py(), root(scene)?).unwrap_or_default();
    to_py(scene.py(), &t.by_creation())
}
/// Check up to `budget_ms` of the stamps an open left for later (the view
/// calls it between frames). Returns (rows left, whether one read stale).
#[pyfunction]
fn live_verify(scene: &Obj<'_>, budget_ms: f64) -> PyResult<(usize, bool)> {
    file::verify(scene, Some(std::time::Duration::from_secs_f64(budget_ms.max(0.) / 1000.)), None)
}
pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    presets::register(m)?;
    component::register(m)?;
    template::register(m)?;
    types::register(m)?;
    roles::register(m)?;
    m.add_function(wrap_pyfunction!(live_verify, m)?)?;
    m.add_function(wrap_pyfunction!(junction::junction_problem_owners, m)?)?;
    m.add_function(wrap_pyfunction!(junction::junction_view_rows, m)?)?;
    m.add_function(wrap_pyfunction!(junction::junction_markers, m)?)?;
    m.add_function(wrap_pyfunction!(junction_apply, m)?)?;
    m.add_function(wrap_pyfunction!(template_apply, m)?)?;
    m.add_function(wrap_pyfunction!(interaction_default, m)?)?;
    m.add_function(wrap_pyfunction!(interaction_questions, m)?)?;
    m.add_function(wrap_pyfunction!(interaction_pieces, m)?)?;
    m.add_function(wrap_pyfunction!(junction_skip, m)?)?;
    m.add_function(wrap_pyfunction!(junction_follow, m)?)?;
    meetings::register(m)?;
    m.add_function(wrap_pyfunction!(pack::pack_read, m)?)?;
    m.add_function(wrap_pyfunction!(pack::pack_export, m)?)?;
    m.add_function(wrap_pyfunction!(pack::pack_row_hash, m)?)?;
    m.add_function(wrap_pyfunction!(pack::junction_words, m)?)?;
    m.add_function(wrap_pyfunction!(pack::junction_thumbnail, m)?)?;
    m.add_function(wrap_pyfunction!(pack::junction_bind, m)?)?;
    m.add_function(wrap_pyfunction!(pack::junction_definitions, m)?)?;
    m.add_function(wrap_pyfunction!(junction_set, m)?)?;
    m.add_function(wrap_pyfunction!(junction_frames, m)?)?;
    m.add_function(wrap_pyfunction!(junction_release, m)?)?;
    m.add_function(wrap_pyfunction!(junction_capture, m)?)?;
    m.add_function(wrap_pyfunction!(junction_capture_preview, m)?)?;
    m.add_function(wrap_pyfunction!(junction_capture_offers, m)?)?;
    m.add_function(wrap_pyfunction!(junction_adopt, m)?)?;
    m.add_function(wrap_pyfunction!(junction_record, m)?)?;
    m.add_function(wrap_pyfunction!(junction_upgrade, m)?)?;
    m.add_function(wrap_pyfunction!(live_cut_display, m)?)?;
    m.add_function(wrap_pyfunction!(live_cuts, m)?)?;
    m.add_function(wrap_pyfunction!(cut::live_openings, m)?)?;
    m.add_function(wrap_pyfunction!(cut::live_holes, m)?)?;
    m.add_function(wrap_pyfunction!(sweep_thumbnail, m)?)?;
    m.add_function(wrap_pyfunction!(live_repeat, m)?)?;
    m.add_function(wrap_pyfunction!(repeat_source_details, m)?)?;
    m.add_function(wrap_pyfunction!(live_sweep, m)?)?;
    m.add_function(wrap_pyfunction!(sweep_profile, m)?)?;
    m.add_function(wrap_pyfunction!(create_sweeps, m)?)?;
    m.add_function(wrap_pyfunction!(live_set, m)?)?;
    m.add_function(wrap_pyfunction!(sketch_commit, m)?)?;
    m.add_function(wrap_pyfunction!(sketch_profile, m)?)?;
    m.add_function(wrap_pyfunction!(sketch_scene::sketch_plane, m)?)?;
    m.add_function(wrap_pyfunction!(sketch_scene::sketch_context, m)?)?;
    m.add_function(wrap_pyfunction!(live_release, m)?)?;
    m.add_function(wrap_pyfunction!(profile_sketch, m)?)?;
    m.add_function(wrap_pyfunction!(profile_properties, m)?)?;
    m.add_function(wrap_pyfunction!(live_reevaluate, m)?)?;
    m.add_function(wrap_pyfunction!(live_seed_presets, m)?)?;
    m.add_function(wrap_pyfunction!(along::live_wall_run, m)?)?;
    m.add_function(wrap_pyfunction!(along::live_over_members, m)?)?;
    m.add_function(wrap_pyfunction!(along::live_room_at, m)?)?;
    m.add_function(wrap_pyfunction!(live_picked_element, m)?)?;
    m.add_function(wrap_pyfunction!(live_host, m)?)?;
    m.add_function(wrap_pyfunction!(live_rows, m)?)
}

/// The reference a pick on an element makes (`path`: the occurrence, `id`:
/// its element id), as the Sweep and Repeat tools bind it: through a
/// Repeat's copy, that copy's reference to the source's element.
#[pyfunction]
fn live_picked_element<'p>(scene: &Obj<'p>, path: Vec<String>, id: String) -> PyResult<Obj<'p>> {
    let reference = repeat::copies::picked(scene, &path, |path| serde_json::json!({"path": path, "id": id}))?;
    to_py(scene.py(), &reference)
}

/// What a member offers something placed against it (`fit::host`), as the
/// Sweep tool reads it under the pointer.
#[pyfunction]
fn live_host<'p>(scene: &Obj<'p>, placement: &str) -> PyResult<Obj<'p>> {
    to_py(scene.py(), &fit::host(scene, placement)?)
}

/// A template's presets in a new model's "This model" presets (a Steel
/// fabrication model starts with its Column preset). No History step: like
/// its units and structure, the template is where the document starts.
#[pyfunction]
fn live_seed_presets(scene: &Obj<'_>, presets: &Obj<'_>) -> PyResult<()> {
    let rows: Vec<presets::Preset> = json(presets)?;
    if rows.is_empty() {
        return Ok(());
    }
    let document = root(scene)?;
    let mut t = current(scene.py(), document).unwrap_or_else(|| LiveTable {
        groups: Arc::new(index(document)),
        ..Default::default()
    });
    for p in &rows {
        p.validate()?;
    }
    let table = Arc::make_mut(&mut t.presets);
    for p in rows {
        table.insert(p.uid.clone(), p);
    }
    put(scene, t)
}
pub(crate) fn default_preset(scene: &Obj<'_>) -> PyResult<serde_json::Value> {
    let t = current(scene.py(), root(scene)?).unwrap_or_default();
    Ok(serde_json::json!(crate::structure::sweep_default(
        scene, None
    )?
    .and_then(|id| presets::lookup(&t, &id))))
}
pub(crate) fn clear(scene: &Obj<'_>) -> PyResult<()> {
    if let Some(root) = scene.getattr_opt("_root")? {
        root.call_method1("_set_attr", (TABLE, scene.py().None()))?;
    }
    Ok(())
}

pub(crate) fn repeat_labels(scene: &Obj<'_>) -> PyResult<HashMap<String, String>> {
    let mut labels = HashMap::new();
    let Some(k) = scene
        .getattr_opt("_root")?
        .and_then(|r| r.getattr("_doc_key").ok())
        .and_then(|v| v.extract().ok())
    else {
        return Ok(labels);
    };
    if let Some(t) = current(scene.py(), k) {
        for id in &t.repeats {
            let row = &t.rows[id];
            let rule = &row.repeat.rule;
            let label = if let Some(n) = rule.get("count") {
                format!("Repeat · {n}×")
            } else if let Some(n) = rule.get("divide") {
                format!("Repeat · /{n}")
            } else if let Some(n) = rule.get("fit_max") {
                format!("Repeat · ≤{n}")
            } else {
                format!("Repeat · {}", rule["spacing"])
            };
            labels.insert(row.owner.clone(), label);
        }
    }
    Ok(labels)
}

/// What each recipe is, in the words of the tree ("Extrude · 40",
/// "Sweep · 30 × 100", "Repeat · 11×"), looked up by row uid or owner uid
/// (a copy of a part keeps its row's uid in `ext`): one row per part asked.
pub(crate) struct PartLabels(Option<LiveTable>);

impl PartLabels {
    pub(crate) fn of(scene: &Obj<'_>) -> PyResult<Self> {
        let key = scene
            .getattr_opt("_root")?
            .and_then(|r| r.getattr("_doc_key").ok())
            .and_then(|v| v.extract().ok());
        Ok(Self(key.and_then(|k| current(scene.py(), k))))
    }

    /// The member a row (or a copy of it, by its row uid) belongs to.
    pub(crate) fn owner(&self, key: &str) -> Option<&str> {
        let t = self.0.as_ref()?;
        t.rows.get(key).map(|r| r.owner.as_str())
    }

    pub(crate) fn get(&self, key: &str) -> Option<String> {
        let t = self.0.as_ref()?;
        let row = t.rows.get(key).or_else(|| t.owners.get(key).and_then(|u| t.rows.get(u)))?;
        match row.kind.as_str() {
            "sweep" => {
                let s = row.sweep.as_deref()?;
                let p = &s.profile;
                let size = match (p.params.get("width"), p.params.get("height")) {
                    (Some(w), Some(h)) if p.type_ref.is_none() => Some(format!("{} × {}", built_types::show_number(*w), built_types::show_number(*h))),
                    _ => p.type_ref.as_ref().map(|r| r.name.clone()).filter(|n| !n.is_empty()).or_else(|| p.name().map(str::to_owned)),
                };
                Some(match (s.path.depth, size) {
                    (Some(d), _) => format!("Extrude · {}", built_types::show_number(d.abs())),
                    (None, Some(size)) => format!("Sweep · {size}"),
                    (None, None) => "Sweep".into(),
                })
            }
            "repeat" => {
                let rule = &row.repeat.rule;
                Some(if let Some(n) = rule.get("count") {
                    format!("Repeat · {n}×")
                } else if let Some(n) = rule.get("divide") {
                    format!("Repeat · /{n}")
                } else if let Some(n) = rule.get("fit_max") {
                    format!("Repeat · ≤{n}")
                } else {
                    format!("Repeat · {}", rule["spacing"])
                })
            }
            _ => None,
        }
    }
}

pub(crate) fn cut_labels(
    scene: &Obj<'_>,
) -> PyResult<HashMap<String, Vec<(String, String, bool)>>> {
    let mut labels = HashMap::new();
    let Some(r) = scene
        .getattr_opt("_root")?
        .and_then(|g| g.getattr("_doc_key").ok())
        .and_then(|k| k.extract().ok())
    else {
        return Ok(labels);
    };
    let Some(t) = current(scene.py(), r) else {
        return Ok(labels);
    };
    for id in &t.cut_targets {
        let row = &t.rows[id];
        let items = row
            .cuts
            .iter()
            .filter_map(|id| {
                let c = t.rows.get(id)?;
                let kind = match c.cutter.as_ref()? {
                    cut::Cutter::Plane(_) => "plane",
                    cut::Cutter::Bisector(_) => "joint bisector",
                    cut::Cutter::Body(_) => "body",
                    cut::Cutter::Repeat(_) => "Repeat · cutter",
                    cut::Cutter::Section(_) => "section",
                    cut::Cutter::Opening(_) => "Opening",
                    cut::Cutter::Hole(_) => "Hole",
                    cut::Cutter::Block(_) => "Block",
                };
                Some((
                    id.clone(),
                    format!(
                        "{} · {kind}",
                        c.sketch_fields
                            .name
                            .as_str()
                            .or(c.operation.as_deref())
                            .unwrap_or("subtract")
                    ),
                    c.on != Some(false),
                ))
            })
            .collect();
        labels.insert(row.owner.clone(), items);
    }
    Ok(labels)
}

pub(crate) fn finish_migration(scene: &Obj<'_>) -> PyResult<()> {
    if let Some(mut t) = current(scene.py(), root(scene)?) {
        let dirty = std::mem::take(&mut t.pending).into_iter().collect();
        run(scene, &mut t, dirty)?;
        put(scene, t)?;
    }
    Ok(())
}

#[pyfunction]
fn live_cuts<'p>(scene: &Obj<'p>, owner: &str) -> PyResult<Obj<'p>> {
    let t = current(scene.py(), root(scene)?).unwrap_or_default();
    let cuts: Vec<_> = t
        .owners
        .get(owner)
        .and_then(|uid| t.rows.get(uid))
        .into_iter()
        .flat_map(|r| &r.cuts)
        .filter_map(|id| t.rows.get(id))
        .collect();
    to_py(scene.py(), &cuts)
}

pub(crate) fn change_interaction<'p>(
    history: &Obj<'p>,
    junction: &str,
    detail: &str,
) -> PyResult<Bound<'p, PyDict>> {
    let scene = history.getattr("scene")?;
    let t = current(scene.py(), root(&scene)?).unwrap_or_default();
    let mut row = t
        .rows
        .get(junction)
        .map(|r| (**r).clone())
        .ok_or_else(|| PyValueError::new_err("Missing interaction"))?;
    let previous = junction::detail(&t, &row)?;
    let next = presets::lookup(&t, detail)
        .ok_or_else(|| PyValueError::new_err("Missing interaction template"))?;
    let names = |p: &presets::Preset| {
        junction::hosting::hosted_roles(p)
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
            .ok_or_else(|| PyValueError::new_err("Choose a hosted interaction"))
    };
    let (a, b) = names(&previous)?;
    let (c, d) = names(&next)?;
    row.joint.roles =
        serde_json::json!({c:row.joint.roles[a].clone(),d:row.joint.roles[b].clone()});
    row.joint.detail = serde_json::json!({"uid":detail});
    row.joint.overrides = serde_json::Value::Null;
    edit(history, Edit::Set(vec![row], vec![]))
}
#[pyfunction]
fn interaction_pieces<'p>(
    history: &Obj<'p>,
    junction: String,
    member: String,
    choice: &str,
) -> PyResult<Bound<'p, PyDict>> {
    if !matches!(choice, "keep" | "split") {
        return Err(PyValueError::new_err("Choose how to keep the pieces"));
    }
    let scene = history.getattr("scene")?;
    let t = current(scene.py(), root(&scene)?).unwrap_or_default();
    let mut row = t
        .rows
        .get(&junction)
        .filter(|r| !r.joint.takes.is_null())
        .map(|r| (**r).clone())
        .ok_or_else(|| PyValueError::new_err("Missing interaction"))?;
    if !row
        .joint
        .contents
        .as_array()
        .into_iter()
        .flatten()
        .any(|c| c["on"] == member && c["pieces"].as_u64().unwrap_or(0) > 1)
    {
        return Err(PyValueError::new_err(
            "That member no longer has separate pieces",
        ));
    }
    row.joint.local["pieces"][member] = serde_json::json!(choice);
    edit(history, Edit::Set(vec![row], vec![]))
}
#[pyfunction]
#[pyo3(signature=(history,fill,host,detail=None))]
fn interaction_default<'p>(
    history: &Obj<'p>,
    fill: String,
    host: String,
    detail: Option<String>,
) -> PyResult<Bound<'p, PyDict>> {
    edit(history, Edit::InteractionDefault(fill, host, detail))
}

/// Unanswered decisions in this document, queried once per window edit.
#[pyfunction]
fn interaction_questions(scene: &Obj<'_>) -> PyResult<Vec<(String,String,String,u64)>> {
    let mut out = Vec::new();
    if !scene.hasattr("_root")? {return Ok(out);}
    if let Some(t) = current(scene.py(),root(scene)?) {
        for id in &t.interactions {
            let row = &t.rows[id];
            let mut seen = HashSet::new();
            for c in row.joint.contents.as_array().into_iter().flatten() {
                let (Some(member),Some(n)) = (c["on"].as_str(),c["pieces"].as_u64().filter(|n|*n>1)) else {continue};
                if row.joint.local["pieces"][member].is_null() && seen.insert(member) {
                    let name = group(scene.py(),&t,member).map(|g|g.getattr("name")?.extract::<String>()).transpose()?.unwrap_or_else(||member.into());
                    out.push((id.clone(),member.to_owned(),name,n));
                }
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Apply an existing model template with per-use parameters in one history step.
#[pyfunction]
#[pyo3(signature=(history, template, roles, values=None))]
fn template_apply<'p>(history: &Obj<'p>, template: String, roles: &Obj<'p>, values: Option<&Obj<'p>>) -> PyResult<Bound<'p, PyDict>> {
    let uid = eid::new_uid();
    let roles: serde_json::Map<String, serde_json::Value> = json(roles)?;
    let overrides: serde_json::Map<String, serde_json::Value> = values.map(json).transpose()?.unwrap_or_default();
    let row = serde_json::from_value(serde_json::json!({"uid":uid,"kind":"junction",
        "detail":{"uid":template},"roles":roles,"overrides":overrides}))
        .map_err(|e| PyValueError::new_err(e.to_string()))?;
    let reply = edit(history, Edit::Set(vec![row], vec![]))?;
    reply.set_item("uid", uid)?;
    Ok(reply)
}

/// Apply a detail to bound members: one binding map or a list (one step).
/// `definitions` are the detail and the presets it needs, embedded in the
/// same step when the model lacks them (a Library or pack detail). `force`:
/// outside its rule (the tool's Alt-click). `along`: `{"end": "start"|"end"|
/// "both"}` applies it to every copy of the Repeat the binding's member
/// belongs to.
#[pyfunction]
#[pyo3(signature=(history, detail, bindings, definitions=None, force=false, along=None))]
fn junction_apply<'p>(
    history: &Obj<'p>,
    detail: String,
    bindings: &Obj<'p>,
    definitions: Option<&Obj<'p>>,
    force: bool,
    along: Option<&Obj<'p>>,
) -> PyResult<Bound<'p, PyDict>> {
    let roles: serde_json::Value = json(bindings)?;
    if let Some(along) = along.filter(|a| !a.is_none()) {
        let mut along: serde_json::Value = json(along)?;
        if along["repeat"].is_null() {
            let scene = history.getattr("scene")?;
            let t = current(scene.py(), root(&scene)?).unwrap_or_default();
            along["repeat"] = serde_json::json!(junction::along_repeat(&scene, &t, &roles)
                .ok_or_else(|| PyValueError::new_err("Not a copy of a Repeat"))?);
        }
        let uid = eid::new_uid();
        let row: Row = serde_json::from_value(serde_json::json!({"kind":"junction","uid":uid,"detail":{"uid":detail},"along":along}))
            .map_err(|e| PyValueError::new_err(e.to_string()))?;
        let definitions: Vec<presets::Preset> = match definitions {
            Some(d) if !d.is_none() => json(d)?,
            _ => Vec::new(),
        };
        let reply = edit(history, Edit::Set(vec![row], definitions))?;
        reply.set_item("uid", uid)?;
        return Ok(reply);
    }
    // One use, or several applied in one History step (a review's Enter).
    let many = roles.is_array();
    let uses: Vec<serde_json::Value> = match roles {
        serde_json::Value::Array(list) => list,
        one => vec![one],
    };
    if uses.is_empty() {
        return Err(PyValueError::new_err("Expected junction bindings"));
    }
    let uids: Vec<String> = uses.iter().map(|_| eid::new_uid()).collect();
    let rows = uses
        .into_iter()
        .zip(&uids)
        .map(|(roles, uid)| {
            let mut row = serde_json::json!({"kind":"junction","uid":uid,"detail":{"uid":detail},"roles":roles});
            if force {
                row["local"] = serde_json::json!({"forced": true});
            }
            serde_json::from_value::<Row>(row).map_err(|e| PyValueError::new_err(e.to_string()))
        })
        .collect::<PyResult<Vec<_>>>()?;
    // The detail and the presets it needs, embedded in the same step when
    // the model lacks them (a Library or pack detail).
    let definitions: Vec<presets::Preset> = match definitions {
        Some(d) if !d.is_none() => json(d)?,
        _ => Vec::new(),
    };
    let reply = edit(history, Edit::Set(rows, definitions))?;
    if many {
        reply.set_item("uids", uids)?;
    } else {
        reply.set_item("uid", &uids[0])?;
    }
    Ok(reply)
}
/// Skip a meeting for a detail (remembered, undoable), or un-skip it.
#[pyfunction]
#[pyo3(signature=(history, detail, meeting, skip=true))]
fn junction_skip<'p>(history: &Obj<'p>, detail: String, meeting: &Obj<'p>, skip: bool) -> PyResult<Bound<'p, PyDict>> {
    let keys: Vec<String> = match meeting.extract::<String>() {
        Ok(one) => vec![one],
        Err(_) => meeting.extract()?,
    };
    if keys.is_empty() {
        return Err(PyValueError::new_err("Expected meeting keys"));
    }
    edit(history, Edit::Skip(detail, keys, skip))
}
/// Follow a detail: matching meetings that appear are listed on it.
#[pyfunction]
#[pyo3(signature=(history, detail, on=true))]
fn junction_follow<'p>(history: &Obj<'p>, detail: String, on: bool) -> PyResult<Bound<'p, PyDict>> {
    edit(history, Edit::Follow(detail, on))
}
#[pyfunction]
fn junction_set<'p>(history: &Obj<'p>, row: &Obj<'p>) -> PyResult<Bound<'p, PyDict>> {
    let copy = row.call_method0("copy")?;
    copy.set_item("kind", "junction")?;
    if !copy.contains("uid")? {
        let uid = match (copy.get_item("parent"), copy.get_item("key")) {
            (Ok(parent), Ok(key)) => {
                junction::id(&parent.extract::<String>()?, &key.extract::<String>()?)
            }
            _ => eid::new_uid(),
        };
        copy.set_item("uid", uid)?;
    }
    let reply = live_set(history, &copy)?;
    reply.set_item("uid", copy.get_item("uid")?)?;
    Ok(reply)
}
#[pyfunction]
#[pyo3(signature=(history,uid,deep=false))]
fn junction_release<'p>(history: &Obj<'p>, uid: String, deep: bool) -> PyResult<Bound<'p, PyDict>> {
    let scene = history.getattr("scene")?;
    if current(scene.py(), root(&scene)?).is_none_or(|t| !t.junctions.contains(&uid)) {
        return Err(PyValueError::new_err("Unknown junction"));
    }
    if deep {
        edit(history, Edit::ReleaseTree(uid))
    } else {
        live_release(history, uid)
    }
}
/// Capture the items at a meeting as a detail and its first use, one
/// History step (docs/junctions.md §5). `seed`: a cut row, a part or a
/// junction uid, or the two member placements.
#[pyfunction]
#[pyo3(signature=(history, seed, options=None))]
fn junction_capture<'p>(history: &Obj<'p>, seed: &Obj<'p>, options: Option<&Obj<'p>>) -> PyResult<Bound<'p, PyDict>> {
    let seed: serde_json::Value = json(seed)?;
    let options = match options {
        Some(o) if !o.is_none() => json(o)?,
        _ => serde_json::json!({}),
    };
    let scene = history.getattr("scene")?;
    let reply = edit(history, Edit::Capture(seed, options))?;
    if let Some(v) = scene.getattr_opt("_junction_captured")?.filter(|v| !v.is_none()) {
        reply.set_item("uid", v.get_item(0)?)?;
        reply.set_item("detail", v.get_item(1)?)?;
        scene.setattr("_junction_captured", scene.py().None())?;
    }
    Ok(reply)
}
/// What capture would gather and save, without writing anything: the
/// popover's data (members, Includes, parameters, rule, similar count).
#[pyfunction]
#[pyo3(signature=(scene, seed, options=None))]
fn junction_capture_preview<'p>(scene: &Obj<'p>, seed: &Obj<'p>, options: Option<&Obj<'p>>) -> PyResult<Obj<'p>> {
    let seed: serde_json::Value = json(seed)?;
    let opts: junction::capture::Options = match options {
        Some(o) if !o.is_none() => json(o)?,
        _ => Default::default(),
    };
    let t = current(scene.py(), root(scene)?).unwrap_or_default();
    let d = junction::capture::draft(scene, &t, &seed, &opts)?;
    to_py(scene.py(), &d)
}
/// Meetings where two or more items no junction owns follow the members:
/// where the capture chip is offered.
#[pyfunction]
fn junction_capture_offers<'p>(scene: &Obj<'p>) -> PyResult<Obj<'p>> {
    let t = current(scene.py(), root(scene)?).unwrap_or_default();
    let offers: Vec<_> = junction::capture::offers(scene, &t)?
        .into_iter()
        .map(|(m, items)| serde_json::json!({"key": m.key, "at": m.at, "label": m.label, "members": m.members, "items": items}))
        .collect();
    to_py(scene.py(), &offers)
}
/// The junction record for the inspector (`uid`: the row or its assembly).
#[pyfunction]
fn junction_record<'p>(scene: &Obj<'p>, uid: &str) -> PyResult<Obj<'p>> {
    let row = current(scene.py(), root(scene)?)
        .and_then(|t| t.rows.get(uid).map(|r| r.uid.clone()).or_else(|| t.owners.get(uid).cloned()));
    if let Some(row) = row {
        file::verify(scene, None, Some(&row))?;
    }
    let t = current(scene.py(), root(scene)?).unwrap_or_default();
    let v = junction::capture::record_of(scene, &t, uid)?;
    to_py(scene.py(), &v)
}
/// Upgrade to detail: this use's overrides become the detail's values (a
/// revision every use follows); the use then has none (§6.1).
#[pyfunction]
fn junction_upgrade<'p>(history: &Obj<'p>, uid: String) -> PyResult<Bound<'p, PyDict>> {
    edit(history, Edit::Upgrade(uid))
}
/// Adopt cut rows or parts into a junction (a cut dragged onto it, or what
/// was made inside it): this use only (`detail=False`), or its detail.
#[pyfunction]
#[pyo3(signature=(history, junction, rows, detail=false))]
fn junction_adopt<'p>(history: &Obj<'p>, junction: String, rows: Vec<String>, detail: bool) -> PyResult<Bound<'p, PyDict>> {
    if rows.is_empty() {
        return Err(PyValueError::new_err("Nothing to adopt"));
    }
    edit(history, Edit::Adopt(junction, rows, detail))
}
#[pyfunction]
fn junction_frames<'p>(scene: &Obj<'p>, uid: &str) -> PyResult<Obj<'p>> {
    let t = current(scene.py(), root(scene)?).unwrap_or_default();
    let row = t
        .rows
        .get(uid)
        .filter(|r| r.kind == "junction")
        .ok_or_else(|| PyValueError::new_err("Unknown junction"))?;
    to_py(scene.py(), &row.frames)
}
