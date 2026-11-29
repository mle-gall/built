// SPDX-License-Identifier: GPL-3.0-or-later
//! Member roles from drawn direction (docs/general-base.md, Member roles).
//!
//! A profile (HEA 200) says nothing about use: a swept member's role comes
//! from where it is placed. A **role rule** is data: direction bands
//! (vertical, horizontal, anything else) within a tolerance, each giving a
//! role with an IFC class and predefined type. The model's rule lives in
//! its structure registry (`structure.roles`, written by a template such as
//! Steel fabrication); a preset may carry its own (`values.roles`); without
//! either, the general default (Column, Beam, Brace) applies.
//!
//! Without an override the role follows the member: placing, rotating or
//! re-drawing it re-derives the class, and the Project Structure files it
//! under the node of that class, in the same History step. A manual choice
//! is stored on the placement's record (`ifc.role`) and sticks. A preset
//! that fixes its class (Steel column, Timber joist) keeps it.
use super::*;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Rule {
    /// Degrees: an axis within this of the vertical is vertical, within
    /// this of the horizontal plane is horizontal.
    #[serde(default = "default_tolerance")]
    pub tolerance: f64,
    pub roles: Vec<Role>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Role {
    pub key: String,
    pub label: String,
    /// The band that gives this role: `vertical`, `horizontal`, `other`;
    /// empty for a role only chosen by hand.
    #[serde(default)]
    pub when: String,
    pub class: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub predefined_type: Option<String>,
}

fn default_tolerance() -> f64 {
    5.0
}

pub(crate) const BANDS: [&str; 3] = ["vertical", "horizontal", "other"];

impl Default for Rule {
    fn default() -> Self {
        let role = |key: &str, label: &str, when: &str, class: &str, pt: &str| Role {
            key: key.into(),
            label: label.into(),
            when: when.into(),
            class: class.into(),
            predefined_type: Some(pt.into()),
        };
        Rule {
            tolerance: default_tolerance(),
            roles: vec![
                role("column", "Column", "vertical", "IfcColumn", "COLUMN"),
                role("beam", "Beam", "horizontal", "IfcBeam", "BEAM"),
                role("brace", "Brace", "other", "IfcMember", "BRACE"),
            ],
        }
    }
}

/// The band of an axis: its elevation against `tolerance` degrees.
pub(crate) fn band(axis: DVec3, tolerance: f64) -> &'static str {
    let len = axis.length();
    if !(len > 1e-12) {
        return "other";
    }
    let elevation = (axis.z.abs() / len).clamp(0., 1.).asin().to_degrees();
    if 90. - elevation <= tolerance + 1e-9 {
        "vertical"
    } else if elevation <= tolerance + 1e-9 {
        "horizontal"
    } else {
        "other"
    }
}

impl Rule {
    pub fn validate(&self) -> Result<(), String> {
        if !(0. ..45.).contains(&self.tolerance) {
            return Err("The tolerance must be at least 0° and under 45°".into());
        }
        let mut keys = HashSet::new();
        for r in &self.roles {
            if r.key.is_empty() || !keys.insert(r.key.as_str()) {
                return Err("Each role needs its own key".into());
            }
            if !r.class.starts_with("Ifc") {
                return Err(format!("{}: expected an IFC class", r.label));
            }
            if !r.when.is_empty() && !BANDS.contains(&r.when.as_str()) {
                return Err(format!("{}: unknown direction {}", r.label, r.when));
            }
        }
        for b in BANDS {
            if self.roles.iter().filter(|r| r.when == b).count() != 1 {
                return Err(format!("Exactly one role must be {b}"));
            }
        }
        Ok(())
    }
    pub fn derive(&self, axis: DVec3) -> Option<&Role> {
        let b = band(axis, self.tolerance);
        self.roles.iter().find(|r| r.when == b)
    }
    pub fn by_key(&self, key: &str) -> Option<&Role> {
        self.roles.iter().find(|r| r.key == key)
    }
    pub fn of_class(&self, class: &str) -> Option<&Role> {
        self.roles.iter().find(|r| r.class == class)
    }
    fn has_class(&self, class: &str) -> bool {
        self.of_class(class).is_some()
    }
}

/// The model's rule: its structure registry's `roles`, or the default.
pub(crate) fn model_rule(scene: &Obj<'_>) -> PyResult<Rule> {
    let data = scene.getattr("plugin_data")?;
    if !data.contains("bim_registry")? {
        return Ok(Rule::default());
    }
    let registry = data.get_item("bim_registry")?;
    let Ok(section) = registry.get_item("structure") else { return Ok(Rule::default()) };
    let Ok(raw) = section.get_item("roles") else { return Ok(Rule::default()) };
    if raw.is_none() {
        return Ok(Rule::default());
    }
    Ok(json::<Rule>(&raw).ok().filter(|r| r.validate().is_ok()).unwrap_or_default())
}

/// Which rule decides a member's role, if any: its preset's own rule, none
/// when its preset fixes the class, else the model's. Walls, extrusions
/// (slabs, pads) and junction parts have no role.
pub(crate) fn rule_for<'a>(t: &'a LiveTable, row: &Row, model: &'a Rule) -> Option<Cow<'a, Rule>> {
    let spec = row.sweep.as_deref()?;
    if row.kind != "sweep" || row.junction.is_some() || spec.path.depth.is_some() || spec.profile.library == "basic/wall" {
        return None;
    }
    if let Some(p) = presets::follower(row).and_then(|id| t.presets.get(id)) {
        if let Some(own) = p.values.get("roles").and_then(|v| serde_json::from_value::<Rule>(v.clone()).ok()) {
            return own.validate().is_ok().then_some(Cow::Owned(own));
        }
        if p.locks.get("class").is_some_and(|l| l == "fixed") {
            return None;
        }
    }
    Some(Cow::Borrowed(model))
}

/// What the document says about one member: its class, predefined type,
/// manual role and world axis.
#[derive(Debug, Default)]
pub(crate) struct Member {
    pub owner: String,
    pub class: Option<String>,
    pub predefined: Option<String>,
    pub manual: Option<String>,
    pub axis: Option<DVec3>,
}

fn text(v: &doc::value::Value) -> Option<String> {
    match v {
        doc::value::Value::Str(s) => Some(s.clone()),
        _ => None,
    }
}
fn field<'a>(v: &'a doc::value::Value, name: &str) -> Option<&'a doc::value::Value> {
    let doc::value::Value::Dict(items) = v else { return None };
    items.iter().find(|(k, _)| matches!(k, doc::value::Value::Str(s) if s == name)).map(|(_, v)| v)
}
fn point(v: &doc::value::Value) -> Option<DVec3> {
    let (doc::value::Value::List(c) | doc::value::Value::Tuple(c)) = v else { return None };
    let n = |v: &doc::value::Value| match v {
        doc::value::Value::Float(f) => Some(*f),
        doc::value::Value::Int(i) => Some(*i as f64),
        _ => None,
    };
    (c.len() == 3).then(|| Some(DVec3::new(n(&c[0])?, n(&c[1])?, n(&c[2])?)))?
}

/// Read the members of `owners` from the document (one lock).
pub(crate) fn members(t: &LiveTable, owners: &[String]) -> Vec<Member> {
    let (Ok(ifc), Ok(ext)) = (doc::attr_id("ifc"), doc::attr_id("ext")) else { return Vec::new() };
    let mut out = Vec::with_capacity(owners.len());
    let d = doc::lock();
    for owner in owners {
        let Some(&k) = t.groups.get(owner) else { continue };
        let Some(row) = t.owners.get(owner).and_then(|id| t.rows.get(id)) else { continue };
        let Some(n) = d.node(k) else { continue };
        let record = n.attr(ifc);
        // The evaluated axis (the marker's path, in the owner's frame),
        // else the recipe's own points when they are in that frame.
        let local: Option<Vec<DVec3>> = n
            .attr(ext)
            .and_then(|e| field(e, EXT))
            .and_then(|m| field(m, "path"))
            .and_then(|p| match p {
                doc::value::Value::List(items) | doc::value::Value::Tuple(items) => items.iter().map(point).collect(),
                _ => None,
            })
            .or_else(|| {
                let s = row.sweep.as_deref()?;
                s.path.definition_space.then(|| s.path.points.iter().map(|p| DVec3::from(*p)).collect())
            });
        // The world frame: the placement and its parents.
        let mut m = DMat4::IDENTITY;
        let mut at = k;
        while let Some(node) = d.node(at) {
            let Data::Placement(p) = &node.data else { break };
            if let Some(x) = &p.xform {
                m = DMat4::from_cols_array(&x.doubles()) * m;
            }
            let Some(parent) = node.owners.first() else { break };
            at = *parent;
        }
        let axis = local
            .filter(|pts| pts.len() >= 2)
            .map(|pts| m.transform_vector3(pts[pts.len() - 1] - pts[0]));
        out.push(Member {
            owner: owner.clone(),
            class: record.and_then(|r| field(r, "class")).and_then(text),
            predefined: record.and_then(|r| field(r, "predefined_type")).and_then(text),
            manual: record.and_then(|r| field(r, "role")).and_then(text),
            axis,
        });
    }
    out
}

/// The role a member should have under `rule`, and whether the rule
/// applies to it at all (its class is one of the rule's, or a manual role).
pub(crate) fn target<'r>(rule: &'r Rule, m: &Member) -> Option<&'r Role> {
    if let Some(key) = &m.manual {
        return rule.by_key(key);
    }
    if m.class.as_deref().is_some_and(|c| !rule.has_class(c)) {
        return None;
    }
    rule.derive(m.axis?)
}

/// Write `role`'s class (and predefined type, when the class changes) on a
/// placement's record. `manual`: also store (Some) or clear (None) the
/// manual choice; untouched when not given.
fn write(py: Python<'_>, g: &Obj<'_>, role: Option<&Role>, manual: Option<Option<&str>>) -> PyResult<()> {
    write_as(py, g, role, manual, false)
}
/// `retype`: the class changed earlier in this step (a node's recipe wrote
/// it), so the old predefined type is replaced too.
fn write_as(py: Python<'_>, g: &Obj<'_>, role: Option<&Role>, manual: Option<Option<&str>>, retype: bool) -> PyResult<()> {
    let old = g.getattr("ifc")?;
    let record = if old.is_none() { PyDict::new(py) } else { old.cast::<PyDict>()?.copy()? };
    if let Some(role) = role {
        let class: Option<String> = record.get_item("class")?.and_then(|c| c.extract().ok());
        let typed = record.get_item("predefined_type")?.is_some_and(|v| !v.is_none());
        if retype || class.as_deref() != Some(role.class.as_str()) || (!typed && role.predefined_type.is_some()) {
            record.set_item("class", &role.class)?;
            match &role.predefined_type {
                Some(pt) => record.set_item("predefined_type", pt)?,
                None => {
                    if record.contains("predefined_type")? {
                        record.del_item("predefined_type")?;
                    }
                }
            }
        }
    }
    match manual {
        Some(Some(key)) => record.set_item("role", key)?,
        Some(None) if record.contains("role")? => record.del_item("role")?,
        _ => {}
    }
    if !record.eq(&old)? {
        g.setattr("ifc", record)?;
    }
    Ok(())
}

/// Bring the members of `owners` in line with their role: the class on
/// the record and the node in the Project Structure. Returns the owners
/// whose class changed.
pub(crate) fn follow(scene: &Obj<'_>, t: &LiveTable, owners: &[String]) -> PyResult<Vec<String>> {
    let candidates: Vec<String> = owners
        .iter()
        .filter(|o| {
            t.owners.get(*o).and_then(|id| t.rows.get(id)).is_some_and(|r| {
                r.kind == "sweep" && r.junction.is_none() && r.sweep.as_deref().is_some_and(|s| s.path.depth.is_none())
            })
        })
        .cloned()
        .collect();
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let py = scene.py();
    let model = model_rule(scene)?;
    let mut changed = Vec::new();
    let mut refile: Vec<(Obj<'_>, String)> = Vec::new();
    let mut writes: Vec<(Obj<'_>, Role, bool)> = Vec::new();
    for m in members(t, &candidates) {
        let row = &t.rows[&t.owners[&m.owner]];
        let Some(rule) = rule_for(t, row, &model) else { continue };
        let Some(role) = target(&rule, &m) else { continue };
        let reclass = m.class.as_deref() != Some(role.class.as_str());
        if !reclass && (m.predefined.is_some() || role.predefined_type.is_none()) {
            continue;
        }
        let Some(g) = group(py, t, &m.owner) else { continue };
        if reclass {
            changed.push(m.owner.clone());
            refile.push((g.clone(), role.class.clone()));
        }
        writes.push((g, role.clone(), reclass));
    }
    // Filed first: a node's recipe writes its class; the role then adds
    // its predefined type.
    if !refile.is_empty() {
        let classes: Vec<String> = model.roles.iter().map(|r| r.class.clone()).collect();
        crate::structure::file_roles(scene, &refile, &classes)?;
    }
    for (g, role, reclass) in writes {
        write_as(py, &g, Some(&role), None, reclass)?;
    }
    Ok(changed)
}

/// A record edit that set a member class by hand (the IFC class picker, a
/// drag to another node of the Structure tree): the class becomes the
/// member's manual role, so the next move keeps it.
pub(crate) fn adopt_manual(scene: &Obj<'_>, t: &LiveTable, owners: &[String]) -> PyResult<()> {
    if owners.is_empty() {
        return Ok(());
    }
    let py = scene.py();
    let model = model_rule(scene)?;
    for m in members(t, owners) {
        if m.manual.is_some() {
            continue;
        }
        let row = &t.rows[&t.owners[&m.owner]];
        let Some(rule) = rule_for(t, row, &model) else { continue };
        let (Some(class), Some(axis)) = (m.class.as_deref(), m.axis) else { continue };
        let (Some(chosen), Some(derived)) = (rule.of_class(class), rule.derive(axis)) else { continue };
        if chosen.key != derived.key {
            if let Some(g) = group(py, t, &m.owner) {
                write(py, &g, None, Some(Some(&chosen.key)))?;
            }
        }
    }
    Ok(())
}

/// Set (Some) or clear (None) the manual role of members, then bring their
/// class and filing in line: one History step (`member_role`).
pub(crate) fn set_manual(scene: &Obj<'_>, t: &LiveTable, owners: &[String], key: Option<&str>) -> PyResult<()> {
    let py = scene.py();
    let model = model_rule(scene)?;
    let mut any = false;
    for owner in owners {
        let Some(row) = t.owners.get(owner).and_then(|id| t.rows.get(id)) else { continue };
        if row.kind != "sweep" || row.junction.is_some() {
            continue;
        }
        // A role chosen by hand is one of the model's (or the preset's own).
        let rule = match row.sweep.as_deref().and_then(|_| {
            presets::follower(row).and_then(|id| t.presets.get(id)).and_then(|p| p.values.get("roles").cloned())
        }) {
            Some(v) => serde_json::from_value::<Rule>(v).unwrap_or_else(|_| model.clone()),
            None => model.clone(),
        };
        if let Some(k) = key {
            if rule.by_key(k).is_none() {
                return Err(PyValueError::new_err(format!("Unknown role: {k}")));
            }
        }
        let Some(g) = group(py, t, owner) else { continue };
        // The class, its node and predefined type follow below.
        write(py, &g, None, Some(key))?;
        any = true;
    }
    if !any {
        return Err(PyValueError::new_err("Select a swept member"));
    }
    follow(scene, t, owners)?;
    Ok(())
}

/// Open: a file saved before roles keeps what its author chose and derives
/// the rest. A member classed by the old default (IfcBeam) takes its role
/// from its direction; one classed otherwise keeps that class as its
/// manual role. Members saved with roles already agree and are untouched.
pub(crate) fn migrate(scene: &Obj<'_>) -> PyResult<()> {
    let Some(t) = current(scene.py(), root(scene)?) else { return Ok(()) };
    let owners: Vec<String> = t.rows.values().filter(|r| r.kind == "sweep").map(|r| r.owner.clone()).collect();
    if owners.is_empty() {
        return Ok(());
    }
    let py = scene.py();
    let model = model_rule(scene)?;
    let mut derive = Vec::new();
    for m in members(&t, &owners) {
        if m.manual.is_some() {
            continue;
        }
        let row = &t.rows[&t.owners[&m.owner]];
        let Some(rule) = rule_for(&t, row, &model) else { continue };
        let Some(role) = target(&rule, &m) else { continue };
        match m.class.as_deref() {
            Some(c) if c == role.class => {}
            None | Some("IfcBeam") => derive.push(m.owner.clone()),
            Some(c) => {
                if let (Some(kept), Some(g)) = (rule.of_class(c), group(py, &t, &m.owner)) {
                    write(py, &g, None, Some(Some(&kept.key)))?;
                }
            }
        }
    }
    follow(scene, &t, &derive)?;
    Ok(())
}

/// The selected members' role for the inspector: the rule's roles, the
/// current one (or "mixed"), whether it was chosen by hand, the one their
/// direction gives, the tolerance; None when no selected item has a role.
#[pyfunction]
pub(crate) fn member_roles<'p>(scene: &Obj<'p>, owners: Vec<String>) -> PyResult<Obj<'p>> {
    let py = scene.py();
    let none = || Ok(py.None().into_bound(py));
    let Some(t) = current(py, root(scene)?) else { return none() };
    let model = model_rule(scene)?;
    let mut rule: Option<Rule> = None;
    let mut shown_roles = std::collections::BTreeSet::new();
    let mut derived_roles = std::collections::BTreeSet::new();
    let mut manual = (0usize, 0usize);
    let mut fixed_by: Option<String> = None;
    let mut eligible = Vec::new();
    for m in members(&t, &owners) {
        let row = &t.rows[&t.owners[&m.owner]];
        let Some(r) = rule_for(&t, row, &model) else {
            if let Some(p) = presets::follower(row).and_then(|id| t.presets.get(id)) {
                fixed_by.get_or_insert_with(|| p.name.clone());
            }
            continue;
        };
        if m.manual.is_none() && m.class.as_deref().is_some_and(|c| !r.has_class(c)) {
            continue;
        }
        let from_axis = m.axis.and_then(|a| r.derive(a)).map(|x| x.key.clone());
        let shown = m
            .manual
            .clone()
            .or_else(|| m.class.as_deref().and_then(|c| r.of_class(c)).map(|x| x.key.clone()))
            .or_else(|| from_axis.clone());
        shown_roles.insert(shown);
        derived_roles.insert(from_axis);
        if m.manual.is_some() { manual.0 += 1 } else { manual.1 += 1 }
        rule.get_or_insert_with(|| r.into_owned());
        eligible.push(m.owner.clone());
    }
    let one = |set: &std::collections::BTreeSet<Option<String>>| -> Option<String> {
        if set.len() > 1 { Some("mixed".into()) } else { set.iter().next().cloned().flatten() }
    };
    let (current_role, derived) = (one(&shown_roles), one(&derived_roles));
    let Some(rule) = rule else {
        return match fixed_by {
            Some(name) => to_py(py, &serde_json::json!({"fixed_by": name, "owners": owners})),
            None => none(),
        };
    };
    to_py(
        py,
        &serde_json::json!({
            "owners": eligible,
            "roles": rule.roles,
            "tolerance": rule.tolerance,
            "current": current_role,
            "manual": if manual.0 > 0 && manual.1 > 0 { serde_json::json!("mixed") } else { serde_json::json!(manual.0 > 0) },
            "derived": derived,
        }),
    )
}

/// Choose a role by hand (`role`), or give members back their role from
/// direction (`role=None`); one History step.
#[pyfunction]
#[pyo3(signature = (history, owners, role=None))]
pub(crate) fn member_role<'p>(history: &Obj<'p>, owners: Vec<String>, role: Option<String>) -> PyResult<Bound<'p, PyDict>> {
    if owners.is_empty() {
        return Err(PyValueError::new_err("Select a swept member"));
    }
    edit(history, Edit::Role(owners, role))
}

/// Replace the model's role rule (the tolerance, the roles and their
/// classes); every member without a manual role re-derives in the same step.
#[pyfunction]
pub(crate) fn member_role_rule<'p>(history: &Obj<'p>, rule: &Obj<'p>) -> PyResult<Bound<'p, PyDict>> {
    let rule: Rule = json(rule)?;
    rule.validate().map_err(PyValueError::new_err)?;
    edit(history, Edit::RoleRule(rule))
}

/// Write the model's rule into its structure registry.
pub(crate) fn store_rule(scene: &Obj<'_>, rule: &Rule) -> PyResult<()> {
    let py = scene.py();
    let api = py.import("built_core.structure")?;
    let registry = api.getattr("bim_registry")?.call_method1("get", (scene,))?;
    let registry = py.import("copy")?.call_method1("deepcopy", (registry,))?;
    let section = registry.call_method1("setdefault", ("structure", PyDict::new(py)))?;
    section.set_item("roles", to_py(py, rule)?)?;
    api.call_method1("SetRegistryCommand", (&registry,))?.call_method1("do", (scene,))?;
    Ok(())
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(member_roles, m)?)?;
    m.add_function(wrap_pyfunction!(member_role, m)?)?;
    m.add_function(wrap_pyfunction!(member_role_rule, m)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_follow_the_tolerance() {
        let r = Rule::default();
        assert_eq!(band(DVec3::Z, 5.), "vertical");
        assert_eq!(band(DVec3::new(0.05, 0., 1.), 5.), "vertical"); // 2.9° off
        assert_eq!(band(DVec3::X, 5.), "horizontal");
        assert_eq!(band(DVec3::new(1., 0., 0.07), 5.), "horizontal"); // 4.0°
        assert_eq!(band(DVec3::new(1., 0., 1.), 5.), "other");
        assert_eq!(band(DVec3::new(1., 0., 0.1), 5.), "other"); // 5.7°
        assert_eq!(band(DVec3::new(1., 0., 0.1), 6.), "horizontal");
        assert_eq!(r.derive(-DVec3::Z).unwrap().class, "IfcColumn");
        assert_eq!(r.derive(DVec3::Y).unwrap().class, "IfcBeam");
        assert_eq!(r.derive(DVec3::new(3., 0., 2.)).unwrap().class, "IfcMember");
    }

    #[test]
    fn a_rule_needs_one_role_per_band() {
        let mut r = Rule::default();
        assert!(r.validate().is_ok());
        r.roles[2].when = "horizontal".into();
        assert!(r.validate().is_err());
        let mut r = Rule::default();
        r.tolerance = 50.;
        assert!(r.validate().is_err());
        let timber: Rule = serde_json::from_value(serde_json::json!({"roles": [
            {"key": "post", "label": "Post", "when": "vertical", "class": "IfcColumn"},
            {"key": "joist", "label": "Joist", "when": "horizontal", "class": "IfcBeam", "predefined_type": "JOIST"},
            {"key": "brace", "label": "Brace", "when": "other", "class": "IfcMember", "predefined_type": "BRACE"},
            {"key": "stud", "label": "Stud", "class": "IfcMember", "predefined_type": "STUD"}]}))
        .unwrap();
        assert!(timber.validate().is_ok());
        assert_eq!(timber.tolerance, 5.);
        assert_eq!(timber.derive(DVec3::Z).unwrap().key, "post");
    }
}
