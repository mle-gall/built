// SPDX-License-Identifier: GPL-3.0-or-later
//! Generate and Update a sheet set (docs/documentation.md §1.3, §1.6; P6
//! slice G1).
//!
//! A **sheet set** is a set recipe kept in the model with its state:
//! `plugin_data["built.sheet_sets"][key] = {recipe, recipe_id, name,
//! left_out: [[rule, object]], made: [[rule, object]]}`. Generate makes the
//! pages the recipe's rules ask for; Update runs them again. Every page a
//! rule makes says so (`made_by: {rule, object, title, views}`, `set`), every
//! view it makes too (`gen: {rule, source}`), so a rerun finds them again
//! and restates only what the recipe made:
//!
//! - a page made before is updated in place: its views follow their
//!   template again, its generated dimensions and tags are made again
//!   (keeping the offsets a person gave them), and everything a person
//!   added stays;
//! - a page for a new target (a storey added) is added;
//! - a page deleted by hand stays **left out**: the set records it and no
//!   rerun brings it back (`left_out`);
//! - a page whose target is gone is kept (nothing made is deleted);
//! - an issued page waits for its next revision (owner P2), and the answer
//!   says which.
//!
//! The whole run is one step of the History.
use super::anchor::{self, Dim, Pt, Tag, GAP_MM};
use super::recipe::{fill, recipe_part, PerSheet, Recipe, Rule};
use super::targets::{of_kind, Target};
use crate::sheets::template::{self as tpl, Look, Plane};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use serde_json::{json, Map, Value as J};
use std::collections::{BTreeMap, HashMap, HashSet};

type Obj<'p> = Bound<'p, PyAny>;

/// Where a model keeps its sheet sets.
pub const SETS: &str = "built.sheet_sets";

// ---- Planning --------------------------------------------------------------------------

/// A page a set made before, as the model holds it.
#[derive(Clone, Debug, PartialEq)]
pub struct Existing {
    pub uid: String,
    pub rule: String,
    pub object: String,
}

/// A page the recipe asks for: its rule, the key it is found by (its first
/// target's), its place in the rule (1-based) and its targets.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub rule: String,
    pub object: String,
    pub index: usize,
    pub targets: Vec<Target>,
    /// The page already in the model.
    pub existing: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub pages: Vec<Page>,
    /// Every page left out, the ones this run found deleted among them.
    pub left_out: Vec<(String, String)>,
    pub newly_left_out: Vec<(String, String)>,
}

fn pair(rule: &str, object: &str) -> (String, String) {
    (rule.to_owned(), object.to_owned())
}

/// The pages of `recipe` for the model's targets (`targets(rule)`), given
/// the pages it made before (`existing`, still in the model), every page
/// it ever made (`made`) and what it leaves out.
pub fn plan(recipe: &Recipe, targets: impl Fn(&Rule) -> Vec<Target>, existing: &[Existing], made: &[(String, String)],
            left_out: &[(String, String)]) -> Plan {
    let mut out = Plan { left_out: left_out.to_vec(), ..Plan::default() };
    for rule in recipe.rules.iter().filter(|r| r.enabled) {
        let mut ts = targets(rule);
        if rule.descending {
            ts.reverse();
        }
        let n = match rule.per_sheet {
            PerSheet::Count(n) => n.max(1),
            PerSheet::Fill => 1,
        };
        for (i, chunk) in ts.chunks(n).enumerate() {
            let object = chunk[0].source();
            let key = pair(&rule.key, &object);
            let here = existing.iter().find(|e| e.rule == rule.key && e.object == object);
            if let Some(e) = here {
                out.pages.push(Page { rule: rule.key.clone(), object, index: i + 1, targets: chunk.to_vec(), existing: Some(e.uid.clone()) });
            } else if out.left_out.contains(&key) {
                continue;
            } else if made.contains(&key) {
                // Made before and gone: deleted by hand, so left out from now on.
                out.left_out.push(key.clone());
                out.newly_left_out.push(key);
            } else {
                out.pages.push(Page { rule: rule.key.clone(), object, index: i + 1, targets: chunk.to_vec(), existing: None });
            }
        }
    }
    out
}

/// The first free number of `pattern` from page `start` on (`taken`:
/// numbers the model already uses); a pattern without `{n}` gets `-2`, `-3`….
pub fn number(pattern: &str, start: usize, taken: &HashSet<String>) -> String {
    let counted = pattern.contains("{n");
    for k in 0..1000 {
        let n = if counted { fill(pattern, start + k, &[]) } else if k == 0 { fill(pattern, start, &[]) } else { format!("{}-{}", fill(pattern, start, &[]), k + 1) };
        if !taken.contains(&n) {
            return n;
        }
    }
    fill(pattern, start, &[])
}

// ---- The model -------------------------------------------------------------------------

fn plain(v: &Obj<'_>) -> PyResult<J> {
    tpl::plain(v)
}

fn to_py<'p>(py: Python<'p>, v: &J) -> PyResult<Obj<'p>> {
    tpl::to_py(py, v)
}

fn text(v: &J) -> String {
    v.as_str().unwrap_or("").to_owned()
}

fn tr(py: Python<'_>, s: &str) -> PyResult<String> {
    tpl::tr(py, s)
}

fn sets_of(scene: &Obj<'_>) -> PyResult<J> {
    let raw = scene.getattr("plugin_data")?.call_method1("get", (SETS,))?;
    let v = if raw.is_none() { json!({}) } else { plain(&raw)? };
    Ok(if v.is_object() { v } else { json!({}) })
}

fn pairs(v: &J) -> Vec<(String, String)> {
    v.as_array().into_iter().flatten().filter_map(|p| Some((p[0].as_str()?.to_owned(), p[1].as_str()?.to_owned()))).collect()
}

/// The template kind a rule's views are.
fn view_kind(kind: &str) -> &'static str {
    match kind {
        "storey" => "plan",
        "plane" => "section",
        _ => "elevation",
    }
}

/// The view a frame starts from before its template's (a standard one).
fn std_view(kind: &str) -> &'static str {
    match kind {
        "storey" => "std:top",
        _ => "std:front",
    }
}

/// A frame's record fields (its JSON).
fn fields_of(o: &Obj<'_>) -> PyResult<Map<String, J>> {
    tpl::frame_fields(o)
}

fn set_fields(o: &Obj<'_>, c: &Map<String, J>) -> PyResult<()> {
    let py = o.py();
    for (k, v) in c {
        let v = if k == "cam_target" && !v.is_null() { py.get_type::<pyo3::types::PyTuple>().call1((to_py(py, v)?,))? } else { to_py(py, v)? };
        o.setattr(k.as_str(), v)?;
    }
    Ok(())
}

fn issued(sheet: &Obj<'_>) -> PyResult<bool> {
    Ok(crate::sheets::issues::sheet_rev_brief(sheet)?.0 == "issued")
}

/// What one run needs of the model once.
struct Ctx<'p> {
    py: Python<'p>,
    scene: Obj<'p>,
    lib: J,
    storeys: Vec<tpl::Storey>,
    planes: Vec<Plane>,
    bounds: Option<([f64; 3], [f64; 3])>,
    /// Every world point of the model (asked for once, by `overall`).
    points: Option<Vec<[f64; 3]>>,
    /// Each element's world points by its key.
    element_points: HashMap<String, Vec<[f64; 3]>>,
    /// Elements by condition (`schedules::rows::collect`).
    elements: HashMap<String, Vec<crate::schedules::rows::Element>>,
    notes: Vec<String>,
}

impl<'p> Ctx<'p> {
    fn model_points(&mut self) -> PyResult<&Vec<[f64; 3]>> {
        if self.points.is_none() {
            self.points = Some(anchor::model_points(&self.scene)?);
        }
        Ok(self.points.as_ref().unwrap())
    }
    fn points_of(&mut self, key: &str) -> PyResult<Vec<[f64; 3]>> {
        if let Some(p) = self.element_points.get(key) {
            return Ok(p.clone());
        }
        let path: Vec<String> = key.split('/').map(str::to_owned).collect();
        let p = anchor::group_points(&self.scene, &path)?;
        self.element_points.insert(key.to_owned(), p.clone());
        Ok(p)
    }
    /// The elements a condition lists (a column `field` read for each).
    fn listed(&mut self, condition: &str, field: &str) -> PyResult<Vec<(crate::schedules::rows::Element, String)>> {
        use crate::schedules::{rows, Schedule};
        let column = if field.is_empty() { "copy.name" } else { field };
        let data = json!({"format": "built.schedule", "v": 1, "lists": condition, "scope": {"linked": false},
            "columns": [{"key": "f", "field": column}]});
        let s = match Schedule::parse(&data) {
            Ok(s) => s,
            Err(e) => {
                self.notes.push(format!("Tag rule: {e}"));
                return Ok(Vec::new());
            }
        };
        let cache = format!("{condition}\u{1f}{}", s.needs_quantities());
        if !self.elements.contains_key(&cache) {
            let els = rows::collect(&self.scene, &s)?;
            self.elements.insert(cache.clone(), els);
        }
        Ok(self.elements[&cache].iter().map(|e| (e.clone(), rows::cell(e, &s.columns[0]).text)).collect())
    }
    /// The model's template `id` (a v2 payload).
    fn template(&self, id: &str) -> Option<J> {
        let e = &self.lib["scenes"][id];
        e.is_object().then(|| tpl::upgrade(&e["data"]))
    }
}

/// Points of `world` that a view's scope keeps, with their page points.
fn on_page(proj: &crate::sheets::anchors::Projector, world: &[[f64; 3]], keep: impl Fn(&[f64; 3]) -> bool) -> Vec<Pt> {
    world.iter().filter(|p| keep(p)).map(|p| (proj.page(*p), *p)).collect()
}

/// Whether a view's cut crosses an element (its points on both sides), or
/// the view has no cut.
fn crossed(cut: Option<([f64; 3], [f64; 3])>, pts: &[[f64; 3]]) -> bool {
    let Some((o, n)) = cut else { return true };
    let side = |p: &[f64; 3]| (p[0] - o[0]) * n[0] + (p[1] - o[1]) * n[1] + (p[2] - o[2]) * n[2];
    pts.iter().any(|p| side(p) > 1e-6) && pts.iter().any(|p| side(p) < -1e-6)
}

/// The dimensions and tags template `t`'s rules make for a view of
/// `target` through `proj` (frame fields `f`).
fn rules_for(cx: &mut Ctx<'_>, t: &J, target: &Target, look: &Look, f: &Map<String, J>) -> PyResult<(Vec<Dim>, Vec<Tag>)> {
    let proj = anchor::projector(look, f, cx.bounds);
    let cut = anchor::cut_of(look, &cx.planes);
    let n = |k: &str, d: f64| f.get(k).and_then(J::as_f64).unwrap_or(d);
    let centre = [n("x_mm", 0.0) + n("w_mm", 100.0) * 0.5, n("y_mm", 0.0) + n("h_mm", 100.0) * 0.5];
    let band = target.band;
    let mut dims = Vec::new();
    let rules: Vec<String> = t["dimensions"].as_array().into_iter().flatten().filter_map(J::as_str).map(str::to_owned).collect();
    for rule in &rules {
        match rule.as_str() {
            "overall" => {
                let pts = cx.model_points()?.clone();
                dims.extend(anchor::overall(&on_page(&proj, &pts, |p| anchor::in_band(p[2], band)), GAP_MM));
            }
            "openings" => {
                // Every hosted copy the view's cut crosses: its width.
                for (el, _) in cx.listed("", "copy.name")? {
                    let g = cx.scene.call_method1("resolve_occurrence", (el.key.split('/').collect::<Vec<_>>(),))?;
                    if g.is_none() || !hosted(&g)? {
                        continue;
                    }
                    let pts = cx.points_of(&el.key)?;
                    if !crossed(cut, &pts) {
                        continue;
                    }
                    if let Some(d) = anchor::span(&format!("dim:opening:{}", el.key), &on_page(&proj, &pts, |_| true), GAP_MM * 0.5, centre, None) {
                        dims.push(d);
                    }
                }
            }
            "rooms" => {
                for (el, _) in cx.listed("class == 'IfcSpace'", "copy.name")? {
                    let pts = cx.points_of(&el.key)?;
                    if !crossed(cut, &pts) && cut.is_some() {
                        continue;
                    }
                    let page = on_page(&proj, &pts, |p| anchor::in_band(p[2], band));
                    for axis in ['x', 'y'] {
                        if let Some(d) = anchor::span(&format!("dim:room:{}:{axis}", el.key), &page, -GAP_MM * 0.5, centre, Some(axis)) {
                            dims.push(d);
                        }
                    }
                }
            }
            "grid" => {
                if !cx.notes.iter().any(|n| n.starts_with("Grid")) {
                    cx.notes.push("Grid dimensions: this model has no grid".into());
                }
            }
            other => cx.notes.push(format!("Unknown dimension rule “{other}”")),
        }
    }
    let mut tags = Vec::new();
    for (i, rule) in t["tags"].as_array().into_iter().flatten().enumerate() {
        let classes: Vec<String> = rule["classes"].as_array().into_iter().flatten().filter_map(J::as_str).map(str::to_owned).collect();
        let mut condition = rule["condition"].as_str().unwrap_or("").trim().to_owned();
        if !classes.is_empty() {
            let any = classes.iter().map(|c| format!("class == '{}'", c.replace('\'', ""))).collect::<Vec<_>>().join(" or ");
            condition = if condition.is_empty() { any } else { format!("({any}) and ({condition})") };
        }
        let field = rule["field"].as_str().unwrap_or("copy.name").to_owned();
        for (el, words) in cx.listed(&condition, &field)? {
            if words.trim().is_empty() {
                continue;
            }
            let pts = cx.points_of(&el.key)?;
            if !crossed(cut, &pts) {
                continue;
            }
            if let Some((page, world)) = anchor::tag_point(&on_page(&proj, &pts, |_| true)) {
                tags.push(Tag { source: format!("tag:{i}:{}", el.key), point: world, page, text: words });
            }
        }
    }
    Ok((dims, tags))
}

fn hosted(g: &Obj<'_>) -> PyResult<bool> {
    let ext = g.getattr("ext")?;
    Ok(!ext.is_none() && !ext.call_method1("get", ("wall_host",))?.is_none())
}

/// What a run does to one sheet already in the model.
#[derive(Default)]
struct Edits<'p> {
    add: Vec<Obj<'p>>,
    edit: Vec<(Obj<'p>, Map<String, J>)>,
    remove: Vec<Obj<'p>>,
}

/// The generated items of `sheet` for frame `uid`, by source.
fn gen_items<'p>(sheet: &Obj<'p>, uid: &str) -> PyResult<BTreeMap<String, Obj<'p>>> {
    let mut out = BTreeMap::new();
    for list in ["cotas", "etiquetas"] {
        for item in sheet.getattr(list)?.try_iter()? {
            let item = item?;
            let g = plain(&item.getattr("gen")?)?;
            if g["frame"].as_str() == Some(uid) {
                out.insert(text(&g["source"]), item);
            }
        }
    }
    Ok(out)
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

fn num(m: &Map<String, J>, k: &str) -> f64 {
    m.get(k).and_then(J::as_f64).unwrap_or(0.0)
}

/// Make the dimensions and tags of one view: new items into `out.add`,
/// changes to the ones made before into `out.edit`, the ones no longer
/// made into `out.remove`.
#[allow(clippy::too_many_arguments)]
fn annotate<'p>(cx: &mut Ctx<'p>, sheet: &Obj<'p>, rule: &str, frame_uid: &str, f: &Map<String, J>, t: &J, target: &Target,
                look: &Look, out: &mut Edits<'p>) -> PyResult<()> {
    let py = cx.py;
    let (dims, tags) = rules_for(cx, t, target, look, f)?;
    let mut before = gen_items(sheet, frame_uid)?;
    let scale = num(f, "scale_n");
    let comp = sheet.clone();
    let mut z = crate::sheets::display::sheet_next_z(sheet)?;
    for d in dims {
        let gen = json!({"rule": rule, "frame": frame_uid, "source": d.source, "sep": d.sep});
        match before.remove(&d.source) {
            Some(item) => {
                let old = fields_of(&item)?;
                let old_gen = plain(&item.getattr("gen")?)?;
                let mut c = Map::new();
                let mut want = |k: &str, v: J| {
                    if old.get(k) != Some(&v) && !(v.is_f64() && old.get(k).and_then(J::as_f64).is_some_and(|o| close(o, v.as_f64().unwrap()))) {
                        c.insert(k.to_owned(), v);
                    }
                };
                want("x_mm", json!(d.pa[0]));
                want("y_mm", json!(d.pa[1]));
                want("dx_mm", json!(d.pb[0] - d.pa[0]));
                want("dy_mm", json!(d.pb[1] - d.pa[1]));
                want("axis", json!(d.axis));
                want("scale_n", json!(scale));
                want("a_world", json!(d.a));
                want("b_world", json!(d.b));
                // A line a person moved off its points keeps its offset.
                let moved = !old_gen["sep"].as_f64().is_some_and(|s| close(s, num(&old, "sep_mm")));
                let mut g = gen.clone();
                if moved {
                    g["sep"] = old_gen["sep"].clone();
                } else {
                    want("sep_mm", json!(d.sep));
                }
                want("gen", g);
                if !c.is_empty() {
                    out.edit.push((item, c));
                }
            }
            None => {
                let item = crate::sheets::create::sheet_new_cota(py, &comp, (d.pa[0], d.pa[1]), (d.pb[0], d.pb[1]), d.sep, d.axis, Some(cx.scene.clone()))?;
                item.setattr("scale_n", scale)?;
                item.setattr("anchor_uid", frame_uid)?;
                item.setattr("a_world", d.a.to_vec())?;
                item.setattr("b_world", d.b.to_vec())?;
                item.setattr("gen", to_py(py, &gen)?)?;
                item.setattr("z", z)?;
                z += 1.0;
                out.add.push(item);
            }
        }
    }
    let class = py.import("built_core.composition")?.getattr("EtiquetaItem")?;
    for tg in tags {
        let at = [tg.page[0] + 6.0, tg.page[1] - 9.0];
        let gen = json!({"rule": rule, "frame": frame_uid, "source": tg.source, "at": at});
        let width = (tg.text.chars().count() as f64 * 1.9 + 4.0).clamp(8.0, 60.0);
        match before.remove(&tg.source) {
            Some(item) => {
                let old = fields_of(&item)?;
                let old_gen = plain(&item.getattr("gen")?)?;
                let was = old_gen["at"].as_array().map(|a| [a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0)]);
                let moved = !was.is_some_and(|w| close(w[0], num(&old, "x_mm")) && close(w[1], num(&old, "y_mm")));
                let (x, y) = if moved { (num(&old, "x_mm"), num(&old, "y_mm")) } else { (at[0], at[1]) };
                let mut c = Map::new();
                let mut want = |k: &str, v: J| {
                    if old.get(k) != Some(&v) && !(v.is_f64() && old.get(k).and_then(J::as_f64).is_some_and(|o| close(o, v.as_f64().unwrap()))) {
                        c.insert(k.to_owned(), v);
                    }
                };
                want("text", json!(tg.text));
                want("x_mm", json!(x));
                want("y_mm", json!(y));
                want("ax_mm", json!(tg.page[0] - x));
                want("ay_mm", json!(tg.page[1] - y));
                want("a_world", json!(tg.point));
                let mut g = gen.clone();
                if moved {
                    g["at"] = old_gen["at"].clone();
                }
                want("gen", g);
                if !c.is_empty() {
                    out.edit.push((item, c));
                }
            }
            None => {
                let kw = PyDict::new(py);
                kw.set_item("x_mm", at[0])?;
                kw.set_item("y_mm", at[1])?;
                kw.set_item("w_mm", width)?;
                kw.set_item("text", &tg.text)?;
                kw.set_item("size_pt", 8.0)?;
                kw.set_item("ax_mm", tg.page[0] - at[0])?;
                kw.set_item("ay_mm", tg.page[1] - at[1])?;
                kw.set_item("anchor_uid", frame_uid)?;
                kw.set_item("a_world", tg.point.to_vec())?;
                kw.set_item("gen", to_py(py, &gen)?)?;
                kw.set_item("z", z)?;
                z += 1.0;
                out.add.push(class.call((), Some(&kw))?);
            }
        }
    }
    // What the rules no longer make goes; hand items are never here.
    out.remove.extend(before.into_values());
    Ok(())
}

/// Room for views on a page: inside its margin, above its title block.
fn area(sheet: &Obj<'_>) -> PyResult<(f64, f64, f64, f64)> {
    let (pw, ph): (f64, f64) = sheet.call_method0("page_size_mm")?.extract()?;
    let m: f64 = sheet.getattr("margin_mm")?.extract()?;
    let block = sheet.getattr("cajetin")?;
    let bottom = if block.is_none() { ph - m } else { block.getattr("y_mm")?.extract::<f64>()? - 4.0 };
    Ok((m + 4.0, m + 4.0, pw - 2.0 * m - 8.0, (bottom - m - 4.0).max(40.0)))
}

/// Where the i-th of n views goes in `area`, `natural` its size: centred
/// in its column, never larger than it (a view too big for it is cropped
/// around its target). Its title goes below it.
fn slot(area: (f64, f64, f64, f64), i: usize, n: usize, natural: (f64, f64)) -> (f64, f64, f64, f64) {
    let gap = 10.0;
    let title = 10.0;
    let cw = (area.2 - gap * (n as f64 - 1.0)) / n as f64;
    let ch = area.3 - title;
    let (w, h) = (natural.0.min(cw).max(20.0), natural.1.min(ch).max(20.0));
    let x = area.0 + i as f64 * (cw + gap) + (cw - w) * 0.5;
    let y = area.1 + (ch - h) * 0.5;
    (x, y, w, h)
}

/// A frame for `target` following template `id` (`t`), at its slot.
#[allow(clippy::too_many_arguments)]
fn new_frame<'p>(cx: &mut Ctx<'p>, sheet: &Obj<'p>, rule: &Rule, id: &str, t: &J, target: &Target, i: usize, n: usize,
                 out: &mut Edits<'p>) -> PyResult<Obj<'p>> {
    let py = cx.py;
    let class = py.import("built_core.composition")?.getattr("MarcoVista")?;
    let uid = crate::element_ids::fresh_uid(py)?.to_lowercase();
    let frame = class.call0()?;
    frame.setattr("view_key", std_view(&target.kind))?;
    frame.setattr("uid", &uid)?;
    frame.setattr("show_title", true)?;
    let fields = fields_of(&frame)?;
    let c = tpl::follow_changes(&fields, id, t, Map::new(), target.view());
    set_fields(&frame, &c)?;
    frame.setattr("gen", to_py(py, &json!({"rule": rule.key, "source": target.source()}))?)?;
    let mut f = fields_of(&frame)?;
    let scale = num(&f, "scale_n").max(1.0);
    let look = tpl::look(t, &Map::new(), &target.view(), cx.bounds, &cx.storeys, &cx.planes);
    let natural = match (&look, cx.bounds) {
        (Some(l), Some(b)) => anchor::natural_size(l, b, scale, GAP_MM * 2.0),
        _ => (120.0, 90.0),
    };
    let (x, y, w, h) = slot(area(sheet)?, i, n, natural);
    for (k, v) in [("x_mm", x), ("y_mm", y), ("w_mm", w), ("h_mm", h)] {
        frame.setattr(k, v)?;
        f.insert(k.into(), json!(v));
    }
    frame.setattr("z", crate::sheets::display::sheet_next_z(sheet)?)?;
    if let Some(l) = look {
        annotate(cx, sheet, &rule.key, &uid, &f, t, target, &l, out)?;
    }
    Ok(frame)
}

/// A new page of `rule` for `targets`, numbered `number`, titled `title`.
#[allow(clippy::too_many_arguments)]
fn new_page<'p>(cx: &mut Ctx<'p>, recipe: &Recipe, set: &str, rule: &Rule, id: &str, page: &Page, number: &str, title: &str)
    -> PyResult<(Obj<'p>, Vec<String>)> {
    let py = cx.py;
    let comp = py.import("built_core.composition")?;
    let sheet = comp.getattr("Composicion")?.call0()?;
    sheet.setattr("name", title)?;
    sheet.setattr("number", number)?;
    sheet.setattr("uid", crate::element_ids::fresh_uid(py)?.to_lowercase())?;
    sheet.setattr("paper", &recipe.paper)?;
    sheet.setattr("landscape", recipe.landscape)?;
    sheet.setattr("set", set)?;
    let block = sheet.call_method0("default_cajetin")?;
    let fields = &cx.lib["title_blocks"][&recipe.title_block]["data"]["fields"];
    if let Some(map) = fields.as_object() {
        let known = block.getattr("_record_fields")?;
        let (x, y, w, h): (f64, f64, f64, f64) =
            (block.getattr("x_mm")?.extract()?, block.getattr("y_mm")?.extract()?, block.getattr("w_mm")?.extract()?, block.getattr("h_mm")?.extract()?);
        for (k, v) in map {
            if !["x_mm", "y_mm", "z", "locked", "group_id", "uid"].contains(&k.as_str()) && known.contains(k)? {
                block.setattr(k.as_str(), to_py(py, v)?)?;
            }
        }
        let (nw, nh) = (map.get("w_mm").and_then(J::as_f64).unwrap_or(w), map.get("h_mm").and_then(J::as_f64).unwrap_or(h));
        block.setattr("x_mm", x + w - nw)?;
        block.setattr("y_mm", y + h - nh)?;
    }
    sheet.setattr("cajetin", &block)?;
    let mut views = Vec::new();
    if rule.kind != "schedule" {
        let t = cx.template(id).unwrap_or_else(|| tpl::upgrade(&json!({"kind": view_kind(&rule.kind)})));
        let mut out = Edits::default();
        let n = page.targets.len();
        for (i, target) in page.targets.iter().enumerate() {
            let f = new_frame(cx, &sheet, rule, id, &t, target, i, n, &mut out)?;
            sheet.getattr("frames")?.call_method1("append", (&f,))?;
            views.push(target.source());
        }
        for item in out.add {
            sheet.getattr(if item.hasattr("dx_mm")? { "cotas" } else { "etiquetas" })?.call_method1("append", (item,))?;
        }
    }
    sheet.setattr("made_by", to_py(py, &json!({"rule": rule.key, "object": page.object, "title": title, "views": views}))?)?;
    Ok((sheet, views))
}

/// Run `recipe` as set `key` on the model: the steps, and what it did.
struct Run<'p> {
    steps: Vec<Obj<'p>>,
    new_sheets: Vec<Obj<'p>>,
    /// Generated items whose ends bind to the model after the step.
    bind: Vec<Obj<'p>>,
    updated: Vec<String>,
    waiting: Vec<String>,
    made: Vec<(String, String)>,
}

fn library_steps<'p>(py: Python<'p>, lib: &J) -> PyResult<Obj<'p>> {
    let step = py.import("built_core.history")?.call_method1("SetPluginDataCommand", ("library", to_py(py, lib)?))?;
    step.setattr("keeps_rows", true)?;
    Ok(step)
}

/// Generate (or update) set `set` from `recipe` (data or a Library entry
/// `{id, name, data}`); `entries`: Library entries the recipe names (view
/// templates, schedules, title blocks) from other destinations, kept in the
/// model in the same step. One step; the answer adds `set`, `made`
/// (pages added), `updated`, `left_out` (newly), `waiting` (issued pages
/// that wait for their next revision), `notes`, `sheets` (the new pages' uids).
#[pyfunction]
#[pyo3(signature = (history, recipe=None, set=None, entries=None))]
pub fn sheet_set_generate<'p>(history: &Obj<'p>, recipe: Option<&Obj<'p>>, set: Option<&str>, entries: Option<&Obj<'p>>)
    -> PyResult<Bound<'p, PyDict>> {
    let py = history.py();
    let scene = history.getattr("scene")?;
    let mut sets = sets_of(&scene)?;
    let given = match recipe.filter(|r| !r.is_none()) {
        Some(r) => Some(plain(r)?),
        None => None,
    };
    let key = match set.filter(|s| !s.is_empty()) {
        Some(s) if sets[s].is_object() => s.to_owned(),
        Some(s) if given.is_none() => return tpl::refused(py, &format!("No sheet set “{s}” in this model")),
        Some(s) => s.to_owned(),
        None => crate::element_ids::fresh_uid(py)?.to_lowercase(),
    };
    let mut state = if sets[&key].is_object() { sets[&key].clone() } else { json!({"left_out": [], "made": []}) };
    if let Some(g) = &given {
        let (data, id, name) = if g["data"].is_object() { (g["data"].clone(), text(&g["id"]), text(&g["name"])) } else { (g.clone(), String::new(), String::new()) };
        state["recipe"] = recipe_part(&data);
        if !id.is_empty() {
            state["recipe_id"] = json!(id);
        }
        state["name"] = json!(if name.is_empty() { text(&data["name"]) } else { name });
    }
    let recipe = match Recipe::parse(&state["recipe"]) {
        Ok(r) => r,
        Err(e) => return tpl::refused(py, &e),
    };
    if !state["name"].is_string() || text(&state["name"]).is_empty() {
        state["name"] = json!(recipe.name);
    }
    // The model keeps what the recipe names: its templates, schedules and
    // title block, from the entries given when it has none of its own.
    let mut lib = tpl::library(&scene)?;
    if !lib.is_object() {
        lib = json!({});
    }
    let mut lib_changed = false;
    let offered: Vec<J> = match entries.filter(|e| !e.is_none()) {
        Some(e) => plain(e)?.as_array().cloned().unwrap_or_default(),
        None => Vec::new(),
    };
    let mut notes = Vec::new();
    for (kind, id) in recipe.needs() {
        if lib[kind][&id].is_object() {
            continue;
        }
        match offered.iter().find(|e| e["id"].as_str() == Some(id.as_str())) {
            Some(e) => {
                let mut e = e.clone();
                if kind == "scenes" {
                    e["data"] = tpl::upgrade(&e["data"]);
                }
                e["kind"] = json!(kind);
                e["format"] = json!("built.library");
                if !lib[kind].is_object() {
                    lib[kind] = json!({});
                }
                lib[kind][&id] = e;
                lib_changed = true;
            }
            None => notes.push(match kind {
                "scenes" => tr(py, "A view template the recipe names is in no Library: its views use a plain one")?,
                "schedules" => tr(py, "A schedule the recipe names is in no Library: it is left out")?,
                _ => tr(py, "The recipe's title block is in no Library: pages get the plain one")?,
            }),
        }
    }
    // A rule without a template (or naming one nowhere) follows a plain
    // template of its kind, kept in the model once.
    let mut rule_template: HashMap<String, String> = HashMap::new();
    for rule in recipe.rules.iter().filter(|r| r.kind != "schedule") {
        let id = if !rule.template.is_empty() && lib["scenes"][&rule.template].is_object() {
            rule.template.clone()
        } else {
            let kind = view_kind(&rule.kind);
            let id = format!("set-{kind}");
            if !lib["scenes"][&id].is_object() {
                let dims = if kind == "plan" { json!(["overall", "openings"]) } else { json!(["overall"]) };
                let t = tpl::upgrade(&json!({"kind": kind, "scale": 100.0, "camera": {"perspective": false}, "dimensions": dims}));
                let name = tpl::auto_name(py, &t)?;
                if !lib["scenes"].is_object() {
                    lib["scenes"] = json!({});
                }
                lib["scenes"][&id] = json!({"format": "built.library", "v": 1, "kind": "scenes", "id": id, "rev": 1, "name": name,
                    "description": "", "tags": [], "saved": tpl::now(), "data": t});
                lib_changed = true;
            }
            id
        };
        rule_template.insert(rule.key.clone(), id);
    }
    let (storeys, planes) = tpl::model_targets(&scene)?;
    let mut tags: Vec<(String, String)> = Vec::new();
    for ly in scene.getattr("layers")?.try_iter()? {
        let ly = ly?;
        tags.push((ly.getattr("key")?.str()?.to_string(), ly.getattr("name")?.str()?.to_string()));
    }
    let schedules: Vec<(String, String)> = lib["schedules"].as_object().into_iter().flatten()
        .map(|(id, e)| (id.clone(), e["name"].as_str().unwrap_or(id).to_owned())).collect();
    let targets = |rule: &Rule| of_kind(&rule.kind, &storeys, &planes, &schedules, &rule.tag, &tags, &rule.items);
    // The pages it made before, still in the model.
    let mut existing = Vec::new();
    let mut by_uid: HashMap<String, Obj<'p>> = HashMap::new();
    let mut taken: HashSet<String> = HashSet::new();
    for sheet in scene.getattr("compositions")?.try_iter()? {
        let sheet = sheet?;
        taken.insert(sheet.getattr("number")?.extract::<String>()?);
        if sheet.getattr("set")?.extract::<String>()? != key {
            continue;
        }
        let made_by = plain(&sheet.getattr("made_by")?)?;
        if !made_by.is_object() {
            continue;
        }
        let uid: String = sheet.getattr("uid")?.extract()?;
        existing.push(Existing { uid: uid.clone(), rule: text(&made_by["rule"]), object: text(&made_by["object"]) });
        by_uid.insert(uid, sheet);
    }
    let made_before = pairs(&state["made"]);
    let p = plan(&recipe, targets, &existing, &made_before, &pairs(&state["left_out"]));
    let comp = py.import("built_core.composition")?;
    let mut cx = Ctx {
        py,
        scene: scene.clone(),
        lib: lib.clone(),
        storeys: storeys.clone(),
        planes: planes.clone(),
        bounds: tpl::bounds(&scene)?,
        points: None,
        element_points: HashMap::new(),
        elements: HashMap::new(),
        notes: Vec::new(),
    };
    let hist = py.import("built_core.history")?;
    let mut run = Run { steps: Vec::new(), new_sheets: Vec::new(), bind: Vec::new(), updated: Vec::new(), waiting: Vec::new(), made: Vec::new() };
    let rules: HashMap<&str, &Rule> = recipe.rules.iter().map(|r| (r.key.as_str(), r)).collect();
    for page in &p.pages {
        let rule = rules[page.rule.as_str()];
        let id = rule_template.get(&rule.key).cloned().unwrap_or_default();
        let labels: Vec<String> = page.targets.iter().map(|t| t.label.clone()).collect();
        let title = fill(&rule.title, page.index, &labels);
        run.made.push(pair(&page.rule, &page.object));
        match &page.existing {
            Some(uid) => {
                let sheet = by_uid[uid].clone();
                if issued(&sheet)? {
                    run.waiting.push(sheet.getattr("number")?.extract()?);
                    continue;
                }
                let mut out = Edits::default();
                let mut made_by = plain(&sheet.getattr("made_by")?)?;
                let had: Vec<String> = made_by["views"].as_array().into_iter().flatten().filter_map(J::as_str).map(str::to_owned).collect();
                let mut views = had.clone();
                let mut frames_by_source: HashMap<String, Obj<'p>> = HashMap::new();
                for f in sheet.getattr("frames")?.try_iter()? {
                    let f = f?;
                    let g = plain(&f.getattr("gen")?)?;
                    if g["rule"].as_str() == Some(rule.key.as_str()) {
                        frames_by_source.insert(text(&g["source"]), f);
                    }
                }
                let n = page.targets.len();
                for (i, target) in page.targets.iter().enumerate() {
                    if rule.kind == "schedule" {
                        continue;
                    }
                    let source = target.source();
                    match frames_by_source.get(&source) {
                        Some(frame) => {
                            let mut f = fields_of(frame)?;
                            let fid = text(f.get("template").unwrap_or(&J::Null));
                            // A view a person set to follow another template keeps it.
                            let follows = if fid.is_empty() || fid == id { id.clone() } else { fid };
                            let Some(t) = cx.template(&follows) else { continue };
                            let hand = f.get("hand").and_then(J::as_object).cloned().unwrap_or_default();
                            let mut c = tpl::follow_changes(&f, &follows, &t, hand.clone(), target.view());
                            if !f.get("target").is_some_and(|x| x["kind"].is_string()) || f.get("target") == Some(&target.view()) {
                                c.remove("target");
                            }
                            for (k, v) in &c {
                                f.insert(k.clone(), v.clone());
                            }
                            let shown = f.get("target").filter(|x| x["kind"].is_string()).cloned().unwrap_or(target.view());
                            if !c.is_empty() {
                                out.edit.push((frame.clone(), c));
                            }
                            let uid: String = frame.getattr("uid")?.extract()?;
                            if let Some(l) = tpl::look(&t, &hand, &shown, cx.bounds, &cx.storeys, &cx.planes) {
                                annotate(&mut cx, &sheet, &rule.key, &uid, &f, &t, target, &l, &mut out)?;
                            }
                        }
                        // Made before and deleted by hand: left out of this page.
                        None if had.contains(&source) => {}
                        None => {
                            let t = cx.template(&id).unwrap_or_else(|| tpl::upgrade(&json!({"kind": view_kind(&rule.kind)})));
                            let f = new_frame(&mut cx, &sheet, rule, &id, &t, target, i, n, &mut out)?;
                            out.add.insert(0, f);
                            views.push(source);
                        }
                    }
                }
                // A title it was given by its rule follows its targets' names.
                let current: String = sheet.getattr("name")?.extract()?;
                let mut sheet_edit = Map::new();
                if made_by["title"].as_str() == Some(current.as_str()) && current != title {
                    sheet_edit.insert("name".into(), json!(title));
                }
                if made_by["title"].as_str() != Some(title.as_str()) || views != had {
                    made_by["title"] = json!(if sheet_edit.contains_key("name") || made_by["title"].as_str() == Some(current.as_str()) { title.clone() } else { text(&made_by["title"]) });
                    made_by["views"] = json!(views);
                    sheet_edit.insert("made_by".into(), made_by);
                }
                let changed = !(out.add.is_empty() && out.edit.is_empty() && out.remove.is_empty() && sheet_edit.is_empty());
                if changed {
                    let mut items = Vec::new();
                    for item in &out.add {
                        items.push(comp.call_method1("AddItemCommand", (&sheet, item))?);
                    }
                    for (item, c) in &out.edit {
                        items.push(comp.call_method1("EditItemCommand", (item, to_py(py, &J::Object(c.clone()))?))?);
                    }
                    for item in &out.remove {
                        items.push(comp.call_method1("RemoveItemCommand", (&sheet, item))?);
                    }
                    if !sheet_edit.is_empty() {
                        items.push(comp.call_method1("EditItemCommand", (&sheet, to_py(py, &J::Object(sheet_edit))?))?);
                    }
                    let inner = comp.call_method1("CompoundCommand", (PyList::new(py, items)?,))?;
                    run.steps.push(hist.call_method1("SheetCommand", (inner,))?);
                    run.updated.push(sheet.getattr("number")?.extract()?);
                    run.bind.extend(out.add.iter().filter(|i| !i.hasattr("view_key").unwrap_or(false)).cloned());
                    run.bind.extend(out.edit.iter().filter(|(_, c)| c.contains_key("a_world") || c.contains_key("b_world")).map(|(i, _)| i.clone()));
                }
                // The pages a fill rule continued on stay the set's.
                for e in existing.iter().filter(|e| e.rule == page.rule && e.object.starts_with(&format!("{}#", page.object))) {
                    run.made.push(pair(&e.rule, &e.object));
                }
            }
            None => {
                let number = number(&rule.number, page.index, &taken);
                taken.insert(number.clone());
                let (sheet, _) = new_page(&mut cx, &recipe, &key, rule, &id, page, &number, &title)?;
                for list in ["cotas", "etiquetas"] {
                    for item in sheet.getattr(list)?.try_iter()? {
                        run.bind.push(item?);
                    }
                }
                run.new_sheets.push(sheet.clone());
                if rule.kind == "schedule" {
                    // The schedule's parts, continued on the next numbered sheets.
                    let entry = &lib["schedules"][&page.object["schedule:".len()..]];
                    let (x, y, w, h) = area(&sheet)?;
                    let kw = PyDict::new(py);
                    kw.set_item("data", entry["data"].to_string())?;
                    let sid = &page.object["schedule:".len()..];
                    let name = text(&entry["name"]);
                    let (placed, more): (Bound<'p, PyList>, Bound<'p, PyList>) = py.import("built_core")?
                        .getattr("sheet_schedule_parts")?
                        .call((&scene, &sheet, sid, &name, x, y, w.min(180.0), h), Some(&kw))?
                        .extract()?;
                    for pr in placed.iter() {
                        let (on, item): (Obj, Obj) = pr.extract()?;
                        if on.is_none() {
                            sheet.getattr("schedules")?.call_method1("append", (item,))?;
                        }
                    }
                    for (k, s) in more.iter().enumerate() {
                        let number = self::number(&rule.number, page.index + 1 + k, &taken);
                        taken.insert(number.clone());
                        let object = format!("{}#{}", page.object, k + 2);
                        s.setattr("number", &number)?;
                        s.setattr("set", &key)?;
                        s.setattr("uid", crate::element_ids::fresh_uid(py)?.to_lowercase())?;
                        let t = format!("{title} ({})", k + 2);
                        s.setattr("name", &t)?;
                        s.setattr("made_by", to_py(py, &json!({"rule": rule.key, "object": object, "title": t, "views": []}))?)?;
                        run.made.push(pair(&rule.key, &object));
                        run.new_sheets.push(s);
                    }
                }
            }
        }
    }
    // Pages it made whose target is gone stay the set's, and are kept.
    for e in &existing {
        let k = pair(&e.rule, &e.object);
        if !run.made.contains(&k) && !p.left_out.contains(&k) {
            run.made.push(k);
        }
    }
    state["made"] = json!(run.made.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>());
    state["left_out"] = json!(p.left_out.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>());
    sets[&key] = state;
    let mut steps = Vec::new();
    if lib_changed {
        steps.push(library_steps(py, &lib)?);
    }
    let set_step = hist.call_method1("SetPluginDataCommand", (SETS, to_py(py, &sets)?))?;
    set_step.setattr("keeps_rows", true)?;
    steps.push(set_step);
    for s in &run.new_sheets {
        steps.push(hist.call_method1("AddSheetCommand", (s,))?);
    }
    steps.extend(run.steps.drain(..));
    let command = hist.call_method1("CompoundCommand", (PyList::new(py, steps)?,))?;
    let out = crate::protocol::execute(history, &command)?;
    if out.get_item("ok")?.is_some_and(|v| v.is_truthy().unwrap_or(false)) {
        // Generated ends follow their model vertices, as placed ones do.
        for item in &run.bind {
            anchor::capture_hold(&scene, item, "a_world")?;
            if item.hasattr("b_world")? {
                anchor::capture_hold(&scene, item, "b_world")?;
            }
        }
    }
    notes.extend(cx.notes);
    notes.dedup();
    out.set_item("set", &key)?;
    out.set_item("made", run.new_sheets.len())?;
    out.set_item("updated", run.updated)?;
    out.set_item("left_out", p.newly_left_out.iter().map(|(a, b)| (a.clone(), b.clone())).collect::<Vec<_>>())?;
    // The pages left out in words (`Plans · Level 1`), for what a window says.
    let rule_names: HashMap<&str, &str> = recipe.rules.iter().map(|r| (r.key.as_str(), r.name.as_str())).collect();
    let mut left_words = Vec::new();
    for (rule, object) in &p.newly_left_out {
        left_words.push(format!("{} · {}", rule_names.get(rule.as_str()).copied().unwrap_or(rule), object_label(&scene, object)?));
    }
    out.set_item("left_out_words", left_words)?;
    out.set_item("waiting", run.waiting)?;
    out.set_item("notes", notes)?;
    let uids: Vec<String> = run.new_sheets.iter().map(|s| s.getattr("uid").and_then(|u| u.extract())).collect::<PyResult<_>>()?;
    out.set_item("sheets", uids)?;
    Ok(out)
}

/// Run set `set` again (Generate with the recipe it keeps). One step.
#[pyfunction]
pub fn sheet_set_update<'p>(history: &Obj<'p>, set: &str) -> PyResult<Bound<'p, PyDict>> {
    sheet_set_generate(history, None, Some(set), None)
}

/// What the sheet record says of a page (its inspector): the name of the
/// set it is in (empty: none) and what made it (`Plans · Ground`; empty:
/// a hand sheet).
#[pyfunction]
pub fn sheet_made_by_words(scene: &Obj<'_>, sheet: &Obj<'_>) -> PyResult<(String, String)> {
    let key: String = sheet.getattr("set")?.extract()?;
    let sets = sets_of(scene)?;
    let set = &sets[&key];
    let name = if key.is_empty() { String::new() } else { set["name"].as_str().map(str::to_owned).unwrap_or(key.clone()) };
    let made_by = plain(&sheet.getattr("made_by")?)?;
    if !made_by.is_object() {
        return Ok((name, String::new()));
    }
    let rule = text(&made_by["rule"]);
    let rule_name = set["recipe"]["rules"].as_array().into_iter().flatten()
        .find(|r| r["key"].as_str() == Some(rule.as_str()))
        .and_then(|r| r["name"].as_str().filter(|n| !n.is_empty()))
        .unwrap_or(&rule).to_owned();
    // Every view the page was made with (a page of two façades names both).
    let mut objects: Vec<String> = made_by["views"].as_array().into_iter().flatten().filter_map(J::as_str).map(str::to_owned).collect();
    if objects.len() < 2 {
        objects = vec![text(&made_by["object"])];
    }
    let labels = objects.iter().map(|o| object_label(scene, o)).collect::<PyResult<Vec<_>>>()?;
    Ok((name, format!("{rule_name} · {}", labels.join(" · "))))
}

/// The parts of a page's *Made by* (the sheet inspector's record): the
/// set's name, the rule's name, what it makes a page for (`storey`,
/// `facade`, `plane`, `schedule`) and its objects in words. `None` for a
/// hand sheet.
#[pyfunction]
pub fn sheet_made_by_parts(scene: &Obj<'_>, sheet: &Obj<'_>) -> PyResult<Option<(String, String, String, Vec<String>)>> {
    let made_by = plain(&sheet.getattr("made_by")?)?;
    if !made_by.is_object() {
        return Ok(None);
    }
    let key: String = sheet.getattr("set")?.extract()?;
    let sets = sets_of(scene)?;
    let set = &sets[&key];
    let name = set["name"].as_str().map(str::to_owned).unwrap_or(key);
    let rule = text(&made_by["rule"]);
    let found = set["recipe"]["rules"].as_array().into_iter().flatten().find(|r| r["key"].as_str() == Some(rule.as_str()));
    let rule_name = found.and_then(|r| r["name"].as_str().filter(|n| !n.is_empty())).unwrap_or(&rule).to_owned();
    let kind = found.and_then(|r| r["for_each"]["kind"].as_str()).unwrap_or("").to_owned();
    let mut objects: Vec<String> = made_by["views"].as_array().into_iter().flatten().filter_map(J::as_str).map(str::to_owned).collect();
    if objects.len() < 2 {
        objects = vec![text(&made_by["object"])];
    }
    let labels = objects.iter().map(|o| object_label(scene, o)).collect::<PyResult<Vec<_>>>()?;
    Ok(Some((name, rule_name, kind, labels)))
}

/// What Update would change in each set, without changing anything (the
/// register's banner): `[{key, name, new: [page words], gone: [page words]}]`
/// for the sets whose recipe now asks for pages it has not made (a storey
/// or a plane added) or finds pages deleted by hand it does not yet leave out.
#[pyfunction]
pub fn sheet_set_pending<'p>(scene: &Obj<'p>) -> PyResult<Bound<'p, PyList>> {
    let py = scene.py();
    let out = PyList::empty(py);
    let sets = sets_of(scene)?;
    let Some(all) = sets.as_object().filter(|m| !m.is_empty()) else { return Ok(out) };
    let lib = tpl::library(scene)?;
    let (storeys, planes) = tpl::model_targets(scene)?;
    let mut tags: Vec<(String, String)> = Vec::new();
    for ly in scene.getattr("layers")?.try_iter()? {
        let ly = ly?;
        tags.push((ly.getattr("key")?.str()?.to_string(), ly.getattr("name")?.str()?.to_string()));
    }
    let schedules: Vec<(String, String)> = lib["schedules"].as_object().into_iter().flatten()
        .map(|(id, e)| (id.clone(), e["name"].as_str().unwrap_or(id).to_owned())).collect();
    let mut existing: HashMap<String, Vec<Existing>> = HashMap::new();
    for sheet in scene.getattr("compositions")?.try_iter()? {
        let sheet = sheet?;
        let made_by = plain(&sheet.getattr("made_by")?)?;
        if !made_by.is_object() {
            continue;
        }
        existing.entry(sheet.getattr("set")?.extract()?).or_default().push(Existing {
            uid: sheet.getattr("uid")?.extract()?, rule: text(&made_by["rule"]), object: text(&made_by["object"]) });
    }
    for (key, state) in all {
        let Ok(recipe) = Recipe::parse(&state["recipe"]) else { continue };
        let targets = |rule: &Rule| of_kind(&rule.kind, &storeys, &planes, &schedules, &rule.tag, &tags, &rule.items);
        let p = plan(&recipe, targets, existing.get(key).map_or(&[][..], Vec::as_slice), &pairs(&state["made"]), &pairs(&state["left_out"]));
        let new: Vec<String> = p.pages.iter().filter(|pg| pg.existing.is_none())
            .map(|pg| object_label(scene, &pg.object)).collect::<PyResult<_>>()?;
        let gone: Vec<String> = p.newly_left_out.iter().map(|(_, o)| object_label(scene, o)).collect::<PyResult<_>>()?;
        if new.is_empty() && gone.is_empty() {
            continue;
        }
        let d = PyDict::new(py);
        d.set_item("key", key)?;
        d.set_item("name", if text(&state["name"]).is_empty() { recipe.name.clone() } else { text(&state["name"]) })?;
        d.set_item("new", new)?;
        d.set_item("gone", gone)?;
        out.append(d)?;
    }
    Ok(out)
}

/// A page's or view's object in words: `storey:L0` → `Ground`.
pub fn object_label(scene: &Obj<'_>, object: &str) -> PyResult<String> {
    let (kind, k) = object.split_once(':').unwrap_or(("", object));
    let (k, more) = k.split_once('#').map_or((k, None), |(a, b)| (a, Some(b)));
    let mut label = if kind == "schedule" {
        tpl::library(scene)?["schedules"][k]["name"].as_str().unwrap_or(k).to_owned()
    } else {
        tpl::sheet_view_targets(scene)?.into_iter().find(|(kk, key, _)| kk == kind && key == k).map(|(_, _, l)| l)
            .unwrap_or_else(|| k.to_owned())
    };
    if let Some(n) = more {
        label = format!("{label} ({n})");
    }
    Ok(label)
}

/// The model's sheet sets: `[{key, name, rules, pages, left_out}]`.
#[pyfunction]
pub fn sheet_sets<'p>(scene: &Obj<'p>) -> PyResult<Bound<'p, PyList>> {
    let py = scene.py();
    let sets = sets_of(scene)?;
    let mut pages: HashMap<String, usize> = HashMap::new();
    for sheet in scene.getattr("compositions")?.try_iter()? {
        let s: String = sheet?.getattr("set")?.extract()?;
        *pages.entry(s).or_default() += 1;
    }
    let out = PyList::empty(py);
    for (key, s) in sets.as_object().into_iter().flatten() {
        let d = PyDict::new(py);
        d.set_item("key", key)?;
        d.set_item("name", text(&s["name"]))?;
        d.set_item("rules", s["recipe"]["rules"].as_array().map_or(0, Vec::len))?;
        d.set_item("pages", pages.get(key).copied().unwrap_or(0))?;
        d.set_item("left_out", pairs(&s["left_out"]))?;
        out.append(d)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recipe() -> Recipe {
        Recipe::parse(&json!({"format": "built.set_recipe", "v": 1, "rules": [
            {"key": "plans", "for_each": {"kind": "storey"}, "number": "A-1{nn}"},
            {"key": "elev", "for_each": {"kind": "facade"}, "per_sheet": 2, "number": "A-2{nn}"}]})).unwrap()
    }

    fn t(kind: &str, key: &str) -> Target {
        Target { kind: kind.into(), key: key.into(), label: key.into(), band: None }
    }

    fn targets(storeys: &'static [&'static str]) -> impl Fn(&Rule) -> Vec<Target> {
        move |r: &Rule| match r.kind.as_str() {
            "storey" => storeys.iter().map(|k| t("storey", k)).collect(),
            _ => ["N", "E", "S", "W"].iter().map(|k| t("facade", k)).collect(),
        }
    }

    #[test]
    fn a_first_run_makes_a_page_per_storey_and_one_per_two_facades() {
        let p = plan(&recipe(), targets(&["L0", "L1"]), &[], &[], &[]);
        let got: Vec<(&str, &str, usize, usize)> = p.pages.iter().map(|p| (p.rule.as_str(), p.object.as_str(), p.index, p.targets.len())).collect();
        assert_eq!(got, [("plans", "storey:L0", 1, 1), ("plans", "storey:L1", 2, 1), ("elev", "facade:N", 1, 2), ("elev", "facade:S", 2, 2)]);
        assert!(p.pages.iter().all(|p| p.existing.is_none()));
    }

    #[test]
    fn a_rerun_finds_its_pages_adds_a_new_storey_and_leaves_out_a_deleted_page() {
        let existing = [Existing { uid: "u0".into(), rule: "plans".into(), object: "storey:L0".into() }];
        let made = [pair("plans", "storey:L0"), pair("plans", "storey:L1"), pair("elev", "facade:N"), pair("elev", "facade:S")];
        // L1's page and the façade pages were deleted by hand; L2 is new.
        let p = plan(&recipe(), targets(&["L0", "L1", "L2"]), &existing, &made, &[]);
        let got: Vec<(&str, Option<&str>)> = p.pages.iter().map(|p| (p.object.as_str(), p.existing.as_deref())).collect();
        assert_eq!(got, [("storey:L0", Some("u0")), ("storey:L2", None)]);
        assert_eq!(p.newly_left_out, [pair("plans", "storey:L1"), pair("elev", "facade:N"), pair("elev", "facade:S")]);
        // Left out stays left out on the next run.
        let again = plan(&recipe(), targets(&["L0", "L1", "L2"]), &existing, &made, &p.left_out);
        assert!(again.newly_left_out.is_empty());
        assert_eq!(again.pages.len(), 2);
    }

    #[test]
    fn numbers_skip_the_ones_taken() {
        let taken: HashSet<String> = ["A-101".to_owned(), "A-102".to_owned(), "COVER".to_owned()].into();
        assert_eq!(number("A-1{nn}", 1, &taken), "A-103");
        assert_eq!(number("A-1{nn}", 4, &taken), "A-104");
        assert_eq!(number("COVER", 1, &taken), "COVER-2");
    }

    #[test]
    fn views_fit_their_column_above_the_title_block() {
        let s = slot((14.0, 14.0, 392.0, 230.0), 1, 2, (500.0, 100.0));
        assert!((s.2 - 191.0).abs() < 1e-9, "never wider than its column: {s:?}");
        assert!((s.0 - (14.0 + 201.0)).abs() < 1e-9);
        assert!((s.1 - (14.0 + 60.0)).abs() < 1e-9, "centred in the room under its title: {s:?}");
    }
}
