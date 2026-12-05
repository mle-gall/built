// SPDX-License-Identifier: GPL-3.0-or-later
//! Plan symbols (docs/documentation.md §2): a template's 2D part, drawn in a
//! plan instead of the parts it hides. A door's leaf and arc, a window's glass line
//! or any trade's convention is data in its template, never code here:
//!
//! ```jsonc
//! {"key": "plan", "name": "Plan symbol",
//!  "plan_symbol": {"detail": "fine", "hides": ["leaf", "handle_*"], "pen": "thin",
//!    "items": [{"line": {"from": ["frame", 0], "to": ["frame", "-(W - 2 * frame)"]}},
//!              {"arc": {"center": ["frame", 0], "r": "W - 2 * frame", "from": -90, "to": 0}}],
//!    "mirror": [{"when": "hand == 'Right'", "x": "W / 2"}]}}
//! ```
//!
//! Coordinates are the template's own (x along its face, y through it), in
//! millimetres, each a formula over the template's parameters plus the
//! extent of its box parts (`x_min`, `x_max`, `y_min`, `y_max`). Items are
//! `line`, `arc`, `polyline` and `fill` (a closed ring, drawn as its
//! outline), each with an optional `when`, `pen` and `repeat`
//! (`{count, step: [dx, dy]}`). A `mirror` reflects the whole symbol across
//! `x = …` or `y = …` when its condition holds.
use super::{component, expr, presets::Preset, LiveTable};
use crate::doc::{self, value::Value as DocValue, Data, Key};
use glam::{DMat4, DVec3};
use pyo3::prelude::*;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};

/// What a pack that ships plan symbols requires.
pub(crate) const FEATURE: &str = "template.plan_symbol.v1";
/// A copy made for placing (`component_copy`) leaves its symbol here, by
/// its uid (metres, its own frame), never in the document: the place tool
/// previews it before the copy is in the model. The last few are kept.
static PREVIEWS: std::sync::Mutex<Vec<(String, Vec<[[f64; 3]; 2]>)>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn remember_preview(uid: String, lines: Vec<[[f64; 3]; 2]>) {
    let mut p = PREVIEWS.lock().unwrap_or_else(|e| e.into_inner());
    p.retain(|(u, _)| *u != uid);
    if !lines.is_empty() {
        p.push((uid, lines));
    }
    let extra = p.len().saturating_sub(16);
    p.drain(..extra);
}
/// The key a template part's group carries (`ext`), so a plan can leave out
/// the lines of the parts a symbol hides.
pub(crate) const PART_EXT: &str = "built.part";

/// How much a view draws of plan symbols (a view template's
/// `plan_symbols`): none, the Coarse part, or the Fine one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Detail {
    Off,
    Coarse,
    Fine,
}

impl Detail {
    pub(crate) fn parse(word: &str) -> Option<Self> {
        match word.trim().to_ascii_lowercase().as_str() {
            "off" | "none" => Some(Self::Off),
            "coarse" => Some(Self::Coarse),
            "fine" => Some(Self::Fine),
            _ => None,
        }
    }
}

/// The style pen a symbol line takes: the frame's edge, profile or cut pen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pen {
    Thin,
    Medium,
    Cut,
}

impl Pen {
    fn parse(v: &Value) -> Result<Option<Self>, String> {
        Ok(match v.as_str() {
            None if v.is_null() => None,
            Some("thin") => Some(Self::Thin),
            Some("medium") => Some(Self::Medium),
            Some("cut") => Some(Self::Cut),
            _ => return Err(format!("pen: expected thin, medium or cut, not {v}")),
        })
    }
}

/// One evaluated line of a symbol: a polyline in the template's plan (mm).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SymLine {
    pub pen: Pen,
    pub points: Vec<[f64; 2]>,
}

/// A template's plan symbol part.
#[derive(Clone, Copy)]
pub(crate) struct PlanSymbol<'a> {
    pub name: &'a str,
    pub detail: Detail,
    part: &'a Value,
}

impl PlanSymbol<'_> {
    fn body(&self) -> &Value {
        &self.part["plan_symbol"]
    }
    /// Whether the part `key` (a content key, `mullion:2` for a repeat's
    /// third, or a master child's name) is one this symbol stands in for.
    fn globs(&self) -> Vec<String> {
        self.body()["hides"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect()
    }
}

/// Whether the part `key` (a content key, `mullion:2` for a repeat's
/// third, or a master child's name) is one a symbol hiding `globs` stands
/// in for.
pub(crate) fn hidden_by(globs: &[String], key: &str) -> bool {
    let base = key.split(':').next().unwrap_or(key);
    globs.iter().any(|g| matches(g, key) || matches(g, base))
}

/// `*` matches any run of characters; everything else itself.
fn matches(glob: &str, text: &str) -> bool {
    let Some((head, rest)) = glob.split_once('*') else {
        return glob == text;
    };
    let Some(mut tail) = text.strip_prefix(head) else {
        return false;
    };
    if rest.is_empty() {
        return true;
    }
    loop {
        if matches(rest, tail) {
            return true;
        }
        let mut chars = tail.chars();
        if chars.next().is_none() {
            return false;
        }
        tail = chars.as_str();
    }
}

pub(crate) fn is_symbol(part: &Value) -> bool {
    part.get("plan_symbol").is_some_and(Value::is_object)
}

/// The template's plan symbol parts, in contents order.
pub(crate) fn parts(t: &Preset) -> Vec<PlanSymbol<'_>> {
    t.values
        .get("contents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|c| is_symbol(c))
        .map(|c| {
            PlanSymbol {
                name: c["name"].as_str().or(c["key"].as_str()).unwrap_or("Plan symbol"),
                detail: match c["plan_symbol"]["detail"].as_str().map(Detail::parse) {
                    Some(Some(Detail::Coarse)) => Detail::Coarse,
                    _ => Detail::Fine,
                },
                part: c,
            }
        })
        .collect()
}

/// Every formula and condition a symbol part holds, for the template's
/// compiled program and its checks.
pub(crate) fn formulas(part: &Value) -> Vec<&Value> {
    let mut out = Vec::new();
    let body = &part["plan_symbol"];
    for item in body["items"].as_array().into_iter().flatten() {
        for v in [&item["repeat"]["count"], &item["repeat"]["step"]] {
            out.push(v);
        }
        let Some((_, shape)) = shape_of(item) else { continue };
        for k in ["from", "to", "center", "r"] {
            out.push(&shape[k]);
        }
        for p in shape["points"].as_array().into_iter().flatten() {
            out.push(p);
        }
    }
    for m in mirrors(body) {
        out.push(&m["x"]);
        out.push(&m["y"]);
    }
    out.into_iter().filter(|v| !v.is_null()).collect()
}

pub(crate) fn conditions(part: &Value) -> Vec<&Value> {
    let body = &part["plan_symbol"];
    body["items"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|i| &i["when"])
        .chain(mirrors(body).map(|m| &m["when"]))
        .filter(|v| v.is_string())
        .collect()
}

fn mirrors(body: &Value) -> impl Iterator<Item = &Value> {
    match &body["mirror"] {
        Value::Array(a) => a.iter().collect::<Vec<_>>().into_iter(),
        v @ Value::Object(_) => vec![v].into_iter(),
        _ => Vec::new().into_iter(),
    }
}

fn shape_of(item: &Value) -> Option<(&'static str, &Value)> {
    ["line", "arc", "polyline", "fill"]
        .into_iter()
        .find_map(|k| item.get(k).filter(|v| v.is_object()).map(|v| (k, v)))
}

/// The symbol a view of `detail` draws for these values: Fine falls back
/// to Coarse, Coarse to none (the projection). A part's Show when applies.
pub(crate) fn chosen<'a>(
    t: &'a Preset,
    r: &component::Resolved,
    detail: Detail,
) -> Result<Option<PlanSymbol<'a>>, String> {
    if detail == Detail::Off {
        return Ok(None);
    }
    let mut found: Option<PlanSymbol<'a>> = None;
    for s in parts(t) {
        if s.detail == Detail::Fine && detail != Detail::Fine {
            continue;
        }
        if !component::shown(&s.part["when"], r).map_err(|e| format!("{}: {e}", s.name))? {
            continue;
        }
        if found.is_none_or(|f| f.detail == Detail::Coarse && s.detail == Detail::Fine) {
            found = Some(s);
        }
    }
    Ok(found)
}

/// The names a symbol's formulas read besides the parameters: the
/// extent of the template's box parts (mm).
fn numbers(t: &Preset, r: &component::Resolved) -> expr::Values {
    let mut out = r.numbers.clone();
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for p in component::parts(t, r).unwrap_or_default() {
        for i in 0..2 {
            lo[i] = lo[i].min(p.min[i]);
            hi[i] = hi[i].max(p.min[i] + p.size[i]);
        }
    }
    for (k, v) in [("x_min", lo[0]), ("x_max", hi[0]), ("y_min", lo[1]), ("y_max", hi[1])] {
        out.entry(k.to_owned()).or_insert(if v.is_finite() { v } else { 0. });
    }
    out
}

fn point(v: &Value, n: &expr::Values, what: &str) -> Result<[f64; 2], String> {
    let a = v.as_array().filter(|a| a.len() == 2).ok_or_else(|| format!("{what}: expected two values"))?;
    let mut out = [0.; 2];
    for (i, e) in a.iter().enumerate() {
        out[i] = number(e, n, what)?;
    }
    Ok(out)
}

fn number(v: &Value, n: &expr::Values, what: &str) -> Result<f64, String> {
    let x = match v.as_f64() {
        Some(x) => x,
        None => expr::field(v, n, &expr::Values::new()).map_err(|e| format!("{what}: {e}"))?,
    };
    if !x.is_finite() {
        return Err(format!("{what}: not a number"));
    }
    Ok(x)
}

fn holds(when: &Value, n: &expr::Values, r: &component::Resolved) -> Result<bool, String> {
    match when {
        Value::Null => Ok(true),
        Value::Bool(b) => Ok(*b),
        Value::String(s) if s.trim().is_empty() => Ok(true),
        Value::String(s) => expr::condition(s, n, &r.texts),
        _ => Err("Show when: expected a condition".into()),
    }
}

/// The symbol's lines for these values, in the template's plan (mm).
pub(crate) fn evaluate(t: &Preset, s: &PlanSymbol<'_>, r: &component::Resolved) -> Result<Vec<SymLine>, String> {
    let n = numbers(t, r);
    let body = s.body();
    let pen = Pen::parse(&body["pen"])?.unwrap_or(Pen::Thin);
    let mut out = Vec::new();
    for (i, item) in body["items"].as_array().into_iter().flatten().enumerate() {
        let what = format!("{} item {}", s.name, i + 1);
        if !holds(&item["when"], &n, r).map_err(|e| format!("{what}: {e}"))? {
            continue;
        }
        let (kind, shape) = shape_of(item).ok_or_else(|| format!("{what}: expected a line, arc, polyline or fill"))?;
        let pen = Pen::parse(&item["pen"]).map_err(|e| format!("{what}: {e}"))?.unwrap_or(pen);
        let points = match kind {
            "line" => vec![point(&shape["from"], &n, &what)?, point(&shape["to"], &n, &what)?],
            "arc" => {
                let c = point(&shape["center"], &n, &what)?;
                let radius = number(&shape["r"], &n, &what)?;
                if radius <= 0. {
                    return Err(format!("{what}: radius {} mm", built_types::show_number(radius)));
                }
                let (a, b) = (number(&shape["from"], &n, &what)?, number(&shape["to"], &n, &what)?);
                let steps = ((b - a).abs() / 5.).ceil().clamp(2., 144.) as usize;
                (0..=steps)
                    .map(|k| {
                        let t = (a + (b - a) * k as f64 / steps as f64).to_radians();
                        [c[0] + radius * t.cos(), c[1] + radius * t.sin()]
                    })
                    .collect()
            }
            _ => {
                let mut ring = shape["points"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|p| point(p, &n, &what))
                    .collect::<Result<Vec<_>, _>>()?;
                if ring.len() < 2 {
                    return Err(format!("{what}: expected at least two points"));
                }
                if kind == "fill" || shape["closed"].as_bool().unwrap_or(false) {
                    ring.push(ring[0]);
                }
                ring
            }
        };
        let (count, step) = match item.get("repeat").filter(|r| r.is_object()) {
            Some(rep) => {
                let c = number(&rep["count"], &n, &what)?;
                if !(0. ..=500.).contains(&c) {
                    return Err(format!("{what}: count {}", built_types::show_number(c.round())));
                }
                let step = if rep["step"].is_null() { [0.; 2] } else { point(&rep["step"], &n, &what)? };
                (c.round() as usize, step)
            }
            None => (1, [0.; 2]),
        };
        for k in 0..count {
            let f = k as f64;
            out.push(SymLine { pen, points: points.iter().map(|p| [p[0] + step[0] * f, p[1] + step[1] * f]).collect() });
        }
    }
    for m in mirrors(body) {
        if !holds(&m["when"], &n, r).map_err(|e| format!("{} mirror: {e}", s.name))? {
            continue;
        }
        for (axis, k) in [(0, "x"), (1, "y")] {
            if m[k].is_null() {
                continue;
            }
            let at = number(&m[k], &n, &format!("{} mirror", s.name))?;
            for line in &mut out {
                for p in &mut line.points {
                    p[axis] = 2. * at - p[axis];
                }
            }
        }
    }
    Ok(out)
}

/// Every symbol part a template shows for these values reads: the check a
/// template edit and Try values run, so a broken symbol is named before a
/// plan meets it.
pub(crate) fn check(t: &Preset, r: &component::Resolved) -> Result<(), String> {
    for s in parts(t) {
        if !component::shown(&s.part["when"], r).map_err(|e| format!("{}: {e}", s.name))? {
            continue;
        }
        Pen::parse(&s.body()["pen"]).map_err(|e| format!("{}: {e}", s.name))?;
        evaluate(t, &s, r)?;
    }
    Ok(())
}

/// The tree's words for a symbol part: "Plan symbol · Fine · 2 items".
pub(crate) fn label(part: &Value) -> String {
    let detail = if part["plan_symbol"]["detail"].as_str() == Some("coarse") { "Coarse" } else { "Fine" };
    let n = part["plan_symbol"]["items"].as_array().map_or(0, Vec::len);
    format!("Plan symbol · 2D · {detail} · {}", built_types::words::counted(n, "item"))
}

/// A copy's symbol for `detail`, as lines in its own frame (metres, z 0),
/// and the symbol to ask what it hides. `state` is the copy's
/// `built.component` record.
pub(crate) fn copy_lines(t: &LiveTable, state: &Map<String, Value>, detail: Detail) -> Option<(Vec<SymLine>, Vec<String>)> {
    let uid = state.get("preset").and_then(Value::as_str)?;
    let p = t.presets.get(uid)?;
    let compiled = t.template_cache.get(&t.presets, uid).ok()?;
    let values = state.get("values").and_then(Value::as_object).cloned().unwrap_or_default();
    let r = compiled.resolve(p, state.get("type").and_then(Value::as_str), &values).ok()?;
    let s = chosen(p, &r, detail).ok()??;
    let lines = evaluate(p, &s, &r).ok()?;
    Some((lines, s.globs()))
}

/// A copy's symbol as 3D segments in its own frame (metres).
pub(crate) fn segments(lines: &[SymLine]) -> Vec<[DVec3; 2]> {
    let mut out = Vec::new();
    for l in lines {
        for w in l.points.windows(2) {
            out.push([0, 1].map(|i| DVec3::new(w[i][0], w[i][1], 0.) / 1000.));
        }
    }
    out
}

/// The symbol lines a copy (a `built.component` group, as Python sees it)
/// shows for `detail`, in its own frame (metres).
pub(crate) fn of_group(scene: &Bound<'_, PyAny>, g: &Bound<'_, PyAny>, detail: Detail) -> PyResult<Vec<[DVec3; 2]>> {
    let Some(state) = component::copy_state(g)? else { return Ok(Vec::new()) };
    let Some(t) = super::root(scene).ok().and_then(|k| super::current(scene.py(), k)) else { return Ok(Vec::new()) };
    Ok(copy_lines(&t, &state, detail).map(|(l, _)| segments(&l)).unwrap_or_default())
}

/// The same for a copy known only by its group (the place tool's): its
/// model is the document root it hangs under, kept or placed.
pub(crate) fn of_placed(g: &Bound<'_, PyAny>, detail: Detail) -> PyResult<Vec<[DVec3; 2]>> {
    let uid: String = g.getattr("uid")?.extract().unwrap_or_default();
    if let Some((_, lines)) = PREVIEWS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(u, _)| *u == uid) {
        return Ok(lines.iter().map(|s| s.map(DVec3::from_array)).collect());
    }
    let Some(state) = component::copy_state(g)? else { return Ok(Vec::new()) };
    let Some(key) = g.getattr_opt("_doc_key")?.and_then(|k| k.extract::<Key>().ok()) else { return Ok(Vec::new()) };
    let root = {
        let d = doc::lock();
        let mut k = key;
        let mut found = None;
        for _ in 0..64 {
            let Some(&parent) = d.node(k).and_then(|n| n.owners.first()) else { break };
            if d.node(parent).is_some_and(|n| n.kind == doc::Kind::Root) {
                found = Some(parent);
                break;
            }
            k = parent;
        }
        found
    };
    let Some(t) = root.and_then(|r| super::current(g.py(), r)) else { return Ok(Vec::new()) };
    Ok(copy_lines(&t, &state, detail).map(|(l, _)| segments(&l)).unwrap_or_default())
}

/// A document value as JSON (dict keys as text).
pub(crate) fn json_of(v: &DocValue) -> Value {
    match v {
        DocValue::None | DocValue::Opaque(_) => Value::Null,
        DocValue::Bool(b) => Value::Bool(*b),
        DocValue::Int(i) => Value::from(*i),
        DocValue::Float(f) => serde_json::Number::from_f64(*f).map_or(Value::Null, Value::Number),
        DocValue::Str(s) => Value::String(s.clone()),
        DocValue::ElementKey(k) => Value::String(k.to_string()),
        DocValue::Vector(v) => serde_json::json!(v),
        DocValue::List(items) | DocValue::Tuple(items) => Value::Array(items.iter().map(json_of).collect()),
        DocValue::Dict(items) => Value::Object(
            items
                .iter()
                .map(|(k, v)| {
                    let key = match k {
                        DocValue::Str(s) => s.clone(),
                        other => json_of(other).to_string(),
                    };
                    (key, json_of(v))
                })
                .collect(),
        ),
    }
}

fn dict_get<'a>(v: &'a DocValue, key: &str) -> Option<&'a DocValue> {
    let DocValue::Dict(items) = v else { return None };
    items.iter().find(|(k, _)| matches!(k, DocValue::Str(s) if s == key)).map(|(_, v)| v)
}

/// Whether a placement node is a template copy: its `ext` names one.
pub(crate) fn is_copy(d: &doc::Doc, key: Key, ext: u16) -> bool {
    d.node(key).and_then(|n| n.attr(ext)).is_some_and(|e| dict_get(e, component::EXT_COMPONENT).is_some())
}

/// A copy a plan frame shows: its node, world placement and the tag its
/// lines are inked with.
pub(crate) struct Copy {
    pub key: Key,
    pub world: DMat4,
    pub tag: String,
}

/// What a plan frame draws for its copies' symbols.
#[derive(Default)]
pub(crate) struct Placed {
    /// Part placements whose lines the symbols replace.
    pub hidden: HashSet<Key>,
    /// World segments, each with its tag and pen.
    pub lines: Vec<([[f64; 3]; 2], String, Pen)>,
}

type Symbol = Option<(std::sync::Arc<Vec<SymLine>>, Vec<String>, [DVec3; 2])>;

/// The symbols of a plan's copies at a detail, and the parts they hide,
/// placed a few copies at a time: a sheet capture runs it in the same
/// bounded UI slices as the rest of its walk (sheets/redraw/capture.rs),
/// so ten thousand doors never make one long frame. With a section plane
/// (a point and its normal, the kept side below), only copies the plane
/// crosses draw a symbol: the doors and windows of the storey being cut,
/// not those above or below.
#[derive(Default)]
pub(crate) struct Placer {
    /// The next copy to place.
    next: usize,
    /// The model's live table, read once.
    table: Option<Option<LiveTable>>,
    /// One symbol per preset, type and values.
    cache: HashMap<String, Symbol>,
    pub out: Placed,
}

impl Placer {
    /// Place copies until all are placed (true) or `stop` says the slice
    /// is over (false; the next call goes on from there).
    pub(crate) fn step(&mut self, py: Python<'_>, root: Key, copies: &[Copy], detail: Detail,
                       plane: Option<[[f64; 3]; 2]>, stop: &mut dyn FnMut() -> bool) -> bool {
        if copies.is_empty() || detail == Detail::Off {
            return true;
        }
        let Some(t) = self.table.get_or_insert_with(|| super::current(py, root)).as_ref() else { return true };
        let Ok(ext) = doc::attr_id("ext") else { return true };
        let d = doc::lock();
        while let Some(c) = copies.get(self.next) {
            self.next += 1;
            place_one(t, &d, ext, c, detail, plane, &mut self.cache, &mut self.out);
            if self.next < copies.len() && stop() {
                return false;
            }
        }
        true
    }
}

fn place_one(t: &LiveTable, d: &doc::Doc, ext: u16, c: &Copy, detail: Detail, plane: Option<[[f64; 3]; 2]>,
             cache: &mut HashMap<String, Symbol>, out: &mut Placed) {
    let Some(state) = d.node(c.key).and_then(|n| n.attr(ext)).and_then(|e| dict_get(e, component::EXT_COMPONENT)).map(json_of) else {
        return;
    };
    let Some(state) = state.as_object() else { return };
    let key = serde_json::json!([state.get("preset"), state.get("type"), state.get("values")]).to_string();
    let entry = cache.entry(key).or_insert_with(|| {
        let (lines, hides) = copy_lines(t, state, detail)?;
        let uid = state.get("preset")?.as_str()?;
        let p = t.presets.get(uid)?;
        let compiled = t.template_cache.get(&t.presets, uid).ok()?;
        let values = state.get("values").and_then(Value::as_object).cloned().unwrap_or_default();
        let r = compiled.resolve(p, state.get("type").and_then(Value::as_str), &values).ok()?;
        let mut lo = DVec3::splat(f64::INFINITY);
        let mut hi = -lo;
        for part in component::parts(p, &r).unwrap_or_default() {
            let a = DVec3::from_array(part.min) / 1000.;
            lo = lo.min(a);
            hi = hi.max(a + DVec3::from_array(part.size) / 1000.);
        }
        Some((std::sync::Arc::new(lines), hides, [lo, hi]))
    });
    let Some((lines, hides, [lo, hi])) = entry.as_ref() else { return };
    if let Some([at, n]) = plane {
        let (at, n) = (DVec3::from_array(at), DVec3::from_array(n));
        if !lo.is_finite() {
            return;
        }
        let side: Vec<f64> = (0..8)
            .map(|i| {
                let p = DVec3::new(
                    if i & 1 == 0 { lo.x } else { hi.x },
                    if i & 2 == 0 { lo.y } else { hi.y },
                    if i & 4 == 0 { lo.z } else { hi.z },
                );
                (c.world.transform_point3(p) - at).dot(n)
            })
            .collect();
        let crossed = side.iter().any(|s| *s < 0.) && side.iter().any(|s| *s > 0.);
        if !crossed {
            return;
        }
    }
    // The parts the symbol stands in for: the copy's own part groups
    // (their `built.part` key) or a master's children (their name),
    // never inside a nested copy.
    let mut todo: Vec<Key> = d.node(c.key).map(|n| n.children.clone()).unwrap_or_default();
    while let Some(k) = todo.pop() {
        let Some(n) = d.node(k) else { continue };
        let Data::Placement(p) = &n.data else { continue };
        if is_copy(d, k, ext) {
            continue;
        }
        let part = n.attr(ext).and_then(|e| dict_get(e, PART_EXT)).and_then(|v| match v {
            DocValue::Str(s) => Some(s.as_str()),
            _ => None,
        });
        let hit = |name: &str| hidden_by(hides, name);
        if part.is_some_and(hit) || p.name.as_deref().is_some_and(hit) {
            out.hidden.insert(k);
            let mut below = n.children.clone();
            while let Some(b) = below.pop() {
                out.hidden.insert(b);
                below.extend(d.node(b).map(|n| n.children.clone()).unwrap_or_default());
            }
            continue;
        }
        todo.extend(n.children.iter().copied());
    }
    for l in lines.iter() {
        for w in l.points.windows(2) {
            let seg = [0, 1].map(|i| c.world.transform_point3(DVec3::new(w[i][0], w[i][1], 0.) / 1000.).to_array());
            out.lines.push((seg, c.tag.clone(), l.pen));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn door() -> Preset {
        serde_json::from_value(json!({"uid": "00000000000000d0", "name": "Door", "pack": "", "primitive": "component",
            "record": {"class": "IfcDoor"}, "locks": {}, "rev": 1,
            "values": {"params": [
                {"key": "W", "kind": "length", "expr": 900}, {"key": "frame", "kind": "length", "expr": 60},
                {"key": "depth", "kind": "length", "expr": 100},
                {"key": "hand", "kind": "choice", "choices": ["Left", "Right"], "expr": "Left"},
                {"key": "opens", "kind": "choice", "choices": ["In", "Out"], "expr": "Out"}],
              "contents": [
                {"key": "jamb", "name": "Frame", "box": {"size": ["frame", "depth", 2100], "at": [0, 0, 0]}},
                {"key": "leaf", "name": "Leaf", "box": {"size": ["W - 2 * frame", 40, 2000], "at": ["frame", 30, 8]}},
                {"key": "plan", "name": "Leaf arc", "plan_symbol": {"detail": "fine", "hides": ["leaf", "handle_*"],
                  "items": [{"line": {"from": ["frame", 0], "to": ["frame", "-(W - 2 * frame)"]}},
                            {"arc": {"center": ["frame", 0], "r": "W - 2 * frame", "from": -90, "to": 0}}],
                  "mirror": [{"when": "hand == 'Right'", "x": "W / 2"}, {"when": "opens == 'In'", "y": "depth / 2"}]}},
                {"key": "plan_coarse", "name": "Opening", "plan_symbol": {"detail": "coarse", "hides": ["leaf"],
                  "items": [{"line": {"from": ["frame", "depth / 2"], "to": ["W - frame", "depth / 2"]}}]}}]}}))
        .unwrap()
    }

    fn resolve(t: &Preset, values: Value) -> component::Resolved {
        component::resolve(t, None, values.as_object().unwrap()).unwrap()
    }

    #[test]
    fn fine_draws_the_arc_coarse_the_opening_and_off_nothing() {
        let t = door();
        let r = resolve(&t, json!({}));
        let fine = chosen(&t, &r, Detail::Fine).unwrap().unwrap();
        assert_eq!(fine.name, "Leaf arc");
        let lines = evaluate(&t, &fine, &r).unwrap();
        assert_eq!(lines[0].points, vec![[60., 0.], [60., -780.]]);
        let arc = &lines[1].points;
        assert!((arc[0][0] - 60.).abs() < 1e-9 && (arc[0][1] + 780.).abs() < 1e-9, "{arc:?}");
        assert!((arc.last().unwrap()[0] - 840.).abs() < 1e-9, "the arc ends at the closed leaf's tip");
        let globs = fine.globs();
        assert!(hidden_by(&globs, "leaf") && hidden_by(&globs, "handle_l") && !hidden_by(&globs, "jamb"));
        assert!(hidden_by(&["mullion*".into()], "mullion:2"));
        let coarse = chosen(&t, &r, Detail::Coarse).unwrap().unwrap();
        assert_eq!(evaluate(&t, &coarse, &r).unwrap()[0].points, vec![[60., 50.], [840., 50.]]);
        assert!(chosen(&t, &r, Detail::Off).unwrap().is_none());
        // A template with only a Coarse part: Fine falls back to it.
        let mut only = t.clone();
        only.values.get_mut("contents").unwrap().as_array_mut().unwrap().remove(2);
        assert_eq!(chosen(&only, &r, Detail::Fine).unwrap().unwrap().detail, Detail::Coarse);
    }

    #[test]
    fn the_symbol_follows_width_hand_and_opening_side() {
        let t = door();
        let s = |v: Value| {
            let r = resolve(&t, v);
            evaluate(&t, &chosen(&t, &r, Detail::Fine).unwrap().unwrap(), &r).unwrap()
        };
        let wide = s(json!({"W": 1200}));
        assert_eq!(wide[0].points, vec![[60., 0.], [60., -1080.]], "the leaf follows the width");
        let right = s(json!({"hand": "Right"}));
        assert_eq!(right[0].points, vec![[840., 0.], [840., -780.]], "mirrored about the middle of the opening");
        let inward = s(json!({"opens": "In"}));
        assert_eq!(inward[0].points, vec![[60., 100.], [60., 880.]], "flipped through the frame's depth");
    }

    #[test]
    fn globs_and_repeats() {
        assert!(matches("handle_*", "handle_r") && matches("*", "") && matches("a*c", "abbc") && !matches("a*c", "abd"));
        let mut t = door();
        t.values.get_mut("contents").unwrap()[2]["plan_symbol"]["items"] =
            json!([{"line": {"from": [0, 0], "to": [10, 0]}, "repeat": {"count": 3, "step": ["W / 3", 0]}}]);
        let r = resolve(&t, json!({}));
        let lines = evaluate(&t, &chosen(&t, &r, Detail::Fine).unwrap().unwrap(), &r).unwrap();
        assert_eq!(lines.iter().map(|l| l.points[0][0]).collect::<Vec<_>>(), vec![0., 300., 600.]);
    }

    #[test]
    fn a_broken_item_is_named() {
        let mut t = door();
        t.values.get_mut("contents").unwrap()[2]["plan_symbol"]["items"][1]["arc"]["r"] = json!("frame - 100");
        let r = resolve(&t, json!({}));
        let e = check(&t, &r).unwrap_err();
        assert!(e.starts_with("Leaf arc item 2: radius") && e.contains("40 mm"), "{e}");
    }

    #[test]
    fn the_extent_names_read_the_box_parts() {
        let mut t = door();
        t.values.get_mut("contents").unwrap()[2]["plan_symbol"]["items"] = json!([{"line": {"from": ["x_min", "y_min"], "to": ["x_max", "y_max"]}}]);
        let r = resolve(&t, json!({}));
        let lines = evaluate(&t, &chosen(&t, &r, Detail::Fine).unwrap().unwrap(), &r).unwrap();
        assert_eq!(lines[0].points, vec![[0., 0.], [840., 100.]]);
    }
}
