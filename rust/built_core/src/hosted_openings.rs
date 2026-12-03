// SPDX-License-Identifier: GPL-3.0-or-later
//! Openings in rectangular prismatic hosts: a wall, a slab, a roof panel —
//! any element a hosted role names (docs/components.md, Hosting). Cut
//! dimensions are normalized to the host frame, so a cut on the reverse side
//! shares the same overlap and regeneration rules. The frame's x runs along
//! the face, y through it and z "up" the face: the projection of world Z on
//! a sloped or upright face, the host's own longest edge on a level one.
use crate::math::{mat, xyz, Vec3};
use glam::{DMat4, DVec3};
use pyo3::{
    exceptions::PyValueError,
    prelude::*,
    types::{PyDict, PyList},
};
type Obj<'p> = Bound<'p, PyAny>;
type Rect = [f64; 4]; // left, sill, right, head
type Face = (usize, Vec<DVec3>, Vec<Vec<DVec3>>);
const EPS: f64 = 1e-7;

/// "Up" on a face of normal `n`: world Z projected on the face, or `None`
/// for a level face (a slab's top), whose up comes from the host's edges.
pub(crate) fn face_up(n: DVec3) -> Option<DVec3> {
    let n = n.normalize_or_zero();
    (n.z.abs() < 0.999)
        .then(|| (DVec3::Z - n * n.z).try_normalize())
        .flatten()
}

/// A direction read the same whichever way it was found: its largest
/// component positive.
fn canonical(d: DVec3) -> DVec3 {
    let a = d.abs();
    let k = if a.x >= a.y && a.x >= a.z { d.x } else if a.y >= a.z { d.y } else { d.z };
    if k < 0. { -d } else { d }
}

/// What a hosted copy declares (its `host_role`): the host classes it may
/// sit in, the plan symbol drawn in its opening and its default sill. A
/// copy without one is hosted the way older files were (by the legacy
/// table below), or not at all.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HostRole {
    pub hosts: Vec<String>,
    pub symbol: String,
    /// Metres from the host face's lower edge.
    pub sill: f64,
    pub offset: f64,
    /// The copy's class and the hosted detail it names (the Library's
    /// choice), for the place tool to know what the detail will cut.
    pub class: String,
    pub detail: Option<String>,
    pub aperture: serde_json::Value,
}

/// Walls: what a role naming no host class sits in (every hosted copy did
/// before roles named their hosts).
pub(crate) const DEFAULT_HOSTS: &[&str] = &["IfcWall"];

/// Older files and copies placed before roles were declared: their hosted
/// door or window took its symbol and sill from its class. Data for reading
/// those files only; a new copy declares its role.
const LEGACY_ROLES: &[(&str, &str, f64)] =
    &[("IfcDoor", "swing", 0.), ("IfcWindow", "sash", 0.9), ("IfcOpeningElement", "", 0.)];

/// An element drawn and classified before roles were declared (a box
/// classed as a door standing in a wall): still found as hosted by the
/// meeting index, from the same legacy table.
pub(crate) fn legacy_hosted(class: &str) -> bool {
    LEGACY_ROLES.iter().any(|(c, ..)| *c == class)
}

impl HostRole {
    pub(crate) fn from_json(v: &serde_json::Value) -> Option<Self> {
        let o = v.as_object()?;
        let hosts: Vec<String> = o
            .get("hosts")
            .or_else(|| o.get("class"))
            .and_then(|c| c.as_array())
            .map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_owned)).collect())
            .filter(|h: &Vec<String>| !h.is_empty())
            .unwrap_or_else(|| DEFAULT_HOSTS.iter().map(|s| (*s).to_owned()).collect());
        Some(Self {
            hosts,
            symbol: o.get("symbol").and_then(|s| s.as_str()).unwrap_or("").to_owned(),
            sill: o.get("sill").and_then(|s| s.as_f64()).unwrap_or(0.) / 1000.,
            offset: o.get("offset").and_then(|v| v.as_f64()).unwrap_or(0.) / 1000.,
            class: o.get("fill_class").and_then(|s| s.as_str()).unwrap_or("").to_owned(),
            aperture: o.get("aperture").cloned().unwrap_or_default(),
            detail: o.get("detail").and_then(|s| s.as_str()).map(str::to_owned),
        })
    }
    pub(crate) fn to_json(&self) -> serde_json::Value {
        let mut v = serde_json::json!({"hosts": self.hosts, "symbol": self.symbol, "sill": self.sill * 1000.});
        if self.offset != 0. { v["offset"] = (self.offset * 1000.).into(); }
        if !self.aperture.is_null() {
            v["aperture"] = self.aperture.clone();
        }
        if !self.class.is_empty() {
            v["fill_class"] = self.class.clone().into();
        }
        if let Some(d) = &self.detail {
            v["detail"] = d.clone().into();
        }
        v
    }
    fn legacy(class: &str) -> Option<Self> {
        LEGACY_ROLES.iter().find(|(c, ..)| *c == class).map(|&(_, symbol, sill)| Self {
            hosts: DEFAULT_HOSTS.iter().map(|s| (*s).to_owned()).collect(),
            symbol: symbol.to_owned(),
            sill,
            offset: 0.,
            class: class.to_owned(),
            detail: None,
            aperture: serde_json::Value::Null,
        })
    }
    /// A placement's role: its declared `host_role`, else (older copies
    /// marked `library_host: "wall"`, or already in a wall) the legacy one.
    pub(crate) fn of(g: &Obj) -> PyResult<Option<Self>> {
        let ext = g.getattr("ext")?;
        if let Some(role) = optional(&ext, "host_role")? {
            let v: serde_json::Value = serde_json::from_str(
                &g.py().import("json")?.call_method1("dumps", (role,))?.extract::<String>()?,
            )
            .unwrap_or_default();
            return Ok(Self::from_json(&v));
        }
        let marked = optional(&ext, "library_host")?.is_some_and(|v| v.eq("wall").unwrap_or(false))
            || optional(&ext, "wall_host")?.is_some();
        if !marked {
            return Ok(None);
        }
        let ifc = g.getattr("ifc")?;
        let class = optional(&ifc, "class")?
            .and_then(|c| c.extract::<String>().ok())
            .unwrap_or_default();
        Ok(Some(Self::legacy(&class).unwrap_or(Self {
            hosts: DEFAULT_HOSTS.iter().map(|s| (*s).to_owned()).collect(),
            symbol: String::new(),
            sill: 0.,
            offset: 0.,
            class,
            detail: None,
            aperture: serde_json::Value::Null,
        })))
    }
    pub(crate) fn takes(&self, class: &str) -> bool {
        self.hosts.iter().any(|h| built_types::hosting::is_class(class, h))
    }
}

/// Native length parameters are in mm. Imported length properties are in metres.
pub(crate) fn aperture_size(g: &Obj, mut size: [f64; 2]) -> PyResult<[f64; 2]> {
    let record = g.getattr("ifc")?;
    let Some(psets) = optional(&record, "psets")? else { return Ok(size) };
    let role = HostRole::of(g)?;
    let length = |set: &str, name: &str| -> Option<f64> {
        let field = psets.get_item(set).ok()?.get_item(name).ok()?;
        field.get_item("value").unwrap_or(field).extract::<f64>().ok()
            .filter(|v| v.is_finite() && *v > 0.)
    };
    for (i, (axis, legacy)) in [("width", ["Opening Width", "Rough Width"]),
                                 ("height", ["Opening Height", "Rough Height"])].iter().enumerate() {
        let binding = role.as_ref().and_then(|r| r.aperture.get(*axis)).and_then(|v| v.as_str());
        let value = match binding {
            Some(name) => length("Built_Parameters", name).map(|mm| mm / 1000.)
                .or_else(|| length(".rfa parameters", name)),
            None => legacy.iter().find_map(|name| length(".rfa parameters", name)),
        };
        if let Some(value) = value { size[i] = value; }
    }
    Ok(size)
}

/// The symbol a hosted fill draws in its opening: its link's (written when
/// placed), else its role's.
pub(crate) fn symbol_of(fill: &Obj) -> PyResult<String> {
    if let Some(link) = optional(&fill.getattr("ext")?, "wall_host")? {
        if let Some(s) = optional(&link, "symbol")? {
            return s.extract();
        }
    }
    Ok(HostRole::of(fill)?.map(|r| r.symbol).unwrap_or_default())
}
/// Conventional opening symbol in the same frame as the fitted family.
/// `kind` is the role's symbol: `swing` (a leaf's arc), `sash` (a sash's
/// hinge lines), anything else none.
pub(crate) fn symbol(corners: [DVec3; 4], front: DVec3, kind: &str, flipped: bool) -> Vec<[DVec3; 2]> {
    let [a, b, c, d] = corners;
    let (hinge, tip, high) = if flipped { (b, a, c) } else { (a, b, d) };
    if kind != "swing" && kind != "sash" {
        return vec![];
    }
    if kind == "sash" {
        let latch = if flipped { (a + d) * 0.5 } else { (b + c) * 0.5 };
        return vec![[hinge, latch], [latch, high]];
    }
    let radial = tip - hinge;
    let forward = front.normalize_or_zero() * radial.length();
    let mut lines = vec![[hinge, hinge + forward]];
    let mut previous = tip;
    for i in 1..=16 {
        let angle = std::f64::consts::FRAC_PI_2 * i as f64 / 16.;
        let next = hinge + radial * angle.cos() + forward * angle.sin();
        lines.push([previous, next]);
        previous = next;
    }
    lines
}

fn err() -> PyErr {
    PyValueError::new_err("The host face cannot define a rectangular opening.")
}
fn valid(r: Rect, others: &[Rect]) -> bool {
    let [l, b, h, t] = r;
    r.iter().all(|x| x.is_finite())
        && l > EPS
        && h < 1. - EPS
        && b >= -EPS
        && t < 1. - EPS
        && h - l > EPS
        && t - b > EPS
        && others
            .iter()
            .all(|&[a, z, c, d]| h < a - EPS || l > c + EPS || t < z - EPS || b > d + EPS)
}
fn ring(points: &[(f64, f64)], y: f64) -> Vec<DVec3> {
    points.iter().map(|&(x, z)| DVec3::new(x, y, z)).collect()
}
fn outline([l, b, r, t]: Rect) -> [(f64, f64); 4] {
    [(l, b), (r, b), (r, t), (l, t)]
}
fn prism(r: Rect) -> Vec<Vec<DVec3>> {
    let corners = outline(r);
    let a = ring(&corners, 0.);
    let b = ring(&corners, 1.);
    let mut faces = vec![a.clone(), b.iter().rev().copied().collect()];
    for i in 0..4 {
        let j = (i + 1) % 4;
        faces.push(vec![a[j], a[i], b[i], b[j]]);
    }
    faces
}
fn skin(cuts: &[Rect]) -> Vec<Face> {
    let mut flush: Vec<_> = cuts.iter().copied().filter(|r| r[1] <= EPS).collect();
    flush.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut outer = vec![(0., 0.)];
    let base = prism([0., 0., 1., 1.]);
    let mut out = vec![];
    let mut x = 0.;
    for [l, _, r, t] in flush {
        outer.extend([(l, 0.), (l, t), (r, t), (r, 0.)]);
        out.push((2, prism([x, 0., l, 1.]).remove(2), vec![]));
        x = r;
    }
    out.push((2, prism([x, 0., 1., 1.]).remove(2), vec![]));
    outer.extend([(1., 0.), (1., 1.), (0., 1.)]);
    for side in 0..2 {
        let mut rim = ring(&outer, side as f64);
        let mut holes = vec![];
        for r in cuts.iter().filter(|r| r[1] > EPS) {
            let mut h = ring(&outline(*r), side as f64);
            if side == 0 {
                h.reverse();
            }
            holes.push(h);
        }
        if side == 1 {
            rim.reverse();
        }
        out.push((side, rim, holes));
    }
    for (i, p) in base.into_iter().enumerate().skip(3) {
        out.push((i, p, vec![]));
    }
    for &r in cuts {
        for (i, mut p) in prism(r).into_iter().enumerate().skip(2) {
            if i == 2 && r[1] <= EPS {
                continue;
            }
            p.reverse();
            out.push((6, p, vec![]));
        }
    }
    out
}
fn pose(g: &Obj) -> PyResult<DMat4> {
    if let Some(key) = g.getattr_opt("_doc_key")? {
        return Ok(crate::live::occurrence_frame(key.extract()?));
    }
    let m = g.getattr("xform")?;
    if m.is_none() {
        Ok(DMat4::IDENTITY)
    } else {
        mat(&m)
    }
}
fn optional<'p>(dict: &Obj<'p>, key: &str) -> PyResult<Option<Obj<'p>>> {
    if dict.is_none() {
        return Ok(None);
    }
    Ok(Some(dict.call_method1("get", (key,))?).filter(|v| !v.is_none()))
}
/// An inspector choice, or the named detail on a template that predates
/// declared host roles. A Library suggestion on a role is provisional
/// until placement identifies the actual host.
pub(crate) fn picked_detail(ext: &Obj) -> PyResult<Option<String>> {
    let Some(detail) = optional(ext, "junction")? else { return Ok(None) };
    let picked = match optional(ext, "junction_picked")? {
        Some(flag) => flag.is_truthy()?,
        None => optional(ext, "host_role")?.is_none(),
    };
    Ok(if picked { detail.extract().ok() } else { None })
}
/// "Up" on a host's face of normal `n` (world): world Z on the face, else
/// along the longest edge of the host's face that has this normal, so a
/// slab turned in plan gets a frame along its own sides.
fn host_up(wall: &Obj, n: DVec3) -> PyResult<DVec3> {
    if let Some(up) = face_up(n) {
        return Ok(up);
    }
    let w = pose(wall)?;
    let mut best: Option<(f64, DVec3)> = None;
    for f in wall.getattr("mesh")?.getattr("faces")?.try_iter()? {
        let ring = f?
            .getattr("vertices")?
            .try_iter()?
            .map(|p| Ok(w.transform_point3(xyz(&p?)?)))
            .collect::<PyResult<Vec<_>>>()?;
        let mut newell = DVec3::ZERO;
        for (i, a) in ring.iter().enumerate() {
            newell += a.cross(ring[(i + 1) % ring.len()]);
        }
        if newell.normalize_or_zero().dot(n).abs() < 0.9999 {
            continue;
        }
        for (i, a) in ring.iter().enumerate() {
            let e = ring[(i + 1) % ring.len()] - *a;
            if best.is_none_or(|(l, _)| e.length() > l + EPS) {
                best = Some((e.length(), e));
            }
        }
    }
    let up = best
        .map(|(_, e)| (e - n * e.dot(n)).normalize_or_zero())
        .filter(|e| *e != DVec3::ZERO)
        .unwrap_or(DVec3::Y);
    Ok(canonical(up))
}
// Measure the host envelope in the selected face frame.
fn initial_frame(wall: &Obj, n: DVec3) -> PyResult<DMat4> {
    let mesh = wall.getattr("mesh")?;
    let faces = mesh.getattr("faces")?;
    if !faces.is_truthy()? || wall.getattr("children")?.is_truthy()? {
        return Err(err());
    }
    let w = pose(wall)?;
    let up = host_up(wall, n)?;
    let u = up.cross(n).normalize_or_zero();
    let v = -n;
    let axes = DMat4::from_cols(
        u.extend(0.),
        v.extend(0.),
        up.extend(0.),
        DVec3::ZERO.extend(1.),
    );
    let to_frame = axes.inverse() * w;
    let mut lo = DVec3::splat(f64::INFINITY);
    let mut hi = -lo;
    for p in mesh.getattr("vertices")?.try_iter()? {
        let p = to_frame.transform_point3(xyz(&p?.getattr("position")?)?);
        lo = lo.min(p);
        hi = hi.max(p);
    }
    let frame = w.inverse() * axes * DMat4::from_translation(lo) * DMat4::from_scale(hi - lo);
    if !frame.inverse().is_finite() {
        return Err(err());
    }
    Ok(frame)
}
fn vertices(r: &[DVec3], m: DMat4) -> Vec<Vec3> {
    r.iter().map(|&p| m.transform_point3(p).into()).collect()
}
// Compare rings independent of their first vertex and winding. Definition
// copies have fresh element keys, including after a save/load round trip.
fn same_ring(a: &[DVec3], b: &[DVec3]) -> bool {
    a.len() == b.len()
        && b.iter().enumerate().any(|(j, p)| {
            p.abs_diff_eq(a[0], EPS)
                && [false, true].iter().any(|&reverse| {
                    a.iter().enumerate().all(|(i, q)| {
                        let k = if reverse { j + b.len() - i } else { j + i };
                        q.abs_diff_eq(b[k % b.len()], EPS)
                    })
                })
        })
}
fn same_face(a: &Face, b: &Face) -> bool {
    same_ring(&a.1, &b.1)
        && a.2.len() == b.2.len()
        && a.2.iter().all(|r| b.2.iter().any(|h| same_ring(r, h)))
}
fn mesh_for<'p>(wall: &Obj<'p>, frame: DMat4, before: &[Rect], cuts: &[Rect]) -> PyResult<Obj<'p>> {
    let py = wall.py();
    let mesh = py
        .import("built_core.group")?
        .call_method1("_copy_definition_mesh", (wall.getattr("mesh")?,))?;
    let old = skin(before);
    let mut desired = skin(cuts);
    let read = |ring: &Obj| {
        ring.try_iter()?
            .map(|p| Ok(frame.inverse().transform_point3(xyz(&p?)?)))
            .collect::<PyResult<Vec<_>>>()
    };
    let mut attrs: Vec<Option<Obj>> = vec![None; 6];
    let mut drop_faces = vec![];
    let mut obsolete_edges = std::collections::HashSet::new();
    for e in mesh.getattr("edges")?.try_iter()? {
        let e = e?;
        if e.getattr("faces")?.len()? > 0 {
            obsolete_edges.insert(e.getattr("key")?.extract::<u128>()?);
        }
    }
    let mut matched = 0;
    for f in mesh.getattr("faces")?.try_iter()? {
        let f = f?;
        let shape = (
            0,
            read(&f.getattr("vertices")?)?,
            f.getattr("holes")?
                .try_iter()?
                .map(|r| read(&r?))
                .collect::<PyResult<_>>()?,
        );
        let Some(source) = old.iter().find(|shape0| same_face(shape0, &shape)) else {
            continue;
        };
        matched += 1;
        if source.0 < 6 {
            attrs[source.0] = Some(f.getattr("attrs")?);
        }
        if let Some(i) = desired.iter().position(|next| same_face(next, &shape)) {
            desired.remove(i);
        } else {
            drop_faces.push(f);
        }
    }
    if matched != old.len() {
        return Err(PyValueError::new_err(
            "The host's faces have changed since the opening was placed",
        ));
    }
    for f in drop_faces {
        mesh.call_method1("remove_face", (f,))?;
    }
    for (role, outer, holes) in desired {
        let hs: Vec<_> = holes.iter().map(|r| vertices(r, frame)).collect();
        let f = mesh.call_method1("add_face", (vertices(&outer, frame), hs))?;
        if let Some(Some(a)) = attrs.get(role) {
            f.getattr("attrs")?.call_method1("update", (a,))?;
        }
    }
    let edges = mesh
        .getattr("edges")?
        .try_iter()?
        .collect::<PyResult<Vec<_>>>()?;
    for e in edges {
        if obsolete_edges.contains(&e.getattr("key")?.extract::<u128>()?)
            && e.getattr("faces")?.len()? == 0
        {
            mesh.call_method1("remove_edge", (e,))?;
        }
    }
    mesh.call_method0("purge_debris")?;
    Ok(mesh)
}
fn frame(wall: &Obj, normal: DVec3) -> PyResult<DMat4> {
    if let Some(entries) = optional(&wall.getattr("ifc")?, "openings")? {
        for entry in entries.try_iter()? {
            if let Some(saved) = optional(&entry?, "frame")? {
                let f = DMat4::from_cols_array(&saved.extract()?);
                let world = pose(wall)? * f;
                if world.y_axis.truncate().normalize().dot(normal).abs() > 0.99999 {
                    return Ok(f);
                }
            }
        }
    }
    initial_frame(wall, normal)
}
/// Project an existing cutter into the candidate's normalized face frame.
fn occupied(frame: DMat4, rect: Rect, depth: [f64; 2]) -> (DVec3, DVec3) {
    let mut lo = DVec3::splat(f64::INFINITY);
    let mut hi = -lo;
    for y in depth {
        for (x, z) in outline(rect) {
            let p = frame.transform_point3(DVec3::new(x, y, z));
            lo = lo.min(p);
            hi = hi.max(p);
        }
    }
    (lo, hi)
}

fn entry_volume(entry: &Obj, wall: &Obj, to: DMat4) -> PyResult<Option<(DVec3, DVec3)>> {
    let Some(rect) = optional(entry, "wall_rect")? else { return Ok(None) };
    let frame = match optional(entry, "frame")? {
        Some(frame) => frame,
        None => match optional(&wall.getattr("ext")?, "opening_frame")? {
            Some(frame) => frame,
            None => return Ok(Some(occupied(DMat4::IDENTITY, rect.extract()?, [0., 1.]))),
        },
    };
    let depth = optional(entry, "depth")?.map(|v| v.extract()).transpose()?.unwrap_or([0., 1.]);
    Ok(Some(occupied(to * DMat4::from_cols_array(&frame.extract()?), rect.extract()?, depth)))
}
fn rect(points: [DVec3; 4], world: DMat4) -> PyResult<Rect> {
    let q = points.map(|p| world.inverse().transform_point3(p));
    let mut lo = q[0];
    let mut hi = q[0];
    for p in q {
        lo = lo.min(p);
        hi = hi.max(p);
    }
    if hi.y - lo.y > EPS
        || q.iter().any(|p| {
            (p.x - lo.x).abs().min((p.x - hi.x).abs()) > EPS
                || (p.z - lo.z).abs().min((p.z - hi.z).abs()) > EPS
        })
    {
        return Err(err());
    }
    if lo.z < -EPS {
        return Err(err());
    }
    Ok([lo.x, lo.z.max(0.), hi.x, hi.z])
}
/// The copy's extent through its host (m): along the frame's y, scaled.
fn depth_through(g: &Obj, world: DMat4) -> PyResult<f64> {
    let to = world.inverse() * pose(g)?;
    Ok(crate::live::component::extent(g, to)?
        .map(|(lo, hi)| (hi.y - lo.y).abs() * world.y_axis.truncate().length())
        .unwrap_or(0.))
}

pub(crate) fn resolve_host<'p>(scene: &Obj<'p>, host: &Obj<'p>) -> PyResult<Obj<'p>> {
    let uid = host.get_item("uid")?;
    let path = match optional(host, "path")? {
        Some(path) => path,
        None => PyList::new(scene.py(), [&uid])?.into_any(),
    };
    let mut wall = scene.call_method1("resolve_occurrence", (path,))?;
    if wall.is_none() {
        // Grouping after placement changes the path. The stable placement
        // uid still identifies the same member, including a Repeat station.
        wall = crate::live::linked_occurrence(scene, &uid.extract::<String>()?)?.unwrap_or_else(|| scene.py().None().into_bound(scene.py()));
    }
    Ok(wall)
}

fn restore_relative(g: &Obj, wall: &Obj, relative: &Obj) -> PyResult<()> {
    let key = g.getattr("_doc_key")?.extract()?;
    let parent = crate::doc::lock().node(key).and_then(|n| n.owners.first().copied());
    let parent = parent.map(crate::live::occurrence_frame).unwrap_or(DMat4::IDENTITY);
    let local = parent.inverse() * pose(wall)? * DMat4::from_cols_array(&relative.extract()?);
    g.setattr("xform", crate::math::Matrix4::from(local))
}

/// Place, move or remove a hosted copy. What happens to its host is the
/// hosted detail's (docs/components.md §2a): an opening through it, a
/// recess into it, or nothing at all (the copy is only linked, and follows
/// it). A host that is gone leaves the copy where it is; its junction says
/// so.
fn update(scene: &Obj, g: &Obj, remove: bool) -> PyResult<()> {
    let Some(host) = optional(&g.getattr("ext")?, "wall_host")? else {
        return Ok(());
    };
    let Some(local) = optional(&host, "profile")? else {
        return Ok(());
    }; // earlier documents used a placement-only link
    let wall = resolve_host(scene, &host)?;
    if !wall.is_none() && !remove {
        host.set_item("path", scene.call_method1("occurrence_path", (&wall,))?)?;
    }
    if wall.is_none() {
        // Placed against a host that is gone (deleted since): the copy
        // stays where it is, never moved elsewhere.
        if remove || optional(&host, "relative")?.is_some() {
            return Ok(());
        }
        return Err(PyValueError::new_err("The host is unavailable"));
    }
    if remove {
        crate::live::hosted_link(scene, &wall, g, None, 0.)?;
        return opening(scene, g, &host, &wall, &local, true, None);
    }
    let (cut, detail) = crate::live::hosted_cut(scene, &wall, g)?;
    // Another detail than the one it has (the person chose one, or a rule
    // changed): what the old one cut goes first.
    if let Some(old) = crate::live::linked_detail(scene, &wall, g)? {
        if Some(&old) != detail.as_ref() {
            crate::live::hosted_link(scene, &wall, g, None, 0.)?;
            opening(scene, g, &host, &wall, &local, true, None)?;
        }
    }
    match cut {
        crate::live::HostedCut::Nothing => link_only(scene, g, &host, &wall, &local),
        crate::live::HostedCut::Recess(depth) => {
            opening(scene, g, &host, &wall, &local, false, detail.map(|d| (d, depth)))
        }
        crate::live::HostedCut::Opening => opening(scene, g, &host, &wall, &local, false, None),
    }
}

/// A copy whose detail cuts nothing: linked to its host by its junction
/// alone, at any planar face, inside the host's outline or not.
fn link_only(scene: &Obj, g: &Obj, host: &Obj, wall: &Obj, local: &Obj) -> PyResult<()> {
    let n = DVec3::from_array(host.get_item("normal")?.extract()?).normalize_or_zero();
    let placement = pose(g)?;
    let [a, b, _, d] = local.extract::<[[f64; 3]; 4]>()?.map(|p| placement.transform_point3(DVec3::from_array(p)));
    let wall_pose = pose(wall)?;
    // The host's thickness through the face, where it is a plain solid.
    let thickness = initial_frame(wall, n).map(|f| (wall_pose * f).y_axis.truncate().length()).unwrap_or(0.);
    let mut face = DMat4::from_cols((b - a).extend(0.), (-n).extend(0.), (d - a).extend(0.), a.extend(1.));
    let depth = depth_through(g, face).unwrap_or(0.);
    face.y_axis = (-n * depth.max(1e-6)).extend(0.);
    if !face.inverse().is_finite() {
        return Err(err());
    }
    host.set_item("relative", (wall_pose.inverse() * placement).to_cols_array())?;
    let facing = DVec3::from_array(host.get_item("facing")?.extract()?);
    host.set_item("flipped", placement.transform_vector3(facing).dot(n) < 0.)?;
    // It fills no opening (it may have, under another detail).
    let record = g.getattr("ifc")?;
    if !record.is_none() {
        record.call_method1("pop", ("fills", g.py().None()))?;
    }
    crate::live::hosted_link(scene, wall, g, Some(face), thickness)
}

/// An opening or a recess in the host (`recess`: its detail and depth
/// expression); `remove` takes the copy's away.
#[allow(clippy::too_many_arguments)]
fn opening(scene: &Obj, g: &Obj, host: &Obj, wall: &Obj, local: &Obj, remove: bool, recess: Option<(String, serde_json::Value)>) -> PyResult<()> {
    let py = g.py();
    let uid = g.getattr("uid")?;
    let ifc = wall.getattr("ifc")?;
    let old_entries = optional(&ifc, "openings")?;
    let already_cut = || old_entries.as_ref().map_or(Ok(false), |old| -> PyResult<bool> {
        for o in old.try_iter()? {
            if optional(&o?, "fill_uid")?.is_some_and(|v| v.eq(&uid).unwrap_or(false)) {
                return Ok(true);
            }
        }
        Ok(false)
    });
    if remove && !already_cut()? {
        crate::live::hosted(scene, wall, g, None)?;
        return Ok(());
    }
    let normal = DVec3::from_array(host.get_item("normal")?.extract()?);
    let f = frame(wall, normal)?;
    let world = pose(wall)? * f;
    let corners = local
        .extract::<[[f64; 3]; 4]>()?
        .map(|p| DVec3::from_array(p));
    let placement = pose(g)?;
    let p = corners.map(|p| placement.transform_point3(p));
    let entries = PyList::empty(py);
    let mut cuts = Vec::new();
    let mut guid = None;
    let to_frame = f.inverse();
    if let Some(old) = old_entries {
        for o in old.try_iter()? {
            let o = o?;
            if optional(&o, "fill_uid")?.is_some_and(|v| v.eq(&uid).unwrap_or(false)) {
                guid = Some(o.get_item("guid")?);
                continue;
            }
            if !remove {
                if let Some(volume) = entry_volume(&o, wall, to_frame)? {
                    cuts.push(volume);
                }
            }
            entries.append(o)?;
        }
    }
    if !remove {
        let candidate = rect(p, world).ok().filter(|r| valid(*r, &[]));
        let changed = guid.is_some() && crate::live::wall_faces_changed(&wall)?;
        if candidate.is_none() || changed {
            let reason = if changed {
                "wall_faces"
            } else {
                "wall_edge"
            };
            if let Some(relative) = optional(&host, "relative")? {
                if crate::live::opening_conflict(scene, &wall, g, reason)? {
                    restore_relative(g, wall, &relative)?;
                    return Ok(());
                }
            }
            return Err(PyValueError::new_err(if changed { "The host faces have changed." } else { "Opening extends beyond the host face." }));
        }
        let r = candidate.unwrap();
        // A recess: as deep as its detail says, from the face the copy is
        // on; one as deep as the host is an opening.
        let depth = match recess {
            Some((detail, e)) => {
                let thickness = world.y_axis.truncate().length();
                let width = (r[2] - r[0]) * world.x_axis.truncate().length();
                let height = (r[3] - r[1]) * world.z_axis.truncate().length();
                let d = crate::live::recess_depth(scene, &detail, &e, &[
                    ("host.thickness", thickness * 1000.),
                    ("hosted.depth", depth_through(g, world)? * 1000.),
                    ("hosted.width", width * 1000.),
                    ("hosted.height", height * 1000.),
                ])? / 1000.;
                if !(d > EPS) {
                    return Err(PyValueError::new_err("A recess needs a depth"));
                }
                let k = d / thickness;
                let front = world.y_axis.truncate().dot(normal) < 0.;
                (k < 1. - EPS).then(|| if front { [0., k] } else { [1. - k, 1.] })
            }
            None => None,
        };
        let [near, far] = depth.unwrap_or([0., 1.]);
        let min = DVec3::new(r[0], near, r[1]);
        let max = DVec3::new(r[2], far, r[3]);
        if cuts.iter().any(|(lo, hi)| min.cmple(*hi + EPS).all() && max.cmpge(*lo - EPS).all()) {
            if let Some(relative) = optional(host, "relative")? {
                if crate::live::opening_conflict(scene, wall, g, "opening_overlap")? {
                    restore_relative(g, wall, &relative)?;
                    return Ok(());
                }
            }
            return Err(PyValueError::new_err("Opening overlaps another opening."));
        }
        let entry = PyDict::new(py);
        entry.set_item("frame", f.to_cols_array())?;
        entry.set_item("depth", [near, far])?;
        if let Some(id) = guid {
            entry.set_item("guid", id)?;
        }
        let id = py
            .import("core.ifc_identity")?
            .call_method1("ensure_guid", (&entry,))?;
        let cut =
            crate::live::hosted(scene, wall, g, Some((id.extract()?, f.to_cols_array(), r, depth)))?;
        entry.set_item("cut", cut)?;
        if depth.is_some() {
            entry.set_item("recess", true)?;
        }
        host.set_item(
            "relative",
            (pose(&wall)?.inverse() * placement).to_cols_array(),
        )?;
        entry.set_item("wall_rect", r)?;
        entry.set_item("fill_uid", uid)?;
        entries.append(entry)?;

        g.getattr("ifc")?.set_item("fills", id)?;
        host.set_item("sill", r[1] * world.z_axis.truncate().length())?;
        let front = host.get_item("normal")?.extract::<[f64; 3]>()?;
        let depth = world.y_axis.truncate();
        let anchor = DVec3::from_array(host.get_item("anchor")?.extract()?);
        let y = world
            .inverse()
            .transform_point3(placement.transform_point3(anchor))
            .y;
        host.set_item(
            "offset",
            if depth.dot(front.into()) < 0. {
                y
            } else {
                1. - y
            } * depth.length(),
        )?;
        let facing = DVec3::from_array(host.get_item("facing")?.extract()?);
        host.set_item(
            "flipped",
            placement.transform_vector3(facing).dot(front.into()) < 0.,
        )?;
    }
    if remove {
        crate::live::hosted(scene, wall, g, None)?;
    }
    ifc.set_item("openings", entries)?;
    Ok(())
}
pub(crate) fn place(scene: &Obj, g: &Obj) -> PyResult<()> {
    update(scene, g, false)
}

pub(crate) fn detach(scene: &Obj, g: &Obj) -> PyResult<()> {
    update(scene, g, true)
}

pub(crate) fn pick(wall: &Obj, point: DVec3, normal: DVec3) -> PyResult<Option<serde_json::Value>> {
    let Ok(f) = frame(wall, normal) else {
        return Ok(None);
    };
    let world = pose(wall)? * f;
    let y = world.inverse().transform_point3(point).y;
    if y.abs().min((1. - y).abs()) > EPS
        || world.y_axis.truncate().normalize().dot(normal).abs() < 0.99999
    {
        return Ok(None);
    }
    let world_ring = |r: Rect| {
        ring(&outline(r), y)
            .into_iter()
            .map(|p| world.transform_point3(p).to_array())
            .collect::<Vec<_>>()
    };
    let mut occupied = vec![];
    if let Some(entries) = optional(&wall.getattr("ifc")?, "openings")? {
        for o in entries.try_iter()? {
            if let Some((lo, hi)) = entry_volume(&o?, wall, f.inverse())? {
                if y >= lo.y - EPS && y <= hi.y + EPS {
                    occupied.push(world_ring([lo.x, lo.z, hi.x, hi.z]));
                }
            }
        }
    }
    Ok(Some(
        serde_json::json!({"uid":wall.getattr("uid")?.extract::<String>()?,"point":point.to_array(),"normal":normal.to_array(),"up":world.z_axis.truncate().normalize_or_zero().to_array(),"corners":world_ring([0.,0.,1.,1.]),"occupied":occupied}),
    ))
}

/// A host face for a copy whose detail cuts nothing: any planar face, its
/// own outline as the corners (world), "up" as for an opening.
pub(crate) fn pick_face(host: &Obj, ring: &[DVec3], point: DVec3, normal: DVec3) -> PyResult<serde_json::Value> {
    if ring.len() < 3 {
        return Ok(serde_json::Value::Null);
    }
    let up = host_up(host, normal)?;
    Ok(serde_json::json!({"uid": host.getattr("uid")?.extract::<String>()?, "point": point.to_array(),
        "normal": normal.to_array(), "up": up.to_array(),
        "corners": ring.iter().map(|p| p.to_array()).collect::<Vec<_>>(), "occupied": [], "cuts": "none"}))
}

/// A filled opening may cover the hit face or expose empty space. Intersect
/// the cursor ray with the recorded apertures to retain an invalid preview.
pub(crate) fn aperture_at(
    scene: &Obj,
    origin: DVec3,
    dir: DVec3,
) -> PyResult<Option<serde_json::Value>> {
    let mut best = None;
    let mut nearest = f64::INFINITY;
    for wall in crate::live::opening_targets(scene)? {
        let Some(entries) = optional(&wall.getattr("ifc")?, "openings")? else { continue };
        if wall.getattr("locked")?.is_truthy()? || wall.getattr("hidden")?.is_truthy()? { continue }
        for opening in entries.try_iter()? {
            let opening = opening?;
            let Some(local) = optional(&opening, "frame")?.or(optional(&wall.getattr("ext")?, "opening_frame")?) else { continue };
            let frame = pose(&wall)? * DMat4::from_cols_array(&local.extract()?);
            let from = frame.inverse().transform_point3(origin);
            let ray = frame.inverse().transform_vector3(dir);
            if ray.y.abs() < 1e-10 {
                continue;
            }
            let side = if ray.y > 0. { 0. } else { 1. };
            let depth: [f64; 2] = optional(&opening, "depth")?.map(|v| v.extract()).transpose()?.unwrap_or([0., 1.]);
            if side < depth[0] - EPS || side > depth[1] + EPS { continue }
            let t = (side - from.y) / ray.y;
            if t < 0. || t >= nearest {
                continue;
            }
            let q = from + ray * t;
            let Some(r) = optional(&opening, "wall_rect")? else {
                continue;
            };
            let [l, b, h, z] = r.extract::<Rect>()?;
            if q.x >= l && q.x <= h && q.z >= b && q.z <= z {
                let normal =
                    frame.y_axis.truncate().normalize() * if side == 0. { -1. } else { 1. };
                best = pick(&wall, origin + t * dir, normal)?;
                nearest = t;
            }
        }
    }
    Ok(best)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn volume(faces: &[Face]) -> f64 {
        let mut sum = 0.;
        for (_, rim, holes) in faces {
            for r in std::iter::once(rim).chain(holes) {
                for i in 1..r.len() - 1 {
                    sum += r[0].dot(r[i].cross(r[i + 1])) / 6.;
                }
            }
        }
        sum
    }
    #[test]
    fn closed_window_and_flush_door_regenerate() {
        let window = [0.1, 0.3, 0.3, 0.7];
        let door = [0.5, 0., 0.7, 0.8];
        let both = skin(&[window, door]);
        assert_eq!(both.iter().filter(|f| !f.2.is_empty()).count(), 2);
        assert_eq!(both.iter().filter(|f| f.0 == 6).count(), 7);
        assert_eq!(both.iter().filter(|f| f.0 == 2).count(), 2);
        assert!((volume(&both) - 0.76).abs() < 1e-10);
        assert!((volume(&skin(&[door])) - 0.84).abs() < 1e-10);
        assert!((volume(&skin(&[])) - 1.).abs() < 1e-10);
    }
    #[test]
    fn outlines_on_either_side_validate_in_one_host_frame() {
        let wall = DMat4::from_rotation_z(0.4) * DMat4::from_scale(DVec3::new(8., 0.2, 3.));
        let other = [0.1, 0.2, 0.3, 0.6];
        for side in [0., 1.] {
            let points = outline(other).map(|(x, z)| wall.transform_point3(DVec3::new(x, side, z)));
            let candidate = rect(points, wall).unwrap();
            assert!(valid(candidate, &[]));
            assert!(!valid(candidate, &[other]));
            assert!(!valid([0., 0., 0.15, 0.5], &[]));
        }
    }
}

/// Convert legacy box walls only when their evaluated skin matches every
/// saved aperture. A hand-edited legacy wall retains its original records.
pub(crate) fn migrate(scene: &Obj<'_>) -> PyResult<()> {
    use crate::doc;
    let Some(root) = scene
        .getattr_opt("_root")?
        .and_then(|r| r.getattr("_doc_key").ok())
        .and_then(|k| k.extract().ok())
    else {
        return Ok(());
    };
    let attr = doc::attr_id("ext").map_err(PyValueError::new_err)?;
    let walls = {
        let d = doc::lock();
        let Some(root) = d.node(root) else {
            return Ok(());
        };
        root.children
            .iter()
            .filter_map(|k| {
                let doc::value::Value::Dict(items) = d.node(*k)?.attr(attr)? else {
                    return None;
                };
                items
                    .iter()
                    .any(|(k, _)| matches!(k,doc::value::Value::Str(s) if s=="opening_frame"))
                    .then(|| d.handle_ref(scene.py(), *k))
                    .flatten()
            })
            .collect::<Vec<_>>()
    };
    for wall in walls {
        let wall = wall.bind(scene.py());
        let Some(entries) = optional(&wall.getattr("ifc")?, "openings")? else {
            continue;
        };
        let frame = optional(&wall.getattr("ext")?, "opening_frame")?
            .unwrap()
            .extract()?;
        let mut saved = Vec::new();
        let mut rects = Vec::new();
        for entry in entries.try_iter()? {
            let entry = entry?;
            if optional(&entry, "cut")?.is_some() {
                continue;
            }
            let (Some(uid), Some(r), Some(guid)) = (
                optional(&entry, "fill_uid")?,
                optional(&entry, "wall_rect")?,
                optional(&entry, "guid")?,
            ) else {
                continue;
            };
            let fill =
                scene.call_method1("resolve_occurrence", (vec![uid.extract::<String>()?],))?;
            if fill.is_none() {
                continue;
            }
            let rect = r.extract()?;
            rects.push(rect);
            saved.push((entry, fill, guid.extract()?, rect));
        }
        if saved.is_empty() || saved.len() != entries.len()? {
            continue;
        }
        let baked = wall.getattr("mesh")?;
        let Ok(base) = mesh_for(wall, DMat4::from_cols_array(&frame), &rects, &[]) else {
            continue;
        };
        wall.setattr("mesh", base)?;
        crate::live::migrate_wall(scene, wall, frame)?;
        for (entry, fill, guid, rect) in saved {
            let id = crate::live::hosted(scene, wall, &fill, Some((guid, frame, rect, None)))?;
            entry.set_item("cut", id)?;
            entry.set_item("frame", frame)?;
            entry.set_item("depth", [0., 1.])?;
            if optional(&entry, "faces")?.is_some() {
                entry.del_item("faces")?;
            }
            if let Some(host) = optional(&fill.getattr("ext")?, "wall_host")? {
                host.set_item(
                    "relative",
                    (pose(wall)?.inverse() * pose(&fill)?).to_cols_array(),
                )?;
            }
        }
        wall.setattr("mesh", baked)?;
        crate::live::finish_migration(scene)?;
    }
    Ok(())
}
