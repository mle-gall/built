// SPDX-License-Identifier: GPL-3.0-or-later
//! Parametric components (UX pass 8, docs/components.md).
//!
//! A component is a template with no required roles: a preset row of
//! primitive `component`, in the junction detail's format (`params` with
//! expressions, units, limits and choices; `contents` with `when`), resolved
//! by the same expression engine (`expr.rs`). Its own placement is the
//! frame. Geometry follows values three ways, easiest first:
//!
//! - **stretch planes** over drawn or imported geometry (`stretch`): a plane
//!   bound to a parameter; what lies beyond it moves by the change;
//! - **parts sized from parameters** (`contents[].box`, `repeat`): every
//!   number is an expression of the parameters;
//! - **Show when** (`contents[].when`) and choice and material parameters.
//!
//! A type table (`types`, docs/general-base.md Types) names sets of values:
//! a parameter that is one of its columns is set by the type, every other
//! parameter by the copy. Each placed copy carries
//! `ext["built.component"] = {preset, rev, type, values, key}`; copies whose
//! resolved values are equal share one definition (`key`). Templates live in
//! the model's journalled preset table.
use super::*;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

mod linked;
pub(crate) use linked::refresh_linked;
use linked::linked_stamp;

pub(crate) const EXT_COMPONENT: &str = "built.component";

fn err(e: impl ToString) -> PyErr {
    PyValueError::new_err(e.to_string())
}

/// The parameter kinds: numbers resolve through `expr`, the rest are texts.
pub(super) fn numeric(kind: &str) -> bool {
    matches!(kind, "" | "length" | "count" | "number" | "angle")
}

pub(crate) fn numeric_kind(kind: &str) -> bool {
    numeric(kind)
}

pub(super) fn kind_of(p: &Value) -> &str {
    p["kind"].as_str().unwrap_or(match p["unit"].as_str() {
        Some("count") => "count",
        Some("mm") => "length",
        _ => "",
    })
}

/// A template's parameters, in its order.
pub(crate) fn params(t: &presets::Preset) -> Vec<Value> {
    t.values.get("params").and_then(Value::as_array).cloned().unwrap_or_default()
}

/// The columns of a template's type table that set a parameter: by
/// `drives`, else by the same key.
pub(crate) fn columns(t: &presets::Preset) -> BTreeMap<String, String> {
    let Some(table) = t.table() else { return BTreeMap::new() };
    let keys: BTreeSet<String> = params(t).iter().filter_map(|p| p["key"].as_str().map(String::from)).collect();
    table
        .columns
        .iter()
        .filter_map(|c| {
            let param = if c.drives.is_empty() { c.key.clone() } else { c.drives.clone() };
            keys.contains(&param).then(|| (param, c.key.clone()))
        })
        .collect()
}

/// What a copy resolves to.
#[derive(Debug, Default, Clone)]
pub(crate) struct Resolved {
    pub(super) program: Option<Arc<super::template::Fields>>,
    pub numbers: expr::Values,
    pub texts: BTreeMap<String, String>,
    /// Parameters whose value was clamped to its limits or choices.
    pub limited: Vec<String>,
    /// Columns this copy edits away from its type (Custom).
    pub custom: Vec<String>,
}

impl Resolved {
    fn field(&self, v: &Value) -> Result<f64, String> {
        if let Some(value) = v.as_f64() { return Ok(value); }
        let cached = self.program.as_ref().and_then(|p| p.expressions.get(v.as_str()?));
        match cached {
            Some(e) => expr::field_value(e, &self.numbers, &expr::Values::new()),
            None => expr::field(v, &self.numbers, &expr::Values::new()),
        }
    }
}

fn text_of(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(built_types::show_number(n.as_f64()?)),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// Resolve a copy: the template's defaults, then its type's row for the
/// columns, then the copy's own values (per-copy parameters, and Custom
/// edits of columns).
pub(crate) fn resolve(t: &presets::Preset, type_id: Option<&str>, values: &Map<String, Value>) -> Result<Resolved, String> {
    resolve_with(t,type_id,values,&params(t),&columns(t),t.table().as_ref(),&expr::Values::new(),&BTreeMap::new())
}

pub(super) fn resolve_with(
    t: &presets::Preset,
    type_id: Option<&str>,
    values: &Map<String, Value>,
    defs: &[Value],
    cols: &BTreeMap<String, String>,
    table: Option<&built_types::Table>,
    dims: &expr::Values,
    expressions: &BTreeMap<String, Arc<expr::Expr>>,
) -> Result<Resolved, String> {
    let row = type_id.and_then(|id| table?.find(id).map(|(_, r)| r));
    if type_id.is_some() && row.is_none() && table.is_some() {
        return Err(format!("{} has no type {}", t.name, type_id.unwrap_or("")));
    }
    let mut numeric_defs = Vec::new();
    let mut out = Resolved::default();
    for d in defs {
        let key = d["key"].as_str().ok_or("Expected parameter key")?;
        let listed = cols
            .get(key)
            .and_then(|c| row.as_ref()?.values.get(c).cloned());
        let own = values.get(key).cloned();
        if let (Some(a), Some(b)) = (&listed, &own) {
            let differs = match (built_types::number_of(a), built_types::number_of(b)) {
                (Some(x), Some(y)) => (x - y).abs() > 1e-9,
                _ => text_of(a) != text_of(b),
            };
            if differs {
                out.custom.push(key.to_owned());
            }
        }
        let chosen = own.or(listed);
        if numeric(kind_of(d)) {
            let mut d = d.clone();
            if let Some(v) = chosen {
                d["expr"] = match built_types::number_of(&v) {
                    Some(n) => json!(n),
                    None => v,
                };
            }
            numeric_defs.push(d);
        } else {
            let choices: Vec<String> = d["choices"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(text_of)
                .collect();
            let default = d["expr"]
                .as_str()
                .map(String::from)
                .or_else(|| choices.first().cloned())
                .unwrap_or_default();
            let mut value = chosen.as_ref().and_then(text_of).unwrap_or(default);
            if kind_of(&d) == "choice" && !choices.is_empty() {
                if let Some(c) = choices.iter().find(|c| c.eq_ignore_ascii_case(&value)) {
                    value = c.clone();
                } else {
                    out.limited.push(key.to_owned());
                    value = choices[0].clone();
                }
            }
            out.texts.insert(key.to_owned(), value);
        }
    }
    let (numbers, limited) =
        expr::resolve_compiled(&numeric_defs, &Value::Null, dims, expressions)?;
    out.limited.extend(limited);
    out.numbers = numbers;
    out.numbers.extend(dims.clone());
    Ok(out)
}

/// One evaluated part: a box (mm, in the component's frame), its name,
/// its material.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Part {
    pub key: String,
    pub name: String,
    pub min: [f64; 3],
    pub size: [f64; 3],
    pub material: Option<String>,
}

fn vec3(v: &Value, r: &Resolved, what: &str) -> Result<[f64; 3], String> {
    let a = v.as_array().filter(|a| a.len() == 3).ok_or_else(|| format!("{what}: expected three values"))?;
    let mut out = [0.; 3];
    for (i, e) in a.iter().enumerate() {
        out[i] = r.field(e).map_err(|e| format!("{what}: {e}"))?;
    }
    Ok(out)
}

/// Whether a part shows for these values.
pub(crate) fn shown(when: &Value, r: &Resolved) -> Result<bool, String> {
    match when {
        Value::Null => Ok(true),
        Value::Bool(b) => Ok(*b),
        Value::String(s) if s.trim().is_empty() => Ok(true),
        Value::String(s) => match r.program.as_ref().and_then(|p| p.conditions.get(s)) {
            Some(c) => c.matches(&expr::MapFacts(&r.numbers, &r.texts)),
            None => expr::condition(s, &r.numbers, &r.texts),
        },
        _ => Err("Show when: expected a condition".into()),
    }
}

/// The parts the template's contents give for these values. A failure
/// names the part and what is wrong ("Leaf: width −20 mm").
pub(crate) fn parts(t: &presets::Preset, r: &Resolved) -> Result<Vec<Part>, String> {
    checked_parts(t, r, false)
}

pub(super) fn checked_parts(
    t: &presets::Preset,
    r: &Resolved,
    explain: bool,
) -> Result<Vec<Part>, String> {
    let mut out = Vec::new();
    for c in t
        .values
        .get("contents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let key = c["key"].as_str().unwrap_or("part").to_owned();
        let name = c["name"]
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| key.clone());
        if !shown(&c["when"], r).map_err(|e| format!("{name}: {e}"))? {
            continue;
        }
        let Some(b) = c.get("box") else { continue };
        let size = vec3(&b["size"], r, &name)?;
        let at = if b["at"].is_null() {
            [0.; 3]
        } else {
            vec3(&b["at"], r, &name)?
        };
        for (i, (axis, v)) in ["width", "depth", "height"].iter().zip(size).enumerate() {
            if v <= 0. {
                let reason = format!("{name}: {axis} {} mm", built_types::show_number(v));
                return Err(if explain {
                    format!("{reason} ({} must be greater than 0 mm)", b["size"][i])
                } else {
                    reason
                });
            }
        }
        let material = match c["material"].as_str() {
            Some(m) => Some(r.texts.get(m).cloned().unwrap_or_else(|| m.to_owned())),
            None => None,
        };
        let (count, step) = match c.get("repeat") {
            Some(rep) => {
                let n = r.field(&rep["count"]).map_err(|e| format!("{name}: {e}"))?;
                if !(0. ..=500.).contains(&n) {
                    let reason = format!("{name}: count {}", built_types::show_number(n.round()));
                    return Err(if explain {
                        format!("{reason} ({} must be in 0..500)", rep["count"])
                    } else {
                        reason
                    });
                }
                (
                    n.round() as usize,
                    if rep["step"].is_null() {
                        [0.; 3]
                    } else {
                        vec3(&rep["step"], r, &name)?
                    },
                )
            }
            None => (1, [0.; 3]),
        };
        for i in 0..count {
            let f = i as f64;
            out.push(Part {
                key: if count > 1 {
                    format!("{key}:{i}")
                } else {
                    key.clone()
                },
                name: name.clone(),
                min: [
                    at[0] + step[0] * f,
                    at[1] + step[1] * f,
                    at[2] + step[2] * f,
                ],
                size,
                material: material.clone(),
            });
        }
    }
    Ok(out)
}

/// A recipe part of a template (`contents[].sweep`, board B3 Drive from…):
/// a sweep as data, whose numbers may follow the parameters (`fields`:
/// `length`, `rotation`, `profile.params.<k>` → an expression). Values are
/// evaluated per copy *before* the recipe runs, and it runs once per value
/// set: copies with equal values share the definition it makes. Its end
/// cuts (`ends`, a trim or a mitre) ride with the path's ends, so a longer
/// part keeps its mitre.
pub(crate) struct RecipePart {
    pub key: String,
    pub name: String,
    pub sweep: sweep::Sweep,
    pub points: Vec<[f64; 3]>,
    /// Its end cuts, posed on this evaluation's path.
    pub planes: Vec<cut::EndPlane>,
    /// Its placement in the component's frame (the part as it was drawn,
    /// through every assembly above it).
    pub xform: DMat4,
    /// The master's child it stands for: made in its place (its path in
    /// the assembly and its own placement kept).
    pub replaces: Option<String>,
    pub material: Option<String>,
}

/// The frame of a path's span: along it, across it (level), up.
fn span_frame(points: &[[f64; 3]], span: usize, closed: bool) -> Option<(DVec3, DVec3, DVec3, DVec3, DVec3)> {
    let a = DVec3::from(*points.get(span)?);
    let b = DVec3::from(*points.get(if closed { (span + 1) % points.len() } else { span + 1 })?);
    let along = (b - a).try_normalize()?;
    let across = DVec3::Z.cross(along).try_normalize().unwrap_or(DVec3::X);
    Some((a, b, along, across, along.cross(across)))
}

/// End cuts as recipe data: each plane's point and normal in its span's
/// frame, the point from the end it trims.
fn ends_of(planes: &[cut::EndPlane], points: &[[f64; 3]], closed: bool) -> Vec<Value> {
    planes
        .iter()
        .filter_map(|p| {
            let (a, b, along, across, up) = span_frame(points, p.span, closed)?;
            let tip = if p.end { b } else { a };
            let local = |v: DVec3| [v.dot(along), v.dot(across), v.dot(up)];
            Some(json!({"end": p.end, "span": p.span, "at": local(p.origin - tip), "normal": local(p.normal)}))
        })
        .collect()
}

/// A recipe part's end cuts posed on its (evaluated) path.
fn planes_of(item: &Value, points: &[[f64; 3]]) -> Vec<cut::EndPlane> {
    let closed = item["path"]["closed"] == true;
    let v3 = |v: &Value| DVec3::new(v[0].as_f64().unwrap_or(0.), v[1].as_f64().unwrap_or(0.), v[2].as_f64().unwrap_or(0.));
    item["ends"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(i, e)| {
            let end = e["end"] != false;
            let count = if closed { points.len() } else { points.len().saturating_sub(1) };
            let span = e["span"].as_u64().map(|s| s as usize).unwrap_or(if end { count.saturating_sub(1) } else { 0 }).min(count.saturating_sub(1));
            let (a, b, along, across, up) = span_frame(points, span, closed)?;
            let tip = if end { b } else { a };
            let (at, n) = (v3(&e["at"]), v3(&e["normal"]));
            Some(cut::EndPlane {
                uid: format!("recipe:{i}"),
                end,
                span,
                origin: tip + along * at.x + across * at.y + up * at.z,
                normal: (along * n.x + across * n.y + up * n.z).try_normalize().unwrap_or(along),
            })
        })
        .collect()
}

/// A recipe field's unit and admissible range (its geometry definition's:
/// a section's own numbers by `profile::param_domain`).
pub(crate) fn field_domain(field: &str) -> Option<profile::Domain> {
    match field {
        "length" => Some(profile::Domain::positive("mm")),
        "rotation" => Some(profile::Domain::any("°")),
        f => f.strip_prefix("profile.params.").filter(|k| !k.is_empty() && !k.contains('/')).map(profile::param_domain),
    }
}

/// A part whose path is one straight span has a length to drive.
fn straight(item: &Value) -> bool {
    item["path"]["points"].as_array().is_some_and(|a| a.len() == 2) && item["path"]["closed"] != true
}

/// The numbers of a sweep part that Drive from… offers, each with its unit
/// and domain: its length (a straight part's), its turn and its profile's
/// numbers (along any path).
pub(crate) fn recipe_fields(item: &Value) -> Vec<(String, String, f64, profile::Domain)> {
    let mut out = Vec::new();
    let pts = &item["path"]["points"];
    if let (true, Some(a), Some(b)) = (straight(item), pts.get(0), pts.get(1)) {
        let p = |v: &Value| DVec3::new(v[0].as_f64().unwrap_or(0.), v[1].as_f64().unwrap_or(0.), v[2].as_f64().unwrap_or(0.));
        out.push(("length".to_owned(), "Length".to_owned(), p(b).distance(p(a)) * 1000., profile::Domain::positive("mm")));
    }
    out.push(("rotation".to_owned(), "Rotation".to_owned(), item["sweep"]["rotation"].as_f64().unwrap_or(0.), profile::Domain::any("°")));
    // Only the numbers its section's family reads (a rectangle has no web).
    let family = serde_json::from_value::<profile::Profile>(item["sweep"]["profile"].clone()).ok().map(|p| p.family_key().to_owned());
    let reads = family.as_deref().and_then(profile::family_params);
    for (k, v) in item["sweep"]["profile"]["params"].as_object().into_iter().flatten() {
        if reads.is_some_and(|r| !r.contains(&k.as_str())) {
            continue;
        }
        if let Some(n) = v.as_f64() {
            let field = format!("profile.params.{k}");
            let domain = field_domain(&field).unwrap_or(profile::Domain::positive("mm"));
            out.push((field, format!("Profile {}", k.replace('_', " ").to_lowercase()), n, domain));
        }
    }
    out
}

/// Set one of a sweep part's numbers (`recipe_fields`); a value outside
/// its domain is refused in its own unit ("slope 120%: must be less than
/// 100%").
pub(crate) fn set_recipe_field(item: &mut Value, field: &str, v: f64) -> Result<(), String> {
    let domain = field_domain(field).ok_or_else(|| format!("{field}: not a number of this part"))?;
    let word = field.strip_prefix("profile.params.").unwrap_or(field).replace('_', " ");
    let shown = |v: f64| match domain.unit {
        "" => built_types::show_number(v),
        u @ ("°" | "%") => format!("{}{u}", built_types::show_number(v)),
        u => format!("{} {u}", built_types::show_number(v)),
    };
    if let Some(why) = domain.refuses(v) {
        return Err(format!("{word} {}: {why}", shown(v)));
    }
    match field {
        "length" => {
            if !straight(item) {
                return Err("length: only a part along one straight span has a length to drive".into());
            }
            let pts = item["path"]["points"].as_array_mut().ok_or("no path")?;
            let p = |v: &Value| DVec3::new(v[0].as_f64().unwrap_or(0.), v[1].as_f64().unwrap_or(0.), v[2].as_f64().unwrap_or(0.));
            let (a, b) = (p(&pts[0]), p(&pts[1]));
            let dir = (b - a).try_normalize().ok_or("no path")?;
            pts[1] = json!((a + dir * v / 1000.).to_array());
        }
        "rotation" => item["sweep"]["rotation"] = json!(v),
        f => {
            let k = f.strip_prefix("profile.params.").unwrap_or(f);
            item["sweep"]["profile"]["params"][k] = json!(v);
        }
    }
    Ok(())
}

/// One recipe part's sweep, path and end cuts for an item whose fields are
/// already set.
fn recipe_sweep(item: &Value, name: &str) -> Result<(sweep::Sweep, Vec<[f64; 3]>, Vec<cut::EndPlane>), String> {
    let points: Vec<[f64; 3]> = serde_json::from_value(item["path"]["points"].clone()).map_err(|_| format!("{name}: its path"))?;
    let mut spec = item["sweep"].clone();
    spec["path"] = json!({"points": points, "definition_space": true, "closed": item["path"]["closed"] == true});
    let sweep: sweep::Sweep = serde_json::from_value(spec).map_err(|e| format!("{name}: {e}"))?;
    let planes = planes_of(item, &points);
    Ok((sweep, points, planes))
}

fn xform_of(item: &Value) -> DMat4 {
    item["xform"]
        .as_array()
        .filter(|a| a.len() == 16)
        .map(|a| DMat4::from_cols_array(&std::array::from_fn(|i| a[i].as_f64().unwrap_or(0.))))
        .unwrap_or(DMat4::IDENTITY)
}

/// The recipe parts the template's contents give for these values: each
/// driven number evaluated first. A failure names the part.
pub(crate) fn recipe_parts(t: &presets::Preset, r: &Resolved) -> Result<Vec<RecipePart>, String> {
    let mut out = Vec::new();
    for c in t.values.get("contents").and_then(Value::as_array).into_iter().flatten() {
        if !c["sweep"].is_object() {
            continue;
        }
        let key = c["key"].as_str().unwrap_or("part").to_owned();
        let name = c["name"].as_str().map(String::from).unwrap_or_else(|| key.clone());
        if !shown(&c["when"], r).map_err(|e| format!("{name}: {e}"))? {
            continue;
        }
        let mut item = c.clone();
        for (field, e) in c["fields"].as_object().into_iter().flatten() {
            let v = r.field(e).map_err(|e| format!("{name}: {e}"))?;
            set_recipe_field(&mut item, field, v).map_err(|e| format!("{name}: {e}"))?;
        }
        let (sweep, points, planes) = recipe_sweep(&item, &name)?;
        let material = c["material"].as_str().map(|m| r.texts.get(m).cloned().unwrap_or_else(|| m.to_owned()));
        let replaces = c["replaces"].as_str().map(String::from);
        out.push(RecipePart { key, name, sweep, points, planes, xform: xform_of(&item), replaces, material });
    }
    Ok(out)
}

/// The master's children a recipe part replaces (lifted by Drive from…).
fn replaced(t: &presets::Preset) -> BTreeSet<String> {
    t.values
        .get("contents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| c["replaces"].as_str().map(str::to_owned))
        .collect()
}

/// The nodes of a copied tree whose source (same position in the source
/// tree) a recipe part replaces, by the source's uid: each is remade in
/// place, keeping its path and placement in the assembly.
fn find_replaced<'p>(copy: &Obj<'p>, source: &Obj<'p>, gone: &BTreeSet<String>, out: &mut HashMap<String, Obj<'p>>) -> PyResult<()> {
    if gone.is_empty() {
        return Ok(());
    }
    let (kids, src) = (copy.getattr("children")?, source.getattr("children")?);
    if kids.is_none() || src.is_none() {
        return Ok(());
    }
    let pairs: Vec<(Obj<'_>, Obj<'_>)> = kids.try_iter()?.zip(src.try_iter()?).map(|(a, b)| Ok((a?, b?))).collect::<PyResult<_>>()?;
    for (c, s) in pairs {
        let uid: String = s.getattr("uid")?.extract()?;
        if gone.contains(&uid) {
            out.insert(uid, c);
        } else {
            find_replaced(&c, &s, gone, out)?;
        }
    }
    Ok(())
}

/// A stretch plane resolved for these values: a point and a unit normal
/// (component frame, mm), the move (mm) and whether both sides move.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Stretch {
    pub at: DVec3,
    pub normal: DVec3,
    pub delta: f64,
    pub both: bool,
}

pub(crate) fn stretches(planes: &[Value], r: &Resolved) -> Result<Vec<Stretch>, String> {
    let mut out = Vec::new();
    for p in planes {
        let param = p["param"].as_str().ok_or("Stretch plane: missing parameter")?;
        let value = *r.numbers.get(param).ok_or_else(|| format!("Stretch plane: no parameter {param}"))?;
        let saved = p["saved"].as_f64().ok_or("Stretch plane: missing saved value")?;
        let at = p["at"].as_array().and_then(|a| Some(DVec3::new(a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?))).ok_or("Stretch plane: missing point")?;
        let normal = p["normal"].as_array().and_then(|a| Some(DVec3::new(a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?))).and_then(|n| n.try_normalize()).ok_or("Stretch plane: missing normal")?;
        if (value - saved).abs() > 1e-9 {
            out.push(Stretch { at, normal, delta: value - saved, both: p["side"] == "both" });
        }
    }
    Ok(out)
}

/// Where a point (mm) goes under the stretch planes. Points on a plane
/// (within 1 µm) stay, unless both sides move (each by half).
pub(crate) fn stretched(p: DVec3, planes: &[Stretch]) -> DVec3 {
    let mut q = p;
    for s in planes {
        let side = (p - s.at).dot(s.normal);
        if s.both {
            if side > 1e-3 {
                q += s.normal * s.delta * 0.5;
            } else if side < -1e-3 {
                q -= s.normal * s.delta * 0.5;
            }
        } else if side > 1e-3 {
            q += s.normal * s.delta;
        }
    }
    q
}

/// The key copies share a definition by: the template, its revision and
/// the resolved values (to 1 µm).
pub(crate) fn value_key(t: &presets::Preset, r: &Resolved) -> String {
    keyed(&super::template::geometry_hash(t), r)
}

pub(super) fn keyed(geometry: &str, r: &Resolved) -> String {
    let numbers: Vec<_> = r.numbers.iter().map(|(k, n)| (k, (n * 1000.).round() as i64)).collect();
    eid::derived_uid(&json!(["built:component:v2", geometry, numbers, r.texts]).to_string())
}

/// Try values (board B5): the range ends of every numeric parameter, every
/// type and every choice. Each case is `[label, failure or ""]`.
pub(crate) fn try_values(t: &presets::Preset, base_type: Option<&str>, base: &Map<String, Value>) -> Vec<(String, String)> {
    let mut cases: Vec<(String, Option<String>, Map<String, Value>)> = Vec::new();
    for d in params(t) {
        let key = d["key"].as_str().unwrap_or("").to_owned();
        let name = d["name"].as_str().unwrap_or(&key).to_owned();
        if let Some([lo, hi]) = d["limits"]["range"].as_array().and_then(|a| <[Value; 2]>::try_from(a.clone()).ok()) {
            for (v, end) in [(lo, "min"), (hi, "max")] {
                let mut m = base.clone();
                m.insert(key.clone(), v.clone());
                cases.push((format!("{name} {} ({end})", text_of(&v).unwrap_or_default()), base_type.map(String::from), m));
            }
        }
        if kind_of(&d) == "choice" {
            for c in d["choices"].as_array().into_iter().flatten() {
                let mut m = base.clone();
                m.insert(key.clone(), c.clone());
                cases.push((format!("{name} {}", text_of(c).unwrap_or_default()), base_type.map(String::from), m));
            }
        }
    }
    if let Some(table) = t.table() {
        let cols = columns(t);
        for row in &table.rows {
            // A type is tried as listed: the copy's column edits do not apply.
            let mut m = base.clone();
            for p in cols.keys() {
                m.remove(p);
            }
            cases.push((table.type_name(&t.name, row), Some(row.id.clone()), m));
        }
    }
    let mut out = Vec::new();
    for (label, ty, values) in cases {
        let result = resolve(t, ty.as_deref(), &values).and_then(|r| {
            stretches(t.values.get("stretch").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]), &r)?;
            let parts = parts(t, &r)?;
            if !r.limited.is_empty() {
                return Err(format!("{} clamped to its limits", r.limited.join(", ")));
            }
            Ok(parts.len())
        });
        out.push((label, result.err().unwrap_or_default()));
    }
    out
}

/// The model definition followed by a placed copy.
pub(super) fn template(scene: &Obj<'_>, uid: &str) -> PyResult<Option<presets::Preset>> {
    Ok(current(scene.py(), root(scene)?).and_then(|t| t.presets.get(uid).cloned()))
}

/// What each of a template copy's generated parts is, by part name, in
/// the tree's words: "Box · W × D × 40", "Repeat · {n}" (the caller counts
/// the copies), "… · Show when drawer == 'Left'".
pub(crate) fn content_labels(scene: &Obj<'_>, copy: &Obj<'_>) -> PyResult<HashMap<String, String>> {
    let mut out = HashMap::new();
    let Some(state) = copy_state(copy)? else { return Ok(out) };
    let Some(t) = template(scene, state.get("preset").and_then(Value::as_str).unwrap_or(""))? else { return Ok(out) };
    let word = |v: &Value| match v {
        Value::String(s) => s.replace(" - ", " − "),
        other => built_types::show(other),
    };
    for part in t.values.get("contents").and_then(Value::as_array).into_iter().flatten() {
        let Some(name) = part["name"].as_str() else { continue };
        let mut label = if !part["repeat"].is_null() {
            "Repeat · {n}".to_owned()
        } else if let Some(size) = part["box"]["size"].as_array() {
            format!("Box · {}", size.iter().map(word).collect::<Vec<_>>().join(" × "))
        } else if !part["sweep"].is_null() {
            "Sweep".to_owned()
        } else if super::plan_symbols::is_symbol(part) {
            super::plan_symbols::label(part)
        } else {
            "Part".to_owned()
        };
        if let Some(when) = part["when"].as_str().filter(|w| !w.trim().is_empty()) {
            label = format!("{label} · Show when {when}");
        }
        out.insert(name.to_owned(), label);
    }
    Ok(out)
}

fn checked(v: &Value) -> PyResult<presets::Preset> {
    let mut p: presets::Preset = serde_json::from_value(v.clone()).map_err(err)?;
    super::template::classify(&mut p);
    presets::migrate_symbols(&mut p);
    if p.primitive != "component" {
        return Err(err("Expected a component template"));
    }
    p.check().map_err(err)?;
    Ok(p)
}

/// The material a part asks for: the model's of that name, else a plain
/// grey one registered under that name.
fn part_material<'p>(scene: &Obj<'p>, name: &str) -> PyResult<Obj<'p>> {
    let py = scene.py();
    let mats = scene.getattr("materials")?;
    let found = mats.call_method1("get", (name,))?;
    let m = if found.is_none() {
        let kw = PyDict::new(py);
        kw.set_item("opacity", py.None())?;
        let m = py.import("built_core.materials")?.call_method("Material", (name, (0.78, 0.76, 0.72)), Some(&kw))?;
        mats.set_item(name, &m)?;
        m
    } else {
        found
    };
    m.call_method0("face_attrs")
}

fn new_group<'p>(py: Python<'p>, name: &str) -> PyResult<Obj<'p>> {
    let kw = PyDict::new(py);
    kw.set_item("name", name)?;
    py.import("built_core.group")?.call_method("Group", (), Some(&kw))
}

fn box_group<'p>(scene: &Obj<'p>, part: &Part) -> PyResult<Obj<'p>> {
    let py = scene.py();
    let g = new_group(py, &part.name)?;
    g.setattr("xform",crate::math::Matrix4::from(DMat4::IDENTITY))?;
    let mesh = g.getattr("mesh")?;
    let lo = DVec3::from_array(part.min) / 1000.;
    let s = DVec3::from_array(part.size) / 1000.;
    let points: Vec<DVec3> = (0..8)
        .map(|i| lo + DVec3::new(if i & 1 != 0 { s.x } else { 0. }, if i & 2 != 0 { s.y } else { 0. }, if i & 4 != 0 { s.z } else { 0. }))
        .collect();
    for face in [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]] {
        mesh.call_method1("add_face", (crate::file_model::verts(py, &face.map(|i| points[i]))?,))?;
    }
    g.setattr("component", false)?;
    if let Some(m) = &part.material {
        g.setattr("material", part_material(scene, m)?)?;
    }
    mark_part(&g, &part.key)?;
    Ok(g)
}

/// A part's group says which template part it is (`ext["built.part"]`), so
/// a plan symbol can leave out the lines of the parts it hides.
fn mark_part(g: &Obj<'_>, key: &str) -> PyResult<()> {
    let py = g.py();
    let ext = g.getattr("ext")?;
    let ext = if ext.is_none() { PyDict::new(py).into_any() } else { ext.call_method0("copy")? };
    ext.set_item(super::plan_symbols::PART_EXT, key)?;
    g.setattr("ext", ext)
}

/// Move a mesh's vertices under the stretch planes; `to_local` maps the
/// component frame (m) into the mesh's own.
fn stretch_mesh(mesh: &Obj<'_>, planes: &[Stretch], to_local: DMat4) -> PyResult<()> {
    let from_local = to_local.inverse();
    let store = mesh.getattr("_store")?.cast_into::<crate::store::py::PyMeshStore>()?;
    let mut store = store.try_borrow_mut()?;
    let mut moved_any = false;
    for slot in store.inner.live_slots(crate::store::keys::Kind::Vertex) {
        let local = DVec3::from(*store.inner.state.vpos.get(slot as usize));
        let world = from_local.transform_point3(local) * 1000.;
        let moved = stretched(world, planes);
        if moved.distance(world) > 1e-6 {
            let delta = to_local.transform_vector3((moved - world) / 1000.);
            store.inner.move_vertex(slot, delta.to_array());
            moved_any = true;
        }
    }
    drop(store);
    if moved_any {
        mesh.call_method0("_bump")?;
    }
    Ok(())
}

fn matrix_of(g: &Obj<'_>) -> PyResult<DMat4> {
    let x = g.getattr("xform")?;
    if x.is_none() {
        return Ok(DMat4::IDENTITY);
    }
    crate::math::mat(&x)
}

/// A tree's extent (m): its meshes and children, mapped by `to` from its
/// own frame. None when it holds no vertex.
pub(crate) fn extent(g: &Obj<'_>, to: DMat4) -> PyResult<Option<(DVec3, DVec3)>> {
    let mut out: Option<(DVec3, DVec3)> = None;
    let mut add = |p: DVec3| {
        out = Some(match out {
            Some((lo, hi)) => (lo.min(p), hi.max(p)),
            None => (p, p),
        });
    };
    let mesh = g.getattr("mesh")?;
    if !mesh.is_none() {
        let store = mesh.getattr("_store")?.cast_into::<crate::store::py::PyMeshStore>()?;
        let store = store.try_borrow()?;
        for slot in store.inner.live_slots(crate::store::keys::Kind::Vertex) {
            add(to.transform_point3(DVec3::from(*store.inner.state.vpos.get(slot as usize))));
        }
    }
    let kids = g.getattr("children")?;
    if !kids.is_none() {
        for c in kids.try_iter()? {
            let c = c?;
            if c.getattr("hidden")?.is_truthy()? {
                continue;
            }
            if let Some((lo, hi)) = extent(&c, to * matrix_of(&c)?)? {
                add(lo);
                add(hi);
            }
        }
    }
    Ok(out)
}

/// Stretch a copied definition tree in place: each node gets its own mesh
/// (`make_unique`) only when a plane crosses it; whole children beyond a
/// plane move by their transform and stay shared.
pub(super) fn stretch_tree(g: &Obj<'_>, planes: &[Stretch], to_local: DMat4) -> PyResult<()> {
    let mesh = g.getattr("mesh")?;
    if mesh.getattr("vertices")?.len()? > 0 {
        stretch_mesh(&mesh, planes, to_local)?;
    }
    let kids = g.getattr("children")?;
    if kids.is_none() {
        return Ok(());
    }
    for child in kids.try_iter()? {
        let child = child?;
        let m = matrix_of(&child)?;
        let child_local = m.inverse() * to_local;
        // The child's extent in the component frame: a whole child on one
        // side of every plane just moves.
        let Some((lo, hi)) = extent(&child, to_local.inverse() * m)? else { continue };
        let corners: Vec<DVec3> = (0..8)
            .map(|i| DVec3::new(if i & 1 != 0 { hi.x } else { lo.x }, if i & 2 != 0 { hi.y } else { lo.y }, if i & 4 != 0 { hi.z } else { lo.z }) * 1000.)
            .collect();
        let moves: Vec<DVec3> = corners.iter().map(|c| stretched(*c, planes) - *c).collect();
        let rigid = moves.iter().all(|d| d.distance(moves[0]) < 1e-6);
        if rigid {
            if moves[0].length() > 1e-6 {
                let shift = to_local.transform_vector3(moves[0] / 1000.);
                let moved = DMat4::from_translation(shift) * m;
                child.setattr("xform", crate::math::Matrix4::from(moved))?;
            }
        } else {
            child.call_method0("make_unique")?;
            stretch_tree(&child, planes, child_local)?;
        }
    }
    Ok(())
}

/// Run a recipe part: its sweep along its path, trimmed by its end cuts.
fn recipe_mesh<'p>(py: Python<'p>, p: &RecipePart) -> PyResult<Obj<'p>> {
    let mesh = py.import("built_core.mesh")?.call_method0("Mesh")?;
    {
        let store = mesh.getattr("_store")?.cast_into::<crate::store::py::PyMeshStore>()?;
        let mut s = store.try_borrow_mut()?;
        sweep::generate(&mut s.inner, &p.sweep, &p.points, &p.planes).map_err(|e| err(format!("{}: {e}", p.name)))?;
    }
    Ok(mesh)
}

/// Build the definition a copy shows: the master geometry stretched, then
/// the parts. Returns a detached group to share into copies.
pub(crate) fn build<'p>(scene: &Obj<'p>, t: &presets::Preset, r: &Resolved) -> PyResult<Obj<'p>> {
    build_with_master(scene,t,r,None)
}

pub(super) fn build_with_master<'p>(scene:&Obj<'p>,t:&presets::Preset,r:&Resolved,working_master:Option<&Obj<'p>>) -> PyResult<Obj<'p>> {
    let py = scene.py();
    let planes = stretches(t.values.get("stretch").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]), r).map_err(err)?;
    let parts = parts(t, r).map_err(err)?;
    let def = new_group(py, &t.name)?;
    def.setattr("xform", crate::math::Matrix4::from(DMat4::IDENTITY))?;
    let children = pyo3::types::PyList::empty(py);
    let mut in_place: HashMap<String, Obj<'p>> = HashMap::new();
    if t.values.get("master").and_then(Value::as_str).is_some() {
        let source = match working_master {
            Some(m) => Some(m.clone()),
            None => master_of(scene,t)?,
        };
        let Some(source) = source else {
            return Err(err(format!("{}: its drawn geometry is missing", t.name)));
        };
        let copy = py.import("built_core.group")?.getattr("copy_group")?.call1((&source, py.None(), true, py.None(), true))?;
        copy.setattr("xform", crate::math::Matrix4::from(DMat4::IDENTITY))?;
        copy.setattr("component", false)?;
        if planes.iter().any(|plane| plane.delta.abs() > 1e-6) {
            copy.call_method0("make_unique")?;
            stretch_tree(&copy, &planes, DMat4::IDENTITY)?;
        }
        // Making the stretched mesh unique can replace child placements.
        // Match driven parts against the children the final preview owns.
        find_replaced(&copy, &source, &replaced(t), &mut in_place)?;
        // Its own top-level children come up one level: the copy is the body.
        children.append(copy)?;
    }
    for p in &parts {
        children.append(box_group(scene, p)?)?;
    }
    // Recipe parts: their driven numbers are this value set's; the recipe
    // runs here, once for every copy that shares this definition.
    for p in recipe_parts(t, r).map_err(err)? {
        let mesh = recipe_mesh(py, &p)?;
        // A part of the master is remade where it was drawn: its parent
        // assemblies and its own placement stay (a rail in a cassette
        // moved up keeps its height); a part of the template's own goes
        // at the definition's root, in its placement there.
        if let Some(node) = p.replaces.as_ref().and_then(|u| in_place.get(u)) {
            node.setattr("mesh", mesh)?;
            let ext = node.getattr("ext")?;
            if !ext.is_none() {
                let ext = ext.call_method0("copy")?;
                for k in ["built.live", EXT_RECIPE] {
                    ext.call_method1("pop", (k, py.None()))?;
                }
                node.setattr("ext", ext)?;
            }
            if let Some(m) = &p.material {
                node.setattr("material", part_material(scene, m)?)?;
            }
            continue;
        }
        let g = new_group(py, &p.name)?;
        g.setattr("mesh", mesh)?;
        g.setattr("xform", crate::math::Matrix4::from(p.xform))?;
        g.setattr("component", false)?;
        if let Some(m) = &p.material {
            g.setattr("material", part_material(scene, m)?)?;
        }
        mark_part(&g, &p.key)?;
        children.append(g)?;
    }
    def.call_method1("adopt", (children,))?;
    def.setattr("component", true)?;
    Ok(def)
}

pub(super) fn copy_state(g: &Obj<'_>) -> PyResult<Option<Map<String, Value>>> {
    let ext = g.getattr("ext")?;
    if ext.is_none() {
        return Ok(None);
    }
    let v = ext.call_method1("get", (EXT_COMPONENT,))?;
    if v.is_none() {
        return Ok(None);
    }
    Ok(super::json::<Value>(&v)?.as_object().cloned())
}

/// The record a copy writes: its class from the template, its type's name
/// and IFC type, and the mapped values (`ifc.map`, decision 6) written as
/// properties. Mapping data, not code, says where a parameter goes.
fn record_values(t: &presets::Preset, type_id: Option<&str>, r: &Resolved) -> (Value, Value) {
    // The type object carries the type's listed values; the occurrence its own.
    let listed = resolve(t, type_id, &Map::new()).unwrap_or_else(|_| r.clone());
    let mut type_psets: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
    let mut occ_psets: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
    let mut type_attrs = Map::new();
    let mut occ_attrs = Map::new();
    let cols = columns(t);
    for m in t.values.get("ifc").and_then(|v| v["map"].as_array()).into_iter().flatten() {
        let Some(from) = m["from"].as_str() else { continue };
        let Some(to) = m["to"].as_str() else { continue };
        let on_type = match m["on"].as_str() {
            Some("type") => true,
            Some("occurrence") => false,
            _ => cols.contains_key(from),
        };
        let source = if on_type { &listed } else { r };
        let raw = source.numbers.get(from).map(|n| json!(n)).or_else(|| source.texts.get(from).map(|s| json!(s)));
        let Some(mut value) = raw else { continue };
        if let Some(s) = text_of(&value).and_then(|s| m["values"].get(&s)) {
            value = s.clone();
        }
        if let (Some(n), true) = (value.as_f64(), m["unit"] == "m") {
            value = json!(n / 1000.);
        }
        match to.split_once('.') {
            Some((pset, prop)) => {
                let target = if on_type { &mut type_psets } else { &mut occ_psets };
                target.entry(pset.to_owned()).or_default().insert(prop.to_owned(), value);
            }
            None => {
                let target = if on_type { &mut type_attrs } else { &mut occ_attrs };
                target.insert(to.to_owned(), value);
            }
        }
    }
    // Unmapped values stay readable in the component's own set.
    let mut own = Map::new();
    for (k, v) in &r.numbers {
        own.insert(k.clone(), json!(v));
    }
    for (k, v) in &r.texts {
        own.insert(k.clone(), json!(v));
    }
    occ_psets.entry("Built_Parameters".into()).or_default().extend(own);
    let ty = json!({"psets": type_psets, "attributes": type_attrs, "type": type_id});
    let occ = json!({"psets": occ_psets, "attributes": occ_attrs});
    (ty, occ)
}

/// The registry type key a copy's record names: one per component type
/// used (IFC: one type object each), or the template for a copy without
/// a type.
fn type_key(t: &presets::Preset, type_id: Option<&str>) -> String {
    match type_id {
        Some(id) => format!("component:{}:{id}", t.uid),
        None => format!("component:{}", t.uid),
    }
}

/// Write one copy's record: class, type, mapped occurrence values; the
/// registry type for its component type. What the template gives replaces
/// what `prev` (the template the copy followed) gave: its record fields
/// (class, predefined type) unless the person changed them, and every
/// property and attribute its mapping wrote; what the person set stays.
fn write_record(py: Python<'_>, t: &presets::Preset, prev: Option<&presets::Preset>, type_id: Option<&str>, r: &Resolved, old: &Obj<'_>, registry: &Obj<'_>) -> PyResult<Py<PyAny>> {
    let record = if old.is_none() { PyDict::new(py) } else { old.cast::<PyDict>()?.copy()? };
    // Its own sets, never the old record's (undo keeps that one).
    for k in ["psets", "attributes"] {
        if let Some(v) = record.get_item(k)?.filter(|v| !v.is_none()) {
            record.set_item(k, py.import("copy")?.call_method1("deepcopy", (v,))?)?;
        }
    }
    let (ty, occ) = record_values(t, type_id, r);
    let given = |p: &presets::Preset, k: &str| p.record.get(k).filter(|v| !v.is_null()).cloned();
    let mut keys: BTreeSet<String> = t.record.keys().cloned().collect();
    keys.extend(prev.into_iter().flat_map(|p| p.record.keys().cloned()));
    for k in keys.iter().filter(|k| !matches!(k.as_str(), "type" | "psets" | "attributes")) {
        let now = record.get_item(k)?.filter(|v| !v.is_none()).map(|v| super::json::<Value>(&v)).transpose()?;
        let was_given = prev.and_then(|p| given(p, k));
        let replace = match &now {
            None => true,
            Some(v) => was_given.as_ref() == Some(v),
        };
        if replace {
            match given(t, k) {
                Some(v) => record.set_item(k, super::to_py(py, &v)?)?,
                None => {
                    record.del_item(k).ok();
                }
            }
        }
    }
    // What the previous template's mapping wrote goes (it is not this one's).
    if let Some(p) = prev.filter(|p| p.uid != t.uid || p.rev != t.rev) {
        let psets = record.get_item("psets")?.filter(|v| !v.is_none());
        let attrs = record.get_item("attributes")?.filter(|v| !v.is_none());
        for m in p.values.get("ifc").and_then(|v| v["map"].as_array()).into_iter().flatten() {
            let Some(to) = m["to"].as_str() else { continue };
            match to.split_once('.') {
                Some((pset, prop)) => {
                    if let Some(ps) = &psets {
                        if let Some(set) = ps.get_item(pset).ok().filter(|v| !v.is_none()) {
                            let set = set.cast_into::<PyDict>()?.copy()?;
                            set.del_item(prop).ok();
                            if set.is_empty() { ps.del_item(pset).ok(); } else { ps.set_item(pset, set)?; }
                        }
                    }
                }
                None => {
                    if let Some(a) = &attrs {
                        a.del_item(to).ok();
                    }
                }
            }
        }
    }
    let key = type_key(t, type_id);
    let types = registry.call_method1("setdefault", ("types", PyDict::new(py)))?;
    let table = t.table();
    let name = match (type_id, &table) {
        (Some(id), Some(tb)) => tb.find(id).map(|(_, row)| tb.type_name(&t.name, row)).unwrap_or_else(|| t.name.clone()),
        _ => t.name.clone(),
    };
    let class = record.get_item("class")?.map(|c| c.extract::<String>()).transpose()?.or_else(|| t.record.get("class").and_then(Value::as_str).map(String::from)).unwrap_or_else(|| "IfcBuildingElementProxy".into());
    let entry = json!({"name": name, "ifc_class": class, "psets": ty["psets"], "attributes": ty["attributes"], "component": t.uid});
    types.set_item(&key, super::to_py(py, &entry)?)?;
    record.set_item("type", &key)?;
    let psets = match record.get_item("psets")? {
        Some(p) if !p.is_none() => p.cast::<PyDict>()?.copy()?,
        _ => PyDict::new(py),
    };
    for (pset, props) in occ["psets"].as_object().into_iter().flatten() {
        let mine = match psets.get_item(pset)? {
            Some(p) if !p.is_none() => p.cast::<PyDict>()?.copy()?,
            _ => PyDict::new(py),
        };
        if pset == "Built_Parameters" {
            mine.clear();
        }
        for (k, v) in props.as_object().into_iter().flatten() {
            mine.set_item(k, super::to_py(py, v)?)?;
        }
        psets.set_item(pset, mine)?;
    }
    record.set_item("psets", psets)?;
    let attrs = record.call_method1("setdefault", ("attributes", PyDict::new(py)))?;
    for (k, v) in occ["attributes"].as_object().into_iter().flatten() {
        attrs.set_item(k, super::to_py(py, v)?)?;
    }
    Ok(record.into_any().unbind())
}

/// A hosted copy's opening follows its new size: the link's outline is
/// re-read from the definition and the wall re-cut in the same step;
/// `force` re-cuts whatever changed (another item: its detail, its
/// symbol, its recess depth).
fn rehost(scene: &Obj<'_>, g: &Obj<'_>, force: bool) -> PyResult<()> {
    let ext = g.getattr("ext")?;
    if ext.is_none() {
        return Ok(());
    }
    let Some(host) = ext.call_method1("get", ("wall_host",))?.extract::<Option<Bound<'_, PyDict>>>()? else { return Ok(()) };
    let Some(old) = host.get_item("profile")?.and_then(|p| p.extract::<[[f64; 3]; 4]>().ok()) else { return Ok(()) };
    let Some((lo, hi)) = extent(g, DMat4::IDENTITY)? else { return Ok(()) };
    let [w, h] = crate::hosted_openings::aperture_size(g, [hi.x - lo.x, hi.z - lo.z])?;
    // The opening stays in its plane, centred on the copy, from its base.
    let cx = (lo.x + hi.x) / 2.;
    let dir = if old[1][0] >= old[0][0] { 1. } else { -1. };
    let y = old[0][1];
    let z0 = lo.z;
    let profile = [
        [cx - dir * w / 2., y, z0],
        [cx + dir * w / 2., y, z0],
        [cx + dir * w / 2., y, z0 + h],
        [cx - dir * w / 2., y, z0 + h],
    ];
    if !force && old.iter().zip(profile.iter()).all(|(a, b)| DVec3::from(*a).distance(DVec3::from(*b)) < 1e-7) {
        return Ok(());
    }
    let link = host.copy()?;
    link.set_item("profile", profile)?;
    let ext = ext.call_method0("copy")?;
    ext.set_item("wall_host", link)?;
    g.setattr("ext", ext)?;
    crate::hosted_openings::place(scene, g)
}

/// What a hosted copy's cut does in the step.
#[derive(Clone, Copy, PartialEq)]
enum Rehost {
    /// Follows its new size (re-cut when its outline changed).
    Follow,
    /// Re-placed whatever changed: another item's detail, symbol and size.
    Replace,
    /// No hosted role any more: its cut is mended, its link goes.
    Detach,
}

/// One copy's change, computed before the step runs.
struct Change<'p> {
    group: Obj<'p>,
    source: Obj<'p>,
    /// The copy's whole `ext` after the step.
    ext: Py<PyAny>,
    record: Py<PyAny>,
    /// A new name when the copy was still named after its old type.
    name: Option<String>,
    host: Rehost,
}

/// A type's display name ("Door single leaf 900 × 2100"), or the template's.
fn type_label(t: &presets::Preset, type_id: Option<&str>) -> String {
    match (type_id, t.table()) {
        (Some(id), Some(tb)) => tb.find(id).map(|(_, row)| tb.type_name(&t.name, row)).unwrap_or_else(|| t.name.clone()),
        _ => t.name.clone(),
    }
}

/// A copy's `ext` with its component state replaced.
fn with_state(py: Python<'_>, g: &Obj<'_>, state: &Value) -> PyResult<Py<PyAny>> {
    let ext = g.getattr("ext")?;
    let ext = if ext.is_none() { PyDict::new(py).into_any() } else { ext.call_method0("copy")? };
    ext.set_item(EXT_COMPONENT, super::to_py(py, state)?)?;
    Ok(ext.unbind())
}

/// The copies to change and what they become.
fn plan<'p>(
    scene: &Obj<'p>,
    groups: &[Obj<'p>],
    t: &presets::Preset,
    prev: Option<&presets::Preset>,
    set_type: Option<Option<String>>,
    values: &Map<String, Value>,
    keep: bool,
    registry: &Obj<'p>,
    master: Option<&Obj<'p>>,
    freeze_invalid: bool,
) -> PyResult<Vec<Change<'p>>> {
    let py = scene.py();
    if groups.is_empty() {
        return Ok(Vec::new());
    }
    let mut built: HashMap<String, Obj<'p>> = HashMap::new();
    for g in py
        .import("built_core")?
        .call_method1("purge_iter_groups", (scene.getattr("groups")?,))?
        .try_iter()?
    {
        let g = g?;
        if let Some(state) = g.getattr("ext")?.get_item(EXT_COMPONENT).ok() {
            if let Some(k) = state
                .get_item("key")
                .ok()
                .and_then(|v| v.extract::<String>().ok())
            {
                built.entry(k).or_insert(g);
            }
        }
    }
    let cols = columns(t);
    let compiled = super::template::Compiled::new(t).map_err(err)?;
    let table = t.table();
    let mut resolved = HashMap::new();
    let mut records: HashMap<(Option<String>, String), (Obj<'p>, Py<PyAny>)> = HashMap::new();
    let mut out = Vec::with_capacity(groups.len());
    for g in groups {
        let old_ext = g.getattr("ext")?;
        let old_state = old_ext.get_item(EXT_COMPONENT).ok();
        let old_type = old_state
            .as_ref()
            .and_then(|s| s.get_item("type").ok())
            .filter(|id| !id.is_none())
            .map(|id| id.extract::<String>())
            .transpose()?;
        let mut own: Map<String, Value> =
            match old_state.as_ref().and_then(|s| s.get_item("values").ok()) {
                Some(values) if values.is_truthy()? => super::json(&values)?,
                _ => Map::new(),
            };
        let type_id = match &set_type {
            Some(id) => {
                // Another type: the columns come from it unless the copy
                // keeps its edits (asked once, board C4).
                if !keep {
                    for p in cols.keys() {
                        own.remove(p);
                    }
                }
                id.clone()
            }
            None => old_type.clone(),
        };
        for (k, v) in values {
            if v.is_null() {
                own.remove(k);
            } else {
                own.insert(k.clone(), v.clone());
            }
        }
        let listed = type_id
            .as_deref()
            .and_then(|id| table.as_ref()?.find(id).map(|(_, row)| row));
        let inputs = (type_id.clone(), serde_json::to_string(&own).map_err(err)?);
        if !resolved.contains_key(&inputs) {
            let evaluated = if let Some(draft) = listed.and_then(|row| row.draft.as_ref()) {
                Err(draft.reason.clone())
            } else if freeze_invalid {
                compiled.evaluate(t, type_id.as_deref(), &own)
            } else {
                compiled.resolve(t, type_id.as_deref(), &own).and_then(|r| {
                    compiled.checks(&r)?;
                    Ok(r)
                })
            };
            resolved.insert(inputs.clone(), evaluated);
        }
        let result = resolved[&inputs].as_ref();
        let r = match result {
            Ok(r) => r,
            Err(reason) if freeze_invalid => {
                let mut state: Map<String, Value> = old_state
                    .as_ref()
                    .map(super::json)
                    .transpose()?
                    .unwrap_or_default();
                state.insert("rev".into(), json!(t.rev));
                state.insert("outside".into(), json!(reason));
                let ext = with_state(py, g, &Value::Object(state))?;
                out.push(Change {
                    group: g.clone(),
                    source: g.clone(),
                    ext,
                    record: g.getattr("ifc")?.unbind(),
                    name: None,
                    host: Rehost::Follow,
                });
                continue;
            }
            Err(reason) => return Err(err(reason)),
        };
        for (p, c) in &cols {
            if let (Some(row), Some(v)) = (&listed, own.get(p)) {
                if row.values.get(c).is_some_and(|l| {
                    built_types::number_of(l)
                        .zip(built_types::number_of(v))
                        .map_or(text_of(l) == text_of(v), |(a, b)| (a - b).abs() < 1e-9)
                }) {
                    own.remove(p);
                }
            }
        }
        let key = keyed(&compiled.geometry, &r);
        let source = match built.get(&key) {
            Some(s) => s.clone(),
            None => {
                let d = build_with_master(scene, t, &r, master)?;
                built.insert(key.clone(), d.clone());
                d
            }
        };
        let state = PyDict::new(py);
        if let Some(old) = &old_state {
            if old.get_item("preset").is_ok_and(|uid| uid.eq(&t.uid).unwrap_or(false)) {
                if let Ok(reference) = old.get_item("linked_template") {
                    let reference = reference.call_method0("copy")?;
                    reference.set_item("type_key", &type_id)?;
                    state.set_item("linked_template", reference)?;
                    state.set_item("source_name", &t.name)?;
                    state.set_item("source_stamp", linked_stamp(&t))?;
                    state.set_item("source_type_name", type_label(t, type_id.as_deref()))?;
                }
            }
        }
        state.set_item("preset", &t.uid)?;
        state.set_item("rev", t.rev)?;
        state.set_item("type", &type_id)?;
        state.set_item("key", &key)?;
        if own.is_empty() {
            state.set_item("values", PyDict::new(py))?;
        } else {
            state.set_item("values", super::to_py(py, &own)?)?;
        }
        let previous_record = g.getattr("ifc")?;
        let cache_key = (type_id.clone(), key.clone());
        let record = match records.get(&cache_key) {
            Some((previous, updated)) if previous.eq(&previous_record)? => {
                // DocAttr snapshots assigned records into each placement.
                updated.clone_ref(py)
            }
            _ => {
                let updated = write_record(
                    py,
                    t,
                    prev,
                    type_id.as_deref(),
                    r,
                    &previous_record,
                    registry,
                )?;
                records.insert(cache_key, (previous_record, updated.clone_ref(py)));
                updated
            }
        };
        let old_type = old_type.as_deref();
        let current: Option<String> = g.getattr("name")?.extract().ok().flatten();
        let linked_label = old_state.as_ref().and_then(|s| s.get_item("source_type_name").ok()).and_then(|s| s.extract::<String>().ok());
        let name = if linked_label.is_some() && linked_label == current {
            Some(type_label(t, type_id.as_deref()))
        } else { (old_type != type_id.as_deref()
            && current.as_deref() == Some(type_label(t, old_type).as_str()))
        .then(|| type_label(t, type_id.as_deref())) };
        let ext = if old_ext.is_none() {
            PyDict::new(py).into_any()
        } else {
            old_ext.call_method0("copy")?
        };
        ext.set_item(EXT_COMPONENT, state)?;
        set_host_role(py, &ext, t)?;
        out.push(Change {
            group: g.clone(),
            source,
            ext: ext.unbind(),
            record,
            name,
            host: Rehost::Follow,
        });
    }
    Ok(out)
}

/// A copy's `host_role` follows its template's `values.roles.host` (set,
/// changed or removed with the template).
fn set_host_role(py: Python<'_>, ext: &Obj<'_>, t: &presets::Preset) -> PyResult<()> {
    match t.values.get("roles").and_then(|r| r.get("host")).and_then(crate::hosted_openings::HostRole::from_json) {
        Some(role) => ext.set_item("host_role", super::to_py(py, &role.to_json())?),
        None => ext.call_method1("pop", ("host_role", py.None())).map(|_| ()),
    }
}

fn replace_flat_parts(group: &Obj<'_>, source: &Obj<'_>) -> PyResult<bool> {
    let kids = group.getattr("children")?;
    let defs = source.getattr("children")?;
    if kids.len()? != defs.len()? {
        return Ok(false);
    }
    let pairs = kids
        .try_iter()?
        .zip(defs.try_iter()?)
        .map(|(a, b)| Ok((a?, b?)))
        .collect::<PyResult<Vec<_>>>()?;
    for (kid, def) in &pairs {
        if kid.getattr("children")?.is_truthy()?
            || def.getattr("children")?.is_truthy()?
            || !kid.getattr("name")?.eq(def.getattr("name")?)?
            || kid.getattr("ifc")?.is_truthy()?
            || kid.getattr("ext")?.is_truthy()?
            || def.getattr("ifc")?.is_truthy()?
            || def.getattr("ext")?.is_truthy()?
        {
            return Ok(false);
        }
    }
    for (kid, def) in pairs {
        kid.setattr("definition", def.getattr("definition")?)?;
        let xf = def.getattr("xform")?;
        let old = kid.getattr("xform")?;
        if old.is_none() != xf.is_none()
            || (!xf.is_none() && crate::math::mat(&old)? != crate::math::mat(&xf)?)
        {
            kid.setattr("xform", xf)?;
        }
        let material = def.getattr("material")?;
        if !kid.getattr("material")?.eq(&material)? {
            kid.setattr("material", material)?;
        }
    }
    Ok(true)
}

/// Apply planned changes inside a History step.
#[pyclass(frozen, dict, name = "ComponentCommand")]
struct ComponentStep;

#[pymethods]
#[allow(non_upper_case_globals)]
impl ComponentStep {
    #[classattr]
    const doc_undo: bool = true;
    #[classattr]
    const history_name: &'static str = "Component";
    fn bind_transaction(slf: &Bound<'_, Self>, txn: &Obj<'_>) -> PyResult<()> {
        slf.as_any().setattr("_doc_txn", txn)
    }
    fn doc_after(_slf: &Bound<'_, Self>, scene: &Obj<'_>, _phase: &str) -> PyResult<()> {
        scene.setattr("version", scene.getattr("version")?.add(1)?)
    }
    #[pyo3(name = "do")]
    fn apply(slf: &Bound<'_, Self>, scene: &Obj<'_>) -> PyResult<()> {
        let py = scene.py();
        let me = slf.as_any();
        if let Some(row) = me.getattr_opt("_template")? {
            super::template::store(scene, super::json(&row)?)?;
        }
        let groups = me.getattr("_groups")?;
        let sources = me.getattr("_sources")?;
        let exts = me.getattr("_exts")?;
        let names = me.getattr("_names")?;
        let records = me.getattr("_records")?;
        let hosts: Vec<u8> = me
            .getattr("_hosts")
            .and_then(|h| h.extract())
            .unwrap_or_default();
        let copy = py.import("built_core.group")?.getattr("copy_group")?;
        let kw = PyDict::new(py);
        kw.set_item("_in_definition", true)?;
        let flat = me
            .getattr_opt("_flat")?
            .is_some_and(|v| v.is_truthy().unwrap_or(false));
        for i in 0..groups.len()? {
            let g = groups.get_item(i)?;
            let src = sources.get_item(i)?;
            if !g.getattr("mesh")?.is(&src.getattr("mesh")?) {
                g.setattr("definition", src.getattr("definition")?)?;
                if !flat || !replace_flat_parts(&g, &src)? {
                    let kids = pyo3::types::PyList::empty(py);
                    let original = src.getattr("children")?;
                    if original.is_truthy()? {
                        for c in original.try_iter()? {
                            kids.append(copy.call((c?,), Some(&kw))?)?;
                        }
                    }
                    g.setattr("children", kids)?;
                }
            }
            let ext = exts.get_item(i)?;
            g.setattr("ext", &ext)?;
            let name = names.get_item(i)?;
            if !name.is_none() {
                g.setattr("name", name)?;
            }
            g.setattr("ifc", records.get_item(i)?)?;
            match hosts.get(i).copied().unwrap_or(0) {
                1 => rehost(scene, &g, true)?,
                2 => {
                    // No hosted role any more: the cut is mended, the link goes.
                    crate::hosted_openings::detach(scene, &g)?;
                    let ext = g.getattr("ext")?.call_method0("copy")?;
                    ext.call_method1("pop", ("wall_host", py.None()))?;
                    ext.call_method1("pop", ("junction", py.None()))?;
                    ext.call_method1("pop", ("junction_picked", py.None()))?;
                    g.setattr("ext", ext)?;
                }
                _ if ext.contains("wall_host")? => rehost(scene, &g, false)?,
                _ => {}
            }
        }
        Ok(())
    }
}

fn placement<'p>(scene: &Obj<'p>, p: Obj<'p>) -> PyResult<Obj<'p>> {
    if p.hasattr("uid")? { return Ok(p); }
    let uid = p.extract::<String>()?;
    let g = scene.call_method1("resolve_occurrence", (vec![&uid],))?;
    if g.is_none() {
        if let Some(t) = current(scene.py(), root(scene)?) {
            if let Some(g) = group(scene.py(), &t, &uid) { return Ok(g); }
            if let Some(row) = t.rows.values().find(|r| r.manual.contains_key(&uid)) {
                return Err(err(format!("Repeat {} no longer makes this copy", row.uid)));
            }
        }
    }
    Ok(g)
}

/// Keep the selected type separate from its parameter values on a placement.
fn overlay_values(state: &mut Map<String, Value>, patch: &Map<String, Value>) {
    let mut values = state.get("values").and_then(Value::as_object).cloned().unwrap_or_default();
    for (key, value) in patch {
        if key == "type" {
            state.insert(key.clone(), value.clone());
        } else {
            values.insert(key.clone(), value.clone());
        }
    }
    state.insert("values".into(), Value::Object(values));
}

pub(super) fn repeat_variant<'p>(scene: &Obj<'p>, source: &Obj<'p>, edit: &driven::Manual) -> PyResult<Obj<'p>> {
    let mut state = copy_state(source)?.ok_or_else(|| err("The Repeat source has no component values"))?;
    overlay_values(&mut state, &edit.values);
    let preset = state["preset"].as_str().unwrap_or_default();
    let t = template(scene, preset)?.ok_or_else(|| err("The Repeat source template is missing"))?;
    let ty = state["type"].as_str();
    let values = &state["values"];
    let variant = component_copy(scene, &super::to_py(scene.py(), &t)?, ty.map(String::from), Some(&super::to_py(scene.py(), &values)?))?;
    let component = variant.getattr("ext")?.get_item(EXT_COMPONENT)?;
    component.del_item("template")?;
    component.del_item("registry_types")?;
    if component.get_item("key")?.eq(state["key"].as_str().unwrap_or(""))? {
        variant.setattr("mesh", source.getattr("mesh")?)?;

    }
    Ok(variant)
}

pub(super) fn groups_of<'p>(history: &Obj<'p>, placements: &Obj<'p>) -> PyResult<Vec<Obj<'p>>> {
    let py = history.py();
    let scene = history.getattr("scene")?;
    let mut out = Vec::new();
    for p in placements.try_iter()? {
        let p = p?;
        let g = placement(&scene, p)?;
        if g.is_none() {
            return Err(err("Unknown placement"));
        }
        if crate::model::links::linked_ancestor(&g)?.is_some() {
            return Err(err("Edit this component in its source document"));
        }
        out.push(g);
    }
    let _ = py;
    Ok(out)
}

fn run_step<'p>(
    history: &Obj<'p>,
    changes: Vec<Change<'p>>,
    registry: &Obj<'p>,
    template: Option<&presets::Preset>,
    master: Option<&Obj<'p>>,
) -> PyResult<Bound<'p, PyDict>> {
    let cmd = change_command(history.py(), changes, registry, template, master)?;
    crate::protocol::execute(history, &cmd)
}

fn change_command<'p>(
    py: Python<'p>, changes: Vec<Change<'p>>, registry: &Obj<'p>,
    template: Option<&presets::Preset>, master: Option<&Obj<'p>>,
) -> PyResult<Obj<'p>> {
    let step = Bound::new(py, ComponentStep)?;
    let s = step.as_any();
    if let Some(t) = template {
        s.setattr("_template", super::to_py(py, t)?)?;
        let flat = !t.values.contains_key("master")
            && t.values
                .get("contents")
                .and_then(Value::as_array)
                .is_some_and(|parts| parts.iter().all(|p| p["box"].is_object()));
        s.setattr("_flat", flat)?;
    }
    s.setattr(
        "_groups",
        pyo3::types::PyList::new(py, changes.iter().map(|c| c.group.clone()))?,
    )?;
    s.setattr(
        "_sources",
        pyo3::types::PyList::new(py, changes.iter().map(|c| c.source.clone()))?,
    )?;
    s.setattr(
        "_exts",
        pyo3::types::PyList::new(py, changes.iter().map(|c| c.ext.bind(py).clone()))?,
    )?;
    s.setattr(
        "_names",
        pyo3::types::PyList::new(py, changes.iter().map(|c| c.name.clone()))?,
    )?;
    s.setattr(
        "_records",
        pyo3::types::PyList::new(py, changes.iter().map(|c| c.record.bind(py).clone()))?,
    )?;
    s.setattr(
        "_hosts",
        changes
            .iter()
            .map(|c| match c.host {
                Rehost::Follow => 0u8,
                Rehost::Replace => 1,
                Rehost::Detach => 2,
            })
            .collect::<Vec<u8>>(),
    )?;
    let api = py.import("built_core.history")?;
    let mut steps = Vec::new();
    if let Some(m) = master {
        steps.push(api.call_method1("AddKeptComponentsCommand", (vec![m],))?);
    }
    steps.extend([
        api.call_method1("SetRegistryCommand", (registry,))?,
        s.clone(),
    ]);
    api.call_method1("CompoundCommand", (steps,))
}

/// Set copies' type and values in one History step (the inspector's Type
/// values and This copy, a swap to another type, Revert). `type` absent
/// keeps each copy's type; `None` (JSON null) leaves the table; `keep`
/// keeps column edits on the new type; a value of null clears an edit.
#[pyfunction]
#[pyo3(signature = (history, placements, values=None, type_id=None, set_type=false, keep=false))]
fn component_set<'p>(history: &Obj<'p>, placements: &Obj<'p>, values: Option<&Obj<'p>>, type_id: Option<String>, set_type: bool, keep: bool) -> PyResult<Bound<'p, PyDict>> {
    let py = history.py();
    let scene = history.getattr("scene")?;
    let groups = groups_of(history, placements)?;
    let values: Map<String, Value> = match values {
        Some(v) if !v.is_none() => super::json::<Value>(v)?.as_object().cloned().unwrap_or_default(),
        _ => Map::new(),
    };
    if let Some(table) = current(py, root(&scene)?) {
        let mut rows = Vec::new();
        for g in &groups {
            let uid = g.getattr("uid")?.extract::<String>()?;
            if let Some(address) = repeat::copies::address(&table, &uid) {
                if !address.part.is_empty() {
                    return Err(err(format!("Edit the component inside the source of Repeat {}", address.repeat)));
                }
                let mut row = table.rows[&address.repeat].as_ref().clone();
                let mut patch = values.clone();
                if set_type {
                    if !keep {
                        if let Some(state) = copy_state(g)? {
                            if let Some(t) = template(&scene, state["preset"].as_str().unwrap_or(""))? {
                                for key in columns(&t).keys() {
                                    patch.entry(key.clone()).or_insert(Value::Null);
                                }
                            }
                        }
                    }
                    patch.insert("type".into(), json!(type_id));
                }
                row.driven_edit = Some(driven::Edit::SetValues { copy: uid, values: patch });
                rows.push(row);
            }
        }
        if !rows.is_empty() {
            if rows.len() != groups.len() { return Err(err("Select the Repeat copies separately from their sources")); }
            return super::edit(history, super::Edit::Set(rows, Vec::new()));
        }
    }
    let registry = py.import("core.bim_registry")?.call_method1("get", (&scene,))?;
    let mut by_template: BTreeMap<String, Vec<Obj<'p>>> = BTreeMap::new();
    for g in groups {
        let s = copy_state(&g)?.ok_or_else(|| err("Not a parametric component"))?;
        let uid = s.get("preset").and_then(Value::as_str).unwrap_or("").to_owned();
        by_template.entry(uid).or_default().push(g);
    }
    let mut changes = Vec::new();
    for (uid, gs) in by_template {
        let linked = copy_state(&gs[0])?.and_then(|s| s.get("linked_template").cloned());
        let (t, master) = if let Some(raw) = linked {
            super::linked_templates::resolve(&scene, &serde_json::from_value(raw).map_err(err)?)?
        } else {
            (template(&scene, &uid)?.ok_or_else(|| err("The component's template is missing from this model"))?, None)
        };
        changes.extend(plan(&scene, &gs, &t, Some(&t), set_type.then(|| type_id.clone()), &values, keep, &registry, master.as_ref(), false)?);
    }
    run_step(history, changes, &registry, None, None)
}

/// Replace (or add) a template in the model and re-evaluate its copies in
/// the same step (Make parametric…, an edited table or parameter, a
/// Library update). With `placements` and `type_id`, those copies move onto
/// that type (their Custom edits cleared) in the same step: Save as type….
#[pyfunction]
#[pyo3(signature = (history, template, placements=None, type_id=None))]
pub(super) fn component_template_set<'p>(history: &Obj<'p>, template: &Obj<'p>, placements: Option<&Obj<'p>>, type_id: Option<String>) -> PyResult<Bound<'p, PyDict>> {
    commit_template(history,checked(&super::json(template)?)?,placements,type_id,None,false)
}

pub(super) fn commit_template<'p>(
    history: &Obj<'p>,
    mut t: presets::Preset,
    placements: Option<&Obj<'p>>,
    type_id: Option<String>,
    master: Option<&Obj<'p>>,
    freeze_invalid: bool,
) -> PyResult<Bound<'p, PyDict>> {
    let py = history.py();
    let scene = history.getattr("scene")?;
    let old = super::component::template(&scene, &t.uid)?;
    t.rev = old.as_ref().map_or(t.rev.max(1), |o| o.rev + 1);
    let registry = py
        .import("core.bim_registry")?
        .call_method1("get", (&scene,))?;

    let moved: Vec<Obj<'p>> = match placements.filter(|p| !p.is_none()) {
        Some(p) => groups_of(history, p)?,
        None => Vec::new(),
    };
    let mut copies = Vec::new();
    let mounted = scene.getattr("_root")?.call_method0("_link_configs")?.is_truthy()?;
    for g in py
        .import("built_core")?
        .call_method1("purge_iter_groups", (scene.getattr("groups")?,))?
        .try_iter()?
    {
        let g = g?;
        let follows = g
            .getattr("ext")?
            .get_item(EXT_COMPONENT)
            .and_then(|s| s.get_item("preset"))
            .is_ok_and(|id| id.eq(&t.uid).unwrap_or(false));
        if follows && !moved.iter().any(|m| m.is(&g))
            && (!mounted || crate::model::links::linked_ancestor(&g)?.is_none()) {
            copies.push(g);
        }
    }
    let mut changes = plan(
        &scene,
        &copies,
        &t,
        old.as_ref(),
        None,
        &Map::new(),
        false,
        &registry,
        master,
        freeze_invalid,
    )?;
    if !moved.is_empty() {
        changes.extend(plan(
            &scene,
            &moved,
            &t,
            old.as_ref(),
            Some(type_id),
            &Map::new(),
            false,
            &registry,
            master,
            false,
        )?);
    }
    run_step(history, changes, &registry, Some(&t), master)
}

/// The type table row Save as type… adds for a copy: its type's row
/// cloned (data columns that drive nothing kept: a catalogue code, an
/// order number), each driving column set to the copy's resolved value
/// (exact, by the column that drives the parameter), a fresh id from its
/// key columns.
pub(crate) fn saved_row(t: &presets::Preset, type_id: Option<&str>, r: &Resolved) -> built_types::Table {
    let mut table = t.table().unwrap_or_default();
    let mut row = type_id.and_then(|id| table.find(id).map(|(_, r)| r.clone())).unwrap_or_default();
    row.aliases.clear();
    row.origin.clear();
    row.source.clear();
    row.hidden = false;
    row.draft = None;
    row.provisional = false;
    for (param, column) in columns(t) {
        let v = r.numbers.get(&param).map(|n| json!(n)).or_else(|| r.texts.get(&param).map(|s| json!(s)));
        if let Some(v) = v {
            row.values.insert(column, v);
        }
    }
    let mut id = table.key_label(&row);
    if id.is_empty() {
        id = format!("Type {}", table.rows.len() + 1);
    }
    while table.find(&id).is_some() {
        id.push('′');
    }
    row.id = id;
    table.rows.push(row);
    table
}

/// Save as type… (board C2): the copy's values as a new type of its
/// table (`saved_row`) and the copy moved onto it, in one History step.
/// Returns the step's reply with the new type's `id` and `name`.
#[pyfunction]
fn component_save_type<'p>(history: &Obj<'p>, placement: &Obj<'p>) -> PyResult<Bound<'p, PyDict>> {
    let py = history.py();
    let scene = history.getattr("scene")?;
    let g = groups_of(history, &pyo3::types::PyList::new(py, [placement])?.into_any())?.remove(0);
    let state = copy_state(&g)?.ok_or_else(|| err("Not a parametric component"))?;
    let mut t = template(&scene, state.get("preset").and_then(Value::as_str).unwrap_or(""))?.ok_or_else(|| err("The component's template is missing from this model"))?;
    let own = state.get("values").and_then(Value::as_object).cloned().unwrap_or_default();
    let type_id = state.get("type").and_then(Value::as_str);
    let r = resolve(&t, type_id, &own).map_err(err)?;
    let table = saved_row(&t, type_id, &r);
    let row = table.rows.last().cloned().unwrap_or_default();
    let name = table.type_name(&t.name, &row);
    t.types = Some(table.to_value());
    let reply = component_template_set(history, &super::to_py(py, &t)?, Some(&pyo3::types::PyList::new(py, [&g])?.into_any()), Some(row.id.clone()))?;
    reply.set_item("id", &row.id)?;
    reply.set_item("name", name)?;
    Ok(reply)
}

/// A detached copy to place (the Library's Place, Make parametric's
/// first copy): its definition for a type and values, its state and
/// record. The template rides along as `ext["built.component"].template`
/// until `place_group` files it in the model's registry.
#[pyfunction]
#[pyo3(signature = (scene, template, type_id=None, values=None))]
fn component_copy<'p>(
    scene: &Obj<'p>,
    template: &Obj<'p>,
    type_id: Option<String>,
    values: Option<&Obj<'p>>,
) -> PyResult<Obj<'p>> {
    let py = scene.py();
    let raw: Value = super::json(template)?;
    let reference = raw.get("linked_template").map(|v| serde_json::from_value::<super::linked_templates::Reference>(v.clone()).map_err(err)).transpose()?;
    let (t, master) = match &reference {
        Some(reference) => super::linked_templates::resolve(scene, reference)?,
        None => (checked(&raw)?, None),
    };
    let values: Map<String, Value> = match values {
        Some(v) if !v.is_none() => super::json::<Value>(v)?
            .as_object()
            .cloned()
            .unwrap_or_default(),
        _ => Map::new(),
    };
    let table = current(py, root(scene)?);
    let (t, compiled) = match table
        .as_ref()
        .and_then(|rows| Some((rows, rows.presets.get(&t.uid)?)))
    {
        Some((rows, p)) if reference.is_none() && p.rev >= t.rev => (
            p.clone(),
            rows.template_cache
                .get(&rows.presets, &t.uid)
                .map_err(err)?,
        ),
        _ => {
            let compiled = Arc::new(super::template::Compiled::new(&t).map_err(err)?);
            (t, compiled)
        }
    };
    let r = compiled
        .resolve(&t, type_id.as_deref(), &values)
        .map_err(err)?;
    compiled.checks(&r).map_err(err)?;
    if let Some(reason) = type_id
        .as_deref()
        .and_then(|id| t.table()?.find(id)?.1.draft.clone())
    {
        return Err(err(reason.reason));
    }
    let key = keyed(&compiled.geometry, &r);
    let root_key = root(scene)?;
    let cache = match scene.getattr_opt("_component_definitions")? {
        Some(data) if data.get_item(0)?.eq(root_key)? => data.get_item(1)?.cast_into::<PyDict>()?,
        _ => {
            let cache = PyDict::new(py);
            scene.setattr("_component_definitions", (root_key, &cache))?;
            cache
        }
    };
    let prototype = match cache.get_item(&key)? {
        Some(g) => g,
        None => {
            let def = build_with_master(scene, &t, &r, master.as_ref())?;
            if cache.len() >= 256 {
                cache.clear();
            }
            cache.set_item(&key, &def)?;
            def
        }
    };
    let def = py
        .import("built_core.group")?
        .getattr("copy_group")?
        .call1((&prototype,))?;
    let reg = PyDict::new(py);
    let record = write_record(
        py,
        &t,
        None,
        type_id.as_deref(),
        &r,
        &py.None().into_bound(py),
        &reg,
    )?;
    def.setattr("ifc", record)?;
    let ext = PyDict::new(py);
    let state = super::to_py(
        py,
        &json!({"preset": t.uid, "rev": t.rev, "type": type_id, "values": values, "key": key, "template": t}),
    )?;
    if let Some(reference) = reference {
        state.del_item("template")?;
        let reference = super::to_py(py, &reference)?;
        reference.set_item("type_key", &type_id)?;
        state.set_item("linked_template", reference)?;
        state.set_item("source_name", &t.name)?;
        state.set_item("source_stamp", linked_stamp(&t))?;
        state.set_item("source_type_name", type_label(&t, type_id.as_deref()))?;
    }
    state.set_item("registry_types", reg.get_item("types")?)?;
    ext.set_item(EXT_COMPONENT, state)?;
    // A component that declares a hosted role (`values.roles.host`: the
    // host classes it sits in, its plan symbol, its default sill) is placed
    // into a face of its host; nothing here knows what it is.
    if let Some(role) = t
        .values
        .get("roles")
        .and_then(|r| r.get("host"))
        .and_then(crate::hosted_openings::HostRole::from_json)
    {
        ext.set_item("host_role", super::to_py(py, &role.to_json())?)?;
    }
    def.setattr("ext", ext)?;
    let name = match (&type_id, t.table()) {
        (Some(id), Some(tb)) => tb
            .find(id)
            .map(|(_, row)| tb.type_name(&t.name, row))
            .unwrap_or_else(|| t.name.clone()),
        _ => t.name.clone(),
    };
    def.setattr("name", name)?;
    // What the place tool previews with it: its plan symbol, worked out
    // here where the model is known (a copy being placed is not in it yet).
    use super::plan_symbols as symbols;
    let lines: Vec<[[f64; 3]; 2]> = symbols::chosen(&t, &r, symbols::Detail::Fine)
        .ok()
        .flatten()
        .and_then(|s| symbols::evaluate(&t, &s, &r).ok())
        .map(|l| symbols::segments(&l).into_iter().map(|s| s.map(|p| p.to_array())).collect())
        .unwrap_or_default();
    symbols::remember_preview(def.getattr("uid")?.extract().unwrap_or_default(), lines);
    Ok(def)
}

/// File a placed copy's template and type in the registry (the place step).
pub(crate) fn file_template<'p>(scene: &Obj<'p>, g: &Obj<'p>, registry: &Obj<'p>) -> PyResult<(bool, Option<Obj<'p>>)> {
    let py = scene.py();
    let ext = g.getattr("ext")?;
    if ext.is_none() {
        return Ok((false, None));
    }
    let state = ext.call_method1("get", (EXT_COMPONENT,))?;
    if state.is_none() {
        return Ok((false, None));
    }
    let mut changed = false;
    let raw = state.call_method1("get", ("template",))?;
    if state.contains("linked_template")? { scene.setattr("_has_linked_templates", true)?; }
    let mut store = None;
    if !raw.is_none() {
        let t = checked(&super::json(&raw)?)?;
        if template(scene, &t.uid)?.is_none_or(|old| old.rev < t.rev) {
            store = Some(super::template::store_command(py, &t)?);
        }
    }
    let types = state.call_method1("get", ("registry_types",))?;
    if !types.is_none() {
        let all = registry.call_method1("setdefault", ("types", PyDict::new(py)))?;
        for kv in types.call_method0("items")?.try_iter()? {
            let kv = kv?;
            all.set_item(kv.get_item(0)?, kv.get_item(1)?)?;
            changed = true;
        }
    }
    if !raw.is_none() || !types.is_none() {
        let state = state.call_method0("copy")?;
        for k in ["template", "registry_types"] {
            state.del_item(k).ok();
        }
        let ext = ext.call_method0("copy")?;
        ext.set_item(EXT_COMPONENT, state)?;
        g.setattr("ext", ext)?;
    }
    Ok((changed, store))
}

/// The inspector's data for selected copies (board C): the component,
/// its type, the Type values (columns) and This copy (the others), Custom
/// edits, limits and choices.
#[pyfunction]
fn component_info<'p>(scene: &Obj<'p>, placements: &Obj<'p>) -> PyResult<Obj<'p>> {
    let py = scene.py();
    let mut groups = Vec::new();
    for p in placements.try_iter()? {
        let p = p?;
        let g = placement(&scene, p)?;
        if g.is_none() {
            return Ok(py.None().into_bound(py));
        }
        groups.push(g);
    }
    let table = current(py, root(scene)?);
    let mut repeat_copy = Value::Null;
    let mut states = Vec::new();
    for g in &groups {
        let copy = g.getattr("uid")?.extract::<String>()?;
        let mut state = copy_state(g)?;
        if let Some(t) = &table {
            if let Some(address) = repeat::copies::address(t, &copy) {
                let row = &t.rows[&address.repeat];
                let member = repeat::copies::source_member(t, &row.uid, &address.part);
                let source = member.as_ref().and_then(|uid| group(py, t, uid));
                if let Some(source) = &source { state = copy_state(source)?; }
                let name = source.and_then(|g| g.getattr("name").ok()?.extract::<String>().ok());
                let hand = row.manual.get(&copy).filter(|m| !m.review);
                if let (Some(s), Some(edit)) = (&mut state, hand) {
                    overlay_values(s, &edit.values);
                }
                if groups.len() == 1 {
                    repeat_copy = json!({"row":row.uid,"source":member,"source_name":name,"values":hand.map(|m| &m.values),
                        "nested": !address.part.is_empty()});
                }
            }
        }
        let Some(state) = state else { return Ok(py.None().into_bound(py)) };
        states.push((copy, state));
    }
    let Some(first) = states.first() else { return Ok(py.None().into_bound(py)) };
    let uid = first.1.get("preset").and_then(Value::as_str).unwrap_or("").to_owned();
    if states.iter().any(|(_, s)| s.get("preset").and_then(Value::as_str) != Some(uid.as_str())) {
        return to_py_value(py, &json!({"mixed": true, "owners": states.iter().map(|s| &s.0).collect::<Vec<_>>()}));
    }
    let linked = first.1.get("linked_template");
    let resolved = match linked {
        Some(raw) => super::linked_templates::resolve(scene, &serde_json::from_value(raw.clone()).map_err(err)?).ok().map(|(p, _)| p),
        None => template(scene, &uid)?,
    };
    let Some(t) = resolved else {
        return to_py_value(py, &json!({"missing": true, "owners": states.iter().map(|s| &s.0).collect::<Vec<_>>()}));
    };
    let cols = columns(&t);
    let table = t.table();
    let mut resolved = Vec::new();
    for (_, s) in &states {
        let own = s.get("values").and_then(Value::as_object).cloned().unwrap_or_default();
        let ty = s.get("type").and_then(Value::as_str).map(String::from);
        let r = resolve(&t, ty.as_deref(), &own).unwrap_or_default();
        resolved.push((ty, r));
    }
    let mut type_values = Vec::new();
    let mut copy_values = Vec::new();
    for d in params(&t) {
        let key = d["key"].as_str().unwrap_or("").to_owned();
        let kind = kind_of(&d).to_owned();
        let shown: Vec<String> = resolved.iter().map(|(_, r)| r.numbers.get(&key).map(|n| built_types::show_number(*n)).or_else(|| r.texts.get(&key).cloned()).unwrap_or_default()).collect();
        let mut distinct: Vec<String> = Vec::new();
        for s in &shown {
            if !distinct.contains(s) {
                distinct.push(s.clone());
            }
        }
        let custom = resolved.iter().any(|(_, r)| r.custom.contains(&key));
        let entry = json!({"key": key, "label": d["name"].as_str().unwrap_or(&key), "kind": kind, "unit": d["unit"],
            "value": distinct.join(" · "), "mixed": distinct.len() > 1, "custom": custom, "choices": d["choices"],
            "range": d["limits"]["range"], "computed": numeric(&kind) && d["expr"].as_str().is_some_and(|e| e.chars().any(|c| c.is_ascii_alphabetic())) && !numeric_literal(&d["expr"])});
        if cols.contains_key(&key) {
            type_values.push(entry);
        } else {
            copy_values.push(entry);
        }
    }
    let ids: Vec<Option<String>> = resolved.iter().map(|(t, _)| t.clone()).collect();
    let mut distinct_ids: Vec<Option<String>> = Vec::new();
    for i in &ids {
        if !distinct_ids.contains(i) {
            distinct_ids.push(i.clone());
        }
    }
    let label = |id: &Option<String>| match (id, &table) {
        (Some(id), Some(tb)) => tb.find(id).map(|(_, r)| tb.key_label(r)).unwrap_or_else(|| id.clone()),
        _ => "No type".into(),
    };
    let custom_n = resolved.iter().filter(|(_, r)| !r.custom.is_empty()).count();
    let shown = if distinct_ids.len() == 1 {
        let l = label(&distinct_ids[0]);
        if custom_n > 0 && states.len() == 1 { format!("from {l}") } else { l }
    } else {
        format!("Mixed · {}", distinct_ids.iter().map(label).collect::<Vec<_>>().join(", "))
    };
    // Each limit in the words of the input the person edited: its label,
    // the bound it is held at and the unit; in a selection, how many
    // copies (and which) it holds.
    let mut failures: Vec<(String, Vec<String>)> = Vec::new();
    for ((owner, s), (ty, r)) in states.iter().zip(&resolved) {
        let own = s.get("values").and_then(Value::as_object).cloned().unwrap_or_default();
        for k in &r.limited {
            let listed = cols.get(k).and_then(|c| table.as_ref()?.find(ty.as_deref()?).map(|(_, row)| row.values.get(c).cloned()).flatten());
            let words = limit_words(&t, k, r, own.get(k).cloned().or(listed).as_ref());
            match failures.iter_mut().find(|f| f.0 == words) {
                Some(f) => f.1.push(owner.clone()),
                None => failures.push((words, vec![owner.clone()])),
            }
        }
    }
    let names: HashMap<String, String> = groups.iter().filter_map(|g| Some((g.getattr("uid").ok()?.extract().ok()?, g.getattr("name").ok()?.extract::<Option<String>>().ok()??))).collect();
    let failures: Vec<String> = failures
        .into_iter()
        .map(|(words, who)| {
            if states.len() == 1 {
                return words;
            }
            let mut named: Vec<&str> = who.iter().filter_map(|o| names.get(o).map(String::as_str)).take(3).collect();
            named.dedup();
            let more = if who.len() > named.len() && !named.is_empty() { " …" } else { "" };
            let list = if named.is_empty() { String::new() } else { format!(": {}{more}", named.join(", ")) };
            if who.len() == states.len() {
                return format!("{words} · all {} copies", who.len());
            }
            format!("{words} · {} of {} copies{list}", who.len(), states.len())
        })
        .collect();
    to_py_value(py, &json!({
        "owners": states.iter().map(|s| &s.0).collect::<Vec<_>>(),
        "linked":linked.is_some(), "repeat":repeat_copy, "template": t.uid, "name": t.name, "shown": shown, "custom": custom_n,
        "ids": distinct_ids, "type_values": type_values, "copy_values": copy_values,
        "table": table.map(|tb| tb.to_value()), "failures": failures, "drawn": t.values.get("master").is_some(),
        "hosts": t.values.get("roles").and_then(|r| r.get("host")).and_then(crate::hosted_openings::HostRole::from_json).map(|r| r.hosts),
        "planes": t.values.get("stretch").and_then(Value::as_array).map_or(0, Vec::len),
        "geometry": if t.values.get("master").is_some() && t.values.get("stretch").is_some_and(|s| s.as_array().is_some_and(|a| !a.is_empty())) { "stretched" } else { "follows" },
    }))
}

/// A held value in the words of its input: "Width held at 2400 mm, its
/// maximum (3000 mm asked)"; a choice that is not one: "Drawer: Diagonal is
/// not one of its choices · None is used".
pub(crate) fn limit_words(t: &presets::Preset, key: &str, r: &Resolved, asked: Option<&Value>) -> String {
    let defs = params(t);
    let d = defs.iter().find(|d| d["key"] == key).cloned().unwrap_or(Value::Null);
    let label = d["name"].as_str().unwrap_or(key).to_owned();
    let unit = d["unit"].as_str().filter(|u| !u.is_empty() && *u != "count").map(|u| format!(" {u}")).unwrap_or_default();
    if let Some(n) = r.numbers.get(key) {
        let range: Option<(f64, f64)> = d["limits"]["range"].as_array().and_then(|a| Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?)));
        let bound = match range {
            Some((lo, _)) if (*n - lo).abs() < 1e-9 => "its minimum",
            Some((_, hi)) if (*n - hi).abs() < 1e-9 => "its maximum",
            _ => "its limit",
        };
        let asked = asked.and_then(built_types::number_of).filter(|a| (a - n).abs() > 1e-9).map(|a| format!(" ({}{unit} asked)", built_types::show_number(a))).unwrap_or_default();
        return format!("{label} held at {}{unit}, {bound}{asked}", built_types::show_number(*n));
    }
    let used = r.texts.get(key).cloned().unwrap_or_default();
    match asked.and_then(text_of) {
        Some(a) => format!("{label}: {a} is not one of its choices · {used} is used"),
        None => format!("{label}: {used} is used"),
    }
}

fn numeric_literal(v: &Value) -> bool {
    v.is_number() || v.as_str().is_some_and(|s| s.trim().parse::<f64>().is_ok())
}

fn to_py_value<'p>(py: Python<'p>, v: &Value) -> PyResult<Obj<'p>> {
    super::to_py(py, v)
}

/// Try values for a template (board B5): `[[case, failure or ""], …]`.
#[pyfunction]
#[pyo3(signature = (template, type_id=None, values=None))]
fn component_try<'p>(py: Python<'p>, template: &Obj<'p>, type_id: Option<String>, values: Option<&Obj<'p>>) -> PyResult<Obj<'p>> {
    let t = checked(&super::json(template)?)?;
    let values: Map<String, Value> = match values {
        Some(v) if !v.is_none() => super::json::<Value>(v)?.as_object().cloned().unwrap_or_default(),
        _ => Map::new(),
    };
    to_py_value(py, &json!(try_values(&t, type_id.as_deref(), &values)))
}

/// Make parametric… (board B1): a proposal from a component's bounding
/// box: Width, Depth and Height (mm) with a stretch plane through the
/// middle of each (Height: below the top by a fifth), and its current size
/// as the first type, so placed copies do not change.
pub(crate) fn proposal(name: &str, uid: &str, master: &str, lo: DVec3, hi: DVec3, class: Option<&str>) -> Value {
    let size = (hi - lo) * 1000.;
    let round = |v: f64| (v * 10.).round() / 10.;
    let mid = (lo + hi) * 500.;
    let (w, d, h) = (round(size.x), round(size.y), round(size.z));
    let range = |v: f64| json!([round((v * 0.5).max(1.)), round(v * 2.)]);
    let first = format!("{}", built_types::show_number(w));
    let mut record = json!({});
    if let Some(c) = class {
        record["class"] = json!(c);
    }
    json!({
        "uid": uid, "name": name, "pack": "", "primitive": "component", "rev": 1, "locks": {}, "record": record,
        "values": {
            "params": [
                {"key": "W", "name": "Width", "kind": "length", "unit": "mm", "expr": w, "limits": {"range": range(w)}},
                {"key": "D", "name": "Depth", "kind": "length", "unit": "mm", "expr": d, "limits": {"range": range(d)}},
                {"key": "H", "name": "Height", "kind": "length", "unit": "mm", "expr": h, "limits": {"range": range(h)}}],
            "master": master,
            "stretch": [
                {"param": "W", "at": [round(mid.x), round(mid.y), round(mid.z)], "normal": [1, 0, 0], "saved": w, "side": "far"},
                {"param": "D", "at": [round(mid.x), round(mid.y), round(mid.z)], "normal": [0, 1, 0], "saved": d, "side": "far"},
                {"param": "H", "at": [round(mid.x), round(mid.y), round(hi.z * 1000. - h / 5.)], "normal": [0, 0, 1], "saved": h, "side": "far"}],
            "contents": []},
        "types": {"v": 1, "label": "W", "columns": [
            {"key": "W", "label": "Width", "kind": "length", "unit": "mm", "pick": 1, "drives": "W"},
            {"key": "D", "label": "Depth", "kind": "length", "unit": "mm", "drives": "D"},
            {"key": "H", "label": "Height", "kind": "length", "unit": "mm", "drives": "H"}],
            "rows": [{"id": first, "values": {"W": w, "D": d, "H": h}}]},
    })
}

/// Make a placed component parametric in one History step: its definition
/// is kept as the drawn master, the template proposed from its size is
/// filed, and every copy becomes a copy of the template's first type.
#[pyfunction]
#[pyo3(signature = (history, placement, template=None))]
fn component_make_parametric<'p>(history: &Obj<'p>, placement: &Obj<'p>, template: Option<&Obj<'p>>) -> PyResult<Bound<'p, PyDict>> {
    let py = history.py();
    let scene = history.getattr("scene")?;
    let g = groups_of(history, &pyo3::types::PyList::new(py, [placement])?.into_any())?.remove(0);
    if !g.call_method0("is_component")?.is_truthy()? {
        return Err(err("Make it a component first"));
    }
    if copy_state(&g)?.is_some() {
        return Err(err("Already parametric: open its parameters in the inspector"));
    }
    let api = py.import("built_core.kept_components")?;
    let copies: Vec<Obj<'p>> = api.call_method1("copies_of", (&scene, g.getattr("mesh")?))?.extract()?;
    // The master: the definition as drawn, kept so nothing references a
    // placed copy (copies are re-generated from it).
    let master = api.call_method1("make_template", (&g,))?;
    master.setattr("uid", eid::new_uid())?;
    // Its drawn sweeps keep their recipes (Drive from…, §2b): the rows go
    // with the placements the copies replace.
    if let Some(table) = current(py, root(&scene)?) {
        capture_recipes(&scene, &table, &master)?;
    }
    let uid: String = master.getattr("uid")?.extract()?;
    let name: String = g.getattr("name")?.extract::<Option<String>>()?.filter(|n| !n.is_empty()).unwrap_or_else(|| "Component".into());
    let t = match template {
        Some(v) if !v.is_none() => checked(&super::json(v)?)?,
        _ => {
            let (lo, hi) = extent(&master, DMat4::IDENTITY)?.ok_or_else(|| err("The component is empty"))?;
            let record = g.getattr("ifc")?;
            let class = if record.is_none() { None } else { record.call_method1("get", ("class",))?.extract::<Option<String>>()? };
            checked(&proposal(&name, &eid::new_uid(), &uid, lo, hi, class.as_deref()))?
        }
    };
    let first = t.table().and_then(|tb| tb.rows.first().map(|r| r.id.clone()));
    let registry = py.import("core.bim_registry")?.call_method1("get", (&scene,))?;

    let keep = py.import("built_core.history")?.call_method1("AddKeptComponentsCommand", (vec![&master],))?;
    // Built after the master is kept: plan reads it by uid.
    scene.getattr("kept_components")?.call_method1("append", (&master,))?;
    let planned = plan(&scene, &copies, &t, None, Some(first), &Map::new(), false, &registry, None, false);
    scene.getattr("kept_components")?.call_method1("remove", (&master,))?;
    let changes = planned?;
    let step = Bound::new(py, ComponentStep)?;
    let s = step.as_any();
    s.setattr("_template", super::to_py(py, &t)?)?;
    s.setattr("_groups", pyo3::types::PyList::new(py, changes.iter().map(|c| c.group.clone()))?)?;
    s.setattr("_sources", pyo3::types::PyList::new(py, changes.iter().map(|c| c.source.clone()))?)?;
    s.setattr("_exts", pyo3::types::PyList::new(py, changes.iter().map(|c| c.ext.bind(py).clone()))?)?;
    s.setattr("_names", pyo3::types::PyList::new(py, changes.iter().map(|c| c.name.clone()))?)?;
    s.setattr("_records", pyo3::types::PyList::new(py, changes.iter().map(|c| c.record.bind(py).clone()))?)?;
    let api = py.import("built_core.history")?;
    let cmd = api.call_method1("CompoundCommand", (vec![keep, api.call_method1("SetRegistryCommand", (&registry,))?, s.clone()],))?;
    let out = crate::protocol::execute(history, &cmd)?;
    out.set_item("template", super::to_py(py, &t)?)?;
    Ok(out)
}

/// The type name a family copy was placed with: its definition's registry
/// type name, else the `.rfa` type the record names.
fn old_type_name(g: &Obj<'_>) -> PyResult<Option<String>> {
    let py = g.py();
    let record = g.getattr("ifc")?;
    if record.is_none() {
        return Ok(None);
    }
    let key = record.call_method1("get", ("type",))?;
    if key.is_none() {
        return Ok(None);
    }
    let _ = py;
    let ext = g.getattr("ext")?;
    if ext.is_none() {
        return Ok(None);
    }
    let rfa = ext.call_method1("get", ("rfa",))?;
    if rfa.is_none() {
        return Ok(None);
    }
    Ok(rfa.call_method1("get", ("type_name",))?.extract::<Option<String>>().ok().flatten())
}

/// Another type of an imported family (boards D1, E3): each copy shows the
/// type's definition (`source`, from the Library or another copy in this
/// model; a list gives each copy its own, a bulk edit of one value keeping
/// every copy's other values); its record keeps what it was given here
/// (tag, name, hand-set values) and takes the type's key and the family's
/// values; a hosted copy's opening follows. One History step.
#[pyfunction]
fn family_swap<'p>(history: &Obj<'p>, placements: &Obj<'p>, source: &Obj<'p>) -> PyResult<Bound<'p, PyDict>> {
    let py = history.py();
    let scene = history.getattr("scene")?;
    let deepcopy = py.import("copy")?.getattr("deepcopy")?;
    let groups = groups_of(history, placements)?;
    let sources: Vec<Obj<'p>> = if source.is_instance_of::<pyo3::types::PyList>() || source.is_instance_of::<pyo3::types::PyTuple>() {
        source.try_iter()?.collect::<PyResult<_>>()?
    } else {
        vec![source.clone(); groups.len()]
    };
    if sources.len() != groups.len() {
        return Err(err("One definition per copy"));
    }
    let registry = py.import("core.bim_registry")?.call_method1("get", (&scene,))?;
    let types = registry.call_method1("setdefault", ("types", PyDict::new(py)))?;
    let mut changes = Vec::new();
    for (g, source) in groups.into_iter().zip(sources) {
        let src_ext = source.getattr("ext")?;
        let key = src_ext.get_item("library_family_type")?;
        let src_record = source.getattr("ifc")?;
        if !types.contains(&key)? {
            let ty = PyDict::new(py);
            ty.set_item("name", source.getattr("name")?)?;
            ty.set_item("ifc_class", src_record.call_method1("get", ("class",))?)?;
            ty.set_item("psets", deepcopy.call1((src_record.call_method1("get", ("psets", PyDict::new(py)))?,))?)?;
            types.set_item(&key, ty)?;
        }
        let ext = g.getattr("ext")?;
        let ext = if ext.is_none() { PyDict::new(py).into_any() } else { ext.call_method0("copy")? };
        for k in ["rfa", "library_family_type"] {
            ext.set_item(k, deepcopy.call1((src_ext.get_item(k)?,))?)?;
        }
        // Stretched by planes, with Custom values or not: as the source says.
        for k in ["rfa_stretched", "rfa_custom"] {
            match src_ext.call_method1("get", (k,))? {
                v if v.is_none() => {
                    ext.call_method1("pop", (k, py.None()))?;
                }
                v => ext.set_item(k, deepcopy.call1((v,))?)?,
            }
        }
        let old = g.getattr("ifc")?;
        let record = if old.is_none() { PyDict::new(py) } else { old.cast::<PyDict>()?.copy()? };
        record.set_item("type", &key)?;
        let psets = match record.get_item("psets")? {
            Some(p) if !p.is_none() => p.cast::<PyDict>()?.copy()?,
            _ => PyDict::new(py),
        };
        let theirs = src_record.call_method1("get", ("psets", PyDict::new(py)))?;
        for pset in [".rfa parameters", ".rfa family"] {
            let v = theirs.call_method1("get", (pset,))?;
            if v.is_none() {
                psets.del_item(pset).ok();
            } else {
                psets.set_item(pset, deepcopy.call1((v,))?)?;
            }
        }
        record.set_item("psets", psets)?;
        if record.get_item("class")?.is_none() {
            record.set_item("class", src_record.call_method1("get", ("class",))?)?;
        }
        // A copy still named after its old type takes the new type's name.
        let old_name = old_type_name(&g)?;
        let current: Option<String> = g.getattr("name")?.extract().ok().flatten();
        let name = (current.is_some() && current == old_name).then(|| source.getattr("name").ok()?.extract::<String>().ok()).flatten();
        changes.push(Change { group: g, source, ext: ext.unbind(), record: record.into_any().unbind(), name, host: Rehost::Follow });
    }
    run_step(history, changes, &registry, None, None)
}

/// Stretch planes over a detached definition (an imported family's saved
/// mesh, board D2): `planes` as a template's `stretch`, `values` the type's
/// parameters (mm). The definition is changed in place (call it on a fresh
/// one); returns how many planes moved something.
#[pyfunction]
fn stretch_definition(definition: &Obj<'_>, planes: &Obj<'_>, values: &Obj<'_>) -> PyResult<usize> {
    let planes: Vec<Value> = super::json(planes)?;
    let numbers: expr::Values = super::json(values)?;
    let r = Resolved { numbers, ..Default::default() };
    let moves = stretches(&planes, &r).map_err(err)?;
    if moves.is_empty() {
        return Ok(0);
    }
    definition.call_method0("make_unique")?;
    stretch_tree(definition, &moves, DMat4::IDENTITY)?;
    Ok(moves.len())
}

/// Whether stretch planes keep a definition whole for these values: the
/// far side may not pass back over its plane (board D2's "tried on every
/// type"). Returns the failure or "".
#[pyfunction]
fn stretch_check(definition: &Obj<'_>, planes: &Obj<'_>, values: &Obj<'_>) -> PyResult<String> {
    let planes: Vec<Value> = super::json(planes)?;
    let numbers: expr::Values = super::json(values)?;
    let r = Resolved { numbers, ..Default::default() };
    let Some(bounds) = extent(definition, DMat4::IDENTITY)? else { return Ok("No geometry to stretch".into()) };
    Ok(stretch_limit(&planes, &r, bounds).unwrap_or_else(|e| e))
}

pub(super) fn stretch_limit(planes: &[Value], r: &Resolved, (lo, hi): (DVec3, DVec3)) -> Result<String, String> {
    let moves = stretches(planes, r)?;
    let (lo, hi) = (lo * 1000., hi * 1000.);
    for (s, p) in moves.iter().zip(planes.iter().filter(|p| {
        let k = p["param"].as_str().unwrap_or("");
        r.numbers.get(k).is_some_and(|v| (v - p["saved"].as_f64().unwrap_or(*v)).abs() > 1e-9)
    })) {
        // The extent beyond the plane along its normal.
        let corners = (0..8).map(|i| DVec3::new(if i & 1 != 0 { hi.x } else { lo.x }, if i & 2 != 0 { hi.y } else { lo.y }, if i & 4 != 0 { hi.z } else { lo.z }));
        let far = corners.map(|c| (c - s.at).dot(s.normal)).fold(f64::MIN, f64::max);
        let shrink = if s.both { -s.delta / 2. } else { -s.delta };
        if shrink >= far {
            return Ok(format!("{} {} mm: smaller than the part beyond its plane", p["param"].as_str().unwrap_or(""), built_types::show_number(r.numbers.get(p["param"].as_str().unwrap_or("")).copied().unwrap_or(0.))));
        }
    }
    Ok(String::new())
}

/// The template a copy follows (the inspector's Edit parameters, the
/// Library's model items).
#[pyfunction]
fn component_template<'p>(scene: &Obj<'p>, uid: &str) -> PyResult<Obj<'p>> {
    match template(scene, uid)? {
        Some(t) => super::to_py(scene.py(), &t),
        None => Ok(scene.py().None().into_bound(scene.py())),
    }
}

/// Every template this model holds.
/// A parameter whose value is a formula of others (not carried by a swap).
pub(super) fn formula(d: &Value) -> bool {
    numeric(kind_of(d)) && d["expr"].as_str().is_some_and(|e| e.chars().any(|c| c.is_ascii_alphabetic())) && !numeric_literal(&d["expr"])
}

/// What a copy becomes on another item (Swap component…, board C3): the
/// values of the parameters both items have, by key, carried; the type
/// whose columns match them all, else the named one, else the one of the
/// same id, else the middle one; the carried columns that differ from that
/// type are Custom. Returns (type, own values, carried names, lost names).
pub(crate) fn swap_values(old: &presets::Preset, state: &Map<String, Value>, new: &presets::Preset, want: Option<&str>) -> Result<(Option<String>, Map<String, Value>, Vec<String>, Vec<String>), String> {
    let own: Map<String, Value> = state.get("values").and_then(Value::as_object).cloned().unwrap_or_default();
    let old_type = state.get("type").and_then(Value::as_str);
    let r = resolve(old, old_type, &own)?;
    let new_defs: BTreeMap<String, Value> = params(new).into_iter().filter_map(|d| Some((d["key"].as_str()?.to_owned(), d))).collect();
    let (mut carried, mut lost) = (Map::new(), Vec::new());
    let (mut carried_names, mut lost_names) = (Vec::new(), Vec::new());
    for d in params(old) {
        let key = d["key"].as_str().unwrap_or("").to_owned();
        let name = d["name"].as_str().unwrap_or(&key).to_owned();
        if formula(&d) {
            continue;
        }
        match new_defs.get(&key).filter(|n| !formula(n)) {
            Some(_) => {
                let v = r.numbers.get(&key).map(|n| json!(n)).or_else(|| r.texts.get(&key).map(|t| json!(t)));
                if let Some(v) = v {
                    carried.insert(key, v);
                    carried_names.push(name);
                }
            }
            None => {
                lost.push(key);
                lost_names.push(name);
            }
        }
    }
    let _ = lost;
    let cols = columns(new);
    let table = new.table();
    let same = |a: &Value, b: &Value| match (built_types::number_of(a), built_types::number_of(b)) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-6,
        _ => text_of(a) == text_of(b),
    };
    let type_id = match (&table, want) {
        (Some(tb), Some(id)) => Some(tb.find(id).map(|(_, r)| r.id.clone()).ok_or_else(|| format!("{} has no type {id}", new.name))?),
        (Some(tb), None) => {
            let matching = tb.rows.iter().find(|row| {
                cols.iter().filter(|(p, _)| carried.contains_key(*p)).all(|(p, c)| row.values.get(c).is_some_and(|v| same(v, &carried[p])))
                    && cols.keys().any(|p| carried.contains_key(p))
            });
            matching
                .or_else(|| old_type.and_then(|id| tb.find(id).map(|(_, r)| r)))
                .or_else(|| tb.sorted().get(tb.rows.len() / 2).map(|&i| &tb.rows[i]))
                .map(|r| r.id.clone())
        }
        _ => None,
    };
    let row = type_id.as_deref().and_then(|id| table.as_ref()?.find(id).map(|(_, r)| r.clone()));
    let mut out = Map::new();
    for (k, v) in carried {
        match cols.get(&k) {
            Some(c) => {
                if !row.as_ref().and_then(|r| r.values.get(c)).is_some_and(|l| same(l, &v)) {
                    out.insert(k, v);
                }
            }
            None => {
                out.insert(k, v);
            }
        }
    }
    Ok((type_id, out, carried_names, lost_names))
}

/// Swap copies to another component item in one History step: values
/// carried by key (swap_values); the copy keeps its placement, host and
/// record identity. `type_id` names the new item's type, else one is
/// chosen from the carried values.
#[pyfunction]
#[pyo3(signature = (history, placements, item, type_id=None))]
fn component_swap<'p>(history: &Obj<'p>, placements: &Obj<'p>, item: &Obj<'p>, type_id: Option<String>) -> PyResult<Bound<'p, PyDict>> {
    let py = history.py();
    let scene = history.getattr("scene")?;
    let t = checked(&super::json(item)?)?;
    let t = template(&scene,&t.uid)?.filter(|m|m.rev>=t.rev).unwrap_or(t);
    let registry = py.import("core.bim_registry")?.call_method1("get", (&scene,))?;
    let mut built: HashMap<String, Obj<'p>> = HashMap::new();
    let mut changes = Vec::new();
    for g in groups_of(history, placements)? {
        let state = copy_state(&g)?.ok_or_else(|| err("Not a parametric component"))?;
        let old_uid = state.get("preset").and_then(Value::as_str).unwrap_or("");
        let old = template(&scene, old_uid)?.ok_or_else(|| err("The component's template is missing from this model"))?;
        let (ty, own, _, _) = swap_values(&old, &state, &t, type_id.as_deref()).map_err(err)?;
        let r = resolve(&t, ty.as_deref(), &own).map_err(err)?;
        let key = value_key(&t, &r);
        let source = match built.get(&key) {
            Some(s) => s.clone(),
            None => {
                let d = build(&scene, &t, &r)?;
                built.insert(key.clone(), d.clone());
                d
            }
        };
        let new_state = json!({"preset": t.uid, "rev": t.rev, "type": ty, "values": own, "key": key});
        let record = write_record(py, &t, Some(&old), ty.as_deref(), &r, &g.getattr("ifc")?, &registry)?;
        let old_type = state.get("type").and_then(Value::as_str);
        let current: Option<String> = g.getattr("name")?.extract().ok().flatten();
        let name = (current.as_deref() == Some(type_label(&old, old_type).as_str()) || current.as_deref() == Some(old.name.as_str()))
            .then(|| type_label(&t, ty.as_deref()));
        let ext = with_state(py, &g, &new_state)?;
        // The new item's hosted role (or none) replaces the old one's.
        set_host_role(py, ext.bind(py), &t)?;
        let class = record.bind(py).get_item("class").ok().and_then(|c| c.extract::<String>().ok()).unwrap_or_default();
        let host = swap_hosting(&scene, ext.bind(py), &t, &class)?;
        changes.push(Change { group: g.clone(), source, ext, record, name, host });
    }
    run_step(history, changes, &registry, Some(&t), None)
}

/// A hosted copy swapped to another item takes what the item gives: its
/// plan symbol, and the hosted detail the rule picks for its new class
/// (unless the person picked one, `junction_picked`), its cut re-placed
/// in the same step; an item with no hosted role leaves its host mended.
fn swap_hosting(scene: &Obj<'_>, ext: &Obj<'_>, t: &presets::Preset, class: &str) -> PyResult<Rehost> {
    let py = scene.py();
    let Some(link) = ext.call_method1("get", ("wall_host",))?.extract::<Option<Bound<'_, PyDict>>>()? else { return Ok(Rehost::Follow) };
    let Some(role) = t.values.get("roles").and_then(|r| r.get("host")).and_then(crate::hosted_openings::HostRole::from_json) else {
        return Ok(Rehost::Detach);
    };
    let link = link.copy()?;
    // Older links kept the role's symbol word; the template draws it now.
    if link.contains("symbol")? {
        link.del_item("symbol")?;
    }
    let _ = &role;
    ext.set_item("wall_host", &link)?;
    let picked = ext.call_method1("get", ("junction_picked",))?.is_truthy()?;
    if !picked {
        let host_uid: Option<String> = link.get_item("uid")?.and_then(|u| u.extract().ok());
        let host = match host_uid {
            Some(u) => scene.call_method1("resolve_occurrence", (vec![u],))?,
            None => py.None().into_bound(py),
        };
        let host_class: String = if host.is_none() { String::new() } else {
            let rec = host.getattr("ifc")?;
            if rec.is_none() { String::new() } else { rec.call_method1("get", ("class", ""))?.extract().unwrap_or_default() }
        };
        let table = if scene.hasattr("_root")? { current(py, root(scene)?).unwrap_or_default() } else { LiveTable::default() };
        match super::junction::hosting::detail_for(&table, class, &host_class, false, false) {
            Some(p) => ext.set_item("junction", p.uid)?,
            None => {
                ext.call_method1("pop", ("junction", py.None()))?;
            }
        }
    }
    Ok(Rehost::Replace)
}

/// A stretch plane drawn in the viewport on a parametric copy (the
/// stretch-plane tool, board B2), in one History step: `point` and
/// `normal` in world space; the plane is filed in the copy's template in
/// its master's frame (the copy's own stretch undone), bound to `param`;
/// without one, the plane already on that axis is moved there (dragging a
/// plane), else a new plane is bound to the axis's size parameter (Width,
/// Depth, Height), made if missing. What lies on the normal's side moves
/// (`side` "both": each half by half).
#[pyfunction]
#[pyo3(signature = (history, placement, point, normal, side="far", param=None))]
fn component_stretch_plane<'p>(history: &Obj<'p>, placement: &Obj<'p>, point: [f64; 3], normal: [f64; 3], side: &str, param: Option<String>) -> PyResult<Bound<'p, PyDict>> {
    let scene = history.getattr("scene")?;
    let g = groups_of(history, &pyo3::types::PyList::new(history.py(), [placement])?.into_any())?.remove(0);
    let state = copy_state(&g)?.ok_or_else(|| err("Not a parametric component"))?;
    let mut t = template(&scene, state.get("preset").and_then(Value::as_str).unwrap_or(""))?
        .ok_or_else(|| err("The component's template is missing from this model"))?;
    let master_uid = t.values.get("master").and_then(Value::as_str).map(String::from)
        .ok_or_else(|| err("Stretch planes move drawn geometry: this component has none (its parts follow their values)"))?;
    let master = scene.getattr("kept_components")?.try_iter()?.flatten()
        .find(|k| k.getattr("uid").is_ok_and(|u| u.eq(&master_uid).unwrap_or(false)))
        .ok_or_else(|| err("Its drawn geometry is missing"))?;
    let (lo, hi) = extent(&master, DMat4::IDENTITY)?.ok_or_else(|| err("The component is empty"))?;
    let key: crate::doc::Key = g.getattr("_doc_key")?.extract()?;
    let world = super::reference::frame(key);
    let inv = world.inverse();
    let local = inv.transform_point3(DVec3::from(point)) * 1000.;
    let n = inv.transform_vector3(DVec3::from(normal)).try_normalize().ok_or_else(|| err("Pick a face"))?;
    // The copy's own axis nearest the picked normal, signed like it.
    let axis = (0..3).max_by(|&a, &b| n[a].abs().total_cmp(&n[b].abs())).unwrap_or(2);
    let mut unit = DVec3::ZERO;
    unit[axis] = n[axis].signum();
    // Back to the master's frame: undo this copy's stretch (a few rounds of
    // the forward map settle it; planes on other axes do not interact).
    let own = state.get("values").and_then(Value::as_object).cloned().unwrap_or_default();
    let r = resolve(&t, state.get("type").and_then(Value::as_str), &own).map_err(err)?;
    let planes = stretches(t.values.get("stretch").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]), &r).map_err(err)?;
    let mut at = local;
    for _ in 0..4 {
        at = local - (stretched(at, &planes) - at);
    }
    let existing: Vec<Value> = t.values.get("stretch").and_then(Value::as_array).cloned().unwrap_or_default();
    let normal_of = |p: &Value| p["normal"].as_array().and_then(|a| Some(DVec3::new(a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?)));
    let names = ["Width", "Depth", "Height"];
    let size = (hi - lo)[axis] * 1000.;
    let mut defs = params(&t);
    // Without a named parameter, a plane already on this axis is moved
    // (dragging a plane); else a new one is bound to the axis's size.
    let moved = if param.is_none() { existing.iter().position(|p| normal_of(p).is_some_and(|m| m.dot(unit).abs() > 0.99)) } else { None };
    let (param, saved) = match param {
        Some(k) => {
            let saved = existing.iter().find(|p| p["param"] == k.as_str()).and_then(|p| p["saved"].as_f64()).unwrap_or(size);
            (k, saved)
        }
        None => match moved.map(|i| &existing[i]) {
            Some(p) => (p["param"].as_str().unwrap_or("").to_owned(), p["saved"].as_f64().unwrap_or(size)),
            None => match defs.iter().find(|d| d["name"] == names[axis] && numeric(kind_of(d)) && !formula(d)) {
                Some(d) => (d["key"].as_str().unwrap_or("").to_owned(), size),
                None => {
                    let mut k = ["W", "D", "H"][axis].to_owned();
                    while defs.iter().any(|d| d["key"] == k.as_str()) {
                        k.push('2');
                    }
                    let round = (size * 10.).round() / 10.;
                    defs.push(json!({"key": k, "name": names[axis], "kind": "length", "unit": "mm", "expr": round,
                                     "limits": {"range": [(round * 0.5).max(1.), round * 2.]}}));
                    (k, round)
                }
            },
        },
    };
    if !defs.iter().any(|d| d["key"] == param.as_str()) {
        return Err(err(format!("{} has no parameter {param}", t.name)));
    }
    let before: Vec<(String, String)> = try_values(&t, None, &Map::new()).into_iter().filter(|(_, e)| !e.is_empty()).collect();
    let round = |v: f64| (v * 10.).round() / 10.;
    let mut list = existing;
    let plane = json!({"param": param, "at": [round(at.x), round(at.y), round(at.z)], "normal": [unit.x, unit.y, unit.z],
                       "saved": saved, "side": if side == "both" { "both" } else { "far" }});
    match moved {
        Some(i) => list[i] = plane,
        None => list.push(plane),
    }
    t.values.insert("params".into(), json!(defs));
    t.values.insert("stretch".into(), json!(list));
    // Refused like any template whose stretch inverts a type (Try values).
    if let Some(bad) = try_values(&t, None, &Map::new()).into_iter().find(|f| !f.1.is_empty() && !before.contains(f)) {
        return Err(err(format!("{}: {}", bad.0, bad.1)));
    }
    let py = history.py();
    let reply = component_template_set(history, &super::to_py(py, &t)?, None, None)?;
    reply.set_item("param", &param)?;
    Ok(reply)
}

/// What Swap component… would carry and lose for the first copy, before
/// the swap: `{type, carry: [names], lose: [names]}`.
#[pyfunction]
fn component_swap_preview<'p>(scene: &Obj<'p>, placement: &Obj<'p>, item: &Obj<'p>) -> PyResult<Obj<'p>> {
    let py = scene.py();
    let t = checked(&super::json(item)?)?;
    let g = if placement.hasattr("uid")? { placement.clone() } else { scene.call_method1("resolve_occurrence", (vec![placement.extract::<String>()?],))? };
    let Some(state) = (!g.is_none()).then(|| copy_state(&g)).transpose()?.flatten() else { return Ok(py.None().into_bound(py)) };
    let Some(old) = template(scene, state.get("preset").and_then(Value::as_str).unwrap_or(""))? else { return Ok(py.None().into_bound(py)) };
    let (ty, _, carry, lose) = swap_values(&old, &state, &t, None).map_err(err)?;
    let shown = match (&ty, t.table()) {
        (Some(id), Some(tb)) => tb.find(id).map(|(_, r)| tb.key_label(r)).unwrap_or_else(|| id.clone()),
        _ => String::new(),
    };
    to_py_value(py, &json!({"type": ty, "type_label": shown, "carry": carry, "lose": lose}))
}

#[pyfunction]
fn component_templates<'p>(scene: &Obj<'p>) -> PyResult<Obj<'p>> {
    let py = scene.py();
    let t = current(py, root(scene)?).unwrap_or_default();
    let mut rows: Vec<_> = t.presets.values().filter(|p| p.primitive == "component").map(|p| json!(p)).collect();
    rows.extend(super::linked_templates::catalogue(scene)?);
    super::to_py(py, &rows)
}

/// Where a master's drawn sweep keeps its recipe (captured by Make
/// parametric, when the placement its row drove is replaced by copies).
const EXT_RECIPE: &str = "built.recipe";

/// Capture the recipes of a master's drawn sweeps onto its parts, so Drive
/// from… finds them when their rows are gone (depth first).
fn capture_recipes(scene: &Obj<'_>, t: &LiveTable, g: &Obj<'_>) -> PyResult<()> {
    let kids = g.getattr("children")?;
    if kids.is_none() {
        return Ok(());
    }
    for c in kids.try_iter()? {
        let c = c?;
        match recipe_of_row(scene, t, &c)? {
            Some(recipe) => {
                let ext = metadata(&c)?;
                ext.set_item(EXT_RECIPE, super::to_py(scene.py(), &recipe)?)?;
                c.setattr("ext", ext)?;
            }
            None => capture_recipes(scene, t, &c)?,
        }
    }
    Ok(())
}

/// The words for a cut a recipe does not carry (it would be lost).
fn cut_words(c: &cut::Cutter) -> &'static str {
    match c {
        cut::Cutter::Hole(_) => "hole",
        cut::Cutter::Body(_) => "cut by another body",
        cut::Cutter::Section(_) => "section cut",
        cut::Cutter::Opening(_) => "opening",
        cut::Cutter::Repeat(_) => "cut by a Repeat",
        cut::Cutter::Block(_) => "notch",
        cut::Cutter::Plane(_) | cut::Cutter::Bisector(_) => "end cut",
    }
}

/// A sweep placement's recipe as data: `{sweep, path: {points, closed},
/// ends, missing}`. Its end cuts (trims, mitres) go with it, posed from the
/// ends they trim; a cut the recipe cannot carry (a hole, a notch) is named
/// in `missing`, so Drive from… refuses it rather than losing the cut.
fn recipe_of_row(scene: &Obj<'_>, t: &LiveTable, child: &Obj<'_>) -> PyResult<Option<Value>> {
    let ext = child.getattr("ext")?;
    if ext.is_none() {
        return Ok(None);
    }
    let link = ext.call_method1("get", ("built.live",))?;
    if link.is_none() {
        return Ok(None);
    }
    let Some(uid) = link.call_method1("get", ("row",))?.extract::<Option<String>>()? else { return Ok(None) };
    let Some(row) = t.rows.get(&uid).filter(|r| r.kind == "sweep") else { return Ok(None) };
    let Some(spec) = row.sweep.as_ref() else { return Ok(None) };
    let Some(points) = reference::sweep_path(scene, t, row, &spec.path)? else { return Ok(None) };
    if points.len() < 2 {
        return Ok(None);
    }
    let mut sweep = serde_json::to_value(&**spec).map_err(err)?;
    if let Some(o) = sweep.as_object_mut() {
        for k in ["path", "preset", "preset_uid", "preset_rev", "preset_definition", "type_item", "cut_definitions"] {
            o.remove(k);
        }
    }
    // A section drawn in a sketch travels with the part.
    if let Some(sk) = &spec.profile.sketch {
        if let Some(src) = t.rows.get(sk) {
            sweep["profile"]["drawing"] = json!(src);
            sweep["profile"].as_object_mut().map(|o| o.remove("sketch"));
        }
    }
    let mut missing: Vec<String> = Vec::new();
    let ends = match cut::end_planes(scene, t, row, &points, &mut None)? {
        Ok(planes) => ends_of(&planes, &points, spec.path.closed),
        Err(state) => {
            missing.push(format!("end cut ({state})"));
            Vec::new()
        }
    };
    for id in &row.cuts {
        match t.rows.get(id) {
            Some(c) if c.on == Some(false) => {}
            Some(c) => match &c.cutter {
                Some(cut::Cutter::Plane(_) | cut::Cutter::Bisector(_)) | None => {}
                Some(k) => missing.push(cut_words(k).to_owned()),
            },
            None => missing.push("a cut that is gone".into()),
        }
    }
    missing.dedup();
    Ok(Some(json!({"sweep": sweep, "path": {"points": points, "closed": spec.path.closed}, "ends": ends, "missing": missing})))
}

/// A drawn sweep in the master as a recipe part's data: its section, path,
/// end cuts and its placement in the master's frame through every assembly
/// above it (`xform`; the master is never edited).
fn part_of_master(scene: &Obj<'_>, t: &LiveTable, child: &Obj<'_>, above: DMat4) -> PyResult<Option<Value>> {
    let ext = child.getattr("ext")?;
    let saved = if ext.is_none() { None } else { Some(ext.call_method1("get", (EXT_RECIPE,))?).filter(|v| !v.is_none()) };
    let recipe = match saved {
        Some(v) => Some(super::json::<Value>(&v)?),
        None => recipe_of_row(scene, t, child)?,
    };
    let Some(recipe) = recipe else { return Ok(None) };
    let uid: String = child.getattr("uid")?.extract()?;
    let name: String = child.getattr("name")?.extract::<Option<String>>()?.filter(|n| !n.is_empty()).unwrap_or_else(|| "Part".into());
    Ok(Some(json!({"key": format!("part-{}", &uid[..uid.len().min(8)]), "name": name, "replaces": uid,
        "sweep": recipe["sweep"], "path": recipe["path"], "ends": recipe["ends"], "missing": recipe["missing"],
        "xform": (above * matrix_of(child)?).to_cols_array(), "fields": {}})))
}

/// The master's drawn sweeps (not lifted yet), depth first, at any depth
/// of its assemblies.
fn master_parts(scene: &Obj<'_>, t: &LiveTable, g: &Obj<'_>, above: DMat4, gone: &BTreeSet<String>, out: &mut Vec<Value>) -> PyResult<()> {
    let kids = g.getattr("children")?;
    if kids.is_none() {
        return Ok(());
    }
    for c in kids.try_iter()? {
        let c = c?;
        if gone.contains(&c.getattr("uid")?.extract::<String>()?) {
            continue;
        }
        match part_of_master(scene, t, &c, above)? {
            Some(item) => out.push(item),
            None => master_parts(scene, t, &c, above * matrix_of(&c)?, gone, out)?,
        }
    }
    Ok(())
}

/// The master a template draws from, if it has one.
pub(super) fn master_of<'p>(scene: &Obj<'p>, t: &presets::Preset) -> PyResult<Option<Obj<'p>>> {
    let Some(master) = t.values.get("master").and_then(Value::as_str) else { return Ok(None) };
    Ok(scene.getattr("kept_components")?.try_iter()?.flatten().find(|k| k.getattr("uid").is_ok_and(|u| u.eq(master).unwrap_or(false))))
}

/// Every recipe part of a template: its own (lifted, `contents[].sweep`)
/// and the master's drawn sweeps.
fn all_recipe_parts(scene: &Obj<'_>, t: &presets::Preset) -> PyResult<Vec<Value>> {
    let mut out: Vec<Value> = t.values.get("contents").and_then(Value::as_array).into_iter().flatten().filter(|c| c["sweep"].is_object()).cloned().collect();
    if let Some(source) = master_of(scene, t)? {
        let table = current(scene.py(), root(scene)?).unwrap_or_default();
        master_parts(scene, &table, &source, DMat4::IDENTITY, &replaced(t), &mut out)?;
    }
    Ok(out)
}

/// The volume (m³) and box of a mesh in its own frame.
fn measure(mesh: &Obj<'_>) -> PyResult<(f64, DVec3, DVec3)> {
    let xyz = |v: &Obj<'_>| -> PyResult<DVec3> { Ok(DVec3::new(v.call_method0("x")?.extract()?, v.call_method0("y")?.extract()?, v.call_method0("z")?.extract()?)) };
    let mut volume = 0.;
    for f in mesh.getattr("faces")?.try_iter()? {
        let f = f?;
        if f.getattr("interior")?.is_truthy()? {
            continue;
        }
        for tri in f.call_method0("triangulate")?.try_iter()? {
            let tri = tri?;
            let (a, b, c) = (xyz(&tri.get_item(0)?)?, xyz(&tri.get_item(1)?)?, xyz(&tri.get_item(2)?)?);
            volume += a.dot(b.cross(c)) / 6.;
        }
    }
    let (mut lo, mut hi) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
    for v in mesh.getattr("vertices")?.try_iter()? {
        let p = xyz(&v?.getattr("position")?)?;
        lo = lo.min(p);
        hi = hi.max(p);
    }
    Ok((volume.abs(), lo, hi))
}

/// Whether a master part's recipe gives the part as it is (Drive from…
/// refuses to lift it otherwise): the cut it cannot carry, else the
/// volume or extent that differs, in words.
fn reproduces(scene: &Obj<'_>, t: &presets::Preset, item: &Value) -> PyResult<Result<(), String>> {
    let name = item["name"].as_str().unwrap_or("The part").to_owned();
    let missing: Vec<&str> = item["missing"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !missing.is_empty() {
        return Ok(Err(format!("{name}: its {} is not part of its recipe; driving it would lose it", missing.join(" and "))));
    }
    let Some(uid) = item["replaces"].as_str() else { return Ok(Ok(())) };
    let Some(master) = master_of(scene, t)? else { return Ok(Ok(())) };
    let mut found = HashMap::new();
    let gone = BTreeSet::from([uid.to_owned()]);
    find_replaced(&master, &master, &gone, &mut found)?;
    let Some(child) = found.remove(uid) else { return Ok(Ok(())) };
    let (sweep, points, planes) = match recipe_sweep(item, &name) {
        Ok(v) => v,
        Err(e) => return Ok(Err(e)),
    };
    let part = RecipePart { key: String::new(), name: name.clone(), sweep, points, planes, xform: DMat4::IDENTITY, replaces: None, material: None };
    let made = match recipe_mesh(scene.py(), &part) {
        Ok(m) => m,
        Err(e) => return Ok(Err(e.to_string())),
    };
    let (v0, lo0, hi0) = measure(&child.getattr("mesh")?)?;
    let (v1, lo1, hi1) = measure(&made)?;
    let size = (hi0 - lo0).length().max(1e-3);
    if (v1 - v0).abs() > 1e-6 * v0.max(1e-9) + 1e-12 || lo0.distance(lo1) > 1e-6 * size + 1e-7 || hi0.distance(hi1) > 1e-6 * size + 1e-7 {
        let m3 = |v: f64| format!("{} m³", built_types::show_number((v * 1e6).round() / 1e6));
        return Ok(Err(format!("{name}: its recipe gives {} where the part is {} (an edit or cut it does not carry); driving it would change it", m3(v1), m3(v0))));
    }
    Ok(Ok(()))
}

/// The recipe parts of a parametric copy, each with the numbers Drive
/// from… offers (board B3): `[{key, name, fields: [{field, label, value,
/// expr, unit, domain}], refused}]`, values for this copy; `refused` names
/// what its recipe cannot carry.
#[pyfunction]
fn component_parts<'p>(scene: &Obj<'p>, placement: &Obj<'p>) -> PyResult<Obj<'p>> {
    let py = scene.py();
    let g = if placement.hasattr("uid")? { placement.clone() } else { scene.call_method1("resolve_occurrence", (vec![placement.extract::<String>()?],))? };
    let Some(state) = (if g.is_none() { None } else { copy_state(&g)? }) else { return Ok(py.None().into_bound(py)) };
    let Some(t) = template(scene, state.get("preset").and_then(Value::as_str).unwrap_or(""))? else { return Ok(py.None().into_bound(py)) };
    let values = state.get("values").and_then(Value::as_object).cloned().unwrap_or_default();
    let r = resolve(&t, state.get("type").and_then(Value::as_str), &values).map_err(err)?;
    let mut out = Vec::new();
    for item in all_recipe_parts(scene, &t)? {
        let mut now = item.clone();
        for (field, e) in item["fields"].as_object().into_iter().flatten() {
            if let Ok(v) = r.field(e) {
                set_recipe_field(&mut now, field, v).ok();
            }
        }
        let fields: Vec<Value> = recipe_fields(&now)
            .into_iter()
            .map(|(f, label, v, d)| json!({"field": f, "label": label, "value": v, "expr": item["fields"].get(&f), "unit": d.unit, "domain": d.to_json()}))
            .collect();
        let missing: Vec<&str> = item["missing"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let refused = (!missing.is_empty()).then(|| format!("Its {} is not part of its recipe", missing.join(" and ")));
        out.push(json!({"key": item["key"], "name": item["name"], "fields": fields, "refused": refused}));
    }
    to_py_value(py, &json!(out))
}

/// Drive from… (board B3): one number of a recipe part follows an
/// expression of the component's parameters (`expr`; none returns it to a
/// plain number). A drawn sweep of the master becomes a recipe part of the
/// template the first time (its geometry as drawn, its end cuts carried,
/// in its place in the assembly), refused when its recipe would not give
/// the part as it is; every copy is re-evaluated in the same step, each
/// value set running the recipe once.
#[pyfunction]
#[pyo3(signature = (history, placement, part, field, expr=None))]
fn component_drive<'p>(history: &Obj<'p>, placement: &Obj<'p>, part: &str, field: &str, expr: Option<&Obj<'p>>) -> PyResult<Bound<'p, PyDict>> {
    let py = history.py();
    let scene = history.getattr("scene")?;
    let g = groups_of(history, &pyo3::types::PyList::new(py, [placement])?.into_any())?.remove(0);
    let state = copy_state(&g)?.ok_or_else(|| err("Not a parametric component"))?;
    let mut t = template(&scene, state.get("preset").and_then(Value::as_str).unwrap_or(""))?.ok_or_else(|| err("Its template is missing from this model"))?;
    let all = all_recipe_parts(&scene, &t)?;
    let item = all.iter().find(|c| c["key"] == part).cloned().ok_or_else(|| err("No such part"))?;
    if !recipe_fields(&item).iter().any(|(f, ..)| f == field) {
        return Err(err(format!("{}: not a number of this part", field)));
    }
    let e: Option<Value> = match expr.filter(|e| !e.is_none()) {
        Some(e) => {
            let v: Value = super::json(e)?;
            match &v {
                Value::String(s) if s.trim().is_empty() => None,
                Value::String(s) => Some(json!(s.trim().trim_start_matches('=').trim())),
                Value::Number(_) => Some(v.clone()),
                _ => return Err(err("Drive from: expected an expression")),
            }
        }
        None => None,
    };
    let lifted = t.values.get("contents").and_then(Value::as_array).is_some_and(|l| l.iter().any(|c| c["key"] == part));
    if !lifted {
        if let Err(why) = reproduces(&scene, &t, &item)? {
            return Err(err(why));
        }
    }
    let contents = t.values.entry("contents".to_owned()).or_insert_with(|| json!([]));
    let list = contents.as_array_mut().ok_or_else(|| err("Invalid contents"))?;
    let at = match list.iter().position(|c| c["key"] == part) {
        Some(i) => i,
        None => {
            list.push(item);
            list.len() - 1
        }
    };
    let entry = &mut list[at];
    if !entry["fields"].is_object() {
        entry["fields"] = json!({});
    }
    match e {
        Some(e) => entry["fields"][field] = e,
        None => {
            // Back to a plain number: the value it has for this copy.
            let values = state.get("values").and_then(Value::as_object).cloned().unwrap_or_default();
            let r = resolve(&t.clone(), state.get("type").and_then(Value::as_str), &values).map_err(err)?;
            let entry = &mut t.values.get_mut("contents").unwrap().as_array_mut().unwrap()[at];
            if let Some(old) = entry["fields"].as_object_mut().and_then(|f| f.remove(field)) {
                let v = expr::field(&old, &r.numbers, &expr::Values::new()).map_err(err)?;
                set_recipe_field(entry, field, v).map_err(err)?;
            }
        }
    }
    component_template_set(history, &super::to_py(py, &t)?, None, None)
}

/// One parameter of a template copy as a schedule reads it
/// (docs/documentation.md §4.3): its value, and where an edit would go.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ParamFact {
    pub key: String,
    pub label: String,
    pub kind: String,
    pub unit: String,
    pub number: Option<f64>,
    pub text: Option<String>,
    /// The type table column that sets it: a type value.
    pub column: Option<String>,
    /// A type value this copy edits away from its type.
    pub custom: bool,
    /// Its formula, when it follows other parameters.
    pub formula: Option<String>,
    pub range: Option<(f64, f64)>,
    pub choices: Vec<String>,
}

/// What a schedule reads of a template copy, as the inspector's
/// `component_info` reads it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct CopyFacts {
    pub template: String,
    pub template_name: String,
    pub missing: bool,
    pub type_id: Option<String>,
    pub type_name: String,
    pub type_label: String,
    pub params: Vec<ParamFact>,
    /// A Repeat's copy (its edits go through the Repeat).
    pub repeat: bool,
    /// The template's plan symbol part's name, if it has one.
    pub symbol: String,
}

/// Reads template copies against the model's live table, loaded once.
pub(crate) struct CopyReader {
    table: Option<LiveTable>,
}

impl CopyReader {
    pub(crate) fn new(scene: &Obj<'_>) -> PyResult<Self> {
        Ok(Self { table: current(scene.py(), root(scene)?) })
    }

    pub(crate) fn template(&self, uid: &str) -> Option<&presets::Preset> {
        self.table.as_ref()?.presets.get(uid)
    }

    /// A live member's section, as its type names it ("HEA 200"), else its
    /// catalogue name or built-in label ("I section").
    pub(crate) fn member_type(&self, uid: &str) -> Option<String> {
        let t = self.table.as_ref()?;
        let row = t.rows.get(t.owners.get(uid)?)?;
        let profile = &row.sweep.as_ref()?.profile;
        profile.type_ref.as_ref().map(|r| r.name.clone()).filter(|n| !n.is_empty()).or_else(|| profile.name().map(str::to_owned))
    }

    pub(crate) fn read(&self, g: &Obj<'_>) -> PyResult<Option<CopyFacts>> {
        let py = g.py();
        let uid: String = g.getattr("uid")?.extract().unwrap_or_default();
        let mut state = copy_state(g)?;
        let mut repeat = false;
        if let Some(t) = &self.table {
            if let Some(address) = repeat::copies::address(t, &uid) {
                let row = &t.rows[&address.repeat];
                let member = repeat::copies::source_member(t, &row.uid, &address.part);
                if let Some(source) = member.as_ref().and_then(|u| group(py, t, u)) {
                    state = copy_state(&source)?;
                }
                if let (Some(s), Some(edit)) = (&mut state, row.manual.get(&uid).filter(|m| !m.review)) {
                    overlay_values(s, &edit.values);
                }
                repeat = true;
            }
        }
        let Some(state) = state else { return Ok(None) };
        let tuid = state.get("preset").and_then(Value::as_str).unwrap_or("").to_owned();
        let Some(t) = self.template(&tuid) else {
            return Ok(Some(CopyFacts { template: tuid, missing: true, repeat, ..Default::default() }));
        };
        let cols = columns(t);
        let table = t.table();
        let own = state.get("values").and_then(Value::as_object).cloned().unwrap_or_default();
        let type_id = state.get("type").and_then(Value::as_str).map(String::from);
        let r = resolve(t, type_id.as_deref(), &own).unwrap_or_default();
        let row = type_id.as_deref().and_then(|id| table.as_ref()?.find(id).map(|(_, r)| r.clone()));
        let (type_name, type_label) = match (&row, &table) {
            (Some(row), Some(tb)) => (tb.type_name(&t.name, row), tb.key_label(row)),
            _ => (t.name.clone(), String::new()),
        };
        let params = params(t)
            .iter()
            .map(|d| {
                let key = d["key"].as_str().unwrap_or("").to_owned();
                let range = d["limits"]["range"].as_array().and_then(|a| Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?)));
                ParamFact {
                    label: d["name"].as_str().unwrap_or(&key).to_owned(),
                    kind: kind_of(d).to_owned(),
                    unit: d["unit"].as_str().unwrap_or("").to_owned(),
                    number: r.numbers.get(&key).copied(),
                    text: r.texts.get(&key).cloned(),
                    column: cols.get(&key).filter(|_| row.is_some()).cloned(),
                    custom: r.custom.contains(&key),
                    formula: formula(d).then(|| d["expr"].as_str().unwrap_or("").to_owned()),
                    range,
                    choices: d["choices"].as_array().into_iter().flatten().filter_map(|c| c.as_str().map(String::from).or_else(|| c["value"].as_str().map(String::from))).collect(),
                    key,
                }
            })
            .collect();
        let symbol = t.values.get("contents").and_then(Value::as_array).into_iter().flatten()
            .find(|c| c.get("plan_symbol").is_some())
            .and_then(|c| c["name"].as_str().or(c["key"].as_str()))
            .unwrap_or("")
            .to_owned();
        Ok(Some(CopyFacts { template: tuid, template_name: t.name.clone(), missing: false, type_id, type_name, type_label, params, repeat, symbol }))
    }
}

/// Change one value of a type row of a template's table, every copy of
/// that type following, in one History step (a schedule's type cell,
/// docs/documentation.md §4.3; the same step as an edited table).
pub(crate) fn set_type_value<'p>(history: &Obj<'p>, template_uid: &str, type_id: &str, column: &str, value: Value) -> PyResult<Bound<'p, PyDict>> {
    let scene = history.getattr("scene")?;
    let mut t = template(&scene, template_uid)?.ok_or_else(|| err("The component's template is missing from this model"))?;
    let mut table = t.table().ok_or_else(|| err(format!("{} has no type table", t.name)))?;
    let (i, _) = table.find(type_id).ok_or_else(|| err(format!("{} has no type {type_id}", t.name)))?;
    table.rows[i].values.insert(column.to_owned(), value);
    if let Some(p) = table.validate().into_iter().next() {
        return Err(err(p.message));
    }
    t.types = Some(table.to_value());
    commit_template(history, t, None, None, None, false)
}

/// How many copies follow each (template, type) in the model.
pub(crate) fn type_counts(scene: &Obj<'_>) -> PyResult<BTreeMap<(String, Option<String>), usize>> {
    let py = scene.py();
    let mut out = BTreeMap::new();
    for g in py.import("built_core")?.call_method1("purge_iter_groups", (scene.getattr("groups")?,))?.try_iter()? {
        if let Some(s) = copy_state(&g?)? {
            let key = (s.get("preset").and_then(Value::as_str).unwrap_or("").to_owned(), s.get("type").and_then(Value::as_str).map(String::from));
            *out.entry(key).or_default() += 1;
        }
    }
    Ok(out)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<ComponentStep>()?;
    m.add_function(wrap_pyfunction!(linked::component_duplicate_locally, m)?)?;
    m.add_function(wrap_pyfunction!(linked::component_source_mount, m)?)?;
    m.add_function(wrap_pyfunction!(component_parts, m)?)?;
    m.add_function(wrap_pyfunction!(component_drive, m)?)?;
    m.add_function(wrap_pyfunction!(component_set, m)?)?;
    m.add_function(wrap_pyfunction!(component_save_type, m)?)?;
    m.add_function(wrap_pyfunction!(family_swap, m)?)?;
    m.add_function(wrap_pyfunction!(stretch_definition, m)?)?;
    m.add_function(wrap_pyfunction!(stretch_check, m)?)?;
    m.add_function(wrap_pyfunction!(component_template_set, m)?)?;
    m.add_function(wrap_pyfunction!(component_copy, m)?)?;
    m.add_function(wrap_pyfunction!(component_info, m)?)?;
    m.add_function(wrap_pyfunction!(component_try, m)?)?;
    m.add_function(wrap_pyfunction!(component_make_parametric, m)?)?;
    m.add_function(wrap_pyfunction!(component_template, m)?)?;
    m.add_function(wrap_pyfunction!(component_swap, m)?)?;
    m.add_function(wrap_pyfunction!(component_stretch_plane, m)?)?;
    m.add_function(wrap_pyfunction!(component_swap_preview, m)?)?;
    m.add_function(wrap_pyfunction!(component_templates, m)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bench() -> presets::Preset {
        serde_json::from_value(json!({
            "uid": "00000000000000a1", "name": "Workbench", "pack": "", "primitive": "component", "rev": 1, "locks": {}, "record": {"class": "IfcFurniture"},
            "values": {
                "params": [
                    {"key": "W", "name": "Width", "kind": "length", "unit": "mm", "expr": 1800, "limits": {"range": [1200, 2400]}},
                    {"key": "D", "name": "Depth", "kind": "length", "unit": "mm", "expr": 700},
                    {"key": "H", "name": "Height", "kind": "length", "unit": "mm", "expr": 900},
                    {"key": "slats", "name": "Shelf slats", "unit": "count", "expr": "floor((W - 100) / 150, 1)"},
                    {"key": "drawer", "name": "Drawer", "kind": "choice", "choices": ["None", "Left", "Right", "Both"], "expr": "Left"},
                    {"key": "top", "name": "Top", "kind": "material", "expr": "Oak"}],
                "contents": [
                    {"key": "top", "name": "Top", "box": {"size": ["W", "D", 40], "at": [0, 0, "H - 40"]}, "material": "top"},
                    {"key": "slat", "name": "Shelf slat", "box": {"size": [100, "D - 60", 20], "at": [30, 30, 150]}, "repeat": {"count": "slats", "step": ["(W - 160) / max(slats - 1, 1)", 0, 0]}},
                    {"key": "drawer_l", "name": "Drawer left", "box": {"size": [500, 400, 150], "at": [120, 0, "H - 200"]}, "when": "drawer == 'Left' or drawer == 'Both'"},
                    {"key": "drawer_r", "name": "Drawer right", "box": {"size": [500, 400, 150], "at": ["W - 620", 0, "H - 200"]}, "when": "drawer == 'Right' or drawer == 'Both'"}],
                "ifc": {"map": [{"from": "drawer", "to": "Pset_FurnitureTypeCommon.Style", "on": "occurrence"}, {"from": "W", "to": "Pset_FurnitureTypeCommon.NominalLength"}]}},
            "types": {"v": 1, "label": "W", "columns": [
                {"key": "W", "label": "Width", "kind": "length", "unit": "mm", "pick": 1},
                {"key": "D", "label": "Depth", "kind": "length", "unit": "mm"},
                {"key": "H", "label": "Height", "kind": "length", "unit": "mm"}],
                "rows": [{"id": "1200", "values": {"W": 1200, "D": 600, "H": 900}}, {"id": "1800", "values": {"W": 1800, "D": 700, "H": 900}}]}
        })).unwrap()
    }

    #[test]
    fn a_column_is_set_by_the_type_and_everything_else_per_copy() {
        let t = bench();
        bench().check().unwrap();
        let r = resolve(&t, Some("1200"), &Map::new()).unwrap();
        assert_eq!(r.numbers["W"], 1200.);
        assert_eq!(r.numbers["D"], 600.);
        assert_eq!(r.numbers["slats"], 7., "slats = floor((1200 - 100) / 150)");
        assert_eq!(r.texts["drawer"], "Left");
        assert!(r.custom.is_empty());
        // A copy's own value of a column is Custom; a per-copy one is not.
        let mine = json!({"W": 1650, "drawer": "both"}).as_object().cloned().unwrap();
        let r = resolve(&t, Some("1200"), &mine).unwrap();
        assert_eq!(r.custom, ["W"]);
        assert_eq!(r.texts["drawer"], "Both", "choices compare without case");
        assert_eq!(r.numbers["slats"], 10.);
        // Values outside the range are clamped and named.
        let wide = json!({"W": 3000}).as_object().cloned().unwrap();
        let r = resolve(&t, None, &wide).unwrap();
        assert_eq!(r.numbers["W"], 2400.);
        assert_eq!(r.limited, ["W"]);
        assert!(resolve(&t, Some("9999"), &Map::new()).is_err());
    }

    #[test]
    fn parts_follow_values_and_show_when() {
        let t = bench();
        let both = json!({"drawer": "Both"}).as_object().cloned().unwrap();
        let r = resolve(&t, Some("1800"), &both).unwrap();
        let p = parts(&t, &r).unwrap();
        assert_eq!(p.iter().filter(|p| p.name == "Shelf slat").count(), 11);
        assert!(p.iter().any(|p| p.key == "drawer_l") && p.iter().any(|p| p.key == "drawer_r"));
        let top = p.iter().find(|p| p.key == "top").unwrap();
        assert_eq!(top.size, [1800., 700., 40.]);
        assert_eq!(top.min[2], 860.);
        assert_eq!(top.material.as_deref(), Some("Oak"));
        let last = p.iter().filter(|p| p.name == "Shelf slat").last().unwrap();
        assert!((last.min[0] - (30. + 1640.)).abs() < 1e-9, "the last slat ends at the far rail");
        let none = json!({"drawer": "None"}).as_object().cloned().unwrap();
        let p = parts(&t, &resolve(&t, Some("1800"), &none).unwrap()).unwrap();
        assert!(!p.iter().any(|p| p.key.starts_with("drawer")));
    }

    #[test]
    fn equal_values_share_a_key() {
        let t = bench();
        let a = resolve(&t, Some("1800"), &Map::new()).unwrap();
        let b = resolve(&t, None, &json!({"W": 1800, "D": 700}).as_object().cloned().unwrap()).unwrap();
        assert_eq!(value_key(&t, &a), value_key(&t, &b));
        let c = resolve(&t, Some("1200"), &Map::new()).unwrap();
        assert_ne!(value_key(&t, &a), value_key(&t, &c));
    }

    #[test]
    fn stretch_planes_move_the_far_side() {
        let planes = [json!({"param": "W", "at": [900, 0, 0], "normal": [1, 0, 0], "saved": 1800, "side": "far"}),
                      json!({"param": "H", "at": [0, 0, 1000], "normal": [0, 0, 1], "saved": 2100, "side": "both"})];
        let r = Resolved { numbers: expr::Values::from([("W".into(), 2000.), ("H".into(), 2300.)]), ..Default::default() };
        let s = stretches(&planes, &r).unwrap();
        assert_eq!(stretched(DVec3::new(1800., 0., 2100.), &s), DVec3::new(2000., 0., 2200.));
        assert_eq!(stretched(DVec3::new(100., 0., 0.), &s), DVec3::new(100., 0., -100.));
        assert_eq!(stretched(DVec3::new(900., 0., 1000.), &s), DVec3::new(900., 0., 1000.), "on both planes: stays");
        let same = Resolved { numbers: expr::Values::from([("W".into(), 1800.), ("H".into(), 2100.)]), ..Default::default() };
        assert!(stretches(&planes, &same).unwrap().is_empty());
    }

    #[test]
    fn try_values_names_the_part_and_the_limit() {
        let mut t = bench();
        // A rail that cannot be shorter than 0: fails at the small end.
        t.values.get_mut("contents").unwrap().as_array_mut().unwrap().push(json!({"key": "rail", "name": "Rail", "box": {"size": ["W - 1300", 30, 30]}}));
        let cases = try_values(&t, Some("1800"), &Map::new());
        let failed: Vec<_> = cases.iter().filter(|c| !c.1.is_empty()).collect();
        assert!(failed.iter().any(|c| c.0.starts_with("Width 1200 (min)") && c.1 == "Rail: width -100 mm"), "{failed:?}");
        assert!(cases.iter().any(|c| c.0 == "Workbench 1200" && !c.1.is_empty()));
        assert!(cases.iter().any(|c| c.0 == "Drawer Both" && c.1.is_empty()));
    }

    #[test]
    fn mapped_values_go_on_the_type_or_the_occurrence() {
        let t = bench();
        let r = resolve(&t, Some("1800"), &json!({"drawer": "Right"}).as_object().cloned().unwrap()).unwrap();
        let (ty, occ) = record_values(&t, Some("1800"), &r);
        assert_eq!(ty["psets"]["Pset_FurnitureTypeCommon"]["NominalLength"], 1800.0, "a column goes on the type");
        assert_eq!(occ["psets"]["Pset_FurnitureTypeCommon"]["Style"], "Right", "a per-copy value on the occurrence");
        assert_eq!(occ["psets"]["Built_Parameters"]["slats"], 11.0);
    }

    #[test]
    fn make_parametric_proposes_width_depth_height_and_the_first_type() {
        let p = proposal("Bench", "00000000000000b2", "00000000000000c3", DVec3::ZERO, DVec3::new(1.8, 0.7, 0.9), Some("IfcFurniture"));
        let t: presets::Preset = serde_json::from_value(p).unwrap();
        t.check().unwrap();
        let r = resolve(&t, Some("1800"), &Map::new()).unwrap();
        assert_eq!(r.numbers["W"], 1800.);
        assert!(stretches(t.values["stretch"].as_array().unwrap(), &r).unwrap().is_empty(), "the current size: nothing moves");
        let r = resolve(&t, Some("1800"), &json!({"W": 2000}).as_object().cloned().unwrap()).unwrap();
        let s = stretches(t.values["stretch"].as_array().unwrap(), &r).unwrap();
        assert_eq!(stretched(DVec3::new(1800., 0., 0.), &s).x, 2000.);
        assert_eq!(stretched(DVec3::new(0., 0., 0.), &s).x, 0.);
    }

    #[test]
    fn a_driven_recipe_part_is_evaluated_before_its_recipe_runs() {
        let mut t = bench();
        t.values.insert("contents".into(), json!([{
            "key": "rail", "name": "Rail",
            "sweep": {"profile": {"library": "basic/rectangle", "params": {"width": 40, "height": 30}}},
            "path": {"points": [[0.05, 0, 0.8], [1.55, 0, 0.8]]},
            "fields": {"length": "W - 100", "profile.params.height": "H / 30"}
        }]));
        let at = |w: f64| {
            let mut v = Map::new();
            v.insert("W".into(), json!(w));
            let r = resolve(&t, Some("1800"), &v).unwrap();
            let p = recipe_parts(&t, &r).unwrap().remove(0);
            (DVec3::from(p.points[1]).distance(DVec3::from(p.points[0])), p.sweep.profile.params["height"])
        };
        let (a, h) = at(1800.);
        assert!((a - 1.7).abs() < 1e-9 && (h - 30.).abs() < 1e-9);
        let (b, _) = at(1300.);
        assert!((b - 1.2).abs() < 1e-9, "{b}");
        // A value that breaks the part names it.
        let mut v = Map::new();
        v.insert("W".into(), json!(1200));
        t.values.get_mut("contents").unwrap()[0]["fields"]["length"] = json!("W - 2000");
        let r = resolve(&t, Some("1800"), &v).unwrap();
        let e = recipe_parts(&t, &r).err().unwrap();
        assert!(e.starts_with("Rail: length"), "{e}");
        let fields: Vec<String> = recipe_fields(&t.values["contents"][0]).into_iter().map(|f| f.0).collect();
        assert_eq!(fields, ["length", "rotation", "profile.params.height", "profile.params.width"]);
    }

    #[test]
    fn a_fields_unit_and_domain_come_from_its_geometry() {
        // Council G8: a slope is a percentage that may be 0, a fillet may be 0.
        let mut item = json!({"sweep": {"profile": {"library": "x", "params": {"slope": 8, "radius": 6, "width": 100}}},
                              "path": {"points": [[0, 0, 0], [1, 0, 0]]}});
        let fields = recipe_fields(&item);
        let unit = |f: &str| fields.iter().find(|x| x.0 == f).map(|x| x.3.unit).unwrap();
        assert_eq!((unit("length"), unit("rotation"), unit("profile.params.slope"), unit("profile.params.radius")), ("mm", "°", "%", "mm"));
        set_recipe_field(&mut item, "profile.params.slope", 0.).unwrap();
        set_recipe_field(&mut item, "profile.params.radius", 0.).unwrap();
        assert_eq!(item["sweep"]["profile"]["params"]["slope"], 0.0);
        assert_eq!(set_recipe_field(&mut item, "profile.params.slope", -1.).unwrap_err(), "slope -1%: must be at least 0%");
        assert_eq!(set_recipe_field(&mut item, "profile.params.slope", 100.).unwrap_err(), "slope 100%: must be less than 100%");
        assert_eq!(set_recipe_field(&mut item, "profile.params.width", 0.).unwrap_err(), "width 0 mm: must be more than 0 mm");
        set_recipe_field(&mut item, "rotation", -30.).unwrap();
    }

    #[test]
    fn a_bent_part_offers_its_section_but_no_length() {
        // Council G16: a path of several spans keeps its profile fields.
        let mut item = json!({"sweep": {"profile": {"library": "x", "params": {"width": 40, "height": 30}}},
                              "path": {"points": [[0, 0, 0], [1, 0, 0], [1, 1, 0.5]]}});
        let fields: Vec<String> = recipe_fields(&item).into_iter().map(|f| f.0).collect();
        assert_eq!(fields, ["rotation", "profile.params.height", "profile.params.width"]);
        assert!(set_recipe_field(&mut item, "length", 500.).unwrap_err().starts_with("length: only a part along one straight span"));
        set_recipe_field(&mut item, "profile.params.width", 60.).unwrap();
        let (_, points, _) = recipe_sweep(&item, "Guide").unwrap();
        assert_eq!(points.len(), 3, "the whole path is kept");
    }

    #[test]
    fn an_end_cut_rides_with_the_end_it_trims() {
        // Council G1: a mitre at the far end stays at the far end when the
        // part gets longer, at the same angle.
        let pts = [[0., 0., 0.], [2., 0., 0.]];
        let n = DVec3::new(1., 1., 0.).normalize();
        let mitre = cut::EndPlane { uid: "c".into(), end: true, span: 0, origin: DVec3::new(1., 0., 0.), normal: n };
        let ends = ends_of(&[mitre], &pts, false);
        let mut item = json!({"path": {"points": pts}, "ends": ends});
        let planes = planes_of(&item, &pts);
        assert!(planes[0].origin.distance(DVec3::new(1., 0., 0.)) < 1e-12 && planes[0].normal.distance(n) < 1e-12);
        set_recipe_field(&mut item, "length", 3000.).unwrap();
        let longer: Vec<[f64; 3]> = serde_json::from_value(item["path"]["points"].clone()).unwrap();
        let planes = planes_of(&item, &longer);
        assert!(planes[0].origin.distance(DVec3::new(2., 0., 0.)) < 1e-12, "1 m before the end, as drawn");
        assert!(planes[0].normal.distance(n) < 1e-12 && planes[0].end);
    }

    #[test]
    fn a_limit_says_the_label_the_bound_and_the_unit() {
        // Council E14: "Width held at 2400 mm, its maximum", never "W at its limit".
        let t = bench();
        let wide = json!({"W": 3000}).as_object().cloned().unwrap();
        let r = resolve(&t, None, &wide).unwrap();
        assert_eq!(limit_words(&t, "W", &r, Some(&json!(3000))), "Width held at 2400 mm, its maximum (3000 mm asked)");
        let r = resolve(&t, None, &json!({"W": 100}).as_object().cloned().unwrap()).unwrap();
        assert_eq!(limit_words(&t, "W", &r, Some(&json!(100))), "Width held at 1200 mm, its minimum (100 mm asked)");
        let r = resolve(&t, None, &json!({"drawer": "Diagonal"}).as_object().cloned().unwrap()).unwrap();
        assert_eq!(r.limited, ["drawer"]);
        assert_eq!(limit_words(&t, "drawer", &r, Some(&json!("Diagonal"))), "Drawer: Diagonal is not one of its choices · None is used");
    }

    #[test]
    fn save_as_type_keeps_the_exact_values_and_the_data_columns() {
        // Council E3: a catalogue column (cw) drives Width; an order code
        // drives nothing. The new row is the type's row with cw set to the
        // copy's exact width, its code kept.
        let mut t = bench();
        t.types = Some(json!({"v": 1, "label": "W", "columns": [
            {"key": "cw", "label": "Catalogue width", "kind": "length", "unit": "mm", "pick": 1, "drives": "W"},
            {"key": "D", "label": "Depth", "kind": "length", "unit": "mm"},
            {"key": "H", "label": "Height", "kind": "length", "unit": "mm"},
            {"key": "code", "label": "Order code", "kind": "text"}],
            "rows": [{"id": "1650", "values": {"cw": 1650, "D": 700, "H": 900, "code": "WB-1650"}, "aliases": ["bench"]}]}));
        let own = json!({"W": 1800.0004}).as_object().cloned().unwrap();
        let r = resolve(&t, Some("1650"), &own).unwrap();
        assert_eq!(r.custom, ["W"]);
        let table = saved_row(&t, Some("1650"), &r);
        let row = table.rows.last().unwrap();
        assert_eq!(row.values["cw"], json!(1800.0004), "exact, never the shown 3 decimals");
        assert_eq!(row.values["code"], "WB-1650");
        assert!(!row.values.contains_key("W") && row.aliases.is_empty());
        assert_eq!(row.id, "1800");
        assert_eq!(table.type_name("Workbench", row), "Workbench 1800");
        // The copy on that row is its type again: nothing Custom.
        t.types = Some(table.to_value());
        let back = resolve(&t, Some("1800"), &Map::new()).unwrap();
        assert!(back.custom.is_empty() && (back.numbers["W"] - 1800.0004).abs() < 1e-9 && back.numbers["slats"] == 11.);
    }
}
