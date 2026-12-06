// SPDX-License-Identifier: GPL-3.0-or-later
//! View templates v2 and Follow (docs/documentation.md §1.2, §1.5; P6 slice S2).
//!
//! A **view template** is a Library item of kind `scenes`
//! (`built.view_template`). Version 2 adds what a sheet view needs: its
//! `kind` (plan, section, elevation or 3D), `scale`, the plan's `cut`
//! height, `crop`, how it is `drawing` (vector or shaded), its `pens`, its
//! `plan_symbols` (off, coarse, fine or by scale) and the `dimensions` and
//! `tags` rules a sheet set runs (G1). A version 1 item reads as version 2
//! with its kind taken from its camera.
//!
//! A sheet view **follows** a template when its `template` names one the
//! model keeps (`plugin_data["library"]["scenes"]`). Every field the
//! template drives ([`DRIVEN`]) reads the view's own hand value (`hand`)
//! if there is one, else the template's, else the view's own field; the
//! result is written into the frame's fields, so every reader (page, PDF,
//! SVG, DXF, redraw) keeps reading the frame. A view shows its `target`
//! (a storey, a façade, a section plane or its own saved view), and the
//! camera and cut come from it at draw time (`frame_template_view`).
//!
//! A template edit is one step: the model's copy changes (its `rev` goes
//! up) and every view following it is resolved again, so those frames,
//! and only those, are out of date for the redraw (R1, their signature
//! holds `template_rev`). A view on an issued sheet takes the new values
//! too, but its paper stays as issued until its next revision (S1).
//!
//! Façades (owner Q2): the four sides of the model's bounding box; a
//! section plane marked as an elevation plane (`SectionPlane.elevation`)
//! replaces the bounding-box façade on the side its normal faces.
//! Plan symbols by scale (owner Q6): Fine at 1:50 and larger, Coarse
//! below; a template (an add-on's among them) may set any detail.
use pyo3::exceptions::{PyKeyError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use serde_json::{json, Map, Value as J};

type Obj<'p> = Bound<'p, PyAny>;

pub const FORMAT: &str = "built.view_template";
pub const KINDS: [&str; 4] = ["plan", "section", "elevation", "3d"];
/// The plan's cut above its storey, metres, when a template names none.
pub const CUT_HEIGHT: f64 = 1.2;
/// By scale: Fine at 1:FINE_TO and larger, Coarse below (owner Q6).
pub const FINE_TO: f64 = 50.0;
/// The model's Library map in its plugin data, and the kind.
const LIBRARY: &str = "library";
const KIND: &str = "scenes";

/// The frame fields a template drives, and where the template keeps each.
pub const DRIVEN: &[(&str, &str)] = &[
    ("scale_n", "scale"),
    ("style", "drawing"),
    ("perspective", "camera.perspective"),
    ("plan_symbols", "plan_symbols"),
    ("profiles", "pens.profiles"),
    ("hidden_lines", "pens.hidden_lines"),
    ("pen_cut_mm", "pens.pen_cut_mm"),
    ("pen_profile_mm", "pens.pen_profile_mm"),
    ("pen_edge_mm", "pens.pen_edge_mm"),
    ("pen_hatch_mm", "pens.pen_hatch_mm"),
    ("cut_fill", "pens.cut_fill"),
    ("cut_fill_color", "pens.cut_fill_color"),
    ("cut_fill_by_layer", "pens.cut_fill_by_layer"),
    ("cut_hatch_mm", "pens.cut_hatch_mm"),
    ("layer_colours", "pens.layer_colours"),
];
/// Template values a view may set by hand that are not frame fields.
pub const VIEW_ONLY: &[(&str, &str)] = &[("cut_height", "cut.height")];
/// The pen fields a new template takes from the view it is made from.
const PENS: &[&str] = &["profiles", "hidden_lines", "pen_cut_mm", "pen_profile_mm", "pen_edge_mm", "pen_hatch_mm",
    "cut_fill", "cut_fill_color", "cut_fill_by_layer", "cut_hatch_mm", "layer_colours"];

fn path_of(field: &str) -> Option<&'static str> {
    DRIVEN.iter().chain(VIEW_ONLY).find(|(f, _)| *f == field).map(|(_, p)| *p)
}

/// Whether a view may hold `field` by hand.
pub fn is_driven(field: &str) -> bool {
    path_of(field).is_some()
}

fn get<'a>(v: &'a J, path: &str) -> &'a J {
    path.split('.').fold(v, |at, k| &at[k])
}

fn set(v: &mut J, path: &str, value: J) {
    let mut at = v;
    let parts: Vec<&str> = path.split('.').collect();
    for (i, k) in parts.iter().enumerate() {
        if !at.is_object() {
            *at = json!({});
        }
        if i + 1 == parts.len() {
            at[*k] = value;
            return;
        }
        at = &mut at[*k];
    }
}

fn num(v: &J) -> Option<f64> {
    v.as_f64().filter(|f| f.is_finite())
}

// ---- The template ---------------------------------------------------------------

/// A version 1 template's kind, from its camera: perspective is 3D; a
/// parallel camera looking down (or cut by a level plane) is a plan; cut
/// by an upright plane, a section; else an elevation.
fn guess_kind(t: &J) -> &'static str {
    let cam = &t["camera"];
    if cam["perspective"].as_bool().unwrap_or(true) {
        return "3d";
    }
    if let Some(pitch) = num(&cam["pitch"]) {
        return if pitch.abs() >= 60f64.to_radians() { "plan" } else { "elevation" };
    }
    let plane = &t["section"]["active"];
    if plane.is_object() {
        let n = &plane["normal"];
        let nz = n.get(2).and_then(num).unwrap_or(0.0);
        return if nz.abs() > 0.9 { "plan" } else { "section" };
    }
    "elevation"
}

/// Any view template as version 2: a version 1 item gets its kind from
/// its camera and the defaults of what it did not have; a version 2 item
/// gets the defaults of what it leaves out.
pub fn upgrade(data: &J) -> J {
    let mut t = if data.is_object() { data.clone() } else { json!({}) };
    let kind = match t["kind"].as_str() {
        Some(k) if KINDS.contains(&k) => k.to_owned(),
        _ => guess_kind(&t).to_owned(),
    };
    t["format"] = json!(FORMAT);
    t["v"] = json!(2);
    t["kind"] = json!(kind);
    if !num(&t["scale"]).is_some_and(|s| s > 0.0) {
        t["scale"] = json!(100.0);
    }
    if !t["cut"].is_object() {
        t["cut"] = json!({});
    }
    if !num(&t["cut"]["height"]).is_some() {
        t["cut"]["height"] = json!(CUT_HEIGHT);
    }
    if !matches!(t["crop"]["to"].as_str(), Some("target" | "none")) {
        t["crop"] = json!({"to": "target"});
    }
    if !t["drawing"].is_string() {
        t["drawing"] = json!(if kind == "3d" { "sombreado" } else { "vectorial" });
    }
    if !matches!(t["plan_symbols"].as_str(), Some("off" | "coarse" | "fine" | "by_scale")) {
        t["plan_symbols"] = json!("by_scale");
    }
    for list in ["dimensions", "tags", "hidden_tags", "hidden_folders"] {
        if !t[list].is_array() {
            t[list] = json!([]);
        }
    }
    for text in ["room_labels", "levels"] {
        if !t[text].is_string() {
            t[text] = json!("");
        }
    }
    if !t["pens"].is_object() {
        t["pens"] = json!({});
    }
    if !t["camera"].is_object() {
        t["camera"] = json!({"perspective": kind == "3d"});
    }
    if !t["section"].is_object() {
        t["section"] = json!({"active": null, "planes_shown": false, "cuts_shown": true});
    }
    if !t["rev"].as_u64().is_some_and(|r| r >= 1) {
        t["rev"] = json!(1);
    }
    t
}

/// What the template says for frame field `field` (None: it says nothing,
/// the view keeps its own).
pub fn template_value(t: &J, field: &str) -> Option<J> {
    match field {
        "perspective" => Some(J::Bool(t["kind"] == "3d" && t["camera"]["perspective"].as_bool().unwrap_or(true))),
        // A frame's empty detail is the default, by scale.
        "plan_symbols" => t["plan_symbols"].as_str().map(|d| json!(if d == "by_scale" { "" } else { d })),
        _ => {
            let v = get(t, path_of(field)?);
            (!v.is_null()).then(|| v.clone())
        }
    }
}

/// A view's value for `field`: its hand value, else the template's.
pub fn resolved(t: &J, hand: &Map<String, J>, field: &str) -> Option<J> {
    hand.get(field).cloned().or_else(|| template_value(t, field))
}

fn same(a: &J, b: &J) -> bool {
    match (num(a), num(b)) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-12,
        _ => a == b,
    }
}

/// The frame field changes that make a view show template `t` with its
/// hand values: the driven fields that differ, and `template_rev`.
pub fn changes(t: &J, hand: &Map<String, J>, frame: &Map<String, J>) -> Map<String, J> {
    let mut out = Map::new();
    for (field, _) in DRIVEN {
        if let Some(v) = resolved(t, hand, field) {
            if !frame.get(*field).is_some_and(|old| same(old, &v)) {
                out.insert((*field).to_owned(), v);
            }
        }
    }
    let rev = t["rev"].as_u64().unwrap_or(1);
    if frame.get("template_rev").and_then(J::as_u64) != Some(rev) {
        out.insert("template_rev".into(), json!(rev));
    }
    out
}

/// Template `t` with a view's hand values taken in (Update template from
/// this view): each goes to where the template keeps it.
pub fn take_hand(t: &J, hand: &Map<String, J>) -> J {
    let mut t = t.clone();
    for (field, value) in hand {
        let Some(path) = path_of(field) else { continue };
        let value = match field.as_str() {
            "plan_symbols" if value.as_str() == Some("") => json!("by_scale"),
            "perspective" if t["kind"] != "3d" => continue,
            _ => value.clone(),
        };
        set(&mut t, path, value);
    }
    t
}

/// The plan symbol detail a plan at 1:`scale` draws for the frame's
/// `value` (`""` or `by_scale`: Fine at 1:50 and larger, Coarse below).
pub fn symbol_detail(value: &str, scale: f64) -> &'static str {
    match value {
        "off" => "off",
        "coarse" => "coarse",
        "fine" => "fine",
        _ if scale > 0.0 && scale <= FINE_TO + 1e-9 => "fine",
        _ => "coarse",
    }
}

/// The template's facts in words, for the Library's detail pane.
pub fn rows(t: &J) -> Vec<(String, String)> {
    let t = upgrade(t);
    let kind = match t["kind"].as_str().unwrap_or("") {
        "plan" => "Plan",
        "section" => "Section",
        "elevation" => "Elevation",
        _ => "3D view",
    };
    let scale = num(&t["scale"]).unwrap_or(100.0);
    let mut out = vec![("Kind".to_owned(), kind.to_owned()), ("Scale".to_owned(), format!("1:{}", trim(scale)))];
    if t["kind"] == "plan" {
        out.push(("Cut height".to_owned(), format!("{} m", trim(num(&t["cut"]["height"]).unwrap_or(CUT_HEIGHT)))));
    }
    let symbols = match t["plan_symbols"].as_str().unwrap_or("by_scale") {
        "off" => "Off".to_owned(),
        "coarse" => "Coarse".to_owned(),
        "fine" => "Fine".to_owned(),
        _ => format!("By scale (Fine to 1:{})", trim(FINE_TO)),
    };
    out.push(("Plan symbols".to_owned(), symbols));
    let drawing = if t["drawing"] == "vectorial" { "Vector lines" } else { "Shaded" };
    out.push(("Drawn as".to_owned(), drawing.to_owned()));
    let rules: Vec<&str> = t["dimensions"].as_array().into_iter().flatten().filter_map(J::as_str).collect();
    if !rules.is_empty() {
        out.push(("Dimensions".to_owned(), rules.join(", ")));
    }
    let tags = t["tags"].as_array().map_or(0, Vec::len);
    if tags > 0 {
        out.push(("Tags".to_owned(), format!("{tags} rules")));
    }
    out
}

fn trim(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

// ---- Targets --------------------------------------------------------------------

/// The four sides of the model's box: key, outward normal, label.
pub const SIDES: [(&str, [f64; 3], &str); 4] = [
    ("N", [0.0, 1.0, 0.0], "North façade"),
    ("E", [1.0, 0.0, 0.0], "East façade"),
    ("S", [0.0, -1.0, 0.0], "South façade"),
    ("W", [-1.0, 0.0, 0.0], "West façade"),
];

/// The side an upright plane's normal faces (None: not upright).
pub fn side_of(n: [f64; 3]) -> Option<&'static str> {
    let h = (n[0] * n[0] + n[1] * n[1]).sqrt();
    if h < 0.7 {
        return None;
    }
    Some(if n[1].abs() >= n[0].abs() {
        if n[1] > 0.0 { "N" } else { "S" }
    } else if n[0] > 0.0 {
        "E"
    } else {
        "W"
    })
}

/// A section plane as the targets read it.
#[derive(Clone, Debug)]
pub struct Plane {
    pub uid: String,
    pub label: String,
    pub point: [f64; 3],
    pub normal: [f64; 3],
    pub elevation: bool,
    /// The tag it is on (its key; empty: none).
    pub tag: String,
}

/// A storey: key, label, elevation (m).
#[derive(Clone, Debug)]
pub struct Storey {
    pub key: String,
    pub label: String,
    pub elevation: f64,
}

/// What a view can show: `(kind, key, label)`. Storeys by elevation (the
/// model's lowest level when there are none); façades N, E, S, W, each
/// keeping its key when an elevation plane replaces its box side (a view
/// of the south façade then looks from that plane), a side's further
/// planes by their uid; section planes.
pub fn targets(storeys: &[Storey], planes: &[Plane]) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let mut sorted = storeys.to_vec();
    sorted.sort_by(|a, b| a.elevation.total_cmp(&b.elevation));
    if sorted.is_empty() {
        out.push(("storey".into(), String::new(), "Lowest level".into()));
    }
    for s in sorted {
        out.push(("storey".into(), s.key, s.label));
    }
    for (side, _, label) in SIDES {
        let on: Vec<&Plane> = planes.iter().filter(|p| p.elevation && side_of(p.normal) == Some(side)).collect();
        match on.split_first() {
            None => out.push(("facade".into(), side.into(), label.into())),
            Some((first, more)) => {
                out.push(("facade".into(), side.into(), format!("{label} · {}", first.label)));
                for p in more {
                    out.push(("facade".into(), p.uid.clone(), format!("{label} · {}", p.label)));
                }
            }
        }
    }
    for p in planes.iter().filter(|p| !p.elevation) {
        out.push(("plane".into(), p.uid.clone(), p.label.clone()));
    }
    out
}

/// The target a view of `kind` shows when it names none.
pub fn default_target(kind: &str, storeys: &[Storey], planes: &[Plane]) -> J {
    match kind {
        "plan" => {
            let low = storeys.iter().min_by(|a, b| a.elevation.total_cmp(&b.elevation));
            json!({"kind": "storey", "key": low.map_or("", |s| s.key.as_str())})
        }
        "elevation" => json!({"kind": "facade", "key": "S"}),
        "section" => match planes.iter().find(|p| !p.elevation) {
            Some(p) => json!({"kind": "plane", "key": p.uid}),
            None => json!({"kind": "facade", "key": "S"}),
        },
        _ => json!({"kind": "view", "key": ""}),
    }
}

/// How a view looks at its target: the camera's target point, yaw and
/// pitch (radians, as `OrbitCamera` keeps them), and its cut: a placed
/// plane (`Placed(uid)`), a plane of its own (point, normal) or none.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub target: [f64; 3],
    pub yaw: f64,
    pub pitch: f64,
    pub cut: Cut,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cut {
    None,
    Placed(String),
    Own([f64; 3], [f64; 3]),
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Looking along `-n` (the side a section keeps), at `centre` moved onto
/// the plane through `point`.
fn facing(n: [f64; 3], point: [f64; 3], centre: [f64; 3]) -> ([f64; 3], f64, f64) {
    let d = dot(n, [centre[0] - point[0], centre[1] - point[1], centre[2] - point[2]]);
    let target = [centre[0] - n[0] * d, centre[1] - n[1] * d, centre[2] - n[2] * d];
    let pitch = n[2].clamp(-1.0, 1.0).asin();
    let yaw = if n[2].abs() > 0.999 { (-90f64).to_radians() } else { n[1].atan2(n[0]) };
    (target, yaw, pitch)
}

/// How a view of template `t` looks at `target`, with the model's box
/// `bounds`, its storeys and its section planes. None: the target is gone
/// (a deleted plane) or is the view's own saved view.
pub fn look(t: &J, hand: &Map<String, J>, target: &J, bounds: Option<([f64; 3], [f64; 3])>, storeys: &[Storey],
            planes: &[Plane]) -> Option<Look> {
    let (lo, hi) = bounds.unwrap_or(([0.0; 3], [0.0; 3]));
    let centre = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, (lo[2] + hi[2]) * 0.5];
    let key = target["key"].as_str().unwrap_or("");
    match target["kind"].as_str().unwrap_or("") {
        "storey" => {
            let level = match storeys.iter().find(|s| s.key == key) {
                Some(s) => s.elevation,
                None if key.is_empty() => storeys.iter().map(|s| s.elevation).reduce(f64::min).unwrap_or(lo[2]),
                None => return None,
            };
            let height = hand.get("cut_height").and_then(num).or_else(|| num(&t["cut"]["height"])).unwrap_or(CUT_HEIGHT);
            let z = level + height;
            Some(Look {
                target: [centre[0], centre[1], z],
                yaw: (-90f64).to_radians(),
                pitch: 90f64.to_radians(),
                cut: Cut::Own([centre[0], centre[1], z], [0.0, 0.0, 1.0]),
            })
        }
        "facade" => {
            if let Some((_, n, _)) = SIDES.iter().find(|(s, _, _)| *s == key) {
                // An elevation plane on this side replaces the box's side.
                if let Some(p) = planes.iter().find(|p| p.elevation && side_of(p.normal) == Some(key)) {
                    let (at, yaw, pitch) = facing(p.normal, p.point, centre);
                    return Some(Look { target: at, yaw, pitch, cut: Cut::Placed(p.uid.clone()) });
                }
                let (_, yaw, pitch) = facing(*n, centre, centre);
                return Some(Look { target: centre, yaw, pitch, cut: Cut::None });
            }
            let p = planes.iter().find(|p| p.uid == key)?;
            let (at, yaw, pitch) = facing(p.normal, p.point, centre);
            Some(Look { target: at, yaw, pitch, cut: Cut::Placed(p.uid.clone()) })
        }
        "plane" => {
            let p = planes.iter().find(|p| p.uid == key)?;
            let (at, yaw, pitch) = facing(p.normal, p.point, centre);
            Some(Look { target: at, yaw, pitch, cut: Cut::Placed(p.uid.clone()) })
        }
        _ => None,
    }
}

/// The kind of template a view would make: from its target, else its camera.
pub fn kind_of_view(frame: &Map<String, J>) -> &'static str {
    match frame.get("target").and_then(|t| t["kind"].as_str()) {
        Some("storey") => return "plan",
        Some("facade") => return "elevation",
        Some("plane") => return "section",
        _ => {}
    }
    if frame.get("perspective").and_then(J::as_bool).unwrap_or(false) {
        return "3d";
    }
    match frame.get("view_key").and_then(J::as_str).unwrap_or("") {
        "std:top" | "std:bottom" => "plan",
        "std:front" | "std:back" | "std:left" | "std:right" => "elevation",
        _ => "3d",
    }
}

/// A new template from a view: its kind, scale, drawing, symbols and pens.
pub fn from_view(frame: &Map<String, J>) -> J {
    let kind = kind_of_view(frame);
    let mut pens = Map::new();
    for f in PENS {
        if let Some(v) = frame.get(*f).filter(|v| !v.is_null()) {
            pens.insert((*f).to_owned(), v.clone());
        }
    }
    let symbols = match frame.get("plan_symbols").and_then(J::as_str).unwrap_or("") {
        d @ ("off" | "coarse" | "fine") => d,
        _ => "by_scale",
    };
    let height = frame.get("hand").and_then(|h| num(&h["cut_height"])).unwrap_or(CUT_HEIGHT);
    upgrade(&json!({
        "format": FORMAT, "v": 2, "kind": kind,
        "scale": frame.get("scale_n").and_then(num).unwrap_or(100.0),
        "drawing": frame.get("style").and_then(J::as_str).unwrap_or("vectorial"),
        "plan_symbols": symbols,
        "cut": {"height": height},
        "camera": {"perspective": kind == "3d" && frame.get("perspective").and_then(J::as_bool).unwrap_or(false)},
        "pens": pens,
        "rev": 1,
    }))
}

// ---- The model's templates --------------------------------------------------------

pub(crate) fn plain(v: &Obj<'_>) -> PyResult<J> {
    let py = v.py();
    let p = py.import("built_core.doc_model")?.call_method1("plain", (v,))?;
    let text: String = py.import("json")?.call_method1("dumps", (p,))?.extract()?;
    serde_json::from_str(&text).map_err(|e| PyValueError::new_err(e.to_string()))
}

pub(crate) fn to_py<'p>(py: Python<'p>, v: &J) -> PyResult<Obj<'p>> {
    py.import("json")?.call_method1("loads", (v.to_string(),))
}

pub(crate) fn library(scene: &Obj<'_>) -> PyResult<J> {
    let raw = scene.getattr("plugin_data")?.call_method1("get", (LIBRARY,))?;
    Ok(if raw.is_none() { json!({}) } else { plain(&raw)? })
}

/// The model's view template `id`: its Library entry (None: not kept).
pub fn entry(scene: &Obj<'_>, id: &str) -> PyResult<Option<J>> {
    if id.is_empty() {
        return Ok(None);
    }
    // Only this entry is read: the model's Library may hold large items.
    let py = scene.py();
    let empty = || PyDict::new(py);
    let item = scene
        .getattr("plugin_data")?
        .call_method1("get", (LIBRARY, empty()))?
        .call_method1("get", (KIND, empty()))?
        .call_method1("get", (id,))?;
    if item.is_none() {
        return Ok(None);
    }
    Ok(Some(plain(&item)?).filter(J::is_object))
}

pub(crate) fn frame_fields(frame: &Obj<'_>) -> PyResult<Map<String, J>> {
    let mut m = Map::new();
    for f in frame.getattr("_record_fields")?.try_iter()? {
        let f: String = f?.extract()?;
        if let Ok(v) = plain(&frame.getattr(f.as_str())?) {
            m.insert(f, v);
        }
    }
    Ok(m)
}

fn hand_of(fields: &Map<String, J>) -> Map<String, J> {
    fields.get("hand").and_then(J::as_object).cloned().unwrap_or_default()
}

fn xyz(v: &Obj<'_>) -> PyResult<[f64; 3]> {
    if let Ok(t) = v.call_method0("toTuple") {
        return t.extract();
    }
    v.extract()
}

pub(crate) fn tr(py: Python<'_>, text: &str) -> PyResult<String> {
    py.import("built_core.i18n")?.call_method1("tr", (text,))?.extract()
}

/// The model's storeys (registry) and section planes.
pub fn model_targets(scene: &Obj<'_>) -> PyResult<(Vec<Storey>, Vec<Plane>)> {
    let py = scene.py();
    let registry = py.import("core.bim_registry")?.call_method1("get", (scene,))?;
    let mut storeys = Vec::new();
    if let Ok(J::Object(map)) = plain(&registry.call_method1("get", ("storeys", PyDict::new(py)))?) {
        for (key, v) in map {
            let elevation = num(&v["elevation"]).unwrap_or(0.0);
            let label = v["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(&key).to_owned();
            storeys.push(Storey { key, label, elevation });
        }
    }
    let mut planes = Vec::new();
    if let Some(list) = scene.getattr_opt("section_planes")? {
        for p in list.try_iter()? {
            let p = p?;
            let name: String = p.getattr("name")?.str()?.extract()?;
            let symbol: String = p.getattr("symbol")?.str()?.extract()?;
            let label = match (symbol.is_empty(), name.is_empty()) {
                (false, false) => format!("{symbol} · {name}"),
                (false, true) => symbol,
                _ => name,
            };
            planes.push(Plane {
                uid: p.getattr("uid")?.str()?.extract()?,
                label,
                point: xyz(&p.getattr("point")?)?,
                normal: xyz(&p.getattr("normal")?)?,
                elevation: p.getattr_opt("elevation")?.map(|v| v.is_truthy()).transpose()?.unwrap_or(false),
                tag: match p.getattr_opt("layer")? {
                    Some(l) if !l.is_none() => l.str()?.extract()?,
                    _ => String::new(),
                },
            });
        }
    }
    Ok((storeys, planes))
}

pub(crate) fn bounds(scene: &Obj<'_>) -> PyResult<Option<([f64; 3], [f64; 3])>> {
    let (lo, hi): (Obj, Obj) = scene.call_method0("bounds")?.extract()?;
    if lo.is_none() {
        return Ok(None);
    }
    Ok(Some((xyz(&lo)?, xyz(&hi)?)))
}

/// What a view can show in this model, labelled: `[(kind, key, label)]`.
#[pyfunction]
pub fn sheet_view_targets(scene: &Obj<'_>) -> PyResult<Vec<(String, String, String)>> {
    let py = scene.py();
    let (storeys, planes) = model_targets(scene)?;
    targets(&storeys, &planes)
        .into_iter()
        .map(|(k, key, label)| {
            // The words as literals, so the translation sources list them.
            let words = |text: &str| -> PyResult<String> {
                match text {
                    "North façade" => tr(py, "North façade"),
                    "East façade" => tr(py, "East façade"),
                    "South façade" => tr(py, "South façade"),
                    "West façade" => tr(py, "West façade"),
                    "Lowest level" => tr(py, "Lowest level"),
                    other => Ok(other.to_owned()),
                }
            };
            let label = match k.as_str() {
                "facade" => match label.split_once(" · ") {
                    Some((side, plane)) => format!("{} · {plane}", words(side)?),
                    None => words(&label)?,
                },
                "storey" if key.is_empty() => words(&label)?,
                _ => label,
            };
            Ok((k, key, label))
        })
        .collect()
}

/// The title a following view shows when none is typed: what it shows
/// (`Ground floor plan`, `North façade`, `Section A`). None: it follows no
/// template, shows its own view, or the page has no model in context.
pub fn view_title(frame: &Obj<'_>) -> PyResult<Option<String>> {
    let py = frame.py();
    let id: String = frame.getattr("template")?.extract()?;
    if id.is_empty() {
        return Ok(None);
    }
    let scene = py.import("built_core.composition")?.getattr("_FIELD_CTX")?.call_method1("get", ("scene",))?;
    if scene.is_none() || entry(&scene, &id)?.is_none() {
        return Ok(None);
    }
    let target = plain(&frame.getattr("target")?)?;
    let (Some(kind), key) = (target["kind"].as_str(), target["key"].as_str().unwrap_or("")) else { return Ok(None) };
    let Some((_, _, label)) = sheet_view_targets(&scene)?.into_iter().find(|(k, kk, _)| k == kind && kk == key) else {
        return Ok(None);
    };
    let kw = PyDict::new(py);
    kw.set_item("name", &label)?;
    let tr = |text: &str| -> PyResult<String> { py.import("built_core.i18n")?.getattr("tr")?.call((text,), Some(&kw))?.extract() };
    Ok(Some(match kind {
        "storey" => tr("{name} plan")?,
        "plane" => tr("Section {name}")?,
        _ => label,
    }))
}

/// A view template's payload as version 2 (JSON in, JSON out).
#[pyfunction]
pub fn view_template_upgrade(data: &str) -> PyResult<String> {
    let v: J = serde_json::from_str(data).map_err(|e| PyValueError::new_err(e.to_string()))?;
    Ok(upgrade(&v).to_string())
}

/// A view template's facts in words (Library detail pane).
#[pyfunction]
pub fn view_template_rows(data: &str) -> PyResult<Vec<(String, String)>> {
    let v: J = serde_json::from_str(data).map_err(|e| PyValueError::new_err(e.to_string()))?;
    Ok(rows(&v))
}

/// The frame fields a template drives, and the hand-only values.
#[pyfunction]
pub fn view_template_driven() -> (Vec<&'static str>, Vec<&'static str>) {
    (DRIVEN.iter().map(|d| d.0).collect(), VIEW_ONLY.iter().map(|d| d.0).collect())
}

/// The plan symbol detail a frame draws (`value` its `plan_symbols`).
#[pyfunction]
pub fn plan_symbol_detail(value: &str, scale_n: f64) -> &'static str {
    symbol_detail(value, scale_n)
}

/// The saved-view fields a following frame shows (camera, visibility,
/// style, section) as JSON, or None when it follows no template the model
/// keeps or its target is gone (the frame then shows its own view).
#[pyfunction]
pub fn frame_template_view(scene: &Obj<'_>, frame: &Obj<'_>) -> PyResult<Option<String>> {
    let id: String = frame.getattr("template")?.extract()?;
    if id.is_empty() {
        return Ok(None);
    }
    let Some(e) = entry(scene, &id)? else { return Ok(None) };
    let t = upgrade(&e["data"]);
    let mut fields = Map::new();
    for f in ["hand", "target"] {
        fields.insert(f.to_owned(), plain(&frame.getattr(f)?)?);
    }
    let hand = hand_of(&fields);
    let (storeys, planes) = model_targets(scene)?;
    let mut target = fields.get("target").cloned().unwrap_or(J::Null);
    if !target["kind"].is_string() {
        target = default_target(t["kind"].as_str().unwrap_or(""), &storeys, &planes);
    }
    let mut view = json!({"name": "", "fov_deg": 45.0, "distance": 20.0, "two_point": false, "lens": {},
        "perspective": t["kind"] == "3d" && t["camera"]["perspective"].as_bool().unwrap_or(true)});
    match look(&t, &hand, &target, bounds(scene)?, &storeys, &planes) {
        Some(l) => {
            view["target"] = json!(l.target);
            view["yaw"] = json!(l.yaw);
            view["pitch"] = json!(l.pitch);
            view["perspective"] = json!(false);
            view["section"] = match l.cut {
                Cut::None => json!({"active": null, "planes_shown": false, "cuts_shown": true}),
                Cut::Placed(uid) => json!({"active": uid, "planes_shown": false, "cuts_shown": true}),
                Cut::Own(p, n) => json!({"active": null, "plane": {"point": p, "normal": n},
                                         "planes_shown": false, "cuts_shown": true}),
            };
        }
        None if target["kind"] == "view" => {
            // Its own saved view's camera (a 3D view), else a standard one.
            let key: String = frame.getattr("view_key")?.extract()?;
            let mut found = false;
            if let Some(name) = key.strip_prefix("scene:") {
                for v in scene.getattr("saved_views")?.try_iter()? {
                    let v = v?;
                    if v.getattr("name")?.eq(name)? {
                        for f in ["target", "distance", "yaw", "pitch", "fov_deg", "perspective", "two_point", "lens"] {
                            view[f] = plain(&v.getattr(f)?)?;
                        }
                        found = true;
                        break;
                    }
                }
            }
            if !found {
                let mut cam = super::camera::Cam::default();
                cam.set_view(key.strip_prefix("std:").unwrap_or("iso"));
                let (lo, hi) = bounds(scene)?.unwrap_or(([0.0; 3], [0.0; 3]));
                view["target"] = json!([(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, (lo[2] + hi[2]) * 0.5]);
                view["yaw"] = json!(cam.yaw);
                view["pitch"] = json!(cam.pitch);
            }
            view["section"] = json!({"active": null, "planes_shown": false, "cuts_shown": true});
        }
        None => return Ok(None),
    }
    // The template's hidden tags in this model: by key, then by name.
    let mut hidden = Vec::new();
    let wanted: Vec<(String, String)> = t["hidden_tags"].as_array().into_iter().flatten()
        .map(|h| match h {
            J::String(k) => (k.clone(), String::new()),
            _ => (h["key"].as_str().unwrap_or("").to_owned(), h["name"].as_str().unwrap_or("").to_owned()),
        })
        .collect();
    if !wanted.is_empty() {
        for ly in scene.getattr("layers")?.try_iter()? {
            let ly = ly?;
            let (key, name): (String, String) = (ly.getattr("key")?.str()?.extract()?, ly.getattr("name")?.str()?.extract()?);
            if wanted.iter().any(|(k, n)| (!k.is_empty() && *k == key) || (!n.is_empty() && *n == name)) {
                hidden.push(key);
            }
        }
    }
    view["hidden_layers"] = json!(hidden);
    let folders = t["hidden_folders"].as_array().cloned().unwrap_or_default();
    view["hidden_folders"] = if folders.is_empty() { J::Null } else { J::Array(folders) };
    view["style"] = if t["style"].is_object() { t["style"].clone() } else { J::Null };
    Ok(Some(view.to_string()))
}

// ---- Steps -------------------------------------------------------------------------

pub(crate) fn find_frame<'p>(scene: &Obj<'p>, which: &Obj<'p>) -> PyResult<Obj<'p>> {
    let class = which.py().import("built_core.composition")?.getattr("MarcoVista")?;
    if which.is_instance(&class)? {
        return Ok(which.clone());
    }
    for sheet in scene.getattr("compositions")?.try_iter()? {
        for f in sheet?.getattr("frames")?.try_iter()? {
            let f = f?;
            if let Ok(k) = which.extract::<i64>() {
                if f.getattr("_doc_key")?.extract::<i64>().ok() == Some(k) {
                    return Ok(f);
                }
            } else if let Ok(s) = which.extract::<String>() {
                if !s.is_empty() && f.getattr("uid")?.extract::<String>()? == s {
                    return Ok(f);
                }
            }
        }
    }
    Err(PyKeyError::new_err(format!("No sheet view {}", which.repr()?)))
}

/// Every frame of the model following template `id`.
fn followers<'p>(scene: &Obj<'p>, id: &str) -> PyResult<Vec<Obj<'p>>> {
    let mut out = Vec::new();
    for sheet in scene.getattr("compositions")?.try_iter()? {
        for f in sheet?.getattr("frames")?.try_iter()? {
            let f = f?;
            if f.getattr("template")?.extract::<String>()? == id {
                out.push(f);
            }
        }
    }
    Ok(out)
}

/// One step: the model's Library map (when it changes) and frame edits.
fn run<'p>(history: &Obj<'p>, lib: Option<J>, edits: Vec<(Obj<'p>, Map<String, J>)>) -> PyResult<Bound<'p, PyDict>> {
    let py = history.py();
    let hist = py.import("built_core.history")?;
    let composition = py.import("built_core.composition")?;
    let mut steps = Vec::new();
    if let Some(lib) = lib {
        let step = hist.call_method1("SetPluginDataCommand", (LIBRARY, to_py(py, &lib)?))?;
        // The Library map holds no placement: the step is complete for the
        // feed, and the sheet redraw restates only the following views.
        step.setattr("keeps_rows", true)?;
        steps.push(step);
    }
    let mut items = Vec::new();
    for (frame, changes) in edits.into_iter().filter(|(_, c)| !c.is_empty()) {
        let d = PyDict::new(py);
        for (k, v) in &changes {
            let v = if k == "cam_target" && !v.is_null() {
                py.get_type::<pyo3::types::PyTuple>().call1((to_py(py, v)?,))?
            } else {
                to_py(py, v)?
            };
            d.set_item(k, v)?;
        }
        items.push(composition.call_method1("EditItemCommand", (frame, d))?);
    }
    if !items.is_empty() {
        let inner = if items.len() == 1 { items.pop().unwrap() } else { composition.call_method1("CompoundCommand", (PyList::new(py, items)?,))? };
        steps.push(hist.call_method1("SheetCommand", (inner,))?);
    }
    let command = match steps.len() {
        0 => py.None().into_bound(py),
        1 => steps.pop().unwrap(),
        _ => hist.call_method1("CompoundCommand", (PyList::new(py, steps)?,))?,
    };
    crate::protocol::execute(history, &command)
}

pub(crate) fn refused<'p>(py: Python<'p>, why: &str) -> PyResult<Bound<'p, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("ok", false)?;
    d.set_item("step", py.None())?;
    d.set_item("error", py.None())?;
    d.set_item("rejected", why)?;
    Ok(d)
}

pub(crate) fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The changes that make `frame` follow `t` with `hand` and `target`.
pub(crate) fn follow_changes(frame: &Map<String, J>, id: &str, t: &J, hand: Map<String, J>, target: J) -> Map<String, J> {
    let mut after = frame.clone();
    after.insert("hand".into(), J::Object(hand.clone()));
    let mut c = changes(t, &hand, &after);
    if frame.get("template").and_then(J::as_str) != Some(id) {
        c.insert("template".into(), json!(id));
        // A new source is a new camera: in-place view edits belonged to the old one.
        for k in ["cam_target", "cam_yaw", "cam_pitch", "cam_distance"] {
            if frame.get(k).is_some_and(|v| !v.is_null()) {
                c.insert(k.into(), J::Null);
            }
        }
    }
    if frame.get("hand") != Some(&J::Object(hand.clone())) {
        c.insert("hand".into(), J::Object(hand));
    }
    if frame.get("target") != Some(&target) {
        c.insert("target".into(), target);
    }
    c
}

/// Follow a view template (docs/documentation.md §1.2, §6).
///
/// `frame`: the sheet view (record, document key or uid). `template`: the
/// model's template id to follow, or `""` to stop following (the view
/// keeps the values it shows). `entry`: a Library entry (any destination's,
/// as `{id, name, rev, data, …}`) to keep in the model and follow, in the
/// same step. `target`: `{kind, key}` (storey, facade, plane or view)
/// the view shows. `field`: follow the template again for this hand value
/// (`"*"`: all of them). One step.
#[pyfunction]
#[pyo3(signature = (history, frame, template=None, entry=None, target=None, field=None))]
pub fn frame_follow<'p>(
    history: &Obj<'p>,
    frame: &Obj<'p>,
    template: Option<&str>,
    entry: Option<&Obj<'p>>,
    target: Option<&Obj<'p>>,
    field: Option<&str>,
) -> PyResult<Bound<'p, PyDict>> {
    let py = history.py();
    let scene = history.getattr("scene")?;
    let frame = find_frame(&scene, frame)?;
    let fields = frame_fields(&frame)?;
    let mut lib = None;
    let mut id = fields.get("template").and_then(J::as_str).unwrap_or("").to_owned();
    if let Some(e) = entry.filter(|e| !e.is_none()) {
        let mut e = plain(e)?;
        let eid = e["id"].as_str().unwrap_or("").to_owned();
        if eid.is_empty() || e["data"]["format"] != FORMAT {
            return refused(py, "Not a view template");
        }
        let mut map = library(&scene)?;
        if !map.is_object() {
            map = json!({});
        }
        // The model's own copy stays as it is when it is the same item.
        if !map[KIND][&eid].is_object() {
            e["data"] = upgrade(&e["data"]);
            e["kind"] = json!(KIND);
            e["format"] = json!("built.library");
            e["v"] = json!(1);
            if !map[KIND].is_object() {
                map[KIND] = json!({});
            }
            map[KIND][&eid] = e;
            lib = Some(map);
        }
        id = eid;
    } else if let Some(t) = template {
        if t.is_empty() {
            let mut c = Map::new();
            for k in ["template", "hand", "target"] {
                let blank = match k { "template" => json!(""), _ => json!({}) };
                if fields.get(k) != Some(&blank) {
                    c.insert(k.into(), blank);
                }
            }
            return run(history, None, vec![(frame, c)]);
        }
        id = t.to_owned();
    }
    let held = match &lib {
        Some(map) => map[KIND][&id].clone(),
        None => match self::entry(&scene, &id)? {
            Some(e) => e,
            None if id.is_empty() => return refused(py, "This view follows no template"),
            None => return refused(py, "The model keeps no view template with this id"),
        },
    };
    let t = upgrade(&held["data"]);
    let mut hand = if fields.get("template").and_then(J::as_str) == Some(id.as_str()) { hand_of(&fields) } else { Map::new() };
    match field {
        Some("*") => hand.clear(),
        Some(f) => {
            hand.remove(f);
        }
        None => {}
    }
    let target = match target.filter(|t| !t.is_none()) {
        Some(t) => {
            let t = plain(t)?;
            if !t["kind"].is_string() {
                return Err(PyValueError::new_err("a target is {kind, key}"));
            }
            json!({"kind": t["kind"], "key": t["key"].as_str().unwrap_or("")})
        }
        None => match fields.get("target") {
            Some(t) if t["kind"].is_string() => t.clone(),
            _ => {
                let (storeys, planes) = model_targets(&scene)?;
                default_target(t["kind"].as_str().unwrap_or(""), &storeys, &planes)
            }
        },
    };
    let c = follow_changes(&fields, &id, &t, hand, target);
    let out = run(history, lib, vec![(frame, c)])?;
    out.set_item("template", id)?;
    Ok(out)
}

/// A hand value on a following view (`field` a driven frame field or
/// `cut_height`): the view stops following the template for that field
/// until it follows again. One step.
#[pyfunction]
pub fn frame_set_hand<'p>(history: &Obj<'p>, frame: &Obj<'p>, field: &str, value: &Obj<'p>) -> PyResult<Bound<'p, PyDict>> {
    let py = history.py();
    let scene = history.getattr("scene")?;
    let frame = find_frame(&scene, frame)?;
    let fields = frame_fields(&frame)?;
    if !is_driven(field) {
        return refused(py, &format!("A template does not drive “{field}”"));
    }
    if fields.get("template").and_then(J::as_str).unwrap_or("").is_empty() {
        return refused(py, "This view follows no template");
    }
    let value = plain(value)?;
    let mut hand = hand_of(&fields);
    hand.insert(field.to_owned(), value.clone());
    let mut c = Map::new();
    if DRIVEN.iter().any(|(f, _)| *f == field) && !fields.get(field).is_some_and(|v| same(v, &value)) {
        c.insert(field.to_owned(), value);
    }
    c.insert("hand".into(), J::Object(hand));
    run(history, None, vec![(frame, c)])
}

/// Edit the model's view template `template` (its id): `changes` sets
/// template fields (dotted paths: `scale`, `cut.height`,
/// `pens.pen_cut_mm`…), `from_frame` takes that view's hand values into
/// the template (and clears them), `name` renames it. Its `rev` goes up
/// and every view following it is resolved again, in one step; answers
/// `frames`, how many views changed.
#[pyfunction]
#[pyo3(signature = (history, template, changes=None, from_frame=None, name=None))]
pub fn view_template_edit<'p>(
    history: &Obj<'p>,
    template: &str,
    changes: Option<&Obj<'p>>,
    from_frame: Option<&Obj<'p>>,
    name: Option<&str>,
) -> PyResult<Bound<'p, PyDict>> {
    let py = history.py();
    let scene = history.getattr("scene")?;
    let Some(mut e) = entry(&scene, template)? else {
        return refused(py, "The model keeps no view template with this id");
    };
    let before = upgrade(&e["data"]);
    let mut t = before.clone();
    if let Some(c) = changes.filter(|c| !c.is_none()) {
        let J::Object(c) = plain(c)? else { return Err(PyValueError::new_err("changes: {path: value}")) };
        for (path, v) in c {
            if matches!(path.as_str(), "format" | "v" | "rev") {
                continue;
            }
            set(&mut t, &path, v);
        }
        t = upgrade(&t);
    }
    let mut source = None;
    if let Some(f) = from_frame.filter(|f| !f.is_none()) {
        let f = find_frame(&scene, f)?;
        let fields = frame_fields(&f)?;
        if fields.get("template").and_then(J::as_str) != Some(template) {
            return refused(py, "That view does not follow this template");
        }
        t = take_hand(&t, &hand_of(&fields));
        source = Some(f);
    }
    let renamed = name.map(str::trim).filter(|n| !n.is_empty() && Some(*n) != e["name"].as_str());
    let mut probe = t.clone();
    probe["rev"] = before["rev"].clone();
    if probe == before && renamed.is_none() && source.as_ref().map_or(true, |f| frame_fields(f).map(|m| hand_of(&m).is_empty()).unwrap_or(true)) {
        return refused(py, "Nothing to change");
    }
    t["rev"] = json!(before["rev"].as_u64().unwrap_or(1) + 1);
    e["data"] = t.clone();
    e["rev"] = json!(e["rev"].as_u64().unwrap_or(1) + 1);
    e["saved"] = json!(now());
    if let Some(n) = renamed {
        e["name"] = json!(n);
    } else if e["name"].as_str() == Some(auto_name(py, &before)?.as_str()) {
        // A name it was given from its kind and scale follows them.
        e["name"] = json!(auto_name(py, &t)?);
    }
    let mut map = library(&scene)?;
    map[KIND][template] = e;
    let mut edits = Vec::new();
    for f in followers(&scene, template)? {
        let fields = frame_fields(&f)?;
        let mut hand = hand_of(&fields);
        let from_here = source.as_ref().is_some_and(|s| s.is(&f));
        if from_here {
            hand.clear();
        }
        let mut c = follow_changes(&fields, template, &t, hand, fields.get("target").cloned().unwrap_or(J::Null));
        if !fields.get("target").is_some_and(|t| t["kind"].is_string()) {
            c.remove("target");
        }
        edits.push((f, c));
    }
    let n = edits.iter().filter(|(_, c)| !c.is_empty()).count();
    let out = run(history, Some(map), edits)?;
    out.set_item("frames", n)?;
    out.set_item("rev", t["rev"].as_u64().unwrap_or(1))?;
    Ok(out)
}

/// The name a new template gets: its kind and scale (`Plan 1:100`).
pub(crate) fn auto_name(py: Python<'_>, t: &J) -> PyResult<String> {
    let label = match t["kind"].as_str().unwrap_or("3d") {
        "plan" => tr(py, "Plan")?,
        "section" => tr(py, "Section")?,
        "elevation" => tr(py, "Elevation")?,
        _ => tr(py, "3D view")?,
    };
    Ok(format!("{label} 1:{}", trim(num(&t["scale"]).unwrap_or(100.0))))
}

/// A new view template from `frame` (its kind, scale, drawing, symbols,
/// pens and cut height), kept in the model as `name`; the view follows
/// it. One step; answers `template`, its id.
#[pyfunction]
#[pyo3(signature = (history, frame, name=None))]
pub fn view_template_new<'p>(history: &Obj<'p>, frame: &Obj<'p>, name: Option<&str>) -> PyResult<Bound<'p, PyDict>> {
    let py = history.py();
    let scene = history.getattr("scene")?;
    let frame = find_frame(&scene, frame)?;
    let fields = frame_fields(&frame)?;
    let mut t = from_view(&fields);
    // A view of a saved scene brings that scene's style and hidden tags.
    let key = fields.get("view_key").and_then(J::as_str).unwrap_or("");
    if let Some(scene_name) = key.strip_prefix("scene:") {
        for v in scene.getattr("saved_views")?.try_iter()? {
            let v = v?;
            if v.getattr("name")?.eq(scene_name)? {
                let style = plain(&v.getattr("style")?)?;
                if style.is_object() {
                    t["style"] = style;
                }
                let mut names = std::collections::HashMap::new();
                for ly in scene.getattr("layers")?.try_iter()? {
                    let ly = ly?;
                    names.insert(ly.getattr("key")?.str()?.to_string(), ly.getattr("name")?.str()?.to_string());
                }
                t["hidden_tags"] = J::Array(plain(&v.getattr("hidden_layers")?)?.as_array().into_iter().flatten()
                    .filter_map(J::as_str)
                    .map(|k| json!({"key": k, "name": names.get(k).cloned().unwrap_or_default()}))
                    .collect());
                if let J::Array(f) = plain(&v.getattr("hidden_folders")?)? {
                    t["hidden_folders"] = J::Array(f);
                }
            }
        }
    }
    let kind = t["kind"].as_str().unwrap_or("3d").to_owned();
    let name = match name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => n.to_owned(),
        None => auto_name(py, &t)?,
    };
    let id = crate::element_ids::fresh_uid(py)?.to_lowercase();
    let e = json!({"format": "built.library", "v": 1, "kind": KIND, "id": id, "rev": 1, "name": name,
        "description": "", "tags": [], "saved": now(), "data": t});
    let mut map = library(&scene)?;
    if !map.is_object() {
        map = json!({});
    }
    if !map[KIND].is_object() {
        map[KIND] = json!({});
    }
    map[KIND][&id] = e;
    let target = match fields.get("target") {
        Some(t) if t["kind"].is_string() => t.clone(),
        _ if kind == "3d" => json!({"kind": "view", "key": ""}),
        _ => {
            let (storeys, planes) = model_targets(&scene)?;
            default_target(&kind, &storeys, &planes)
        }
    };
    // The view keeps what it showed: no hand values, its own camera kept
    // only when it is a 3D view of its own saved view.
    let mut c = follow_changes(&fields, &id, &upgrade(&t), Map::new(), target);
    if kind == "3d" {
        for k in ["cam_target", "cam_yaw", "cam_pitch", "cam_distance"] {
            c.remove(k);
        }
    }
    let out = run(history, Some(map), vec![(frame, c)])?;
    out.set_item("template", id)?;
    Ok(out)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(sheet_view_targets, m)?)?;
    m.add_function(wrap_pyfunction!(view_template_upgrade, m)?)?;
    m.add_function(wrap_pyfunction!(view_template_rows, m)?)?;
    m.add_function(wrap_pyfunction!(view_template_driven, m)?)?;
    m.add_function(wrap_pyfunction!(plan_symbol_detail, m)?)?;
    m.add_function(wrap_pyfunction!(frame_template_view, m)?)?;
    Ok(())
}

/// The commands, on `built_core.command_protocol`.
pub(crate) fn register_commands(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(frame_follow, m)?)?;
    m.add_function(wrap_pyfunction!(frame_set_hand, m)?)?;
    m.add_function(wrap_pyfunction!(view_template_edit, m)?)?;
    m.add_function(wrap_pyfunction!(view_template_new, m)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obj(v: J) -> Map<String, J> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn a_v1_template_reads_as_v2_with_the_kind_of_its_camera() {
        let persp = upgrade(&json!({"format": FORMAT, "v": 1, "camera": {"perspective": true}}));
        assert_eq!(persp["kind"], "3d");
        assert_eq!(persp["v"], 2);
        assert_eq!(persp["drawing"], "sombreado");
        let plan = upgrade(&json!({"v": 1, "camera": {"perspective": false},
            "section": {"active": {"normal": [0.0, 0.0, 1.0], "point": [0.0, 0.0, 1.2]}}}));
        assert_eq!(plan["kind"], "plan");
        assert_eq!(plan["plan_symbols"], "by_scale");
        assert_eq!(plan["scale"], 100.0);
        assert_eq!(plan["cut"]["height"], CUT_HEIGHT);
        let section = upgrade(&json!({"v": 1, "camera": {"perspective": false},
            "section": {"active": {"normal": [1.0, 0.0, 0.0]}}}));
        assert_eq!(section["kind"], "section");
        let elevation = upgrade(&json!({"v": 1, "camera": {"perspective": false}, "section": {"active": null}}));
        assert_eq!(elevation["kind"], "elevation");
        let looked = upgrade(&json!({"v": 1, "camera": {"perspective": false, "pitch": 1.5}}));
        assert_eq!(looked["kind"], "plan");
        // A v2 item keeps what it says.
        let v2 = upgrade(&json!({"v": 2, "kind": "section", "scale": 20.0, "plan_symbols": "off", "rev": 4}));
        assert_eq!((v2["kind"].as_str(), v2["scale"].as_f64(), v2["plan_symbols"].as_str(), v2["rev"].as_u64()),
                   (Some("section"), Some(20.0), Some("off"), Some(4)));
    }

    #[test]
    fn a_hand_value_wins_over_the_template_and_follow_restores_it() {
        let t = upgrade(&json!({"kind": "plan", "scale": 100.0, "pens": {"pen_cut_mm": 0.7}, "rev": 3}));
        let frame = obj(json!({"scale_n": 200.0, "style": "sombreado", "pen_cut_mm": 0.5, "plan_symbols": "fine",
                               "perspective": false, "template_rev": 0}));
        let c = changes(&t, &Map::new(), &frame);
        assert_eq!(c["scale_n"], 100.0);
        assert_eq!(c["style"], "vectorial");
        assert_eq!(c["pen_cut_mm"], 0.7);
        assert_eq!(c["plan_symbols"], "");
        assert_eq!(c["template_rev"], 3);
        assert!(!c.contains_key("perspective"));
        // What the template does not name stays the view's own.
        assert!(!c.contains_key("pen_edge_mm"));
        let hand = obj(json!({"scale_n": 50.0}));
        let c = changes(&t, &hand, &frame);
        assert_eq!(c["scale_n"], 50.0);
        // A template edit leaves the hand value as it is.
        let edited = upgrade(&json!({"kind": "plan", "scale": 20.0, "rev": 4}));
        assert_eq!(changes(&edited, &hand, &obj(json!({"scale_n": 50.0, "template_rev": 3})))["template_rev"], 4);
        assert!(!changes(&edited, &hand, &obj(json!({"scale_n": 50.0}))).contains_key("scale_n"));
        // Taking the hand values into the template.
        let taken = take_hand(&t, &obj(json!({"scale_n": 50.0, "plan_symbols": "", "cut_height": 0.9})));
        assert_eq!((taken["scale"].as_f64(), taken["plan_symbols"].as_str(), taken["cut"]["height"].as_f64()),
                   (Some(50.0), Some("by_scale"), Some(0.9)));
    }

    #[test]
    fn plan_symbols_by_scale() {
        assert_eq!(symbol_detail("", 50.0), "fine");
        assert_eq!(symbol_detail("by_scale", 20.0), "fine");
        assert_eq!(symbol_detail("", 100.0), "coarse");
        assert_eq!(symbol_detail("", 75.0), "coarse");
        assert_eq!(symbol_detail("fine", 500.0), "fine");
        assert_eq!(symbol_detail("off", 20.0), "off");
    }

    #[test]
    fn an_elevation_plane_replaces_the_box_side_it_faces() {
        let plane = Plane { uid: "p1".into(), label: "E1".into(), point: [5.0, 20.0, 0.0], normal: [0.0, 1.0, 0.0], elevation: true, tag: String::new() };
        let section = Plane { uid: "p2".into(), label: "A".into(), point: [5.0, 5.0, 0.0], normal: [1.0, 0.0, 0.0], elevation: false, tag: String::new() };
        let list = targets(&[], &[plane.clone(), section.clone()]);
        let keys: Vec<(&str, &str)> = list.iter().map(|(k, key, _)| (k.as_str(), key.as_str())).collect();
        assert_eq!(keys, [("storey", ""), ("facade", "N"), ("facade", "E"), ("facade", "S"), ("facade", "W"), ("plane", "p2")]);
        assert_eq!(list[1].2, "North façade · E1");
        let t = upgrade(&json!({"kind": "elevation"}));
        let b = Some(([0.0, 0.0, 0.0], [10.0, 10.0, 6.0]));
        let north = json!({"kind": "facade", "key": "N"});
        // The box's north side: from the north, uncut.
        let bare = look(&t, &Map::new(), &north, b, &[], &[section.clone()]).unwrap();
        assert_eq!(bare.cut, Cut::None);
        assert!((bare.yaw - 90f64.to_radians()).abs() < 1e-12 && bare.pitch.abs() < 1e-12);
        // With an elevation plane on that side: cut there, looking the same way.
        let placed = look(&t, &Map::new(), &north, b, &[], &[plane, section]).unwrap();
        assert_eq!(placed.cut, Cut::Placed("p1".into()));
        assert_eq!(placed.target, [5.0, 20.0, 3.0]);
        // The south side keeps its box façade.
        let south = look(&t, &Map::new(), &json!({"kind": "facade", "key": "S"}), b, &[], &[]).unwrap();
        assert_eq!(south.cut, Cut::None);
        assert!((south.yaw + 90f64.to_radians()).abs() < 1e-12);
    }

    #[test]
    fn a_storey_plan_cuts_at_its_height() {
        let storeys = [Storey { key: "L1".into(), label: "Level 1".into(), elevation: 3.0 },
                       Storey { key: "L0".into(), label: "Ground".into(), elevation: 0.0 }];
        let t = upgrade(&json!({"kind": "plan", "cut": {"height": 1.0}}));
        let b = Some(([0.0, 0.0, 0.0], [10.0, 8.0, 6.0]));
        let l = look(&t, &Map::new(), &json!({"kind": "storey", "key": "L1"}), b, &storeys, &[]).unwrap();
        assert_eq!(l.cut, Cut::Own([5.0, 4.0, 4.0], [0.0, 0.0, 1.0]));
        let hand = obj(json!({"cut_height": 1.5}));
        let l = look(&t, &hand, &json!({"kind": "storey", "key": "L0"}), b, &storeys, &[]).unwrap();
        assert_eq!(l.cut, Cut::Own([5.0, 4.0, 1.5], [0.0, 0.0, 1.0]));
        assert!(look(&t, &hand, &json!({"kind": "storey", "key": "gone"}), b, &storeys, &[]).is_none());
        assert_eq!(default_target("plan", &storeys, &[])["key"], "L0");
        let list = targets(&storeys, &[]);
        assert_eq!(list[0].1, "L0");
        assert_eq!(list[1].1, "L1");
    }
}
