// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, sync::LazyLock};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub uid: String,
    pub name: String,
    pub pack: String,
    pub primitive: String,
    pub values: BTreeMap<String, Value>,
    pub record: BTreeMap<String, Value>,
    #[serde(default)]
    pub naming: String,
    #[serde(default)]
    pub node: String,
    pub locks: BTreeMap<String, String>,
    pub rev: u64,
    /// Where an imported detail came from: `{"pack", "name", "rev", "hash"}`,
    /// kept with the document so the Library can offer its updates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Value>,
    /// A Library item with a type table (docs/general-base.md, Types): its
    /// columns and rows, as `built_types::Table`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub types: Option<Value>,
    /// A profile series of a pack (HEA): listed in Library › Profiles, not
    /// in Presets; its types are the sizes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub profile_item: bool,
}
impl Preset {
    /// The item's type table, when it has one.
    pub fn table(&self) -> Option<built_types::Table> {
        self.types.as_ref().and_then(|t| built_types::Table::from_value(t).ok())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RepeatPreset {
    pub uid: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub rev: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub definition: Option<Box<Preset>>,
}

pub(super) fn follower(row: &Row) -> Option<&str> {
    row.sweep
        .as_ref()
        .and_then(|s| s.preset_uid.as_deref())
        .or_else(|| row.joint.detail["uid"].as_str())
        .or_else(|| row.repeat.repeat_preset.as_ref().map(|p| p.uid.as_str()))
}

const REPEAT_FIELDS: &[&str] = &["rule", "ends", "measure", "orientation", "adapt"];

fn apply_repeat(row: &mut Row, p: &Preset, fixed_only: bool) -> PyResult<()> {
    let mut fields = json!(row.repeat);
    for (key, val) in &p.values {
        if !fixed_only || p.locks.get(key).is_some_and(|v| v == "fixed") {
            fields[key] = val.clone();
        }
    }
    row.repeat = serde_json::from_value(fields).map_err(error)?;
    row.repeat.repeat_preset = Some(RepeatPreset {
        uid: p.uid.clone(),
        name: p.name.clone(),
        rev: p.rev,
        definition: None,
    });
    Ok(())
}

pub(super) fn bind_repeat(scene: &Obj<'_>, t: &mut LiveTable, row: &mut Row) -> PyResult<()> {
    let Some(link) = &mut row.repeat.repeat_preset else {
        return Ok(());
    };
    let explicit = link.definition.take();
    let p = lookup(t, &link.uid)
        .or_else(|| explicit.as_deref().cloned())
        .filter(|p| p.uid == link.uid && p.primitive == "repeat")
        .ok_or_else(|| error("Missing Repeat preset"))?;
    let owner = group(scene.py(), t, &row.owner).ok_or_else(|| error("Unknown Repeat owner"))?;
    if explicit.is_some() || t.rows.get(&row.uid).and_then(|r| follower(r)) != Some(p.uid.as_str())
    {
        p.validate()?;
        apply_repeat(row, &p, false)?;
        p.record(&owner, false)?;
        Arc::make_mut(&mut t.presets).insert(p.uid.clone(), p);
    } else {
        let old = json!(t.rows[&row.uid].repeat);
        let new = json!(row.repeat);
        if let Some(key) = p
            .values
            .keys()
            .find(|k| p.locks.get(*k).is_some_and(|v| v == "fixed") && old[*k] != new[*k])
        {
            row.repeat.repeat_preset = None;
            owner
                .getattr("ifc")?
                .set_item("preset_note", format!("Detached from {}: {key}", p.name))?;
        }
    }
    Ok(())
}
#[derive(Deserialize)]
struct Pack {
    rows: Vec<Preset>,
}
/// Built's bundled presets: the starter set and the starter detail packs
/// (each a format 2 pack with its rows inline).
pub const PACK_FILES: &[&str] = &[
    include_str!("../../../../resources/presets/starter.builtpreset"),
    include_str!("../../../../resources/presets/packs/generic.builtpreset"),
    // Generic type tables (docs/general-base.md, Types): no trade content.
    include_str!("../../../../resources/presets/packs/types-examples.builtpreset"),
];
#[derive(Deserialize)]
struct PackFile {
    rows: Vec<Value>,
    #[serde(default)]
    pack: Value,
}
static BUILTINS: LazyLock<Pack> = LazyLock::new(|| load_packs(PACK_FILES));
fn load_packs(files: &[&str]) -> Pack {
    let mut rows = Vec::new();
    for text in files {
        let file: PackFile = serde_json::from_str(text).expect("bundled presets");
        for row in file.rows {
            let mut p: Preset = serde_json::from_value(row.clone()).expect("bundled preset");
            version_faces(&mut p, false);
            migrate_when(&mut p);
            migrate_symbols(&mut p);
            // A format 2 pack names where its rows come from, with whom.
            if let Some(id) = file.pack["id"].as_str() {
                p.source = Some(json!({"pack": id, "name": file.pack["name"], "version": file.pack["version"],
                    "rev": p.rev, "hash": row["hash"], "author": file.pack["author"], "licence": file.pack["licence"]}));
            }
            if let Some(pref) = file.pack.get("preference") {
                p.source.as_mut().expect("pack metadata")["preference"] = pref.clone();
            }
            rows.push(p);
        }
    }
    Pack { rows }
}
/// Resolve a legacy drawn-face label when it identifies a single curve.
pub fn bind_face_keys(t: &LiveTable, p: &mut Preset) {
    let Some(roles) = p
        .values
        .get_mut("rule")
        .and_then(|r| r.get_mut("roles")?.as_object_mut())
    else {
        return;
    };
    for role in roles.values_mut() {
        for face in role.get_mut("face").and_then(Value::as_array_mut).into_iter().flatten() {
            let Some(label) = face.as_str().filter(|s| !s.starts_with("curve/")) else {
                continue;
            };
            // These names also designate catalogue flats. Only a drawn-face key
            // can unambiguously restrict such a rule to a sketch.
            if matches!(
                label,
                "side"
                    | "top"
                    | "bottom"
                    | "web"
                    | "toe"
                    | "flange_inner"
                    | "flange_outer"
                    | "underside"
                    | "inner_side"
                    | "inner_top"
                    | "inner_bottom"
                    | "bore"
                    | "end"
            ) {
                continue;
            }
            let mut keys = t
                .rows
                .values()
                .filter(|r| r.kind == "sketch")
                .filter_map(|r| {
                    let outline = super::drawn_profile::outline(&json!(r), 24).ok()?;
                    Some(super::profile_faces::drawn(&outline))
                })
                .flatten()
                .filter(|f| f.label.as_deref() == Some(label))
                .map(|f| f.name);
            if let Some(key) = keys.next().filter(|_| keys.next().is_none()) {
                *face = json!(key);
            }
        }
    }
}

pub fn version_faces(p: &mut Preset, legacy: bool) {
    let Some(rule) = p.values.get_mut("rule").filter(|r| r.is_object()) else {
        return;
    };
    if rule.get("assembly").is_some() || rule.get("face_version").is_some() {
        return;
    }
    if legacy {
        for role in rule
            .get_mut("roles")
            .and_then(Value::as_object_mut)
            .into_iter()
            .flat_map(|r| r.values_mut())
        {
            if role["face"]
                .as_array()
                .is_some_and(|faces| faces.iter().any(|f| f == "top" || f == "side"))
            {
                role["legacy_channel_faces"] = json!(true);
            }
        }
    }
    rule["face_version"] = json!(2);
}

/// Junction and component contents switch with a Show when condition
/// (docs/components.md: `expr::condition`). Details saved before wrote the
/// bare on/off form, `"when": "<parameter>"`: read as `<parameter> != 0`,
/// and written so from then on. Returns whether anything changed.
pub fn migrate_when(p: &mut Preset) -> bool {
    let mut changed = false;
    if let Some(items) = p.values.get_mut("contents").and_then(Value::as_array_mut) {
        for item in items {
            let Some(key) = item.get("when").and_then(Value::as_str) else { continue };
            let key = key.trim();
            let bare = !key.is_empty()
                && key.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
                && !matches!(key, "and" | "or" | "not");
            if bare {
                item["when"] = json!(format!("{key} != 0"));
                changed = true;
            }
        }
    }
    changed
}
/// Hosted roles once named their opening's plan symbol (`symbol` on the
/// host role) and the app drew it. That drawing is now template data (a
/// `plan_symbol` part, live/plan_symbols.rs): a template whose host role
/// still names one and that has no plan symbol part gets the part that
/// draws the same shape, over its box parts' extent, and the role forgets
/// the word. This table is the only place those words remain.
const LEGACY_SYMBOLS: &[(&str, &str)] = &[
    // The leaf opened square to the face, from the hinge at the copy's
    // left, and the arc its tip draws back to the closed position.
    ("swing", r#"{"detail": "fine", "hides": [], "items": [
        {"line": {"from": ["x_min", "y_min"], "to": ["x_min", "y_min - (x_max - x_min)"]}},
        {"arc": {"center": ["x_min", "y_min"], "r": "x_max - x_min", "from": -90, "to": 0}}]}"#),
    // The glass line through the middle of the frame.
    ("sash", r#"{"detail": "fine", "hides": [], "items": [
        {"line": {"from": ["x_min", "(y_min + y_max) / 2"], "to": ["x_max", "(y_min + y_max) / 2"]}}]}"#),
];

pub fn migrate_symbols(p: &mut Preset) -> bool {
    let Some(role) = p.values.get_mut("roles").and_then(|r| r.get_mut("host")).and_then(Value::as_object_mut) else {
        return false;
    };
    let Some(word) = role.remove("symbol") else { return false };
    let has_part = p.values.get("contents").and_then(Value::as_array).is_some_and(|c| c.iter().any(super::plan_symbols::is_symbol));
    let shape = LEGACY_SYMBOLS.iter().find(|(w, _)| Some(*w) == word.as_str()).map(|(_, s)| s);
    if let (false, Some(shape)) = (has_part, shape) {
        let body: Value = serde_json::from_str(shape).expect("legacy plan symbol");
        let contents = p.values.entry("contents".into()).or_insert_with(|| json!([]));
        if let Some(items) = contents.as_array_mut() {
            let mut key = "plan".to_owned();
            while items.iter().any(|i| i["key"] == key.as_str()) {
                key.push('_');
            }
            items.push(json!({"key": key, "name": "Plan symbol", "plan_symbol": body}));
        }
    }
    true
}

/// A bundled preset or detail by uid.
pub fn builtin(uid: &str) -> Option<Preset> {
    BUILTINS.rows.iter().find(|p| p.uid == uid).cloned()
}

/// Every bundled preset, in the bundle's order.
pub fn builtins() -> impl Iterator<Item = &'static Preset> {
    BUILTINS.rows.iter()
}

fn error(msg: impl ToString) -> PyErr {
    PyValueError::new_err(msg.to_string())
}
impl Preset {
    /// The checks that need no geometry: identity, kind, locks, parameters.
    pub fn check(&self) -> Result<(), String> {
        if self.uid.len() != 16
            || !self.uid.bytes().all(|c| c.is_ascii_hexdigit())
            || self.name.trim().is_empty()
            || !matches!(
                self.primitive.as_str(),
                "sweep" | "cut" | "repeat" | "junction" | "component" | "template"
            )
            || self.locks.values().any(|v| v != "free" && v != "fixed")
        {
            return Err("Invalid preset".into());
        }
        if template::Template(self).use_kind() == "interaction" &&
            (self.values.contains_key("default_on") || self.values.get("rule").is_some_and(|rule|
                rule.get("default_on").is_some() || rule["roles"].as_object().is_some_and(|roles|
                    roles.values().any(|r| r.get("default_on").is_some())))) {
            return Err("An interaction default belongs to the model".into());
        }
        if matches!(self.primitive.as_str(),"junction" | "component" | "template") {
            // A component is a template with no required roles: the same
            // parameters, checked the same way (pass 8).
            let params = self
                .values
                .get("params")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let numbers: Vec<Value> = params
                .iter()
                .filter(|p| !matches!(p["kind"].as_str(), Some("choice" | "material" | "text")))
                .cloned()
                .collect();
            expr::validate(&numbers)?;
        }
        if self.primitive == "sweep" {
            if let Some(raw) = self.values.get("roles") {
                let rule: roles::Rule = serde_json::from_value(raw.clone()).map_err(|e| e.to_string())?;
                rule.validate()?;
            }
        }
        if self.primitive == "repeat"
            && self
                .values
                .keys()
                .any(|k| !REPEAT_FIELDS.contains(&k.as_str()))
        {
            return Err("Unknown Repeat preset field".into());
        }
        Ok(())
    }
    pub(super) fn validate(&self) -> PyResult<()> {
        self.check().map_err(error)?;
        if self.primitive == "sweep" {
            if self
                .record
                .get("class")
                .and_then(Value::as_str)
                .is_none_or(|class| !class.starts_with("Ifc"))
            {
                return Err(error("Choose an IFC class"));
            }
            // A preset with no profile acts on the profile in hand: probe it
            // with a plain section.
            let start = if self.values.contains_key("profile") { json!({"path":{"points":[]}}) } else { json!({"path":{"points":[]},"profile":{"library":"basic/i"}}) };
            if self.values.get("direction").is_some_and(|d| d != "vertical") {
                return Err(error("Unknown direction"));
            }
            let probe = self.apply_values(start, false)?;
            let section = probe.profile.outline(probe.segments).map_err(error)?;
            section.attachment(&probe.attachment).map_err(error)?;
        }
        Ok(())
    }
    pub(super) fn apply_values(&self, mut spec: Value, fixed_only: bool) -> PyResult<sweep::Sweep> {
        for (key, val) in &self.values {
            if !matches!(
                key.as_str(),
                "profile"
                    | "attachment"
                    | "rotation"
                    | "mirror"
                    | "segments"
                    | "corner"
                    | "cut_definitions"
                    | "depth"
                    | "edge"
                    | "shift"
                    | "fit"
                    // The member role rule (roles.rs): read from the preset,
                    // not written on the element.
                    | "roles"
                    // How the tool draws the path (`vertical`: a column).
                    | "direction"
                    // A hosted role (docs/components.md, Hosting): the
                    // member cuts its opening in a host it crosses.
                    | "host"
            ) {
                return Err(error("Unknown sweep preset field"));
            }
            if key == "roles" || key == "direction" || key == "host" {
                continue;
            }
            if !fixed_only || self.locks.get(key).is_some_and(|lock| lock == "fixed") {
                match key.as_str() {
                    // An extrusion's thickness is its path's depth.
                    "depth" => spec["path"]["depth"] = val.clone(),
                    // The host is the element's own; the preset gives the sizes.
                    "fit" => spec["fit"]["values"] = val["values"].clone(),
                    _ => spec[key] = val.clone(),
                }
            }
        }
        if spec["fit"].is_object() && !spec["fit"]["values"].is_object() {
            spec["fit"] = Value::Null;
        }
        spec["preset"] = json!(self.name);
        spec["preset_uid"] = json!(self.uid);
        spec["preset_rev"] = json!(self.rev);
        serde_json::from_value(spec).map_err(error)
    }
    pub fn record(&self, g: &Obj<'_>, fixed_only: bool) -> PyResult<()> {
        let old = g.getattr("ifc")?;
        let record = if old.is_none() {
            PyDict::new(g.py())
        } else {
            old.cast::<PyDict>()?.copy()?
        };
        for (key, val) in &self.record {
            if !fixed_only || self.locks.get(key).is_some_and(|lock| lock == "fixed") {
                record.set_item(key, to_py(g.py(), val)?)?;
            }
        }
        g.setattr("ifc", record)
    }
}
pub fn lookup(t: &LiveTable, uid: &str) -> Option<Preset> {
    t.presets
        .get(uid)
        .cloned()
        .or_else(|| builtin(uid))
}
pub fn link(t: &mut LiveTable, spec: &mut sweep::Sweep) -> PyResult<Option<Preset>> {
    let Some(uid) = &spec.preset_uid else {
        return Ok(None);
    };
    let p = match lookup(t, uid) {
        Some(p) => p,
        None => spec
            .preset_definition
            .take()
            .filter(|p| &p.uid == uid)
            .ok_or_else(|| error("Missing preset"))?,
    };
    p.validate()?;
    spec.preset_definition = None;
    if p.primitive != "sweep" {
        return Err(error("Expected a Sweep preset"));
    }
    spec.preset = Some(p.name.clone());
    spec.preset_rev = p.rev;
    Arc::make_mut(&mut t.presets).insert(uid.clone(), p.clone());
    Ok(Some(p))
}
pub fn detach(old: &sweep::Sweep, new: &mut sweep::Sweep, p: &Preset) -> Option<String> {
    if new.preset_uid != old.preset_uid {
        return None;
    }
    let (a, b) = (json!(old), json!(new));
    let read = |v: &Value, k: &str| match k {
        "depth" => v["path"]["depth"].clone(),
        "fit" => v["fit"]["values"].clone(),
        _ => v[k].clone(),
    };
    let field = p
        .values
        .keys()
        .find(|k| p.locks.get(*k).is_some_and(|v| v == "fixed") && read(&a, k) != read(&b, k))?;
    new.preset_uid = None;
    new.preset = None;
    new.preset_rev = 0;
    Some(format!("Detached from {}: {}", p.name, field))
}
/// Embed presets a step needs that the model does not hold yet. A preset the
/// model already has keeps the model's revision: updating it is its own,
/// explicit step (the Library's Update).
pub fn embed(t: &mut LiveTable, presets: &[Preset]) -> PyResult<()> {
    let mut seen = HashSet::new();
    for p in presets {
        p.validate()?;
        if !seen.insert(&p.uid) {
            return Err(error("Duplicate preset ID"));
        }
    }
    for p in presets {
        if !t.presets.contains_key(&p.uid) {
            let mut p = p.clone();
            template::classify(&mut p);
            bind_face_keys(t, &mut p);
            version_faces(&mut p, false);
            migrate_when(&mut p);
            migrate_symbols(&mut p);
            Arc::make_mut(&mut t.presets).insert(p.uid.clone(), p);
        }
    }
    Ok(())
}
pub fn update(scene: &Obj<'_>, t: &mut LiveTable, presets: &[Preset]) -> PyResult<()> {
    let mut seen = HashSet::new();
    for p in presets {
        p.validate()?;
        if !seen.insert(&p.uid) {
            return Err(error("Duplicate preset ID"));
        }
        let mut p = p.clone();
        template::classify(&mut p);
        bind_face_keys(t, &mut p);
        version_faces(&mut p, false);
        migrate_when(&mut p);
        migrate_symbols(&mut p);
        p.rev = lookup(t, &p.uid).map_or(1, |v| v.rev.saturating_add(1));
        let followers: Vec<_> = t
            .rows
            .values()
            .filter(|r| follower(r) == Some(p.uid.as_str()))
            .cloned()
            .collect();
        let mut shared_profile = None;
        for row in followers {
            if row.kind != p.primitive || row.state == "stale" {
                return Err(error("Preset has an incompatible or stale follower"));
            }
            let mut row = (*row).clone();
            if row.kind == "junction" {
                junction::prepare(scene, t, &mut row, &p)?;
                t.pending.insert(row.uid.clone());
                t.insert(row).map_err(error)?;
                continue;
            }
            if row.kind == "repeat" {
                apply_repeat(&mut row, &p, true)?;
                if let Some(g) = group(scene.py(), t, &row.owner) {
                    p.record(&g, true)?;
                }
                t.pending.insert(row.uid.clone());
                t.insert(row).map_err(error)?;
                continue;
            }
            let mut sweep = p.apply_values(json!(row.sweep), true)?;
            if p.locks.get("profile").is_some_and(|lock| lock == "fixed")
                && sweep.profile.drawing.is_some()
            {
                if let Some(profile) = &shared_profile {
                    sweep.profile = profile::Profile::clone(profile);
                } else {
                    bind_drawing(t, &mut sweep.profile)?;
                    shared_profile = Some(sweep.profile.clone());
                }
            }
            row.sweep = Some(Box::new(sweep));
            if let Some(g) = group(scene.py(), t, &row.owner) {
                p.record(&g, true)?;
            }
            t.pending.insert(row.uid.clone());
            t.insert(row).map_err(error)?;
        }
        Arc::make_mut(&mut t.presets).insert(p.uid.clone(), p);
    }
    Ok(())
}
#[pyfunction]
#[pyo3(signature=(scene=None))]
fn preset_catalog<'p>(py: Python<'p>, scene: Option<&Obj<'p>>) -> PyResult<Obj<'p>> {
    let table = scene
        .map(root)
        .transpose()?
        .and_then(|k| current(py, k))
        .unwrap_or_default();
    let mut rows = Vec::new();
    for p in &BUILTINS.rows {
        if !table.presets.contains_key(&p.uid) {
            rows.push((p, "bundled"));
        }
    }
    rows.extend(table.presets.values().map(|p| (p, "model")));
    to_py(py, &rows)
}
#[pyfunction]
fn preset_update<'p>(history: &Obj<'p>, rows: &Obj<'p>) -> PyResult<Bound<'p, PyDict>> {
    edit(history, Edit::Presets(json(rows)?))
}
#[pyfunction]
fn preset_delete<'p>(history: &Obj<'p>, uid: String) -> PyResult<Bound<'p, PyDict>> {
    edit(history, Edit::DeletePreset(uid))
}
pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(preset_catalog, m)?)?;
    m.add_function(wrap_pyfunction!(preset_update, m)?)?;
    m.add_function(wrap_pyfunction!(preset_delete, m)?)
}
