// SPDX-License-Identifier: GPL-3.0-or-later
//! Generated annotations, anchors and lost annotations
//! (docs/documentation.md §1.6).
//!
//! A view template's rules (`dimensions`: `overall`, `openings`, `rooms`,
//! `grid`; `tags`: `{classes or condition, field}`) run on every view a set
//! makes. Each item they make carries `gen` (`{rule, frame, source}`) and
//! is anchored to model points (its frame's `anchor_uid`, the world points
//! and a hold on the model vertex), so it follows the model between runs
//! the way a hand annotation does. A rerun matches items by `gen.source`:
//! an unchanged one keeps its key and the offset a person gave it (a
//! dimension's line moved off its points, a tag's text moved), a new one is
//! added, one its rule no longer makes is removed. Hand items are never
//! touched.
//!
//! A hand annotation whose model point is gone (its hold no longer resolves
//! and no vertex stands where it was) is **lost**: it stays where it was,
//! the paper marks it, and it is listed in Problems and the Handover check.
//! Lost is derived, never stored: undo the erase and it is found again.
use crate::sheets::anchors::Projector;
use crate::sheets::template::{Cut, Look};
use glam::{DMat4, DVec3};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use serde_json::{json, Map, Value as J};

type Obj<'p> = Bound<'p, PyAny>;

/// Paper millimetres between what a view shows and a generated dimension.
pub const GAP_MM: f64 = 8.0;

/// One generated dimension: world ends, their page points, the axis it
/// measures along (`h`, `v`) and its line's offset from its first point.
#[derive(Clone, Debug, PartialEq)]
pub struct Dim {
    pub source: String,
    pub a: [f64; 3],
    pub b: [f64; 3],
    pub pa: [f64; 2],
    pub pb: [f64; 2],
    pub axis: &'static str,
    pub sep: f64,
}

/// One generated tag: the model point it points at and its text.
#[derive(Clone, Debug, PartialEq)]
pub struct Tag {
    pub source: String,
    pub point: [f64; 3],
    pub page: [f64; 2],
    pub text: String,
}

/// A model point and where it lands on the page.
pub type Pt = ([f64; 2], [f64; 3]);

fn page_box(pts: &[Pt]) -> Option<([f64; 2], [f64; 2])> {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for (p, _) in pts {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    lo[0].is_finite().then_some((lo, hi))
}

/// The point that is least in `key` (ties: the lower on the page).
fn least(pts: &[Pt], key: impl Fn(&Pt) -> f64) -> Pt {
    *pts.iter()
        .min_by(|a, b| key(a).total_cmp(&key(b)).then(b.0[1].total_cmp(&a.0[1])).then(a.0[0].total_cmp(&b.0[0])))
        .expect("not empty")
}

/// The overall dimensions of what a view shows: its width below it and
/// its height on its left, `gap` mm off, between the outermost points.
pub fn overall(pts: &[Pt], gap: f64) -> Vec<Dim> {
    let Some((lo, hi)) = page_box(pts) else { return Vec::new() };
    let mut out = Vec::new();
    if hi[0] - lo[0] > 1e-6 {
        let a = least(pts, |p| p.0[0]);
        let b = least(pts, |p| -p.0[0]);
        out.push(Dim { source: "dim:overall:x".into(), a: a.1, b: b.1, pa: a.0, pb: b.0, axis: "h", sep: hi[1] + gap - a.0[1] });
    }
    if hi[1] - lo[1] > 1e-6 {
        let a = least(pts, |p| -p.0[1]);
        let b = least(pts, |p| p.0[1]);
        out.push(Dim { source: "dim:overall:y".into(), a: a.1, b: b.1, pa: a.0, pb: b.0, axis: "v", sep: lo[0] - gap - a.0[0] });
    }
    out
}

/// An element's width along its longer side on the page, `gap` mm off it
/// on the side away from `centre` (the middle of what the view shows):
/// an opening's width, a room's length. `which`: `x`, `y` or the longer.
pub fn span(source: &str, pts: &[Pt], gap: f64, centre: [f64; 2], which: Option<char>) -> Option<Dim> {
    let (lo, hi) = page_box(pts)?;
    let (w, h) = (hi[0] - lo[0], hi[1] - lo[1]);
    let across = match which {
        Some('x') => true,
        Some('y') => false,
        _ => w >= h,
    };
    let mid = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5];
    if across {
        if w < 1e-6 {
            return None;
        }
        let a = least(pts, |p| p.0[0]);
        let b = least(pts, |p| -p.0[0]);
        let sep = if mid[1] >= centre[1] { hi[1] + gap - a.0[1] } else { lo[1] - gap - a.0[1] };
        Some(Dim { source: source.into(), a: a.1, b: b.1, pa: a.0, pb: b.0, axis: "h", sep })
    } else {
        if h < 1e-6 {
            return None;
        }
        let a = least(pts, |p| -p.0[1]);
        let b = least(pts, |p| p.0[1]);
        let sep = if mid[0] <= centre[0] { lo[0] - gap - a.0[0] } else { hi[0] + gap - a.0[0] };
        Some(Dim { source: source.into(), a: a.1, b: b.1, pa: a.0, pb: b.0, axis: "v", sep })
    }
}

/// Where a tag points: the element's point nearest the middle of its page box.
pub fn tag_point(pts: &[Pt]) -> Option<Pt> {
    let (lo, hi) = page_box(pts)?;
    let mid = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5];
    pts.iter().copied().min_by(|a, b| {
        let d = |p: &Pt| (p.0[0] - mid[0]).powi(2) + (p.0[1] - mid[1]).powi(2);
        d(a).total_cmp(&d(b))
    })
}

/// Whether a point is in a storey's band (its elevation up to the next one's).
pub fn in_band(z: f64, band: Option<(f64, f64)>) -> bool {
    match band {
        None => true,
        Some((lo, hi)) => z >= lo - 1e-6 && z < hi - 1e-6,
    }
}

// ---- Projection ---------------------------------------------------------------------

/// The projector of a view of `look` with frame fields `f` (x, y, w, h,
/// scale): the same camera the frame draws through.
pub fn projector(look: &Look, f: &Map<String, J>, bounds: Option<([f64; 3], [f64; 3])>) -> Projector {
    use crate::doc::value::Value;
    use crate::sheets::camera::{frame_camera, Cam, ViewCam};
    let mut fields = crate::sheets::model::Fields::default();
    for k in ["x_mm", "y_mm", "w_mm", "h_mm", "scale_n", "rot_deg"] {
        if let Some(v) = f.get(k).and_then(J::as_f64) {
            fields.0.insert(k.into(), Value::Float(v));
        }
    }
    fields.0.insert("perspective".into(), Value::Bool(false));
    let view = ViewCam {
        target: DVec3::from_array(look.target),
        distance: 20.0,
        yaw: look.yaw,
        pitch: look.pitch,
        fov_deg: 45.0,
        perspective: false,
        two_point: false,
        lens: None,
    };
    let b = bounds.map(|(lo, hi)| (DVec3::from_array(lo), DVec3::from_array(hi)));
    let cam = frame_camera(Cam::default(), &fields, Some(&view), b);
    let n = |k: &str, d: f64| f.get(k).and_then(J::as_f64).unwrap_or(d);
    Projector::with(cam, n("x_mm", 0.0), n("y_mm", 0.0), n("w_mm", 100.0), n("h_mm", 100.0), n("scale_n", 100.0))
}

/// The page size (mm) the model's box needs in a view of `look` at 1:`n`,
/// centred on the look's target, with `pad` mm around.
pub fn natural_size(look: &Look, bounds: ([f64; 3], [f64; 3]), n: f64, pad: f64) -> (f64, f64) {
    let mut f = Map::new();
    f.insert("w_mm".into(), json!(100.0));
    f.insert("h_mm".into(), json!(100.0));
    f.insert("scale_n".into(), json!(n));
    let p = projector(look, &f, Some(bounds));
    let (lo, hi) = bounds;
    let (mut ex, mut ey) = (0.0f64, 0.0f64);
    let c = p.page(look.target);
    for i in 0..8 {
        let q = [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }];
        let pq = p.page(q);
        ex = ex.max((pq[0] - c[0]).abs());
        ey = ey.max((pq[1] - c[1]).abs());
    }
    (2.0 * ex + 2.0 * pad, 2.0 * ey + 2.0 * pad)
}

/// A section's cut (a placed plane or the plan's own) as point and normal:
/// a tag or an opening dimension in a plan only for what the cut reaches.
pub fn cut_of(look: &Look, planes: &[crate::sheets::template::Plane]) -> Option<([f64; 3], [f64; 3])> {
    match &look.cut {
        Cut::None => None,
        Cut::Own(p, n) => Some((*p, *n)),
        Cut::Placed(uid) => planes.iter().find(|p| &p.uid == uid).map(|p| (p.point, p.normal)),
    }
}

// ---- The model's points ---------------------------------------------------------------

fn xyz(v: &Obj<'_>) -> PyResult<[f64; 3]> {
    if let Ok(t) = v.call_method0("toTuple") {
        return t.extract();
    }
    v.extract()
}

fn matrix(m: &Obj<'_>) -> PyResult<DMat4> {
    let d: Vec<f64> = m.call_method0("data")?.extract()?;
    Ok(DMat4::from_cols_slice(&d))
}

fn compose<'p>(a: Option<Obj<'p>>, b: Obj<'p>) -> PyResult<Obj<'p>> {
    match a {
        None => Ok(b),
        Some(a) if b.is_none() => Ok(a),
        Some(a) => a.mul(b),
    }
}

/// The world points of a group and everything placed in it.
pub fn group_points(scene: &Obj<'_>, path: &[String]) -> PyResult<Vec<[f64; 3]>> {
    let py = scene.py();
    let mut base: Option<Obj<'_>> = None;
    for end in 1..path.len() {
        let g = scene.call_method1("resolve_occurrence", (path[..end].to_vec(),))?;
        if g.is_none() {
            return Ok(Vec::new());
        }
        base = Some(compose(base, g.getattr("xform")?)?);
    }
    let g = scene.call_method1("resolve_occurrence", (path.to_vec(),))?;
    if g.is_none() {
        return Ok(Vec::new());
    }
    let base = base.unwrap_or_else(|| py.None().into_bound(py));
    let mut out = Vec::new();
    for row in py.import("built_core.group")?.call_method1("iter_placements", (&g, base))?.try_iter()? {
        let (pg, m): (Obj, Obj) = row?.extract()?;
        let xf = if m.is_none() { None } else { Some(matrix(&m)?) };
        let mesh = pg.getattr("mesh")?;
        if mesh.is_none() {
            continue;
        }
        for v in mesh.getattr("vertices")?.try_iter()? {
            let p = DVec3::from_array(xyz(&v?.getattr("position")?)?);
            out.push(xf.map_or(p, |m| m.transform_point3(p)).to_array());
        }
    }
    Ok(out)
}

/// Every world point of the model: its groups and its loose geometry.
pub fn model_points(scene: &Obj<'_>) -> PyResult<Vec<[f64; 3]>> {
    let mut out = Vec::new();
    for g in scene.getattr("groups")?.try_iter()? {
        let g = g?;
        if g.getattr_opt("hidden")?.is_some_and(|h| h.is_truthy().unwrap_or(false)) {
            continue;
        }
        let uid: String = g.getattr("uid")?.extract().unwrap_or_default();
        out.extend(group_points(scene, &[uid])?);
    }
    if let Some(loose) = scene.getattr_opt("loose_mesh")?.filter(|m| !m.is_none()) {
        for v in loose.getattr("vertices")?.try_iter()? {
            let v = v?;
            if v.getattr("edges")?.is_truthy()? {
                out.push(xyz(&v.getattr("position")?)?);
            }
        }
    }
    Ok(out)
}

// ---- Holds and lost annotations -------------------------------------------------------

fn vec3<'p>(py: Python<'p>, p: [f64; 3]) -> PyResult<Obj<'p>> {
    py.import("built_core")?.getattr("Vec3")?.call1((p[0], p[1], p[2]))
}

/// Bind `item`'s end `attr` (`a_world`, `b_world`) to the model vertex at
/// its point, as a placed annotation's end is; false when no vertex stands there.
pub fn capture_hold(scene: &Obj<'_>, item: &Obj<'_>, attr: &str) -> PyResult<bool> {
    let py = scene.py();
    let Some(cur) = item.getattr_opt(attr)?.filter(|v| v.is_truthy().unwrap_or(false)) else { return Ok(false) };
    let p: Vec<f64> = cur.extract()?;
    if p.len() < 3 {
        return Ok(false);
    }
    let point = vec3(py, [p[0], p[1], p[2]])?;
    let hold = py.import("built_core.dimension")?.call_method1("resolve_vertex_anchor", (scene, &point))?;
    if hold.is_none() {
        return Ok(false);
    }
    let chain = hold.getattr("chain")?;
    let owner = if chain.is_truthy()? { chain.get_item(-1)? } else { py.None().into_bound(py) };
    let attachment = py.import("built_core.annotation_anchor")?.getattr("Attachment")?
        .call_method1("capture", (scene, hold.getattr("vertex")?, owner, &point))?;
    if attachment.is_none() {
        return Ok(false);
    }
    let tuple = py.get_type::<pyo3::types::PyTuple>().call1((cur,))?;
    item.setattr(format!("hold_{}", &attr[..1]), (tuple, attachment))?;
    Ok(true)
}

/// Whether a bound end's model point is gone: its hold no longer resolves
/// and no vertex stands where it was.
fn end_lost(scene: &Obj<'_>, point: &Obj<'_>, hold: &Obj<'_>) -> PyResult<bool> {
    let py = scene.py();
    let reference = hold.get_item(1)?;
    let p: Vec<f64> = point.extract()?;
    if p.len() < 3 {
        return Ok(false);
    }
    let at = vec3(py, [p[0], p[1], p[2]])?;
    let found = if reference.is_instance_of::<PyDict>() {
        let r = py.import("built_core.annotation_anchor")?.getattr("Attachment")?.call_method1("restore", (scene, &reference, &at))?;
        !r.is_none() && !r.call_method0("position")?.is_none()
    } else if reference.is_none() {
        false
    } else {
        !reference.call_method0("position")?.is_none()
    };
    if found {
        return Ok(false);
    }
    Ok(py.import("built_core.dimension")?.call_method1("resolve_vertex_anchor", (scene, at))?.is_none())
}

/// The sheet lists whose items may be bound to a view's model points.
pub const BOUND_LISTS: [&str; 3] = ["cotas", "etiquetas", "niveles"];

/// The hand annotations of `sheet` that lost their model point, with the
/// end(s) lost (`a`, `b`).
pub fn lost_items<'p>(scene: &Obj<'p>, sheet: &Obj<'p>) -> PyResult<Vec<(Obj<'p>, Vec<&'static str>)>> {
    let py = scene.py();
    let holds = py.import("built_core.composition")?.getattr("sheet_holds")?;
    let mut out = Vec::new();
    let mut frames = std::collections::HashSet::new();
    for f in sheet.getattr("frames")?.try_iter()? {
        frames.insert(f?.getattr("uid")?.extract::<String>()?);
    }
    for list in BOUND_LISTS {
        let Some(items) = sheet.getattr_opt(list)?.filter(|v| !v.is_none()) else { continue };
        for item in items.try_iter()? {
            let item = item?;
            let bound: String = item.getattr("anchor_uid")?.extract().unwrap_or_default();
            if bound.is_empty() || !frames.contains(&bound) {
                // Not bound, or its view is gone (counted as such, `status::lost`).
                continue;
            }
            let gen = item.getattr_opt("gen")?;
            if gen.is_some_and(|g| g.is_truthy().unwrap_or(false)) {
                // A generated item is made again by its rule, not lost.
                continue;
            }
            let mut ends = Vec::new();
            for pair in holds.call1((&item,))?.try_iter()? {
                let (name, hold): (String, Obj) = pair?.extract()?;
                let point = item.getattr(format!("{name}_world"))?;
                if end_lost(scene, &point, &hold)? {
                    ends.push(if name == "a" { "a" } else { "b" });
                }
            }
            // An end bound to a point of its view's drawing (a section's
            // corner: no model vertex) is lost when the view's current
            // drawing has nothing near it (the follow pass's last resolution).
            let key: i64 = item.getattr("_doc_key")?.extract().unwrap_or(0);
            for (name, end) in [("a_world", 'a'), ("b_world", 'b')] {
                let Some(p) = item.getattr_opt(name)?.filter(|v| v.is_truthy().unwrap_or(false)) else { continue };
                let p: Vec<f64> = p.extract()?;
                let word = if end == 'a' { "a" } else { "b" };
                if p.len() >= 3 && !ends.contains(&word) && crate::sheets::anchors::unresolved(key, end, [p[0], p[1], p[2]]) {
                    ends.push(word);
                }
            }
            if !ends.is_empty() {
                out.push((item, ends));
            }
        }
    }
    Ok(out)
}

/// What a lost item is, in words.
fn kind_word(item: &Obj<'_>) -> PyResult<&'static str> {
    Ok(match item.get_type().name()?.to_string().as_str() {
        "CotaItem" => "Dimension",
        "EtiquetaItem" => "Label",
        "NivelItem" => "Level mark",
        _ => "Annotation",
    })
}

/// Every lost annotation of the model, for Problems and the Handover
/// check: `[{sheet, number, title, item, kind, ends, at}]` (`item` its
/// document key, `at` its page point).
#[pyfunction]
pub fn sheet_lost_annotations<'p>(scene: &Obj<'p>) -> PyResult<Bound<'p, PyList>> {
    let py = scene.py();
    let out = PyList::empty(py);
    for sheet in scene.getattr("compositions")?.try_iter()? {
        let sheet = sheet?;
        for (item, ends) in lost_items(scene, &sheet)? {
            let d = PyDict::new(py);
            d.set_item("sheet", sheet.getattr("uid")?)?;
            d.set_item("number", sheet.getattr("number")?)?;
            d.set_item("title", sheet.getattr("name")?)?;
            d.set_item("item", item.getattr("_doc_key")?)?;
            d.set_item("kind", kind_word(&item)?)?;
            d.set_item("ends", ends)?;
            d.set_item("at", (item.getattr("x_mm")?, item.getattr("y_mm")?))?;
            out.append(d)?;
        }
    }
    Ok(out)
}

/// How many times the follow pass's unresolved ends changed (a cache key
/// for the lost marks and the status).
#[pyfunction]
pub fn sheet_lost_generation() -> u64 {
    crate::sheets::anchors::unresolved_generation()
}

/// The page points (mm) of `sheet`'s lost ends, for the paper's red marks.
#[pyfunction]
pub fn sheet_lost_marks(scene: &Obj<'_>, sheet: &Obj<'_>) -> PyResult<Vec<(f64, f64)>> {
    let mut out = Vec::new();
    for (item, ends) in lost_items(scene, sheet)? {
        let (x, y): (f64, f64) = (item.getattr("x_mm")?.extract()?, item.getattr("y_mm")?.extract()?);
        let kind = item.get_type().name()?.to_string();
        for e in ends {
            out.push(match (kind.as_str(), e) {
                ("CotaItem", "b") => (x + item.getattr("dx_mm")?.extract::<f64>()?, y + item.getattr("dy_mm")?.extract::<f64>()?),
                ("EtiquetaItem", _) | ("NivelItem", _) => (x + item.getattr("ax_mm")?.extract::<f64>()?, y + item.getattr("ay_mm")?.extract::<f64>()?),
                _ => (x, y),
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: f64, y: f64) -> Pt {
        ([x, y], [x / 10.0, -y / 10.0, 0.0])
    }

    #[test]
    fn overall_dimensions_run_below_and_left_of_what_the_view_shows() {
        let pts = [pt(10.0, 20.0), pt(50.0, 20.0), pt(50.0, 60.0), pt(10.0, 60.0), pt(30.0, 40.0)];
        let d = overall(&pts, 8.0);
        assert_eq!(d.len(), 2);
        let x = &d[0];
        assert_eq!((x.source.as_str(), x.axis), ("dim:overall:x", "h"));
        assert_eq!((x.pa, x.pb), ([10.0, 60.0], [50.0, 60.0]), "the lower corners");
        assert_eq!(x.pa[1] + x.sep, 68.0, "the line 8 mm below the lowest point");
        let y = &d[1];
        assert_eq!((y.axis, y.pa, y.pb), ("v", [10.0, 60.0], [10.0, 20.0]));
        assert_eq!(y.pa[0] + y.sep, 2.0, "the line 8 mm left of the leftmost point");
        assert!(overall(&[], 8.0).is_empty());
    }

    #[test]
    fn a_span_lies_on_the_side_away_from_the_middle() {
        // A door in the bottom wall, wider than deep: its width below it.
        let door = [pt(20.0, 58.0), pt(29.0, 58.0), pt(20.0, 60.0), pt(29.0, 60.0)];
        let d = span("dim:opening:d1", &door, 4.0, [30.0, 40.0], None).unwrap();
        assert_eq!((d.axis, d.pa[0], d.pb[0]), ("h", 20.0, 29.0));
        assert_eq!(d.pa[1] + d.sep, 64.0);
        // A window in the left wall: its height, on the left.
        let win = [pt(10.0, 30.0), pt(12.0, 30.0), pt(10.0, 42.0), pt(12.0, 42.0)];
        let d = span("w", &win, 4.0, [30.0, 40.0], None).unwrap();
        assert_eq!((d.axis, d.pa[1], d.pb[1]), ("v", 42.0, 30.0));
        assert_eq!(d.pa[0] + d.sep, 6.0);
        assert_eq!(span("w", &win, 4.0, [30.0, 40.0], Some('x')).unwrap().axis, "h");
    }

    #[test]
    fn a_tag_points_at_the_point_nearest_the_middle_and_bands_bound_storeys() {
        let pts = [pt(0.0, 0.0), pt(10.0, 0.0), pt(4.0, 1.0)];
        assert_eq!(tag_point(&pts).unwrap().0, [4.0, 1.0]);
        assert!(in_band(0.0, Some((0.0, 3.0))) && !in_band(3.0, Some((0.0, 3.0))) && in_band(9.0, None));
    }
}
