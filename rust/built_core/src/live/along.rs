// SPDX-License-Identifier: GPL-3.0-or-later
//! Paths along a run of members (docs/general-base.md, Slab and Footing
//! along walls). A run is members laid end to end: walls drawn one after
//! the other, open or closed into a ring. The path is their axis lines,
//! each moved in plan to one of the member's faces (inner, outer or
//! centre), with a corner where consecutive lines meet. A slab takes the
//! polygon as its outline (within, under or to the middle of its walls), a
//! strip footing as its path, mitred at the corners.
//!
//! The run is resolved again before each evaluation, so moving or
//! re-drawing a wall moves the slab's edge or the footing with it, in the
//! same History step. The members are references of the path
//! (`Path::references`): the row depends on their stock and their frames.
use super::*;
use glam::DVec2;

/// One member's line in plan: its axis moved onto its section's centre,
/// half its thickness, the height of its underside and of its top.
#[derive(Clone, Copy, Debug)]
pub(super) struct Line {
    pub a: DVec2,
    pub b: DVec2,
    pub half: f64,
    pub z: f64,
    pub top: f64,
}

/// A member's line, from what it offers something placed against it.
fn line_of(host: &serde_json::Value) -> Option<Line> {
    let pts: Vec<[f64; 3]> = serde_json::from_value(host["points"].clone()).ok()?;
    let centre: [f64; 3] = serde_json::from_value(host["centre"].clone()).ok()?;
    let up: [f64; 3] = serde_json::from_value(host["y"].clone()).unwrap_or([0., 0., 1.]);
    let (first, last) = (DVec3::from(*pts.first()?), DVec3::from(*pts.last()?));
    let c = DVec2::new(centre[0], centre[1]);
    let width = host["dims"]["width"].as_f64()? / 1000.;
    let rise = up[2].abs() * host["dims"]["height"].as_f64().unwrap_or(0.) / 2000.;
    Some(Line {
        a: first.truncate() + c,
        b: last.truncate() + c,
        half: width / 2.,
        z: first.z.min(last.z) + centre[2] - rise,
        top: first.z.max(last.z) + centre[2] + rise,
    })
}

/// The convex hull of points in plan, anticlockwise.
fn hull(mut pts: Vec<DVec2>) -> Vec<DVec2> {
    pts.sort_by(|p, q| p.x.total_cmp(&q.x).then(p.y.total_cmp(&q.y)));
    pts.dedup_by(|p, q| p.distance(*q) < 1e-9);
    if pts.len() < 3 {
        return pts;
    }
    let mut out: Vec<DVec2> = Vec::with_capacity(pts.len() * 2);
    for pass in 0..2 {
        let start = out.len();
        let it: Box<dyn Iterator<Item = &DVec2>> = if pass == 0 { Box::new(pts.iter()) } else { Box::new(pts.iter().rev()) };
        for &p in it {
            while out.len() >= start + 2 && cross(out[out.len() - 1] - out[out.len() - 2], p - out[out.len() - 2]) <= 1e-12 {
                out.pop();
            }
            out.push(p);
        }
        out.pop();
    }
    out
}

/// The polygon over members in plan: a ring's outer faces, else the hull
/// of their footprints (a deck over two beams, boards over joists).
pub(super) fn over(lines: &[Line], closed: bool) -> Vec<DVec2> {
    if closed && lines.len() >= 3 {
        return corners(lines, true, "outer", 0.);
    }
    let mut pts = Vec::with_capacity(lines.len() * 4);
    for l in lines {
        let n = (l.b - l.a).normalize_or_zero().perp() * l.half;
        pts.extend([l.a + n, l.a - n, l.b + n, l.b - n]);
    }
    hull(pts)
}

fn cross(a: DVec2, b: DVec2) -> f64 {
    a.perp_dot(b)
}

/// Where two lines (point, direction) meet; None when parallel.
fn meet(p: DVec2, d: DVec2, q: DVec2, e: DVec2) -> Option<DVec2> {
    let den = cross(d, e);
    if den.abs() < 1e-9 * d.length() * e.length() {
        return None;
    }
    Some(p + d * (cross(q - p, e) / den))
}

/// Orient the lines head to tail in run order: each starts at the end
/// nearest the previous line.
pub(super) fn chain(lines: &mut [Line]) {
    if lines.len() >= 2 {
        let near = |p: DVec2, l: &Line| p.distance(l.a).min(p.distance(l.b));
        if near(lines[0].a, &lines[1]) < near(lines[0].b, &lines[1]) {
            let l = &mut lines[0];
            std::mem::swap(&mut l.a, &mut l.b);
        }
    }
    for i in 1..lines.len() {
        let end = lines[i - 1].b;
        if lines[i].b.distance(end) < lines[i].a.distance(end) {
            let l = &mut lines[i];
            std::mem::swap(&mut l.a, &mut l.b);
        }
    }
}

/// +1 when the run turns left (its inside is on the left), else -1.
fn turn(lines: &[Line]) -> f64 {
    let mut area = 0.;
    let pts: Vec<DVec2> = lines.iter().map(|l| l.a).chain(lines.last().map(|l| l.b)).collect();
    for i in 0..pts.len() {
        area += cross(pts[i], pts[(i + 1) % pts.len()]);
    }
    if area < 0. { -1. } else { 1. }
}

/// The polygon of a run at a face: one corner per line start (and the last
/// line's end when open), in plan.
pub(super) fn corners(lines: &[Line], closed: bool, face: &str, offset_mm: f64) -> Vec<DVec2> {
    let n = lines.len();
    if n == 0 {
        return Vec::new();
    }
    let side = turn(lines);
    let moved: Vec<(DVec2, DVec2)> = lines
        .iter()
        .map(|l| {
            let d = (l.b - l.a).normalize_or_zero();
            let left = d.perp();
            let towards_inside = left * side;
            let shift = match face {
                "inner" => l.half,
                "outer" => -l.half,
                _ => 0.,
            } - offset_mm / 1000.;
            (l.a + towards_inside * shift, l.b + towards_inside * shift)
        })
        .collect();
    let corner = |i: usize, j: usize| -> DVec2 {
        let ((p, p2), (q, q2)) = (moved[i], moved[j]);
        // Collinear neighbours (a wall drawn in two goes): the shared end.
        meet(p, p2 - p, q, q2 - q).unwrap_or((p2 + q) / 2.)
    };
    let mut out = Vec::with_capacity(n + 1);
    if closed && n >= 3 {
        for i in 0..n {
            out.push(corner((i + n - 1) % n, i));
        }
    } else {
        out.push(moved[0].0);
        for i in 1..n {
            out.push(corner(i - 1, i));
        }
        out.push(moved[n - 1].1);
    }
    out
}

/// A run member's placement: its row's owner, or the member of the
/// Repeat's copy it names (a deck over a repeated bay).
fn member_placement(t: &LiveTable, r: &Reference) -> Option<String> {
    match r {
        Reference::Axis { sweep, .. } => Some(t.rows.get(sweep)?.owner.clone()),
        Reference::Copy { repeat, copy, part, of } if matches!(**of, Reference::Axis { .. }) => {
            repeat::copies::member(t, repeat, *copy, part).ok()
        }
        _ => None,
    }
}

/// The lines of `members` from the table being evaluated; None when one
/// no longer resolves.
fn lines_in(scene: &Obj<'_>, t: &LiveTable, members: &[Reference]) -> PyResult<Option<Vec<Line>>> {
    let mut out = Vec::with_capacity(members.len());
    for m in members {
        let Some(owner) = member_placement(t, m) else { return Ok(None) };
        let Some(line) = line_of(&fit::host_in(scene, t, &owner)?) else { return Ok(None) };
        out.push(line);
    }
    chain(&mut out);
    Ok(Some(out))
}

fn member_uids(along: &sweep::Along) -> Vec<String> {
    along
        .members
        .iter()
        .filter_map(|r| match r {
            Reference::Axis { sweep, .. } => Some(sweep.clone()),
            _ => None,
        })
        .collect()
}

/// The underside of the extrusions (slabs) the run stands on: those whose
/// top is at `z` and under every member's middle; else `z`. Stacked slabs
/// are followed down. Also the slabs it went under, as row uids.
fn under_slabs(scene: &Obj<'_>, t: &LiveTable, uid: &str, lines: &[Line], mut z: f64) -> PyResult<(f64, Vec<String>)> {
    let py = scene.py();
    let mut boxes = Vec::new();
    for r in t.rows.values() {
        let is_slab = r.uid != uid && r.kind == "sweep" && r.sweep.as_deref().is_some_and(|s| s.path.depth.is_some());
        if !is_slab {
            continue;
        }
        let Some(g) = group(py, t, &r.owner) else { continue };
        let arrays = py.import("built_core.geometry_arrays")?.call_method1("world_arrays", (&g, py.None()))?;
        let a = py.import("built_core.geometry_arrays")?.call_method1("merged", (arrays,))?;
        let pos = a.getattr("pos")?;
        if pos.len()? == 0 {
            continue;
        }
        let lo: [f64; 3] = pos.call_method1("min", (0,))?.call_method0("tolist")?.extract()?;
        let hi: [f64; 3] = pos.call_method1("max", (0,))?.call_method0("tolist")?.extract()?;
        boxes.push((DVec3::from(lo), DVec3::from(hi), r.uid.clone()));
    }
    let mut under = Vec::new();
    for _ in 0..boxes.len() {
        let below = boxes.iter().find(|(lo, hi, _)| {
            (hi.z - z).abs() < 1e-4
                && lines.iter().all(|l| {
                    let m = (l.a + l.b) / 2.;
                    m.x >= lo.x - l.half && m.x <= hi.x + l.half && m.y >= lo.y - l.half && m.y <= hi.y + l.half
                })
        });
        match below {
            Some((lo, _, slab)) if lo.z < z - 1e-9 => {
                z = lo.z;
                under.push(slab.clone());
            }
            _ => break,
        }
    }
    Ok((z, under))
}

/// The section frame an extrusion's direction gives (live/sweep.rs).
fn section_frame(dir: DVec3) -> (DVec3, DVec3) {
    let across = DVec3::Z.cross(dir).try_normalize().unwrap_or(DVec3::X);
    (across, dir.cross(across))
}

/// Follow source can replace a hand outline only when the run resolves.
pub(super) fn available(scene: &Obj<'_>, t: &LiveTable, along: &sweep::Along) -> PyResult<bool> {
    Ok(lines_in(scene, t, &along.members)?.is_some_and(|lines| !lines.is_empty()))
}

/// Resolve `uid`'s path along its members and write it into the row (and
/// an extrusion's outline into its sketch) before it is evaluated. A
/// member that is gone or does not resolve leaves the element as it was.
pub(super) fn apply(scene: &Obj<'_>, t: &mut LiveTable, uid: &str) -> PyResult<()> {
    let Some(row) = t.rows.get(uid) else { return Ok(()) };
    let Some(spec) = row.sweep.as_deref() else { return Ok(()) };
    let Some(along) = spec.path.along.clone() else { return Ok(()) };
    let Some(lines) = lines_in(scene, t, &along.members)?.filter(|lines| !lines.is_empty()) else {
        driven::lost(t, uid, "outline");
        return Ok(());
    };
    let mut z = lines.iter().map(|l| l.z).fold(f64::INFINITY, f64::min);
    let on_top = along.face == "over";
    if on_top {
        z = lines.iter().map(|l| l.top).fold(f64::NEG_INFINITY, f64::max);
    }
    let mut under = Vec::new();
    if spec.path.depth.is_none() && !on_top {
        // A footing goes under what the walls stand on (a slab), not into it.
        (z, under) = under_slabs(scene, t, uid, &lines, z)?;
    }
    let plan = if on_top { over(&lines, along.closed) } else { corners(&lines, along.closed, &along.face, along.offset) };
    let world: Vec<DVec3> = plan.iter().map(|p| p.extend(z)).collect();
    // The frame the row's points are written in: the member's own in
    // definition space, else its parent's.
    let Some(&k) = t.groups.get(&row.owner) else { return Ok(()) };
    let frame = if spec.path.definition_space {
        reference::frame(k)
    } else {
        let local = {
            let d = doc::lock();
            match d.node(k).map(|n| &n.data) {
                Some(Data::Placement(p)) => p.xform.as_ref().map(|x| DMat4::from_cols_array(&x.doubles())).unwrap_or(DMat4::IDENTITY),
                _ => DMat4::IDENTITY,
            }
        };
        reference::frame(k) * local.inverse()
    };
    let inverse = frame.inverse();
    let local: Vec<[f64; 3]> = world.iter().map(|p| inverse.transform_point3(*p).to_array()).collect();
    let mut next = spec.clone();
    let mut outline = None;
    if row.manual.contains_key("outline") {
        // Keep the plan in its authored frame. Elevation remains a separate input.
        for point in &mut next.path.points {
            let mut world = frame.transform_point3((*point).into());
            world.z = z;
            *point = inverse.transform_point3(world).to_array();
        }
    } else if spec.path.depth.is_some() {
        // An extrusion: the polygon is its outline, from its first corner
        // in the section frame of its direction.
        let dir = spec.path.dir.map(DVec3::from).or_else(|| Some(-DVec3::Z)).and_then(|d| d.try_normalize());
        let Some(dir) = dir else { return Ok(()) };
        let (across, up) = section_frame(dir);
        let origin = DVec3::from(local[0]);
        let ring = &local[..];
        let xy = |p: &[f64; 3]| {
            let v = DVec3::from(*p) - origin;
            [v.dot(across) * 1000., v.dot(up) * 1000.]
        };
        let curves: Vec<serde_json::Value> = (0..ring.len())
            .map(|i| serde_json::json!({"id": i + 1, "kind": "line", "a": xy(&ring[i]), "b": xy(&ring[(i + 1) % ring.len()])}))
            .collect();
        next.path.points = vec![local[0]];
        outline = Some(curves);
    } else {
        next.path.points = local;
        next.path.closed = along.closed && lines.len() >= 3;
        next.path.ends = None;
    }
    let moved = |a: &[[f64; 3]], b: &[[f64; 3]]| a.len() != b.len() || a.iter().zip(b).any(|(p, q)| DVec3::from(*p).distance(DVec3::from(*q)) > 1e-9);
    // The slabs it goes under are its inputs from now on: editing one
    // re-evaluates it in the same step.
    let under: Vec<Reference> = under
        .iter()
        .filter_map(|s| serde_json::from_value(serde_json::json!({"sweep": s, "at": "start"})).ok())
        .collect();
    let mut changed = moved(&next.path.points, &spec.path.points) || next.path.closed != spec.path.closed;
    if let Some(a) = next.path.along.as_mut() {
        if a.under != under {
            a.under = under.clone();
            changed = true;
        }
    }
    if let (Some(curves), Some(sketch)) = (&outline, spec.profile.sketch.clone()) {
        if let Some(s) = t.rows.get(&sketch) {
            if s.curves.as_ref() != Some(&serde_json::json!(curves)) {
                let s = Arc::make_mut(t.rows.get_mut(&sketch).unwrap());
                s.curves = Some(serde_json::json!(curves));
            }
        }
    }
    if changed {
        Arc::make_mut(t.rows.get_mut(uid).unwrap()).sweep = Some(Box::new(next));
        for r in &under {
            if let Reference::Axis { sweep, .. } = r {
                t.users.entry(Key::Stock(sweep.clone())).or_default().insert(uid.to_owned());
            }
        }
    }
    Ok(())
}

/// What a run is made of: walls, or members of one class (beams,
/// joists, purlins); None for what is not a linear member.
fn run_kind(t: &LiveTable, r: &Row, placed: Option<&str>) -> Option<String> {
    if !kind::linear(r) {
        return None;
    }
    if kind::is_wall_as(t, r, placed) {
        return Some("wall".into());
    }
    kind::class_of(t, r, placed)
}

/// The plural a run's members are called by in the chip.
pub(crate) fn noun(kind: &str) -> &'static str {
    match kind {
        "wall" => "walls",
        "IfcBeam" => "beams",
        "IfcColumn" => "columns",
        "IfcSlab" => "slabs",
        "IfcRailing" => "railings",
        _ => "members",
    }
}

/// Every member of `kind` in the model with its line in plan (members
/// standing upright have none).
fn members_of(scene: &Obj<'_>, t: &LiveTable, kind: &str) -> Vec<(String, Line)> {
    let linear: Vec<&Row> = t.rows.values().filter(|r| kind::linear(r)).map(|r| &**r).collect();
    let classes = kind::placement_classes(t, linear.iter().map(|r| r.owner.as_str()));
    linear
        .into_iter()
        .filter(|r| run_kind(t, r, classes.get(&r.owner).map(String::as_str)).as_deref() == Some(kind))
        .filter_map(|r| Some((r.uid.clone(), line_of(&fit::host_in(scene, t, &r.owner).ok()?)?)))
        .filter(|(_, l)| l.a.distance(l.b) > 1e-6)
        .collect()
}

/// Every wall of the model and its line.
fn walls_of(scene: &Obj<'_>, t: &LiveTable) -> Vec<(String, Line)> {
    members_of(scene, t, "wall")
}

/// A run as a tool shows it: its members in order, whether it closes, the
/// three faces' polygons (world corners at the walls' base) and the
/// presets already placed along it.
fn run_json(t: &LiveTable, walls: &[(String, Line)], ids: &[String], closed: bool) -> serde_json::Value {
    let mut lines: Vec<Line> = ids.iter().filter_map(|id| walls.iter().find(|(u, _)| u == id).map(|w| w.1)).collect();
    chain(&mut lines);
    let z = lines.iter().map(|l| l.z).fold(f64::INFINITY, f64::min);
    let top = lines.iter().map(|l| l.top).fold(f64::NEG_INFINITY, f64::max);
    let mut faces: serde_json::Map<String, serde_json::Value> = ["inner", "outer", "centre"]
        .iter()
        .map(|f| (f.to_string(), serde_json::json!(corners(&lines, closed, f, 0.).iter().map(|p| [p.x, p.y, z]).collect::<Vec<_>>())))
        .collect();
    faces.insert("over".into(), serde_json::json!(over(&lines, closed).iter().map(|p| [p.x, p.y, top]).collect::<Vec<_>>()));
    let taken: Vec<String> = t
        .rows
        .values()
        .filter_map(|r| {
            let s = r.sweep.as_deref()?;
            let a = s.path.along.as_ref()?;
            member_uids(a).iter().any(|m| ids.contains(m)).then(|| s.preset_uid.clone().unwrap_or_default())
        })
        .collect();
    serde_json::json!({"members": ids, "closed": closed, "z": z, "top": top, "faces": faces, "taken": taken})
}

/// The run a member belongs to: members of its kind (walls, or beams of
/// one class) drawn end to end with it, in order, and whether they close
/// into a ring (`run_json`, with `kind` and its `noun`); None when the
/// placement is no linear member.
pub(crate) fn wall_run(scene: &Obj<'_>, owner: &str) -> PyResult<serde_json::Value> {
    let Some(t) = current(scene.py(), root(scene)?) else { return Ok(serde_json::Value::Null) };
    let Some(start) = t.owners.get(owner).cloned() else { return Ok(serde_json::Value::Null) };
    let Some(row) = t.rows.get(&start) else { return Ok(serde_json::Value::Null) };
    let placed = kind::placement_classes(&t, [owner]);
    let Some(k) = run_kind(&t, row, placed.get(owner).map(String::as_str)) else { return Ok(serde_json::Value::Null) };
    let members = members_of(scene, &t, &k);
    if !members.iter().any(|(u, _)| u == &start) {
        return Ok(serde_json::Value::Null);
    }
    let (ids, closed) = run_from(&members, &start);
    let mut run = run_json(&t, &members, &ids, closed);
    run["kind"] = serde_json::json!(k);
    run["noun"] = serde_json::json!(noun(&k));
    Ok(run)
}

/// Members picked one by one (a deck over two beams): their lines, the
/// polygon over them at their top (`faces.over`), as `run_json` gives it.
pub(crate) fn over_members(scene: &Obj<'_>, owners: &[String]) -> PyResult<serde_json::Value> {
    let Some(t) = current(scene.py(), root(scene)?) else { return Ok(serde_json::Value::Null) };
    let placed = kind::placement_classes(&t, owners.iter().map(String::as_str));
    let mut found: Vec<(String, Line)> = Vec::new();
    let mut refs = Vec::new();
    let mut kinds = Vec::new();
    for owner in owners {
        // A member of a Repeat's copy: its source's row, bound to the copy.
        let copy = if t.owners.contains_key(owner) { None } else { repeat::copies::address(&t, owner) };
        let source = match &copy {
            Some(a) => repeat::copies::source_member(&t, &a.repeat, &a.part),
            None => Some(owner.clone()),
        };
        let Some(row) = source.and_then(|s| t.owners.get(&s)).and_then(|u| t.rows.get(u)) else { continue };
        let Some(k) = run_kind(&t, row, placed.get(owner).map(String::as_str)) else { continue };
        let Some(line) = line_of(&fit::host_in(scene, &t, owner)?) else { continue };
        let (key, reference) = match copy {
            Some(a) => (
                owner.clone(),
                serde_json::json!({"repeat": a.repeat, "copy": a.copy, "part": a.part, "of": {"sweep": row.uid, "at": "start"}}),
            ),
            None => (row.uid.clone(), serde_json::json!(row.uid)),
        };
        if found.iter().all(|(u, _)| u != &key) {
            found.push((key, line));
            refs.push(reference);
            kinds.push(k);
        }
    }
    if found.is_empty() {
        return Ok(serde_json::Value::Null);
    }
    let ids: Vec<String> = found.iter().map(|(u, _)| u.clone()).collect();
    let mut run = run_json(&t, &found, &ids, false);
    // A row uid, or a copy's reference to its source's (the tool binds each).
    run["members"] = serde_json::json!(refs);
    let k = if kinds.iter().all(|k| *k == kinds[0]) { kinds[0].clone() } else { String::new() };
    run["noun"] = serde_json::json!(noun(&k));
    run["kind"] = serde_json::json!(k);
    Ok(run)
}

/// The ring of walls whose inside holds `at` in plan (the smallest, for
/// rooms side by side): a slab clicked in the room fills it.
pub(crate) fn room_at(scene: &Obj<'_>, at: [f64; 3]) -> PyResult<serde_json::Value> {
    let Some(t) = current(scene.py(), root(scene)?) else { return Ok(serde_json::Value::Null) };
    let walls = walls_of(scene, &t);
    let p = DVec2::new(at[0], at[1]);
    let mut seen = HashSet::new();
    let mut best: Option<(f64, Vec<String>)> = None;
    for (uid, _) in &walls {
        if seen.contains(uid) {
            continue;
        }
        let (ids, closed) = run_from(&walls, uid);
        seen.extend(ids.iter().cloned());
        if !closed {
            continue;
        }
        let mut lines: Vec<Line> = ids.iter().filter_map(|id| walls.iter().find(|(u, _)| u == id).map(|w| w.1)).collect();
        chain(&mut lines);
        let ring = corners(&lines, true, "inner", 0.);
        let area = (0..ring.len()).map(|i| cross(ring[i], ring[(i + 1) % ring.len()])).sum::<f64>().abs() / 2.;
        if inside(&ring, p) && best.as_ref().is_none_or(|b| area < b.0) {
            best = Some((area, ids));
        }
    }
    Ok(best.map_or(serde_json::Value::Null, |(_, ids)| run_json(&t, &walls, &ids, true)))
}

/// The run of walls a wall belongs to, for scripts and tests (`wall_run`).
#[pyfunction]
pub(crate) fn live_wall_run<'p>(scene: &Obj<'p>, owner: &str) -> PyResult<Obj<'p>> {
    to_py(scene.py(), &wall_run(scene, owner)?)
}

/// The polygon over picked members, for scripts and tests (`over_members`).
#[pyfunction]
pub(crate) fn live_over_members<'p>(scene: &Obj<'p>, placements: Vec<String>) -> PyResult<Obj<'p>> {
    to_py(scene.py(), &over_members(scene, &placements)?)
}

/// The ring of walls around a point, for scripts and tests (`room_at`).
#[pyfunction]
pub(crate) fn live_room_at<'p>(scene: &Obj<'p>, at: [f64; 3]) -> PyResult<Obj<'p>> {
    to_py(scene.py(), &room_at(scene, at)?)
}

/// Even-odd point in polygon, in plan.
fn inside(ring: &[DVec2], p: DVec2) -> bool {
    let mut odd = false;
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y) {
            odd = !odd;
        }
    }
    odd
}

/// The walls end to end with `start`, in order along the run (walking
/// both ways from it), and whether the run closes. Ends meet when they lie
/// within one and a half of the thicker wall's half thickness.
pub(super) fn run_from(walls: &[(String, Line)], start: &str) -> (Vec<String>, bool) {
    let index: HashMap<&str, &Line> = walls.iter().map(|(u, l)| (u.as_str(), l)).collect();
    let Some(first) = index.get(start).copied() else { return (Vec::new(), false) };
    let touching = |p: DVec2, half: f64, used: &HashSet<String>| -> Option<(String, DVec2)> {
        walls
            .iter()
            .filter(|(u, _)| !used.contains(u))
            .filter_map(|(u, l)| {
                // Centre lines meeting at a corner end √2 half thicknesses apart.
                let reach = 1.5 * half.max(l.half).max(1e-3) + 1e-6;
                let (da, db) = (l.a.distance(p), l.b.distance(p));
                if da.min(db) > reach {
                    return None;
                }
                Some((da.min(db), u.clone(), if da <= db { l.b } else { l.a }))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, u, far)| (u, far))
    };
    let mut used: HashSet<String> = HashSet::from([start.to_owned()]);
    let mut forward = Vec::new();
    let mut at = first.b;
    let mut half = first.half;
    let mut closed = false;
    while let Some((u, far)) = touching(at, half, &used) {
        used.insert(u.clone());
        half = index[u.as_str()].half;
        forward.push(u);
        at = far;
        if at.distance(first.a) <= 1.5 * half.max(first.half) + 1e-6 && forward.len() >= 2 {
            closed = true;
            break;
        }
    }
    let mut backward = Vec::new();
    if !closed {
        let (mut at, mut half) = (first.a, first.half);
        while let Some((u, far)) = touching(at, half, &used) {
            used.insert(u.clone());
            half = index[u.as_str()].half;
            backward.push(u);
            at = far;
        }
    }
    backward.reverse();
    let mut ids = backward;
    ids.push(start.to_owned());
    ids.extend(forward);
    (ids, closed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall(a: [f64; 2], b: [f64; 2]) -> Line {
        Line { a: DVec2::from(a), b: DVec2::from(b), half: 0.1, z: 0., top: 2.7 }
    }

    #[test]
    fn over_two_parallel_members_is_the_hull_of_their_footprints_and_over_a_ring_its_outer_faces() {
        // Two beams 2.5 m apart, 100 mm wide: flange edge to flange edge.
        let beams = [Line { half: 0.05, ..wall([0., 0.], [0., 5.]) }, Line { half: 0.05, ..wall([2.5, 0.], [2.5, 5.]) }];
        let p = over(&beams, false);
        let (lo, hi) = p.iter().fold((DVec2::splat(f64::MAX), DVec2::splat(f64::MIN)), |(lo, hi), q| (lo.min(*q), hi.max(*q)));
        assert_eq!(p.len(), 4, "{p:?}");
        assert!((hi.x - lo.x - 2.6).abs() < 1e-9 && (hi.y - lo.y - 5.).abs() < 1e-9, "{p:?}");
        let mut ring = vec![wall([0., 0.], [0., 4.]), wall([0., 4.], [6., 4.]), wall([6., 4.], [6., 0.]), wall([6., 0.], [0., 0.])];
        chain(&mut ring);
        assert_eq!(over(&ring, true), corners(&ring, true, "outer", 0.));
    }

    #[test]
    fn a_ring_of_walls_gives_its_inner_outer_and_centre_polygons() {
        // A 6 × 4 m ring drawn clockwise, centre lines, 200 mm walls.
        let mut lines = vec![wall([0., 0.], [0., 4.]), wall([0., 4.], [6., 4.]), wall([6., 4.], [6., 0.]), wall([6., 0.], [0., 0.])];
        chain(&mut lines);
        let near = |p: DVec2, q: [f64; 2]| p.distance(DVec2::from(q)) < 1e-9;
        let inner = corners(&lines, true, "inner", 0.);
        assert_eq!(inner.len(), 4);
        assert!(near(inner[0], [0.1, 0.1]) && near(inner[2], [5.9, 3.9]), "{inner:?}");
        let outer = corners(&lines, true, "outer", 0.);
        assert!(near(outer[0], [-0.1, -0.1]) && near(outer[2], [6.1, 4.1]), "{outer:?}");
        let centre = corners(&lines, true, "centre", 0.);
        assert!(near(centre[1], [0., 4.]));
        // 150 mm past the outer face (a footing's toe).
        let past = corners(&lines, true, "outer", 150.);
        assert!(near(past[0], [-0.25, -0.25]), "{past:?}");
    }

    #[test]
    fn an_open_run_keeps_its_ends_and_meets_at_its_corners() {
        let mut lines = vec![wall([5., 0.], [0., 0.]), wall([0., 0.], [0., 3.]), wall([0., 3.], [0., 6.])];
        chain(&mut lines);
        let c = corners(&lines, false, "centre", 0.);
        assert_eq!(c.len(), 4);
        assert!(c[0].distance(DVec2::new(5., 0.)) < 1e-9 && c[3].distance(DVec2::new(0., 6.)) < 1e-9);
        // Collinear walls (one wall drawn in two goes) share their end.
        assert!(c[2].distance(DVec2::new(0., 3.)) < 1e-9, "{c:?}");
    }

    #[test]
    fn runs_are_found_end_to_end_in_order_and_closed_when_they_ring() {
        let w = |u: &str, a, b| (u.to_owned(), wall(a, b));
        let walls = vec![w("a", [0., 0.], [0., 4.]), w("c", [6., 4.], [6., 0.]), w("b", [0., 4.], [6., 4.]),
                         w("d", [6., 0.], [0., 0.]), w("x", [20., 0.], [25., 0.])];
        let (ids, closed) = run_from(&walls, "b");
        assert!(closed && ids.len() == 4, "{ids:?}");
        assert_eq!(ids[0], "b");
        let (ids, closed) = run_from(&walls[..3], "c");
        assert!(!closed);
        assert_eq!(ids, ["a", "b", "c"]);
        assert_eq!(run_from(&walls, "x"), (vec!["x".to_owned()], false));
    }
}
