// SPDX-License-Identifier: GPL-3.0-or-later
//! Junctions read member stock and own ordinary recipe rows.
use super::*;
mod fastener;
mod grid;
pub(super) mod hosting;
pub(super) mod walls;
pub(super) use grid::{attach_holes, detach_holes};
pub(super) mod along;
pub(super) mod capture;
pub(super) mod interaction;
mod parts;
mod seam;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
pub(super) type Frames = BTreeMap<String, [f64; 16]>;
fn err(s: impl ToString) -> PyErr {
    PyValueError::new_err(s.to_string())
}
#[derive(Default, Debug, Clone, Deserialize, Serialize)]
pub struct Fields {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meeting: Option<String>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub detail: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub roles: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub overrides: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub takes: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub params: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub reason: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub contents: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub bindings: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub local: Value,
    /// Applied along a Repeat (§2.8): `{"repeat", "end", "skips"}`; one
    /// child junction per copy and end.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub along: Value,
}
#[derive(Clone, Debug, Default)]
pub(super) struct Stock {
    pub path: Vec<[f64; 3]>,
    pub dims: expr::Values,
    pub layout: Option<repeat::Layout>,
    pub state: &'static str,
    section: Value,
    // Only interaction candidates need their pre-cut vertices. Cache them
    // for the lifetime of the evaluated stock (also shared across undo).
    vertices: std::sync::OnceLock<Arc<[DVec3]>>,
}
impl PartialEq for Stock {
    fn eq(&self, other:&Self) -> bool {
        self.path == other.path && self.dims == other.dims && self.layout == other.layout
            && self.state == other.state && self.section == other.section
    }
}
pub(super) fn stock(scene: &Obj<'_>, t: &LiveTable, r: &Row) -> PyResult<Stock> {
    let mut stock = Stock {
        state: "ok",
        ..Default::default()
    };
    if group(scene.py(), t, &r.owner).is_none() {
        stock.state = "ref_lost";
        return Ok(stock);
    }
    if r.kind == "repeat" {
        match repeat::layout(scene, t, r)? {
            Ok(layout) => {
                stock.path = std::iter::once(layout.base.w_axis.truncate().to_array())
                    .chain(
                        layout
                            .poses
                            .iter()
                            .map(|(_, _, m)| m.w_axis.truncate().to_array()),
                    )
                    .collect();
                stock.layout = Some(layout);
            }
            Err(s) => stock.state = s,
        }
    } else if let Some(s) = &r.sweep {
        stock.path = reference::sweep_path(scene, t, r, &s.path)?.unwrap_or_default();
        let mut profile = s.profile.clone();
        if let Some(id) = &profile.sketch {
            profile.drawing = t.rows.get(id).filter(|r| r.state == "ok").map(|r| json!(r));
        }
        stock.section = json!([profile, s.attachment, s.rotation, s.mirror, s.segments]);
        if let Ok(o) = profile.outline(s.segments) {
            let area: f64 = o
                .rings
                .iter()
                .map(|ring| {
                    ring.iter()
                        .zip(ring.iter().cycle().skip(1))
                        .map(|(a, b)| a.p.perp_dot(b.p))
                        .sum::<f64>()
                        * 0.5
                })
                .sum();
            stock.dims.insert("area".into(), area.abs());
            stock.dims.extend(
                [
                    ("width", o.width),
                    ("height", o.height),
                    ("thickness", o.width),
                    ("web", o.web),
                    ("flange", o.flange),
                    ("radius", o.radius),
                ]
                .map(|(k, v)| (k.into(), v)),
            );
            // The type's columns (h, b, tw, tf, kg/m; a door's leaf width):
            // role dimensions of every junction on the member.
            super::types::dims(&s.profile, &mut stock.dims);
        } else {
            stock.state = "invalid_profile"
        }
        if stock.path.len() < 2 {
            stock.state = "end_unresolved"
        }
    }
    stock.dims.insert(
        "length".into(),
        stock
            .path
            .windows(2)
            .map(|p| DVec3::from(p[0]).distance(p[1].into()) * 1000.)
            .sum(),
    );
    Ok(stock)
}
/// Return geometry before the member's cut list, in its definition coordinates.
pub(super) fn uncut_mesh<'p>(
    scene: &Obj<'p>,
    t: &LiveTable,
    uid: &str,
) -> PyResult<Option<Obj<'p>>> {
    let Some(member) = group(scene.py(), t, uid) else {
        return Ok(None);
    };
    let Some(row) = t.owners.get(uid).and_then(|id| t.rows.get(id)) else {
        return member.getattr("mesh").map(Some);
    };
    if row.kind == "cut_stack" {
        return cut::stack_source(scene, t, row);
    }
    let Some(spec) = row.sweep.as_deref() else {
        return member.getattr("mesh").map(Some);
    };
    let mut spec = spec.clone();
    if let Some(id) = &spec.profile.sketch {
        spec.profile.drawing = t.rows.get(id).map(|r| json!(r));
    }
    let Some(path) = reference::sweep_path(scene, t, row, &spec.path)? else {
        return Ok(None);
    };
    let mesh = scene.py().import("built_core.mesh")?.call_method0("Mesh")?;
    let store = mesh.getattr("_store")?.cast_into::<PyMeshStore>()?;
    if sweep::generate(&mut store.try_borrow_mut()?.inner, &spec, &path, &[]).is_err() {
        return Ok(None);
    }
    Ok(Some(mesh))
}
pub(super) fn id(uid: &str, key: &str) -> String {
    eid::derived_uid(&format!("built:junction:v1:{uid}:{key}"))
}
/// This use's entry for a content key, if it has one.
fn content<'a>(row: &'a Row, key: &str) -> Option<&'a Value> {
    row.joint.contents.as_array()?.iter().find(|c| c["key"] == key)
}
/// The row and placement uids of a content key: a captured item keeps its
/// own (§5); an item a later expansion creates derives them (§2.2).
pub(super) fn content_ids(row: &Row, key: &str) -> (String, String) {
    let entry = content(row, key);
    (
        entry
            .and_then(|c| c["row"].as_str().or_else(|| c["junction"].as_str()))
            .map(String::from)
            .unwrap_or_else(|| id(&row.uid, key)),
        entry
            .and_then(|c| c["placement"].as_str())
            .map(String::from)
            .unwrap_or_else(|| id(&row.uid, &format!("{key}:owner"))),
    )
}
fn pose(p: DVec3, z: DVec3, x: DVec3) -> Option<DMat4> {
    let z = z.try_normalize()?;
    let x = (x - z * x.dot(z))
        .try_normalize()
        .unwrap_or_else(|| z.any_orthonormal_vector());
    Some(DMat4::from_cols(
        x.extend(0.),
        z.cross(x).extend(0.),
        z.extend(0.),
        p.extend(1.),
    ))
}
pub(super) fn local_frame(t: &LiveTable, owner: &str, junction: &str, name: &str) -> Option<DMat4> {
    let j = t.rows.get(junction)?;
    Some(
        reference::frame(*t.groups.get(owner)?).inverse()
            * reference::frame(*t.groups.get(&j.owner)?)
            * DMat4::from_cols_array(j.frames.get(name)?),
    )
}
struct Role {
    pos: DVec3,
    axis: DVec3,
    across: DVec3,
    up: DVec3,
    dims: expr::Values,
    datums: BTreeMap<String, DVec3>,
    flats: Vec<(profile_faces::Face<String>, profile_faces::Flat)>,
    face: Option<(DVec3, DVec3)>,
}
fn placement(b: &Value) -> Option<&str> {
    b["placement"]
        .as_str()
        .or_else(|| b["placement"].as_array()?.last()?.as_str())
}
/// A role bound to a member of a Repeat's copy (§2.8, audit M16): the
/// Repeat, the copy's placement uid and the member's path in the source
/// (empty when the source is the member itself).
pub(super) fn station_of(b: &Value) -> Option<(String, String, Vec<String>)> {
    let station = b.get("station")?;
    let repeat = b["row"].as_str()?;
    let copy = match station {
        Value::String(s) if s.len() == 16 => s.clone(),
        s => repeat::copies::copy_uid(repeat, s.as_u64().or_else(|| s.as_str()?.parse().ok())?),
    };
    let part = b["part"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
        .unwrap_or_default();
    Some((repeat.to_owned(), copy, part))
}
/// How a member in a Repeat's source is bound: by its own row, as a copy
/// of an inner Repeat (a nested Repeat's copy), else by placement.
fn member_binding(t: &LiveTable, uid: &str) -> Value {
    if let Some(row) = t.owners.get(uid) {
        return json!({"placement": uid, "row": row});
    }
    match repeat::copies::address(t, uid) {
        Some(a) => {
            let copy = repeat::copies::copy_uid(&a.repeat, a.copy);
            let mut b = json!({"row": a.repeat, "station": copy});
            if !a.part.is_empty() {
                b["part"] = json!(a.part);
                b["placement"] = json!(uid);
            }
            b
        }
        None => json!({"placement": uid}),
    }
}
fn box_role(scene: &Obj<'_>, t: &LiveTable, j: &Row, b: &Value) -> PyResult<Option<Role>> {
    let Some(uid) = placement(b) else {
        return Ok(None);
    };
    let Some(mesh) = uncut_mesh(scene, t, uid)? else {
        return Ok(None);
    };
    let store = mesh.getattr("_store")?.cast_into::<PyMeshStore>()?;
    let borrow = store.try_borrow()?;
    let mesh = &borrow.inner;
    let mut lo = DVec3::splat(f64::INFINITY);
    let mut hi = -lo;
    for v in mesh.live_slots(Kind::Vertex) {
        let p = DVec3::from(
            mesh.state
                .frame
                .definition_point(*mesh.state.vpos.get(v as usize)),
        );
        lo = lo.min(p);
        hi = hi.max(p);
    }
    if !lo.is_finite() {
        return Ok(None);
    }
    let size = hi - lo;
    let mut axes = [0, 1, 2];
    axes.sort_by(|&a, &b| size[b].total_cmp(&size[a]));
    let [long, wide, thin] = axes;
    let m = reference::frame(t.groups[&j.owner]).inverse() * reference::frame(t.groups[uid]);
    let axis = |i: usize| m.transform_vector3([DVec3::X, DVec3::Y, DVec3::Z][i]);
    let dir = axis(long);
    let across = axis(wide);
    let up = axis(thin);
    let sign = if b["end"] == "start" { -1. } else { 1. };
    let pos = m.transform_point3((hi + lo) * 0.5) + sign * dir * size[long] * 0.5;
    let dims = expr::Values::from([
        ("length".into(), size[long] * dir.length() * 1000.),
        ("width".into(), size[wide] * across.length() * 1000.),
        ("height".into(), size[thin] * up.length() * 1000.),
        ("thickness".into(), size[thin] * up.length() * 1000.),
    ]);
    let half = across * size[wide] * 0.5;
    let rise = up * size[thin] * 0.5;
    let datums = BTreeMap::from([
        ("left".into(), -half),
        ("right".into(), half),
        ("top".into(), rise),
        ("bottom".into(), -rise),
        ("centre".into(), DVec3::ZERO),
    ]);
    Ok(Some(Role {
        pos,
        axis: sign * dir.normalize_or_zero(),
        across,
        up,
        dims,
        datums,
        flats: profile_faces::faces(
            "rectangle",
            size[wide] * 1000.,
            size[thin] * 1000.,
            0.,
            [0.; 2],
            0,
        )
        .map(|f| (f.with_name(f.name.to_owned()), f.flat(DVec3::ZERO, across * 0.001, up * 0.001)))
        .collect(),
        face: None,
    }))
}
fn role(scene: &Obj<'_>, t: &LiveTable, j: &Row, b: &Value) -> PyResult<Option<Role>> {
    let Some(r) = b["row"].as_str().and_then(|id| t.rows.get(id)) else {
        return box_role(scene, t, j, b);
    };
    if r.kind == "cut_stack" {
        return box_role(scene, t, j, b);
    }
    if matches!(r.state.as_str(), "stale" | "cycle") {
        return Ok(None);
    }
    let Some(k) = t.groups.get(&r.owner) else {
        return Ok(None);
    };
    let stock = match t.stock.get(&r.uid) {
        Some(s) => s.clone(),
        None => Arc::new(stock(scene, t, r)?),
    };
    if let Some(station) = b.get("station") {
        let Some(layout) = &stock.layout else {
            return Ok(None);
        };
        let Some(source) = r.source.as_deref() else {
            return Ok(None);
        };
        // The source's member (inside the source when it is a group): its
        // role, carried onto the copy.
        let part = station_of(b).map(|s| s.2).unwrap_or_default();
        let member = part.last().map_or(source, String::as_str);
        let mut binding = b.clone();
        let fields = binding.as_object_mut().unwrap();
        fields.remove("station");
        fields.remove("part");
        fields.remove("row");
        fields.extend(member_binding(t, member).as_object().cloned().unwrap_or_default());
        let Some(mut role) = role(scene, t, j, &binding)? else {
            return Ok(None);
        };
        let index = station.as_u64().or_else(|| station.as_str()?.parse().ok());
        let pose = layout.poses.iter().find(|(i, _, _)| {
            index == Some(*i as u64)
                || station.as_str()
                    == Some(&eid::derived_uid(&format!("built:repeat:v1:{}:{i}", r.uid)))
        });
        let Some((_, _, pose)) = pose else {
            return Ok(None);
        };
        let owner = reference::frame(t.groups[&j.owner]);
        let frame = owner.inverse()
            * reference::frame(*k)
            * *pose
            * reference::frame(t.groups[source]).inverse()
            * owner;
        role.pos = frame.transform_point3(role.pos);
        role.axis = frame.transform_vector3(role.axis).normalize_or_zero();
        role.across = frame.transform_vector3(role.across).normalize_or_zero();
        role.up = frame.transform_vector3(role.up).normalize_or_zero();
        for (_, (offset, normal, tangent, _)) in &mut role.flats {
            *offset = frame.transform_vector3(*offset);
            *normal = frame.transform_vector3(*normal).normalize();
            *tangent = frame.transform_vector3(*tangent).normalize();
        }
        for offset in role.datums.values_mut() {
            *offset = frame.transform_vector3(*offset);
        }
        return Ok(Some(role));
    }
    if stock.state != "ok" || stock.path.len() < 2 {
        return Ok(None);
    }
    let path = &stock.path;
    let end = b["end"] != "start";
    let n = if end { path.len() - 2 } else { 0 };
    let mat = reference::frame(t.groups[&j.owner]).inverse() * reference::frame(*k);
    let pos = mat.transform_point3(path[n + usize::from(end)].into());
    let Some(dir) = (DVec3::from(path[n + 1]) - DVec3::from(path[n])).try_normalize() else {
        return Ok(None);
    };
    let across = DVec3::Z.cross(dir).try_normalize().unwrap_or(DVec3::X);
    let up = dir.cross(across);
    let mut datums = BTreeMap::new();
    let mut flats = Vec::new();
    let mut section_axes = [mat.transform_vector3(across), mat.transform_vector3(up)];
    if let Some(s) = &r.sweep {
        let mut profile = s.profile.clone();
        if let Some(id) = &profile.sketch {
            profile.drawing = t.rows.get(id).map(|r| json!(r));
        }
        if let Ok(o) = profile.outline(s.segments) {
            let Ok(origin) = s.origin(&o) else {
                return Ok(None);
            };
            let convert = |p: glam::DVec2| {
                let mut v = (p - origin) / 1000.;
                if s.mirror {
                    v.x = -v.x
                }
                v = glam::DVec2::from_angle(s.rotation.to_radians()).rotate(v);
                mat.transform_vector3(across * v.x + up * v.y)
            };
            section_axes = [
                convert(origin + glam::DVec2::X) - convert(origin),
                convert(origin + glam::DVec2::Y) - convert(origin),
            ];
            let centre = convert(glam::DVec2::new(o.width, o.height) * 0.5);
            let faces = if matches!(o.family.as_str(), "sketch" | "rhs") {
                profile_faces::drawn(&o)
            } else {
                profile_faces::faces(&o.family, o.width, o.height, o.web, o.flange_ends, s.segments)
                    .map(|f| f.with_name(f.name.to_owned())).collect()
            };
            for f in faces {
                let flat = f.flat(centre, section_axes[0], section_axes[1]);
                flats.push((f, flat));
            }
            if o.web > 0. {
                for (name, sign) in [("web_left", -1.), ("web_right", 1.)] {
                    datums.insert(
                        name.into(),
                        convert(glam::DVec2::new(
                            if matches!(o.family.as_str(), "channel" | "angle") {
                                (1. + sign) * o.web * 0.5
                            } else {
                                (o.width + sign * o.web) * 0.5
                            },
                            o.height * 0.5,
                        )),
                    );
                }
            }
            for name in [
                "centre",
                "bottom",
                "top",
                "left",
                "right",
                "bottom_left",
                "bottom_right",
                "top_left",
                "top_right",
            ]
            .into_iter()
            .chain(o.named.keys().map(String::as_str))
            {
                if let Ok(p) = o.attachment(name) {
                    datums.insert(name.into(), convert(p));
                }
            }
        }
    }
    let axis = mat
        .transform_vector3(if end { dir } else { -dir })
        .normalize_or_zero();
    Ok(Some(Role {
        pos,
        axis,
        across: section_axes[0].normalize_or_zero(),
        up: section_axes[1].normalize_or_zero(),
        dims: stock.dims.clone(),
        datums,
        flats,
        face: None,
    }))
}
fn face_plane(
    scene: &Obj<'_>,
    t: &LiveTable,
    j: &Row,
    binding: &Value,
    pid: u64,
) -> PyResult<Option<(DVec3, DVec3)>> {
    let Some(uid) = placement(binding) else {
        return Ok(None);
    };
    let Some(mesh) = uncut_mesh(scene, t, uid)? else {
        return Ok(None);
    };
    let store = mesh.getattr("_store")?.cast_into::<PyMeshStore>()?;
    let borrow = store.try_borrow()?;
    let s = &borrow.inner;
    let Some(slot) = s.slot_of_pid(Kind::Face, pid) else {
        return Ok(None);
    };
    let m = reference::frame(t.groups[&j.owner]).inverse() * reference::frame(t.groups[uid]);
    let ring = s.face_rings(slot);
    let points: Vec<_> = ring[0]
        .iter()
        .map(|v| {
            m.transform_point3(
                s.state
                    .frame
                    .definition_point(*s.state.vpos.get(*v as usize))
                    .into(),
            )
        })
        .collect();
    let Some(origin) = points.first().copied() else {
        return Ok(None);
    };
    let normal: DVec3 = points
        .windows(2)
        .map(|ab| (ab[0] - origin).cross(ab[1] - origin))
        .sum();
    Ok(normal.try_normalize().map(|n| (origin, n)))
}

pub(super) fn geometry(scene: &Obj<'_>, t: &LiveTable, j: &Row) -> PyResult<Option<(Frames, expr::Values)>> {
    if j.joint.meeting.as_deref() == Some("hosted") && j.joint.roles["hosted"]["attached"] == true {
        return Ok(hosting::geometry(t, j));
    }
    let mut roles = BTreeMap::new();
    let Some(bindings) = j.joint.roles.as_object() else {
        return Ok(None);
    };
    for (name, binding) in bindings {
        let Some(mut r) = role(scene, t, j, binding)? else {
            return Ok(None);
        };
        if let Some((letter, pid)) = binding["face"]
            .as_str()
            .and_then(|id| eid::from_text(id).ok())
        {
            if eid::kind_name(letter).and_then(Kind::parse) != Some(Kind::Face) {
                return Ok(None);
            }
            r.face = face_plane(scene, t, j, binding, pid)?;
            if r.face.is_none() {
                return Ok(None);
            }
        }
        roles.insert(name.as_str(), r);
    }
    let main = if roles.contains_key("main") {
        "main"
    } else if roles.contains_key("host") {
        "host"
    } else {
        roles.keys().next().copied().unwrap_or("")
    };
    let Some(a) = roles.get(main) else {
        return Ok(None);
    };
    let Some(b) = roles
        .get("joining")
        .or_else(|| roles.iter().find(|(k, _)| **k != main).map(|(_, r)| r))
    else {
        return Ok(None);
    };
    let facing = |a: &Role, b: &Role, binding: &Value| {
        let face = binding["face"].as_str();
        if let Some(plane) = a.face {
            return Some(plane);
        }
        let aim = b.pos - a.pos - b.axis * 0.001;
        if let Some(name) = face {
            let aim = if name == "bore" { -aim } else { aim };
            if let Some((_, (offset, n, _, _))) = a
                .flats
                .iter()
                .filter(|(f, _)| {
                    (f.name == name || f.label.as_deref() == Some(name))
                        && binding["face_sign"]
                            .as_i64()
                            .is_none_or(|v| v == i64::from(f.sign))
                })
                .max_by(|(_, x), (_, y)| x.1.dot(aim).total_cmp(&y.1.dot(aim)))
            {
                return Some((a.pos + *offset, *n));
            }
        }
        let choices: &[&str] = match face {
            Some("end") => return Some((a.pos, a.axis)),
            Some("flange_outer") => &["top", "bottom"],
            Some("web_left") => &["web_left"],
            Some("web_right") => &["web_right"],
            Some("left") => &["left"],
            Some("right") => &["right"],
            Some("top") => &["top"],
            Some("bottom") => &["bottom"],
            Some(_) => return None,
            None => &["left", "right", "top", "bottom"],
        };
        choices
            .iter()
            .filter_map(|&name| {
                let offset = *a.datums.get(name)?;
                let normal = match name {
                    "left" | "web_left" => -a.across,
                    "right" | "web_right" => a.across,
                    "top" => a.up,
                    _ => -a.up,
                }
                .normalize_or_zero();
                Some((a.pos + offset, normal))
            })
            .max_by(|(_, n), (_, m)| n.dot(aim).total_cmp(&m.dot(aim)))
            .or_else(|| face.is_none().then_some((a.pos, a.axis)))
    };
    let Some((contact, normal)) = facing(a, b, &bindings[main]) else {
        return Ok(None);
    };
    let delta = a.pos - b.pos;
    let mut overlap = None;
    let (meet, z) = match j.joint.meeting.as_deref() {
        Some("corner")
            if bindings[main]["contact"] == "path"
                || detail(t, j)
                    .is_ok_and(|p| p.values.get("arrangement") == Some(&json!("tee"))) =>
        {
            (b.pos + normal * (contact - b.pos).dot(normal), normal)
        }
        Some("corner") => ((a.pos + b.pos) * 0.5, (a.axis - b.axis).normalize_or_zero()),
        Some("parts") if main == "ply_1" && matches!(bindings[main]["face"].as_str(), Some("top" | "bottom" | "left" | "right")) => {
            // Centre a side-drilled bolt on the finite side of the first ply.
            (contact - a.axis * (a.dims["length"] / 2000.), normal)
        }
        Some("parts") if main == "ply_1" => (a.pos, a.axis),
        Some("end_end" | "parts") => ((a.pos + b.pos) * 0.5, a.axis),
        Some("lap") => {
            let axis = -a.axis;
            let run = -b.axis * (b.dims["length"] / 1000.);
            let mut best = None;
            for (f, (offset, n, t, h)) in &a.flats {
                if bindings[main]["face"]
                    .as_str()
                    .is_some_and(|name| f.name != name)
                {
                    continue;
                }
                if bindings[main]["face_sign"]
                    .as_i64()
                    .is_some_and(|s| s != i64::from(f.sign))
                {
                    continue;
                }
                for (other_face, (other, v, u, k)) in &b.flats {
                    if bindings["joining"]["face"]
                        .as_str()
                        .is_some_and(|name| other_face.name != name)
                        || bindings["joining"]["face_sign"]
                            .as_i64()
                            .is_some_and(|s| s != i64::from(other_face.sign))
                    {
                        continue;
                    }
                    if let Some((pt, len)) = profile_faces::contact(
                        (a.pos + *offset, *n, *t, *h),
                        (b.pos + *other, *v, *u, *k),
                        axis,
                        a.dims["length"] / 1000.,
                        run,
                        0.005,
                    ) {
                        if best.is_none_or(|(_, _, l)| len > l) {
                            best = Some((pt, *n, len));
                        }
                    }
                }
            }
            let Some((pt, n, len)) = best else {
                return Ok(None);
            };
            overlap = Some(len * 1000.);
            (pt, n)
        }
        Some("crossing") => {
            let dot = a.axis.dot(b.axis);
            let den = 1. - dot * dot;
            if den.abs() < 1e-10 {
                return Ok(None);
            }
            let s = (dot * delta.dot(b.axis) - delta.dot(a.axis)) / den;
            let q = a.pos + s * a.axis;
            (
                (q + b.pos + b.axis.dot(q - b.pos) * b.axis) * 0.5,
                a.axis.cross(b.axis),
            )
        }
        Some("hosted") => (b.pos + normal * (contact - b.pos).dot(normal), normal),
        Some("base") if b.axis.dot(a.up).abs() < 1e-8 => {
            let top = a.pos + a.datums.get("top").copied().unwrap_or_default();
            let up = a.up.normalize_or_zero();
            (b.pos + up * (top - b.pos).dot(up), up)
        }
        _ => {
            let den = b.axis.dot(normal);
            if den.abs() < 1e-10 {
                return Ok(None);
            }
            (
                b.pos + b.axis * ((contact - b.pos).dot(normal) / den),
                normal,
            )
        }
    };
    let Some(m) = pose(
        meet,
        z,
        if j.joint.meeting.as_deref() == Some("parts") && main == "ply_1" {
            a.across
        } else if b.axis.cross(z).length_squared() > 1e-12 {
            b.axis
        } else {
            a.axis
        },
    ) else {
        return Ok(None);
    };
    let mut frames = Frames::from([("meet".into(), m.to_cols_array())]);
    if j.joint.meeting.as_deref() == Some("end_face") {
        if let Some(frame) = pose(meet, z, b.up) {
            frames.insert("joining.depth".into(), frame.to_cols_array());
        }
        if let Some(frame) = pose(meet, z, b.across) {
            frames.insert("joining.section".into(), frame.to_cols_array());
        }
    }
    let mut dims = expr::Values::new();
    if let Some(length) = overlap {
        dims.insert("overlap".into(), length);
    }
    for (name, r) in &roles {
        let at = r.pos + r.axis * (meet - r.pos).dot(r.axis);
        let (pt, n) = if *name == main && overlap.is_some() {
            (meet, z)
        } else if *name == main {
            (contact, normal)
        } else {
            let Some(contact) = facing(r, a, &bindings[*name]) else {
                return Ok(None);
            };
            contact
        };
        let end_frame = DMat4::from_cols(
            r.axis.extend(0.),
            r.up.cross(r.axis).normalize_or_zero().extend(0.),
            r.up.normalize_or_zero().extend(0.),
            r.pos.extend(1.),
        );
        for (suffix, frame) in [
            ("end", end_frame),
            ("at", DMat4::from_translation(at - r.pos) * end_frame),
            ("origin", DMat4::from_translation(at - r.pos) * end_frame),
            (
                "contact",
                pose(at + n * (pt - at).dot(n), n, r.axis).unwrap_or(end_frame),
            ),
        ] {
            frames.insert(format!("{name}.{suffix}"), frame.to_cols_array());
        }
        if *name == main && j.joint.meeting.as_deref() == Some("crossing") {
            // A review suggestion can bind a crossing without a picked face.
            // Seat on the face the joining member is on (over the main or
            // under it), whatever the pick order, end or orientation.
            let near = b.pos + b.axis * (at - b.pos).dot(b.axis);
            let (side, up) = if (near - at).dot(r.up) >= 0. { ("top", r.up) } else { ("bottom", -r.up) };
            if let Some(frame) = r.datums.get(side).and_then(|d| pose(at + *d, up, b.axis)) {
                frames.insert(format!("{name}.seat"), frame.to_cols_array());
            }
        }
        for (k, v) in &r.datums {
            frames.insert(
                format!("{name}.{k}"),
                (DMat4::from_translation(at + *v - r.pos) * end_frame).to_cols_array(),
            );
        }
        for (k, v) in &r.dims {
            dims.insert(format!("{name}.{k}"), *v);
        }
        dims.insert(
            format!("{name}.angle"),
            a.axis.dot(r.axis).abs().clamp(0., 1.).acos().to_degrees(),
        );
        let project = |axis: DVec3| glam::DVec2::new(axis.x, axis.y).normalize_or_zero();
        dims.insert(
            format!("{name}.skew"),
            project(a.axis)
                .dot(project(r.axis))
                .abs()
                .clamp(0., 1.)
                .acos()
                .to_degrees(),
        );
        dims.insert(
            format!("{name}.slope"),
            r.axis.z.clamp(-1., 1.).asin().to_degrees(),
        );
    }
    if placement(&bindings[main])
        .and_then(|uid| t.groups.get(uid))
        .is_some_and(|k| reference::frame(*k).determinant() < 0.)
    {
        for frame in frames.values_mut() {
            for v in &mut frame[4..7] {
                *v = -*v;
            }
        }
    }
    for (name, b) in bindings.iter().filter(|(name, _)| name.starts_with("ply_")) {
        if let Some(r) = binding_sweep(scene, t, b)? {
            let is_plate = r
                .sweep
                .as_ref()
                .and_then(|s| s.preset_uid.as_deref())
                .and_then(|uid| presets::lookup(t, uid))
                .is_some_and(|p| p.record.get("class") == Some(&json!("IfcPlate")));
            let field = if matches!(b["face"].as_str(), Some("top" | "bottom")) {
                "height"
            } else if matches!(b["face"].as_str(), Some("left" | "right")) {
                "width"
            } else if is_plate {
                "length"
            } else {
                match b["face"].as_str() {
                    Some("flange_outer" | "flange_inner" | "underside") => "flange",
                    Some("web" | "web_left" | "web_right") => "web",
                    _ => continue,
                }
            };
            if let Some(n) = dims.get(&format!("{name}.{field}")).copied() {
                dims.insert(format!("{name}.thickness"), n);
            }
        }
    }
    Ok(Some((frames, dims)))
}
pub(super) fn detail(t: &LiveTable, j: &Row) -> PyResult<presets::Preset> {
    if j.joint.detail.is_null() {
        let params: Vec<_> = j
            .joint
            .params
            .as_object()
            .into_iter()
            .flatten()
            .map(|(key, value)| json!({"key":key,"expr":value}))
            .collect();
        return Ok(presets::Preset { types: None, profile_item: false,
            uid: String::new(),
            name: "Junction".into(),
            pack: String::new(),
            primitive: "junction".into(),
            values: BTreeMap::from([("params".into(), json!(params))]),
            record: BTreeMap::new(),
            naming: String::new(),
            node: String::new(),
            locks: BTreeMap::new(),
            rev: 1,
            source: None,
        });
    }
    j.joint.detail["uid"]
        .as_str()
        .or_else(|| j.joint.detail.as_str())
        .and_then(|id| presets::lookup(t, id))
        .filter(|p| p.primitive == "junction")
        .ok_or_else(|| err("Unknown junction detail"))
}
fn set_reason(row: &mut Row, state: &str, reason: Value) {
    row.state = state.into();
    row.joint.reason = reason;
}
/// The sweep recipe a role's member was generated from: its own, its
/// Repeat's source (a station or a copy, nested or not), or the sweep whose
/// geometry a copied placement shares.
fn binding_sweep(scene: &Obj<'_>, t: &LiveTable, binding: &Value) -> PyResult<Option<Arc<Row>>> {
    let source = |r: &Row| {
        r.source
            .as_ref()
            .and_then(|s| t.owners.get(s))
            .and_then(|id| t.rows.get(id))
            .filter(|r| r.sweep.is_some())
            .cloned()
    };
    if let Some(r) = binding["row"].as_str().and_then(|id| t.rows.get(id)) {
        if r.sweep.is_some() {
            return Ok(Some(r.clone()));
        }
        if r.kind == "repeat" {
            if let Some(member) = station_of(binding).and_then(|s| s.2.last().cloned()) {
                return binding_sweep(scene, t, &member_binding(t, &member));
            }
            return Ok(source(r));
        }
    }
    let Some(g) = placement(binding).and_then(|id| group(scene.py(), t, id)) else {
        return Ok(None);
    };
    if let Some(r) = metadata(&g)?
        .get_item("built.repeat")?
        .and_then(|m| m.get_item("row").ok())
        .and_then(|id| id.extract::<String>().ok())
        .and_then(|id| t.rows.get(&id))
    {
        return Ok(source(r));
    }
    let mesh = g.getattr("mesh")?;
    for r in t.rows.values().filter(|r| r.kind == "sweep" && r.junction.is_none()) {
        if group(scene.py(), t, &r.owner).is_some_and(|o| o.getattr("mesh").is_ok_and(|m| m.is(&mesh))) {
            return Ok(Some(r.clone()));
        }
    }
    Ok(None)
}
fn outside_role(
    scene: &Obj<'_>,
    t: &LiveTable,
    binding: &Value,
    name: &str,
    rule: &Value,
) -> PyResult<Option<Value>> {
    let problem = |what: &str, value: Value| {
        Some(json!({"role":name,"criterion":what,"value":value,"limit":rule[what]}))
    };
    let classes = if name == "host" {
        built_types::hosting::host_classes(rule, "may_be_chosen_on")
            .filter(|classes| !classes.iter().any(|c| c == "*"))
    } else {
        rule["class"].as_array().map(Vec::as_slice)
    };
    if let Some(classes) = classes {
        // A copy's own class, not its Repeat assembly's.
        let member = station_of(binding)
            .map(|(_, copy, part)| repeat::copies::part_uid(&copy, &part))
            .or_else(|| placement(binding).map(String::from));
        let class = member
            .and_then(|id| group(scene.py(), t, &id))
            .and_then(|g| {
                g.getattr("ifc")
                    .ok()?
                    .get_item("class")
                    .ok()?
                    .extract::<String>()
                    .ok()
            });
        let value = json!(class);
        let matches = if name == "host" {
            value.as_str().is_some_and(|actual| classes.iter().filter_map(Value::as_str)
                .any(|base| built_types::hosting::is_class(actual, base)))
        } else { classes.contains(&value) };
        if !matches {
            return Ok(Some(json!({"role":name,"criterion":"class","value":value,"limit":classes})));
        }
    }
    if let Some(profiles) = rule["profile"].as_array() {
        let owned = binding_sweep(scene, t, binding)?;
        let sweep = owned.as_ref().and_then(|r| r.sweep.as_deref());
        let fits = sweep.is_some_and(|s| {
            profiles.iter().any(|p| {
                let library = p["library"]
                    .as_str()
                    .is_none_or(|prefix| s.profile.library.starts_with(prefix));
                let family = p["family"].as_str().is_none_or(|wanted| {
                    s.profile
                        .outline(s.segments)
                        .is_ok_and(|o| o.family == wanted)
                });
                library && family
            })
        });
        if !fits {
            return Ok(problem("profile", json!(sweep.map(|s| &s.profile.library))));
        }
    }
    if rule["end"]
        .as_str()
        .is_some_and(|end| end != "any" && binding["end"] != end)
    {
        return Ok(problem("end", binding["end"].clone()));
    }
    if let (Some(face), Some(allowed)) = (binding["face"].as_str(), rule["face"].as_array()) {
        let row = binding_sweep(scene, t, binding)?;
        let family = row
            .as_ref()
            .and_then(|r| r.sweep.as_ref())
            .map_or("", |s| s.profile.family_key());
        if !allowed
            .iter()
            .filter_map(Value::as_str)
            .any(|wanted| binding["face_label"] == wanted || profile_faces::matches(rule["legacy_channel_faces"] == true, family, wanted, face))
        {
            return Ok(problem("face", binding["face"].clone()));
        }
    }
    Ok(None)
}

pub(super) fn evaluate(scene: &Obj<'_>, t: &mut LiveTable, uid: &str) -> PyResult<bool> {
    let mut row = (*t.rows[uid]).clone();
    if !row.joint.takes.is_null() {
        t.interactions_dirty.insert(uid.to_owned());
        // Interaction membership and its owned rows are reconciled together after
        // stock and Repeat evaluation, before the history transaction closes.
        return Ok(false);
    }
    if matches!(
        row.joint.reason["criterion"].as_str(),
        Some("opening_overlap" | "wall_edge" | "wall_faces")
    ) {
        return Ok(false);
    }
    let before = (
        row.frames.clone(),
        row.joint.params.clone(),
        row.state.clone(),
    );
    let mut fields_changed = false;
    if row.joint.meeting.as_deref() == Some("hosted") {
        // A linked copy rides on its host's path as on its placement.
        fields_changed |= hosting::follow(scene, t, &row)?;
        match hosting::resize(scene, t, &mut row)? {
            Ok(changed) => fields_changed |= changed,
            Err(reason) => {
                set_reason(
                    &mut row,
                    "failed",
                    json!({"criterion":reason,"role":"host"}),
                );
                t.rows.insert(uid.into(), Arc::new(row));
                return Ok(false);
            }
        }
    }
    if !row.joint.along.is_null() {
        // Its stations are its children: it is lost only with none left.
        let kids = t.owned.get(uid).map_or(0, |o| o.len());
        let (state, reason) = if kids == 0 { ("lost", json!({"criterion":"stations"})) } else { ("ok", Value::Null) };
        let changed = row.state != state;
        set_reason(&mut row, state, reason);
        t.rows.insert(uid.into(), Arc::new(row));
        return Ok(changed);
    }
    let Ok(p) = detail(t, &row) else {
        set_reason(&mut row, "failed", json!({"criterion":"detail_missing"}));
        t.rows.insert(uid.into(), Arc::new(row));
        return Ok(before.2 != "failed");
    };
    if let Some((frames, dims)) = geometry(scene, t, &row)? {
        if let Some(reason) = meetings::applied_miss(scene, t, &row, &p)? {
            let changed = row.state != "outside" || row.joint.reason != reason;
            set_reason(&mut row, "outside", reason);
            t.rows.insert(uid.into(), Arc::new(row));
            return Ok(changed);
        }
        row.frames = frames;
        // Alt-click applies a detail outside its rule (§11): no rule check.
        let rule = if row.joint.local["forced"] == true { &Value::Null } else { p.values.get("rule").unwrap_or(&Value::Null) };
        let mut outside = None;
        for (role, crit) in rule["roles"].as_object().into_iter().flatten() {
            if let (Some(min), Some(length)) =
                (rule["overlap"]["min"].as_f64(), dims.get("overlap"))
            {
                if *length < min - 1e-6 {
                    outside =
                        Some(json!({"criterion":"overlap","value":length,"limit":rule["overlap"]}));
                }
            }
            if let Some(reason) = outside_role(scene, t, &row.joint.roles[role], role, crit)? {
                outside = Some(reason);
                break;
            }
            for (key, range) in crit["size"].as_object().into_iter().flatten() {
                if let Some(v) = dims.get(&format!("{role}.{key}")) {
                    if range[0].as_f64().is_some_and(|l| *v < l)
                        || range[1].as_f64().is_some_and(|h| *v > h)
                    {
                        outside =
                            Some(json!({"role":role,"criterion":"size","value":v,"limit":range}));
                    }
                }
            }
        }
        if let (Some(a), Some(v)) = (rule["angle"]["value"].as_f64(), dims.get("joining.angle")) {
            if (a - v).abs() > rule["angle"]["tol"].as_f64().unwrap_or(2.) {
                outside = Some(json!({"criterion":"angle","value":v,"limit":rule["angle"]}));
            }
        }
        if let (Some(min), Some(length)) = (rule["overlap"]["min"].as_f64(), dims.get("overlap")) {
            if *length < min - 1e-6 {
                outside =
                    Some(json!({"criterion":"overlap","value":length,"limit":rule["overlap"]}));
            }
        }
        if let Some(reason) = outside {
            set_reason(&mut row, "outside", reason);
        } else {
            let compiled = if t.presets.contains_key(&p.uid) {
                t.template_cache.get(&t.presets, &p.uid).map_err(err)?
            } else {
                Arc::new(super::template::Compiled::new(&p).map_err(err)?)
            };
            let overrides = row.joint.overrides.as_object().cloned().unwrap_or_default();
            match compiled.resolve_at(&p, None, &overrides, &dims) {
                Err(e) => {
                    if e.contains("cycle") {
                        return Err(err(e));
                    }
                    set_reason(
                        &mut row,
                        "failed",
                        json!({"criterion":"expression","message":e}),
                    );
                }
                Ok(resolved) => {
                    if let Err(message) = compiled.checks(&resolved) {
                        let reason = json!({"criterion":"check", "words":message});
                        let changed = row.state != "outside" || row.joint.reason != reason;
                        set_reason(&mut row, "outside", reason);
                        t.rows.insert(uid.into(), Arc::new(row));
                        return Ok(changed);
                    }
                    let limited = !resolved.limited.is_empty();
                    let mut params = resolved.numbers;
                    params.retain(|key, _| !dims.contains_key(key));
                    let mut changes = BTreeMap::new();
                    for bind in row.joint.bindings.as_array().into_iter().flatten() {
                        let id = bind["row"]
                            .as_str()
                            .ok_or_else(|| err("Missing binding row"))?;
                        let child = t
                            .rows
                            .get(id)
                            .filter(|r| r.junction.as_deref() == Some(uid))
                            .ok_or_else(|| err("Binding outside junction"))?;
                        let path = bind["field"]
                            .as_str()
                            .ok_or_else(|| err("Missing binding field"))?;
                        let value = expr::field(&bind["param"], &params, &dims).map_err(err)?;
                        let obj = changes
                            .entry(id.to_string())
                            .or_insert_with(|| json!(child));
                        *obj.pointer_mut(path)
                            .ok_or_else(|| err("Missing bound field"))? =
                            json!(value * bind["scale"].as_f64().unwrap_or(1.));
                    }
                    for (id, v) in changes {
                        if v != json!(&t.rows[&id]) {
                            fields_changed = true;
                            let r = serde_json::from_value(v).map_err(err)?;
                            t.rows.insert(id, Arc::new(r));
                        }
                    }
                    let part_result = parts::place(scene, t, &row, &mut params, &dims);
                    fields_changed |= matches!(part_result, Ok(true));
                    row.joint.params = json!(params);
                    for (key, value) in resolved.texts { row.joint.params[key] = json!(value); }
                    if let Err(error) = part_result {
                        set_reason(
                            &mut row,
                            "failed",
                            json!({"criterion":"part","message":error.to_string()}),
                        );
                    } else if limited {
                        set_reason(&mut row, "failed", json!({"criterion":"limit"}));
                    } else {
                        set_reason(&mut row, "ok", Value::Null);
                    }
                }
            }
        }
    } else {
        let mut reason = json!({"criterion":"role"});
        for (name, binding) in row.joint.roles.as_object().into_iter().flatten() {
            if role(scene, t, &row, binding)?.is_none() {
                reason["role"] = json!(name);
                let label = p.values.get("roles").and_then(|r| r[name]["name"].as_str()).unwrap_or(name);
                let member = binding["member_name"].as_str().unwrap_or(label);
                reason["words"] = json!(format!("{label} · {member} is missing"));
                // Its copy is gone (a Repeat made shorter): said so, never
                // bound to another copy.
                if let Some((repeat, copy, part)) = station_of(binding) {
                    if !t.groups.contains_key(&repeat::copies::part_uid(&copy, &part)) {
                        reason["criterion"] = json!("copy_gone");
                        let owner = t.rows.get(&repeat).map(|r| capture::name_of(scene.py(), t, &r.owner)).unwrap_or_else(|| "Repeat".into());
                        reason["words"] = json!(format!("{owner} no longer has copy {}", binding["station_number"].as_u64().or(binding["station"].as_u64()).map(|i| i.to_string()).unwrap_or_else(|| binding["station"].as_str().unwrap_or("?").to_owned())));
                        reason["station"] = binding["station"].clone();
                        reason["repeat"] = json!(repeat);
                    }
                }
                break;
            }
        }
        // The stocks can still exist when their old contact frame cannot be
        // constructed. Report the failed meeting term before a generic loss.
        let miss = if reason.get("role").is_none() {
            meetings::applied_miss(scene, t, &row, &p)?
        } else { None };
        if let Some(term) = miss {
            set_reason(&mut row, "outside", term);
        } else {
            set_reason(&mut row, "lost", reason);
        }
    }
    let changed = fields_changed
        || before.1 != row.joint.params
        || before.2 != row.state
        || before.0.len() != row.frames.len()
        || row.frames.iter().any(|(k, v)| {
            before.0.get(k).is_none_or(|o| {
                o.iter()
                    .zip(v)
                    .any(|(a, b)| (a * 1e6).round() != (b * 1e6).round())
            })
        });
    t.rows.insert(uid.into(), Arc::new(row));
    Ok(changed)
}
fn expand_field(
    v: &mut Value,
    path: &str,
    row: &Row,
    id: &str,
    bindings: &mut Vec<Value>,
) -> PyResult<()> {
    if let Some(obj) = v.as_object_mut() {
        for (k, val) in obj {
            expand_field(val, &format!("{path}/{k}"), row, id, bindings)?;
        }
    } else if let Some(array) = v.as_array_mut() {
        for (i, value) in array.iter_mut().enumerate() {
            expand_field(value, &format!("{path}/{i}"), row, id, bindings)?;
        }
    } else if let Some(s) = v.as_str() {
        if let Some(frame) = s.strip_prefix('@') {
            *v = if path == "/end" {
                let role = frame
                    .strip_suffix(".end")
                    .ok_or_else(|| err("Expected role end"))?;
                row.joint.roles[role]
                    .get("end")
                    .cloned()
                    .unwrap_or(json!("end"))
            } else if path == "/cutter/body" || path == "/cutter/bisector" {
                json!(placement(&row.joint.roles[frame]).ok_or_else(|| err("Unknown cutter role"))?)
            } else if path == "/anchor/ref" {
                json!({"junction":row.uid,"frame":frame})
            } else {
                return Err(err("Unknown symbolic cut field"));
            };
        } else if matches!(
            path,
            "/cutter/hole/frame/12"
                | "/cutter/hole/frame/13"
                | "/cutter/hole/frame/14"
                | "/cutter/hole/d"
                | "/offset"
                | "/anchor/offset"
                | "/clearance"
                | "/cutter/plane/angle"
                | "/cutter/block/size/0"
                | "/cutter/block/size/1"
                | "/cutter/block/size/2"
                | "/cutter/block/at/0"
                | "/cutter/block/at/1"
                | "/cutter/block/at/2"
        ) {
            bindings.push(json!({"row":id,"field":path,"param":s}));
            *v = if path == "/cutter/hole/d" {
                json!(1.)
            } else {
                json!(0.)
            };
        }
    }
    Ok(())
}
pub(super) fn remove_cut(t: &mut LiveTable, uid: &str) -> PyResult<()> {
    if let Some(cut) = t.remove(uid) {
        if let Some(id) = t.owners.get(&cut.owner).cloned() {
            let mut target = (*t.rows[&id]).clone();
            target.cuts.retain(|s| s != uid);
            t.insert(target).map_err(err)?;
            t.pending.insert(id);
        }
    }
    Ok(())
}
/// Seat an unanchored member's stock datum on a role plane in the Apply edit.
/// A content item with a Show when condition (`"when"`, the components'
/// grammar, `expr::condition`: `stiffeners != 0`, `n >= 2 and gap > 10`)
/// is expanded only while it holds, from this use's own values (its
/// overrides), else the detail's numbers, else (formulas) the values last
/// resolved. Older
/// details' bare `"<parameter>"` reads the same (true when not zero); a
/// condition that cannot be read keeps the item.
pub(super) fn switched_on(row: &Row, p: &presets::Preset, when: &Value) -> bool {
    let Some(text) = when.as_str().map(str::trim).filter(|t| !t.is_empty()) else { return true };
    let number = |v: &Value| v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()));
    let mut numbers = expr::Values::new();
    let mut texts = BTreeMap::new();
    for d in p.values.get("params").and_then(Value::as_array).into_iter().flatten() {
        let Some(key) = d["key"].as_str() else { continue };
        // The use's override, else the detail's own number, else (a
        // formula) the value it last resolved to.
        if !component::numeric(component::kind_of(d)) {
            if let Some(value) = row.joint.overrides.get(key).unwrap_or(&d["expr"]).as_str() {
                texts.insert(key.to_owned(), value.to_owned());
            }
            continue;
        }
        let value = row.joint.overrides.get(key).and_then(number)
            .or_else(|| number(&d["expr"]))
            .or_else(|| row.joint.params.get(key).and_then(number));
        if let Some(v) = value {
            numbers.insert(key.to_owned(), v);
        }
    }
    expr::condition(text, &numbers, &texts).unwrap_or(true)
}

pub(super) fn prepare(
    scene: &Obj<'_>,
    t: &mut LiveTable,
    row: &mut Row,
    p: &presets::Preset,
) -> PyResult<()> {
    let mut ancestor = row.joint.parent.as_deref();
    let mut levels = 1;
    while let Some(uid) = ancestor {
        levels += 1;
        if levels > 8 {
            return Err(err("Junctions can nest up to 8 levels"));
        }
        ancestor = t
            .rows
            .get(uid)
            .and_then(|parent| parent.joint.parent.as_deref());
    }
    if let Some(defs) = p.values.get("params").and_then(Value::as_array) {
        let mut defs: Vec<_> = defs.iter().filter(|d| component::numeric(component::kind_of(d))).cloned().collect();
        for d in &mut defs {
            if let Some(v) = d["key"].as_str().and_then(|k| row.joint.overrides.get(k)) {
                d["expr"] = v.clone();
            }
        }
        expr::validate(&defs).map_err(err)?;
    }
    if !row.joint.along.is_null() {
        return along::expand(scene, t, row, p);
    }
    if super::template::Template(p).use_kind() == "interaction" {
        return interaction::prepare(scene, t, row, p);
    }
    let roles = row
        .joint
        .roles
        .as_object_mut()
        .filter(|r| r.len() >= 2)
        .ok_or_else(|| err("Bind at least two junction roles"))?;
    if let Some(required) = p.values.get("roles").and_then(Value::as_object) {
        if let Some(key) = required.keys().find(|key| !roles.contains_key(*key)) {
            return Err(err(format!("Missing junction role {key}")));
        }
    }
    row.inputs.clear();
    rest_parts(scene, t, roles)?;
    for binding in roles.values_mut() {
        if binding["end"]
            .as_str()
            .is_some_and(|s| !matches!(s, "start" | "end"))
        {
            return Err(err("Unknown member end"));
        }
        // A member of a group's copy: its own placement in that copy.
        let station = station_of(binding);
        if let Some((repeat,copy,_)) = &station {
            if let Some(ordinal) = t.rows.get(repeat).and_then(|r| repeat::copies::ordinal(t,r,copy)) {
                binding["station_number"] = json!(ordinal);
            }
        }
        if let Some((_, copy, part)) = station.as_ref().filter(|s| !s.2.is_empty()) {
            let uid = repeat::copies::part_uid(copy, part);
            if !t.groups.contains_key(&uid) {
                return Err(err("That copy of the Repeat is gone"));
            }
            binding["placement"] = json!(uid);
        }
        if let Some(path) = binding["placement"].as_array() {
            let occurrence =
                scene.call_method1("resolve_occurrence", (to_py(scene.py(), path)?,))?;
            if occurrence.is_none() {
                return Err(err("Unknown member occurrence"));
            }
        }
        let member = binding["placement"]
            .as_str()
            .or_else(|| binding["placement"].as_array()?.last()?.as_str());
        let saved_name = member.and_then(|uid| group(scene.py(),t,uid))
            .and_then(|g| g.getattr("name").ok()?.extract::<String>().ok());
        let r = binding["row"]
            .as_str()
            .or_else(|| t.owners.get(member?).map(String::as_str))
            .and_then(|id| t.rows.get(id));
        let Some(r) = r else {
            let uid = member
                .filter(|id| t.groups.contains_key(*id))
                .ok_or_else(|| err("Unknown role placement"))?;
            row.inputs.push(Reference::Placement {
                placement: uid.into(),
            });
            if let Some(name) = saved_name { binding["member_name"] = json!(name); }
            continue;
        };
        if !matches!(r.kind.as_str(), "sweep" | "repeat" | "cut_stack") {
            return Err(err("Unknown member stock"));
        }
        if station.is_none() && member.is_some_and(|s| s != r.owner) {
            return Err(err("Role owner mismatch"));
        }
        bind_station_inputs(t, binding, &mut row.inputs);
        if let Some(name) = saved_name { binding["member_name"] = json!(name); }
        binding["row"] = json!(r.uid);
        if binding["placement"].is_null() {
            binding["placement"] = json!(r.owner)
        }
        row.inputs.push(Reference::Axis {
            sweep: r.uid.clone(),
            at: table::Station::End("end".into()),
            point: None,
        });
    }
    let first = roles
        .get("main")
        .or_else(|| roles.get("host"))
        .unwrap_or_else(|| roles.values().next().unwrap());
    let main = placement(first)
        .ok_or_else(|| err("Missing main placement"))?
        .to_owned();
    ensure_assembly(scene, t, row, p, &main)?;
    if row.joint.detail.is_null() {
        return Ok(());
    }
    row.joint.detail = json!({"uid":p.uid,"rev":p.rev,"name":p.name});
    row.joint.meeting = p
        .values
        .get("meeting")
        .and_then(Value::as_str)
        .map(String::from);
    let mut contents = Vec::new();
    let mut bindings = Vec::new();
    let mut keep = HashSet::new();
    for item in &fastener::contents(row, p)? {
        let key = item["key"]
            .as_str()
            .filter(|k| !k.is_empty() && *k != "owner")
            .ok_or_else(|| err("Invalid content key"))?;
        if row.joint.local["removed"]
            .as_array()
            .is_some_and(|a| a.contains(&json!(key)))
        {
            continue;
        }
        if !switched_on(row, p, &item["when"]) {
            continue;
        }
        if item["hosted_opening"] == true {
            let host =
                placement(&row.joint.roles["host"]).ok_or_else(|| err("Missing opening host"))?;
            let fill =
                placement(&row.joint.roles["hosted"]).ok_or_else(|| err("Missing opening fill"))?;
            let cut = t
                .owners
                .get(host)
                .and_then(|id| t.rows.get(id))
                .into_iter()
                .flat_map(|r| &r.cuts)
                .filter_map(|id| t.rows.get(id))
                .find(|r| matches!(&r.cutter,Some(cut::Cutter::Opening(o)) if o.fill==fill))
                .ok_or_else(|| err("Place the hosted component on its wall first"))?;
            if cut.junction.as_ref().is_some_and(|id| id != &row.uid) {
                return Err(err("Opening already belongs to a junction"));
            }
            let mut cut = (**cut).clone();
            cut.junction = Some(row.uid.clone());
            cut.key = Some(key.into());
            cut.inputs.clear();
            keep.insert(cut.uid.clone());
            contents.push(json!({"key":key,"row":cut.uid}));
            t.insert(cut).map_err(err)?;
            continue;
        }
        let uid = content_ids(row, key).0;
        if !keep.insert(uid.clone()) {
            return Err(err("Duplicate junction content key"));
        }
        if let Some(spec) = item.get("part") {
            let item = parts::prepare(scene, t, row, p, key, spec, &mut bindings)?;
            if item.get("row").is_none() {
                let uid = item["placement"]
                    .as_str()
                    .ok_or_else(|| err("Missing part placement"))?;
                let g = group(scene.py(), t, uid).ok_or_else(|| err("Missing junction part"))?;
                let ext = metadata(&g)?;
                ext.set_item(
                    "built.junction_part",
                    to_py(scene.py(), &json!({"junction":row.uid,"key":key}))?,
                )?;
                g.setattr("ext", ext)?;
            }
            contents.push(item);
            continue;
        }
        if let Some(spec) = item.get("junction") {
            let child = prepare_child(scene, t, row, key, spec, &mut bindings, None, None)?;
            contents.push(local_content(&child));
            if let Some(spec) = spec.get("repeat").filter(|_| {
                !row.joint.local["removed"]
                    .as_array()
                    .is_some_and(|v| v.contains(&json!(format!("{key}:repeat"))))
            }) {
                let grid = grid::prepare(scene, t, row, &child, spec, &mut bindings)?;
                if !keep.insert(grid.uid.clone()) {
                    return Err(err("Duplicate grid key"));
                }
                contents.push(local_content(&grid));
            }
            t.pending.insert(uid);
            continue;
        }
        let on = item["on"].as_str().ok_or_else(|| err("Missing cut role"))?;
        // A Repeat's copy (a junction along the Repeat, §2.8): the cut
        // goes on that copy, a plain solid cut target (general-base §5.6).
        let binding = &row.joint.roles[on];
        let in_group = station_of(binding).is_some_and(|s| !s.2.is_empty());
        let target = binding["station"]
            .as_str()
            .filter(|s| !in_group && t.groups.contains_key(*s))
            .or_else(|| placement(binding))
            .ok_or_else(|| err("Unknown cut role"))?
            .to_owned();
        let mut v = item["row"].clone();
        if v["kind"] != "cut" {
            return Err(err("Expected cut content"));
        }
        expand_field(&mut v, "", row, &uid, &mut bindings)?;
        v["uid"] = json!(uid);
        v["owner"] = json!(target);
        v["key"] = json!(key);
        v["junction"] = json!(row.uid);
        if let Some(old) = t.rows.get(&uid) {
            if old.junction.as_deref() != Some(&row.uid) {
                return Err(err("Junction content identity collision"));
            }
            if old.owner != target {
                remove_cut(t, &uid)?;
            }
        }
        if let Some(old) = t.rows.get(&uid) {
            let previous = json!(old);
            for path in bindings
                .iter()
                .filter(|b| b["row"] == uid)
                .filter_map(|b| b["field"].as_str())
            {
                if let (Some(old), Some(next)) = (previous.pointer(path), v.pointer_mut(path)) {
                    *next = old.clone();
                }
            }
        }
        let mut cut: Row = serde_json::from_value(v).map_err(err)?;
        if let (Some(cut::Cutter::Hole(h)), Some(cut::Cutter::Hole(old))) = (
            &mut cut.cutter,
            t.rows.get(&uid).and_then(|r| r.cutter.as_ref()),
        ) {
            h.repeat.clone_from(&old.repeat);
            h.stations.clone_from(&old.stations);
        }
        cut::attach(scene, t, &mut cut)?;
        t.insert(cut).map_err(err)?;
        t.pending.insert(uid.clone());
        contents.push(json!({"key":key,"row":uid}));
    }
    for old in row
        .joint
        .contents
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| {
            c.get("component").is_some()
                || c.get("fastener").is_some()
                || c.get("weld").is_some()
                || c.get("glue").is_some()
        })
    {
        if !contents.iter().any(|c| c["key"] == old["key"]) {
            if let Some(uid) = old["placement"].as_str() {
                if let Some(g) = group(scene.py(), t, uid) {
                    group(scene.py(), t, &row.owner)
                        .ok_or_else(|| err("Missing junction assembly"))?
                        .getattr("children")?
                        .call_method1("remove", (g,))?;
                    Arc::make_mut(&mut t.groups).remove(uid);
                }
            }
        }
    }
    for uid in t.owned.get(&row.uid).cloned().unwrap_or_default() {
        if !keep.contains(&uid)
            && !row.joint.local["added"]
                .as_array()
                .is_some_and(|a| a.contains(&json!(uid)))
        {
            if let Some(child) = t.rows.get(&uid).filter(|r| r.kind != "cut").cloned() {
                if child.kind == "repeat" {
                    detach_holes(scene, t, &child, false)?;
                }
                remove_descendants(scene, t, &uid)?;
                let assembly = group(scene.py(), t, &row.owner)
                    .ok_or_else(|| err("Missing junction assembly"))?;
                if let Some(part) = group(scene.py(), t, &child.owner) {
                    assembly
                        .getattr("children")?
                        .call_method1("remove", (part,))?;
                }
                Arc::make_mut(&mut t.groups).remove(&child.owner);
                t.remove(&uid);
            } else {
                remove_cut(t, &uid)?;
            }
        }
    }
    // A plain solid acquires a stock source when its first cut is attached.
    // Bind its new stock node before checking the expanded graph.
    for b in row
        .joint
        .roles
        .as_object_mut()
        .into_iter()
        .flat_map(|m| m.values_mut())
    {
        if b["row"].is_null() {
            if let Some((uid, r)) = placement(b).and_then(|uid| Some((uid, t.owners.get(uid)?))) {
                row.inputs
                    .retain(|i| !matches!(i,Reference::Placement{placement} if placement==uid));
                row.inputs.push(Reference::Axis {
                    sweep: r.clone(),
                    at: table::Station::End("end".into()),
                    point: None,
                });
                b["row"] = json!(r);
            }
        }
    }
    for uid in row.joint.local["added"].as_array().into_iter().flatten() {
        if let Some(child) = uid.as_str().and_then(|id| t.rows.get(id)) {
            contents.push(local_content(child));
        }
    }
    row.joint.contents = json!(contents);
    row.joint.bindings = json!(bindings);
    Ok(())
}
/// Expand a nested detail using the roles and member placements of its parent.
fn prepare_child(
    scene: &Obj<'_>,
    t: &mut LiveTable,
    row: &Row,
    key: &str,
    spec: &Value,
    bindings: &mut Vec<Value>,
    many: Option<&BTreeMap<String, Vec<String>>>,
    numbers: Option<&expr::Values>,
) -> PyResult<Row> {
    let uid = content_ids(row, key).0;
    let mut child_roles = spec["roles"].clone();
    for binding in child_roles
        .as_object_mut()
        .ok_or_else(|| err("Missing child roles"))?
        .values_mut()
    {
        let extra = binding.as_object().cloned();
        let name = binding
            .as_str()
            .or_else(|| binding["placement"].as_str())
            .and_then(|s| s.strip_prefix('@'))
            .ok_or_else(|| err("Expected child role reference"))?;
        *binding = if let Some(role) = row.joint.roles.get(name) {
            role.clone()
        } else if let Some(uid) = many.and_then(|m| m.get(name)).and_then(|v| v.first()) {
            member_binding(t, uid)
        } else {
            let owner = content_ids(row, name).1;
            if !t.groups.contains_key(&owner) {
                return Err(err("Missing child role part"));
            }
            json!({"placement":owner})
        };
        for (k, v) in extra
            .into_iter()
            .flatten()
            .filter(|(k, _)| k != "placement")
        {
            binding[k] = v;
        }
    }
    let mut child: Row = serde_json::from_value(json!({
        "kind":"junction","uid":uid,"junction":row.uid,"parent":row.uid,"key":key,
        "detail":spec["detail"],"roles":child_roles,"overrides":spec["params"]
    }))
    .map_err(err)?;
    if let Some(old) = t.rows.get(&uid) {
        child.joint.local = old.joint.local.clone();
        child.joint.contents = old.joint.contents.clone();
    }
    for (param, value) in child.joint.overrides.as_object_mut().into_iter().flatten() {
        if value.is_string() {
            if let Some(params) = numbers {
                *value = json!(expr::field(value, params, &expr::Values::new()).map_err(err)?);
                continue;
            }
            bindings.push(json!({"row":uid,"field":format!("/overrides/{param}"),"param":value}));
            *value = json!(0.);
        }
    }
    // The child resolves its assembly and ancestor chain through the table.
    t.insert(row.clone()).map_err(err)?;
    let preset = detail(t, &child)?;
    prepare(scene, t, &mut child, &preset)?;
    // A captured junction becomes a child: its assembly moves under ours.
    if t.adopt.contains(&child.owner) {
        if let Some(own) = t.groups.get(&row.owner).copied() {
            let _ = own;
            capture::reparent(scene, t, &child.owner, &row.owner)?;
        }
    }
    t.insert(child.clone()).map_err(err)?;
    Ok(child)
}

/// A stored station binding reads the source member's stock and its profile
/// sketch even when the Repeat's layout does not move.
pub(super) fn bind_station_inputs(t: &LiveTable, binding: &Value, inputs: &mut Vec<Reference>) {
    let Some((repeat, _, part)) = station_of(binding) else {
        return;
    };
    let Some(source) = repeat::copies::source_member(t, &repeat, &part)
        .and_then(|uid| t.owners.get(&uid))
        .and_then(|id| t.rows.get(id))
    else {
        return;
    };
    let axis = Reference::Axis {
        sweep: source.uid.clone(),
        at: table::Station::End("end".into()),
        point: None,
    };
    if !inputs.contains(&axis) {
        inputs.push(axis);
    }
    if let Some(id) = source.sweep.as_ref().and_then(|s| s.profile.sketch.as_ref()) {
        let sketch = Reference::Row { row: id.clone() };
        if !inputs.contains(&sketch) {
            inputs.push(sketch);
        }
    }
}

/// A loose part bound in a role and anchored to a face of another role's
/// member (a plate drawn on a column flange, then bolted through it) would
/// read that member's result while the junction cuts it: a cycle. Its
/// anchored end is pinned where it is, and it remembers the member it rests
/// on so capture still gathers it with that member.
fn rest_parts(scene: &Obj<'_>, t: &mut LiveTable, roles: &serde_json::Map<String, Value>) -> PyResult<()> {
    let members: HashSet<String> = roles.values().filter_map(|b| placement(b).map(String::from)).collect();
    for b in roles.values() {
        let Some(uid) = placement(b) else { continue };
        let Some(r) = t.owners.get(uid).and_then(|id| t.rows.get(id)).filter(|r| r.kind == "sweep" && r.junction.is_none()).cloned() else { continue };
        let Some(s) = r.sweep.as_deref() else { continue };
        let Some(ends) = &s.path.ends else { continue };
        let on: Vec<String> = ends
            .iter()
            .filter_map(|e| match e {
                sweep::End::Anchored { to: Reference::Element { path, .. }, .. } => path.last().cloned(),
                _ => None,
            })
            .filter(|m| m != uid && members.contains(m))
            .collect();
        if on.is_empty() {
            continue;
        }
        let Some(points) = reference::sweep_path(scene, t, &r, &s.path)? else { continue };
        // The resolved path is in the part's own frame: kept as it is when the
        // path is written there, else taken to its parent's space.
        let local = if s.path.definition_space {
            DMat4::IDENTITY
        } else {
            let k = t.groups[&r.owner];
            let parent = doc::lock().node(k).and_then(|n| n.owners.first().copied());
            parent.map(reference::frame).unwrap_or(DMat4::IDENTITY).inverse() * reference::frame(k)
        };
        let mut row = (*r).clone();
        let spec = row.sweep.as_mut().unwrap();
        let pinned: Vec<[f64; 3]> = points.iter().map(|p| local.transform_point3(DVec3::from(*p)).to_array()).collect();
        spec.path.points = pinned.clone();
        spec.path.ends = None;
        spec.path.rests_on = on.first().cloned();
        row.inputs.retain(|i| !matches!(i, Reference::Element { path, .. } if path.last().is_some_and(|m| on.contains(m))));
        t.pending.insert(row.uid.clone());
        t.insert(row).map_err(err)?;
    }
    Ok(())
}

/// The junction's assembly: created beside `main` (in its parent's
/// children), or under the parent junction's assembly for a child.
pub(super) fn ensure_assembly(
    scene: &Obj<'_>,
    t: &mut LiveTable,
    row: &mut Row,
    p: &presets::Preset,
    main: &str,
) -> PyResult<()> {
    let owner = id(&row.uid, "owner");
    if let Some(old) = t.rows.get(&row.uid) {
        if old.kind != "junction" || old.owner != owner {
            return Err(err("Junction identity collision"));
        }
        row.frames = old.frames.clone();
        row.joint.params = old.joint.params.clone();
    } else {
        if t.groups.contains_key(&owner) {
            return Err(err("Junction assembly already exists"));
        }
        let py = scene.py();
        let g = py.import("built_core.group")?.getattr("Group")?.call0()?;
        g.setattr("uid", &owner)?;
        g.setattr("name", &p.name)?;
        g.setattr("xform", crate::math::Matrix4::from(DMat4::IDENTITY))?;
        g.setattr(
            "ifc",
            to_py(py, &json!({"class":"IfcElementAssembly","name":p.name}))?,
        )?;
        p.record(&g, false)?;
        g.setattr("ext", to_py(py, &json!({"built.live":{"row":row.uid}}))?)?;
        let parent = if let Some(parent) = row.joint.parent.as_deref() {
            t.rows
                .get(parent)
                .and_then(|p| t.groups.get(&p.owner))
                .copied()
        } else {
            // Beside the Repeat for a member of its copy: copies are laid
            // out again whenever the Repeat runs (audit M16).
            let beside = repeat::copies::outermost_assembly(t, t.groups[main]).unwrap_or(t.groups[main]);
            doc::lock()
                .node(beside)
                .and_then(|n| n.owners.first().copied())
        };
        let siblings = match parent
            .and_then(|k| doc::lock().handle_ref(py, k))
            .and_then(|g| g.bind(py).getattr("children").ok())
        {
            Some(children) => children,
            None => scene.getattr("groups")?,
        };
        // A newly placed family remains the last sibling, as ordinary
        // placement callers expect. Keep its assembly immediately beside it.
        let fill = row
            .joint
            .roles
            .get("hosted")
            .filter(|b| b["attached"] == true)
            .and_then(placement)
            .and_then(|uid| group(py, t, uid));
        if let Some(index) = fill.and_then(|f| siblings.call_method1("index", (f,)).ok()) {
            siblings.call_method1("insert", (index, &g))?;
        } else {
            siblings.call_method1("append", (&g,))?;
        }
        crate::structure::file_sweep(scene, &g, "", false)?;
        Arc::make_mut(&mut t.groups).insert(owner.clone(), g.getattr("_doc_key")?.extract()?);
    }
    row.owner = owner;
    Ok(())
}
pub(super) fn release(scene: &Obj<'_>, t: &mut LiveTable, j: &Row) -> PyResult<()> {
    for uid in t.owned.get(&j.uid).cloned().unwrap_or_default() {
        let mut r = (*t.rows[&uid]).clone();
        if let Some(anchor) = &r.anchor {
            if let Reference::Frame { junction, frame } = &anchor.reference {
                let m = local_frame(t, &r.owner, junction, frame)
                    .or_else(|| {
                        let frame = j.frames.get(frame)?;
                        Some(
                            reference::frame(*t.groups.get(&r.owner)?).inverse()
                                * reference::frame(*t.groups.get(&j.owner)?)
                                * DMat4::from_cols_array(frame),
                        )
                    })
                    .ok_or_else(|| err("Missing last good frame"))?;
                if let Some(cut::Cutter::Plane(p)) = &mut r.cutter {
                    p.origin = m.w_axis.truncate().to_array();
                    p.normal = Some(m.z_axis.truncate().normalize().to_array());
                }
                if let Some(cut::Cutter::Hole(h)) = &mut r.cutter {
                    let base = h
                        .frame
                        .as_ref()
                        .map(DMat4::from_cols_array)
                        .unwrap_or(DMat4::IDENTITY);
                    h.frame = Some(
                        (m * base * DMat4::from_translation(DVec3::Z * anchor.offset / 1000.))
                            .to_cols_array(),
                    );
                }
                r.offset = Some(anchor.offset);
                r.anchor = None;
            }
        }
        if r.kind == "repeat" && r.repeat.run["junction"] == j.uid {
            if let Some(name) = r.repeat.run["frame"].as_str() {
                let frame = local_frame(t, &r.owner, &j.uid, name)
                    .ok_or_else(|| err("Missing last good grid frame"))?;
                r.repeat.run = json!({"basis":frame.to_cols_array(),"axis":r.repeat.run["axis"]});
            }
        }
        r.junction = None;
        r.key = None;
        r.joint.parent = None;
        t.insert(r).map_err(err)?;
        t.pending.insert(uid);
    }
    if let Some(g) = group(scene.py(), t, &j.owner) {
        let record = g.getattr("ifc")?.call_method0("copy")?;
        let role_owners: BTreeMap<_, _> = j
            .joint
            .roles
            .as_object()
            .into_iter()
            .flat_map(|r| r.iter())
            .filter_map(|(name, b)| {
                let uid = b["placement"]
                    .as_str()
                    .or_else(|| b["placement"].as_array()?.last()?.as_str())?;
                Some((name.as_str(), uid))
            })
            .collect();
        let main = role_owners
            .get("main")
            .or_else(|| role_owners.get("host"))
            .or_else(|| role_owners.values().next());
        let related: Vec<_> = role_owners.values().filter(|u| Some(*u) != main).collect();
        let realizing: Vec<_> = j
            .joint
            .contents
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c["placement"].as_str())
            .collect();
        let export = json!({
            "uid": j.uid, "owner": j.owner, "parent": j.joint.parent,
            "roles": j.joint.roles, "meeting": j.joint.meeting, "takes":j.joint.takes,
            "detail": j.joint.detail, "contents": j.joint.contents,
            "params": j.joint.params, "overrides": j.joint.overrides, "state": j.state,
        });
        record.set_item("junction_export", to_py(scene.py(), &export)?)?;
        record.set_item("connects",to_py(scene.py(),&json!({"relating":main,"related":related,"realizing":realizing,"type":j.joint.detail["name"]}))?)?;
        g.setattr("ifc", record)?;
    }
    Ok(())
}

/// The outermost Repeat a role binding's member is a copy (or the source)
/// of: what "every copy" means for the Junction tool.
pub(super) fn along_repeat(scene: &Obj<'_>, t: &LiveTable, roles: &Value) -> Option<String> {
    let py = scene.py();
    let mut found = None;
    for b in roles.as_object()?.values() {
        if let Some(row) = b["row"].as_str().and_then(|id| t.rows.get(id)).filter(|r| r.kind == "repeat") {
            found = Some(row.uid.clone());
        }
        let Some(uid) = placement(b) else { continue };
        let Some(g) = group(py, t, uid) else { continue };
        let path: Vec<String> = scene.call_method1("occurrence_path", (&g,)).ok()?.extract().ok()?;
        for p in &path {
            if let Some(r) = t.owners.get(p).and_then(|id| t.rows.get(id)).filter(|r| r.kind == "repeat") {
                found.get_or_insert(r.uid.clone());
                // The outermost wins: the first along the path.
                found = Some(r.uid.clone());
                break;
            }
        }
        if found.is_none() {
            if let Some(r) = t.rows.values().find(|r| r.kind == "repeat" && r.source.as_deref() == Some(uid)) {
                found = Some(r.uid.clone());
            }
        }
    }
    // A Repeat whose source is this one's owner is outer still.
    let mut out = found?;
    while let Some(outer) = t
        .rows
        .values()
        .find(|r| r.kind == "repeat" && t.rows.get(&out).is_some_and(|inner| r.source.as_deref() == Some(inner.owner.as_str())))
    {
        out = outer.uid.clone();
    }
    Some(out)
}

/// A member as a person tells it apart: the name it was given, else (still
/// named after its section, as placed from the Library) its class and a
/// short id. `source`: the Repeat source member a copy repeats, whose
/// section the copy's name follows.
fn element_name(py: Python<'_>, t: &LiveTable, uid: &str, source: Option<&str>) -> Option<String> {
    let g = group(py, t, uid)?;
    let name = g.getattr("name").ok()?.extract::<String>().unwrap_or_default();
    let section = |id: &str| t.owners.get(id).and_then(|row| t.rows.get(row))
        .and_then(|r| r.sweep.as_ref()).and_then(|s| s.profile.name().map(str::to_owned));
    let named_after_section = section(source.unwrap_or(uid)).is_some_and(|s| s == name);
    if !name.trim().is_empty() && !named_after_section {
        return Some(name);
    }
    let class = g.getattr("ifc").ok()
        .and_then(|r| r.get_item("class").ok()?.extract::<String>().ok())
        .map(|c| c.trim_start_matches("Ifc").to_owned())
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| "Member".into());
    let id = source.unwrap_or(uid);
    Some(format!("{class} #{}", id.get(..4).unwrap_or(id)))
}

fn problem(t: &LiveTable, r: &Row, py: Python<'_>) -> Option<(String,String)> {
    if let Some(uid) = super::roles::unassigned_owner(t, r) { return Some((format!("no_role:{uid}"), "No role takes this member".into())); }
    if r.state == "ok" { return None; }
    for reference in r.references() {
        let mut current = reference;
        while let Reference::Copy { repeat, copy, part, of } = current {
            if repeat::copies::member(t,repeat,*copy,part).is_err() {
                let owner = t.rows.get(repeat).map(|row|capture::name_of(py,t,&row.owner)).unwrap_or_else(|| "Repeat".into());
                return Some(("copy_gone".into(),format!("{owner} no longer has copy {copy}")));
            }
            current = of;
        }
    }
    if r.kind != "junction" || r.joint.parent.is_some() { return None; }
    let cause = r.joint.reason["criterion"].as_str().unwrap_or(&r.state);
    let words = r.joint.reason["words"].as_str().or(r.joint.reason["message"].as_str())
        .map(str::to_owned).unwrap_or_else(|| built_types::problems::term(&r.state, Some(cause)));
    Some((cause.into(),words))
}

#[pyfunction]
pub(super) fn junction_problem_owners(scene: &Obj<'_>, cause: &str) -> PyResult<Vec<String>> {
    let py = scene.py();
    let Some(t) = current(py, root(scene)?) else {
        return Ok(Vec::new());
    };
    Ok(t.rows
        .values()
        .filter(|r| problem(&t, r, py).is_some_and(|p| p.0 == cause || (cause == "no_role" && p.0.starts_with("no_role:"))))
        .map(|r| r.owner.clone())
        .collect())
}

/// The Junctions view's rows as the tree gets them, for scripts and tests:
/// (key, name, label, kind, depth).
#[pyfunction]
pub(super) fn junction_view_rows(scene: &Obj<'_>, expanded: Vec<String>) -> PyResult<Vec<(String, String, String, String, usize)>> {
    let open: HashSet<String> = expanded.into_iter().collect();
    Ok(view_rows(scene, &open)?.into_iter().map(|(k, n, l, kind, d, _, _)| (k, n, l, kind.to_owned(), d)).collect())
}

/// The project Junctions view: by detail (default), by arrangement (the
/// meeting signatures, with how many are detailed), or the problems.
/// Rows: (key, name, label, kind, depth, count, expandable).
#[allow(clippy::type_complexity)]
pub(crate) fn view_rows(scene: &Obj<'_>, expanded: &HashSet<String>) -> PyResult<Vec<(String, String, String, &'static str, usize, usize, bool)>> {
    let py = scene.py();
    let mut out = Vec::new();
    if scene.getattr_opt("_junction_view")?.is_some_and(|v| v.eq("problems").unwrap_or(false)) {
        super::file::verify(scene, None, None)?;
    }
    let Some(t) = root(scene).ok().and_then(|k| current(py, k)) else { return Ok(out) };
    let tops: Vec<&Arc<Row>> = t.junctions.iter().filter_map(|id| t.rows.get(id)).filter(|r| r.joint.parent.is_none()).collect();
    let details = t.presets.values().filter(|p| p.primitive == "junction").count();
    if tops.is_empty() && details == 0 && !t.rows.values().any(|r| problem(&t,r,py).is_some()) {
        return Ok(out);
    }
    let mode = scene.getattr_opt("_junction_view")?.and_then(|v| v.extract::<String>().ok()).unwrap_or_else(|| "detail".into());
    let words = match mode.as_str() { "arrangement" => "By arrangement", "problems" => "Problems", _ => "By detail" };
    let problems = if mode == "problems" { t.rows.values().filter(|r|problem(&t,r,py).is_some()).count() } else { tops.iter().filter(|j| j.state != "ok").count() };
    let head = if problems > 0 { format!("{words} · {problems} to fix") } else { words.to_string() };
    out.push(("jv:".to_string(), "Junctions".to_string(), head, "junctions", 0, tops.len(), true));
    if !expanded.contains("jv:") {
        return Ok(out);
    }
    let link = |j: &Row| -> PyResult<Option<(String, String)>> {
        let Some(g) = group(py, &t, &j.owner) else { return Ok(None) };
        let address = scene.call_method1("occurrence_path", (&g,))?;
        let path: String = py.import("built_core.link_structure")?.call_method1("row_id", (address,))?.extract()?;
        let name = element_name(py, &t, &j.owner, None).unwrap_or_default();
        Ok(Some((format!("g:{path}"), name)))
    };
    // Each member by its own name, the host or main last (docs/junctions.md
    // §11): never by its section, which two problems may share.
    let member_names = |j: &Row, fallback: String| {
        let mut roles: Vec<_> = j.joint.roles.as_object().into_iter().flat_map(|r| r.iter()).collect();
        roles.sort_by_key(|(role,_)| matches!(role.as_str(), "main" | "host"));
        let names: Vec<_> = roles.into_iter().filter_map(|(role,b)| {
            let uid = meetings::bound_member(&t,b)?;
            let source = station_of(b).and_then(|(id,_,part)| repeat::copies::source_member(&t,&id,&part));
            let copy = station_of(b).and(b["station_number"].as_u64().or(b["station"].as_u64()));
            let name = element_name(py,&t,&uid,source.as_deref())
                .or_else(|| source.as_deref().and_then(|s| element_name(py,&t,s,None)))
                .or_else(|| b["member_name"].as_str().filter(|s| !s.is_empty()).map(str::to_owned))
                .unwrap_or_else(|| format!("missing {role}"));
            Some(match copy { Some(k) => format!("{name} (copy {k})"), None => name })
        }).collect();
        if names.is_empty() { fallback } else { names.join(" · ") }
    };
    let state_words = |j: &Row| match j.state.as_str() {
        "ok" => "fits".to_string(),
        _ if j.joint.reason["words"].is_string() => j.joint.reason["words"].as_str().unwrap().into(),
        s => built_types::problems::term(s, j.joint.reason["criterion"].as_str()),
    };
    match mode.as_str() {
        "arrangement" => {
            let groups = super::meetings::junction_arrangements(scene)?;
            for g in groups.try_iter()? {
                let g = g?;
                let sig: String = g.get_item("signature")?.extract()?;
                let words: String = g.get_item("arrangement")?.extract()?;
                let count: usize = g.get_item("count")?.extract()?;
                let detailed: usize = g.get_item("detailed")?.extract()?;
                let status: String = g.get_item("status")?.extract()?;
                let label = match status.as_str() { "all" => format!("all {count} detailed"), "none" => "none detailed".into(), _ => format!("{detailed} of {count} detailed") };
                out.push((format!("ja:{sig}"), words, label, "arrangement", 1, count, false));
            }
        }
        "problems" => {
            let mut causes = BTreeMap::<String, Vec<(&Row,String)>>::new();
            for j in t.rows.values() {
                if let Some((cause,words)) = problem(&t,j,py) { causes.entry(cause).or_default().push((j,words)); }
            }
            for (cause, rows) in causes {
                let key = format!("jp:{cause}");
                let open = expanded.contains(&key);
                // A member no role takes is its own group, named as its rows are.
                let title = cause.strip_prefix("no_role:").map_or_else(|| built_types::problems::heading(&cause),
                    |uid| format!("No role · {}", element_name(py, &t, uid, None).unwrap_or_else(|| capture::name_of(py, &t, uid))));
                out.push((key, title, format!("{} to fix",rows.len()), "junction-problem",1,rows.len(),true));
                if open {
                    // In a stable order, by what each row reads.
                    let mut shown = Vec::new();
                    for (j,words) in rows {
                        if let Some((key,name)) = link(j)? {
                            shown.push((member_names(j,name), words, key));
                        }
                    }
                    shown.sort();
                    for (name, words, key) in shown {
                        out.push((key, name, words,"junction-failure",2,0,false));
                    }
                }
            }
        }
        _ => {
            let mut by: BTreeMap<String, (String, Vec<&Arc<Row>>)> = BTreeMap::new();
            for j in &tops {
                let uid = j.joint.detail["uid"].as_str().unwrap_or("custom").to_string();
                let name = j.joint.detail["name"].as_str().unwrap_or("Custom").to_string();
                by.entry(uid).or_insert_with(|| (name, Vec::new())).1.push(j);
            }
            let mut groups: Vec<_> = by.into_iter().collect();
            groups.sort_by(|a, b| a.1 .0.cmp(&b.1 .0));
            for (uid, (name, uses)) in groups {
                let key = format!("jd:{uid}");
                let bad = uses.iter().filter(|j| j.state != "ok").count();
                let label = if bad > 0 { format!("Detail · {bad} to fix") } else { "Detail".into() };
                let open = expanded.contains(&key);
                out.push((key, name, label, "detail", 1, uses.len(), true));
                if open {
                    for j in uses {
                        if let Some((key, name)) = link(j)? {
                            out.push((key, member_names(j,name), state_words(j), "group", 2, 0, false));
                        }
                    }
                }
            }
        }
    }
    Ok(out)
}

pub(crate) fn labels(scene: &Obj<'_>) -> PyResult<HashMap<String, Vec<(String, String, String)>>> {
    let mut labels = HashMap::<String, Vec<_>>::new();
    let Some(t) = root(scene).ok().and_then(|k| current(scene.py(), k)) else {
        return Ok(labels);
    };
    for id in &t.junctions {
        let j = &t.rows[id];
        let Some(g) = group(scene.py(), &t, &j.owner) else {
            continue;
        };
        let address = scene.call_method1("occurrence_path", (&g,))?;
        let path: String = scene
            .py()
            .import("built_core.link_structure")?
            .call_method1("row_id", (address,))?
            .extract()?;
        let label: String = g.getattr("name")?.extract()?;
        // Under a member, its own junctions come first, then the ones nested
        // in them (a knee, its bolt group, the group's bolt), in one order.
        let mut depth = 0;
        let mut up = j.joint.parent.as_deref();
        while let Some(p) = up.and_then(|p| t.rows.get(p)) {
            depth += 1;
            up = p.joint.parent.as_deref();
        }
        let label = format!("{depth:02}\u{1f}{label}");
        for member in j
            .joint
            .roles
            .as_object()
            .into_iter()
            .flat_map(|r| r.values())
            .filter_map(|b| t.rows.get(b["row"].as_str()?))
        {
            labels.entry(member.owner.clone()).or_default().push((
                path.clone(),
                label.clone(),
                j.state.clone(),
            ));
        }
    }
    for rows in labels.values_mut() {
        rows.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        for row in rows.iter_mut() {
            if let Some((_, name)) = row.1.split_once('\u{1f}') {
                row.1 = name.to_string();
            }
        }
    }
    Ok(labels)
}
#[pyfunction]
pub(super) fn junction_markers<'p>(scene: &Obj<'p>) -> PyResult<Obj<'p>> {
    let mut marks = Vec::new();
    if let Some(t) = root(scene).ok().and_then(|k| current(scene.py(), k)) {
        let selected = scene.getattr("selection")?;
        for uid in &t.junctions {
            let j = &t.rows[uid];
            let visible = std::iter::once(j.owner.as_str())
                .chain(
                    j.joint
                        .roles
                        .as_object()
                        .into_iter()
                        .flat_map(|m| m.values())
                        .filter_map(placement),
                )
                .filter_map(|id| group(scene.py(), &t, id))
                .any(|g| selected.contains(g).unwrap_or(false));
            if visible {
                if let Some(m) = local_frame(&t, &j.owner, uid, "meet") {
                    marks.push((
                        reference::frame(t.groups[&j.owner])
                            .transform_point3(m.w_axis.truncate())
                            .to_array(),
                        j.state == "ok",
                        j.owner.clone(),
                    ));
                }
            }
        }
    }
    to_py(scene.py(), &marks)
}

fn local_content(row: &Row) -> Value {
    match row.kind.as_str() {
        "junction" => json!({"key":row.key,"junction":row.uid,"placement":id(&row.uid,"owner")}),
        "repeat" => json!({"key":row.key,"repeat":row.uid,"placement":row.owner}),
        "cut" => json!({"key":row.key,"row":row.uid}),
        _ => json!({"key":row.key,"row":row.uid,"placement":row.owner}),
    }
}

pub(super) fn forget_removed_parts(
    py: Python<'_>,
    t: &mut LiveTable,
    removed: &[String],
    seeds: &mut HashSet<String>,
) -> PyResult<()> {
    for uid in removed {
        let Some(g) = group(py, t, uid) else { continue };
        let Some(part) = metadata(&g)?.get_item("built.junction_part")? else {
            continue;
        };
        let parent: String = part.get_item("junction")?.extract()?;
        let key: String = part.get_item("key")?.extract()?;
        if *uid != id(&parent, &format!("{key}:owner")) {
            continue;
        }
        let Some(j) = t.rows.get_mut(&parent) else {
            continue;
        };
        let j = Arc::make_mut(j);
        let Some(contents) = j.joint.contents.as_array_mut() else {
            continue;
        };
        if contents.iter().any(|c| c["placement"] == *uid) {
            contents.retain(|c| c["placement"] != *uid);
            let mut removed = j.joint.local["removed"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            removed.push(json!(key));
            j.joint.local["removed"] = json!(removed);
            seeds.insert(parent);
        }
    }
    Ok(())
}
pub(super) fn forget_content(t: &mut LiveTable, row: &Row) {
    let owner = row.junction.as_ref().or(row.joint.parent.as_ref());
    let Some(parent) = owner.and_then(|id| t.rows.get_mut(id)) else {
        return;
    };
    let parent = Arc::make_mut(parent);
    let local = &mut parent.joint.local;
    let added = local["added"].as_array_mut().and_then(|items| {
        let index = items.iter().position(|id| id == &row.uid)?;
        Some(items.remove(index))
    });
    if added.is_none() {
        let mut removed = local["removed"].as_array().cloned().unwrap_or_default();
        removed.push(json!(row.key));
        local["removed"] = json!(removed);
    }
    if let Some(items) = parent.joint.contents.as_array_mut() {
        items.retain(|item| item["key"] != json!(row.key));
    }
}

pub(super) fn remove_descendants(scene: &Obj<'_>, t: &mut LiveTable, uid: &str) -> PyResult<()> {
    let mut pending = vec![uid.to_owned()];
    while let Some(parent) = pending.pop() {
        for child in t.owned.get(&parent).cloned().unwrap_or_default() {
            if let Some(j) = t.rows.get(&parent).cloned() {
                interaction::remove_member(scene,t,&j,&child)?;
            }
            let owner = t.rows.get(&child).filter(|r|r.joint.local["interaction_cut"]==true).map(|r|r.owner.clone());
            pending.push(child.clone());
            remove_cut(t, &child)?;
            if let Some(owner)=owner {along::drop_empty_stack(scene,t,&owner)?;}
        }
    }
    Ok(())
}

/// Keep an owned sweep under its assembly, using the same placement on re-expansion.
pub(super) fn place_owned_sweep(scene: &Obj<'_>, t: &mut LiveTable, row: &Row) -> PyResult<()> {
    let Some(parent) = row.junction.as_deref().filter(|_| row.kind == "sweep") else {
        return Ok(());
    };
    let key = row.key.as_deref().ok_or_else(|| err("Missing part key"))?;
    let recorded = t
        .rows
        .get(parent)
        .and_then(|j| content(j, key))
        .and_then(|c| c["placement"].as_str())
        .is_some_and(|p| p == row.owner);
    if row.owner != id(parent, &format!("{key}:owner")) && !recorded && !t.adopt.contains(&row.owner) {
        return Err(err("Invalid junction part placement"));
    }
    let owner = &t
        .rows
        .get(parent)
        .ok_or_else(|| err("Missing junction"))?
        .owner;
    let parent_key = *t
        .groups
        .get(owner)
        .ok_or_else(|| err("Missing junction assembly"))?;
    if let Some(existing) = t.groups.get(&row.owner) {
        if doc::lock()
            .node(*existing)
            .is_none_or(|n| !n.owners.contains(&parent_key))
        {
            if t.adopt.contains(&row.owner) {
                let owner = owner.clone();
                return capture::reparent(scene, t, &row.owner, &owner);
            }
            return Err(err("Part must be under its junction assembly"));
        }
        return Ok(());
    }
    let py = scene.py();
    let g = py.import("built_core.group")?.getattr("Group")?.call0()?;
    g.setattr("uid", &row.owner)?;
    g.setattr("name", key)?;
    g.setattr("xform", crate::math::Matrix4::from(DMat4::IDENTITY))?;
    let parent = group(py, t, owner).ok_or_else(|| err("Missing junction assembly"))?;
    parent.getattr("children")?.call_method1("append", (&g,))?;
    Arc::make_mut(&mut t.groups).insert(row.owner.clone(), g.getattr("_doc_key")?.extract()?);
    Ok(())
}

pub(super) fn validate_ownership(t: &mut LiveTable, row: &Row) -> PyResult<()> {
    let owner = row.junction.as_ref().or(row.joint.parent.as_ref());
    if let Some(old) = t.rows.get(&row.uid) {
        if old.junction != row.junction
            || old.joint.parent != row.joint.parent
            || old.key != row.key
        {
            return Err(err("Ownership change requires junction edit"));
        }
        if let Some(parent) = owner.and_then(|id| t.rows.get(id)) {
            let before = json!(old);
            let next = json!(row);
            if parent
                .joint
                .bindings
                .as_array()
                .into_iter()
                .flatten()
                .filter(|b| b["row"] == row.uid)
                .filter_map(|b| b["field"].as_str())
                .any(|path| before.pointer(path) != next.pointer(path))
            {
                return Err(err("Override bound fields on the junction"));
            }
        }
        return Ok(());
    }
    let Some(owner) = owner else { return Ok(()) };
    if owner == &row.uid {
        return Err(err("Junction ownership cycle"));
    }
    let key = row
        .key
        .as_deref()
        .filter(|key| !key.is_empty())
        .ok_or_else(|| err("Missing content key"))?;
    if !t.junctions.contains(owner) || row.uid != id(owner, key) {
        return Err(err("Invalid junction content identity"));
    }
    if row.joint.parent.is_some()
        && (row.kind != "junction"
            || row
                .joint
                .parent
                .as_ref()
                .is_some_and(|parent| parent != owner))
    {
        return Err(err("Invalid junction parent"));
    }
    let parent = Arc::make_mut(t.rows.get_mut(owner).unwrap());
    let mut added = parent.joint.local["added"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    added.push(json!(row.uid));
    parent.joint.local["added"] = json!(added);
    let mut contents = parent
        .joint
        .contents
        .as_array()
        .cloned()
        .unwrap_or_default();
    contents.push(local_content(row));
    parent.joint.contents = json!(contents);
    Ok(())
}
