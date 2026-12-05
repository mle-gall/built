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
//!
//! An **assembly role rule** is the same rule held by an assembly: members
//! inside a group tagged Stair (or classed IfcStair) take their role from
//! the stair, sloped a Stringer, level a Tread, upright a Post, whatever
//! the model's rule says; a manual role still wins. The assembly group gets
//! the rule's class (IfcStair), so its members aggregate under it in IFC.
//! The rules are data: built in (Stair), or the model's
//! `structure.assemblies` (a Ladder, a Railing), by tag or class.
use super::*;
pub(super) mod facts;
use facts::MemberFacts;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Rule {
    /// Degrees: an axis within this of the vertical is vertical, within
    /// this of the horizontal plane is horizontal.
    #[serde(default = "default_tolerance")]
    pub tolerance: f64,
    #[serde(default = "default_tolerance")]
    pub tolerance_mm: f64,
    pub roles: Vec<Role>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Role {
    pub key: String,
    pub label: String,
    #[serde(flatten)]
    pub condition: RoleCondition,
    pub class: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub predefined_type: Option<String>,
    /// The record's object type, for a predefined type of USERDEFINED (a
    /// stair's Tread: IfcMember USERDEFINED "TREAD").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_type: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "ConditionFields")]
pub(crate) struct RoleCondition {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub takes: String,
}

#[derive(Deserialize)]
struct ConditionFields {
    takes: Option<String>,
    when: Option<String>,
}

impl TryFrom<ConditionFields> for RoleCondition {
    type Error = String;

    fn try_from(fields: ConditionFields) -> Result<Self, String> {
        let takes = match (fields.takes, fields.when.as_deref()) {
            (Some(source), _) => source,
            (None, Some(b @ ("vertical" | "horizontal" | "other"))) => format!("band == '{b}'"),
            (None, Some(b)) if !b.is_empty() => return Err(format!("Unknown direction {b}")),
            _ => String::new(),
        };
        Ok(Self { takes })
    }
}

impl RoleCondition {
    fn takes(&self, facts: &MemberFacts<'_>) -> bool {
        !self.takes.is_empty() && expr::compiled_condition(&self.takes)
            .is_ok_and(|condition| condition.eval(facts) == expr::Verdict::Pass)
    }
}

fn default_tolerance() -> f64 {
    5.0
}

/// An assembly role rule: members inside an assembly it matches (by the
/// assembly's tag, key or label, or its IFC class) take their roles from
/// `rule` instead of the model's; the assembly is given `class`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Assembly {
    pub key: String,
    pub label: String,
    /// Tags (keys or labels, any case) that make a group this assembly.
    #[serde(default)]
    pub tags: Vec<String>,
    /// IFC classes that make a group this assembly.
    #[serde(default)]
    pub classes: Vec<String>,
    /// The class the assembly's group is given when it has none.
    pub class: String,
    /// The filing node (its key) the roles' nodes go under (council G4);
    /// none: the one node whose recipe gives `class`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    pub rule: Rule,
}

impl Assembly {
    pub(super) fn matches(&self, tag: Option<&str>, label: Option<&str>, class: Option<&str>) -> bool {
        let named = |t: Option<&str>| t.is_some_and(|t| self.tags.iter().any(|x| x.eq_ignore_ascii_case(t.trim())));
        named(tag) || named(label) || class.is_some_and(|c| self.classes.iter().any(|x| x == c))
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.key.is_empty() || !self.class.starts_with("Ifc") {
            return Err(format!("{}: expected a key and an IFC class", self.label));
        }
        if self.tags.is_empty() && self.classes.is_empty() {
            return Err(format!("{}: matches no tag or class", self.label));
        }
        self.rule.validate()
    }
}

/// The built-in assembly rules (owner decision 2026-11-29): a Stair's
/// sloped members are stringers, level ones treads, upright ones posts.
/// A tread drawn as a member is an IfcMember (a linear member spanning the
/// stringers, which IfcStair aggregates beside them); IfcMemberTypeEnum
/// has STRINGER but no TREAD, so the tread is USERDEFINED with the object
/// type TREAD (IfcPlate is a planar sheet, IfcSlab a landing, and
/// IfcStairFlight the whole run of steps, not one of them).
pub(crate) fn builtin_assemblies() -> Vec<Assembly> {
    static RULES: std::sync::LazyLock<Vec<Assembly>> = std::sync::LazyLock::new(|| presets::builtins().filter_map(template::as_assembly).collect());
    RULES.clone()
}

/// Model templates override bundled rules by key. Extension clients can
/// still provide legacy rules before their first save.
pub(crate) fn model_assemblies(scene: &Obj<'_>) -> PyResult<Vec<Assembly>> {
    let table = current(scene.py(), root(scene)?);
    assemblies_in(scene, table.as_ref())
}

pub(super) fn assemblies_in(scene: &Obj<'_>, table: Option<&LiveTable>) -> PyResult<Vec<Assembly>> {
    let mut out: Vec<Assembly> = Vec::new();
    let data = scene.getattr("plugin_data")?;
    if data.contains("bim_registry")? {
        if let Ok(raw) = data.get_item("bim_registry")?.get_item("structure").and_then(|s| s.get_item("assemblies")) {
            if !raw.is_none() {
                out = json::<Vec<Assembly>>(&raw).unwrap_or_default().into_iter().filter(|a| a.validate().is_ok()).collect();
            }
        }
    }
    if let Some(t) = table {
        for a in t.presets.values().filter_map(template::as_assembly) {
            out.retain(|old| old.key != a.key);
            out.push(a);
        }
    }
    for a in builtin_assemblies() {
        if !out.iter().any(|o| o.key == a.key) {
            out.push(a);
        }
    }
    Ok(out)
}



impl Default for Rule {
    fn default() -> Self {
        let role = |key: &str, label: &str, when: &str, class: &str, pt: &str| Role {
            key: key.into(),
            label: label.into(),
            condition: RoleCondition { takes: format!("band == '{when}'") },
            class: class.into(),
            predefined_type: Some(pt.into()),
            object_type: None,
        };
        Rule {
            tolerance: default_tolerance(),
            tolerance_mm: default_tolerance(),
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
            if !r.condition.takes.is_empty() {
                expr::compiled_condition(&r.condition.takes).map_err(|why| format!("{}: {why}", r.label))?;
            }
        }
        if !self.tolerance_mm.is_finite() || self.tolerance_mm < 0. {
            return Err("Place tolerance must be a nonnegative distance".into());
        }
        Ok(())
    }

    // Direction-only rules leave a fixed non-member class (such as a railing) alone.
    fn accepts_class(&self, class: Option<&str>) -> bool {
        class.is_none_or(|c| self.has_class(c)) || self.roles.iter().any(|r| {
            !matches!(r.condition.takes.as_str(), "" | "band == 'vertical'" | "band == 'horizontal'" | "band == 'other'")
        })
    }

    fn matching(&self, m: &Member) -> Option<&Role> {
        let facts = MemberFacts { member: m, rule: self };
        self.roles.iter().find(|r| r.condition.takes(&facts))
    }
    #[cfg(test)]
    fn derive(&self, axis: DVec3) -> Option<&Role> {
        self.matching(&Member { axis: Some(axis), ..Default::default() })
    }
    pub fn by_key(&self, key: &str) -> Option<&Role> {
        self.roles.iter().find(|r| r.key == key)
    }
    pub fn of_class(&self, class: &str) -> Option<&Role> {
        self.roles.iter().find(|r| r.class == class)
    }
    /// The one role a record names on its own: the role with its class,
    /// predefined and object type, else the only role of its class. None
    /// when several roles share what the record says (three roles all
    /// IfcPipeSegment): the record cannot tell them apart (council E11).
    pub fn named_by_record(&self, class: &str, predefined: Option<&str>, object_type: Option<&str>) -> Option<&Role> {
        let exact: Vec<&Role> = self.roles.iter()
            .filter(|r| r.class == class && r.predefined_type.as_deref() == predefined && r.object_type.as_deref() == object_type)
            .collect();
        if !exact.is_empty() {
            return (exact.len() == 1).then(|| exact[0]);
        }
        let of_class: Vec<&Role> = self.roles.iter().filter(|r| r.class == class).collect();
        (of_class.len() == 1).then(|| of_class[0])
    }
    /// More than one of its roles has `class`: the predefined type tells
    /// them apart.
    fn shares_class(&self, class: &str) -> bool {
        self.roles.iter().filter(|r| r.class == class).count() > 1
    }
    pub(crate) fn has_class(&self, class: &str) -> bool {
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

/// Which rule decides a member's role, if any: its preset's own rule, else
/// the model's. A preset never fixes a member's role (owner decision
/// 2026-11-30): its class lock no longer counts here; a class outside the
/// rule (a railing, a plate) is still left alone by `target`. Walls,
/// extrusions (slabs, pads) and junction parts have no role.
/// Inside an assembly its rule decides, over the preset's and the model's.
/// `class`: the member's placement class, as read.
pub(crate) fn rule_in<'a>(t: &'a LiveTable, row: &Row, class: Option<&str>, model: &'a Rule, assembly: Option<&'a Assembly>) -> Option<Cow<'a, Rule>> {
    let spec = row.sweep.as_deref()?;
    if row.kind != "sweep" || row.junction.is_some() || spec.path.depth.is_some() || kind::is_wall_as(t, row, class) {
        return None;
    }
    if let Some(a) = assembly {
        return Some(Cow::Borrowed(&a.rule));
    }
    if let Some(p) = presets::follower(row).and_then(|id| t.presets.get(id)) {
        if let Some(own) = p.values.get("roles").and_then(|v| serde_json::from_value::<Rule>(v.clone()).ok()) {
            return own.validate().is_ok().then_some(Cow::Owned(own));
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
    pub object_type: Option<String>,
    pub manual: Option<String>,
    pub assembly_filing: bool,
    pub axis: Option<DVec3>,
    length: f64,
    tags: Vec<String>,
    row: Option<Arc<Row>>,
    template: Option<String>,
    // Before and after filing, for conditions that read a field the role writes.
    source_record: Option<[Option<String>; 3]>,
    previous_output: Option<[Option<String>; 3]>,
    unassigned: Option<String>,
    stock: Option<Arc<junction::Stock>>,
    section: std::cell::OnceCell<Option<expr::Values>>,
    // Axis extents in each enclosing placement frame.
    extents: HashMap<String, (DVec3, DVec3)>,
    place: Option<((DVec3, DVec3), (DVec3, DVec3))>,
    /// The groups holding it, nearest first: (placement uid, tag key, tag
    /// label, record class).
    pub holders: Vec<(String, Option<String>, Option<String>, Option<String>, Option<String>)>,
}

pub(super) fn plain_member(g:&Obj<'_>,uid:&str) -> PyResult<Member> {
    let record=g.getattr("ifc")?;
    let field=|key:&str|record.get_item(key).ok().and_then(|v|v.extract::<String>().ok());
    Ok(Member {owner:uid.to_owned(),class:field("class"),predefined:field("predefined_type"),
        object_type:field("object_type"),manual:field("role"),..Default::default()})
}

impl Member {
    /// The assembly it is inside (the nearest holder an assembly rule
    /// matches), and that holder's uid.
    pub fn assembly<'a>(&self, rules: &'a [Assembly]) -> Option<(&'a Assembly, &str)> {
        self.holders.iter().find_map(|(uid, tag, label, class, bound)| {
            resolve(rules, bound.as_deref(), tag.as_deref(), label.as_deref(), class.as_deref()).map(|a| (a, uid.as_str()))
        })
    }
}

fn resolve<'a>(rules: &'a [Assembly], bound: Option<&str>, tag: Option<&str>, label: Option<&str>, class: Option<&str>) -> Option<&'a Assembly> {
    rules.iter().find(|a| match bound {
        Some(key) => a.key == key,
        None => a.matches(tag, label, class),
    })
}

pub(super) fn group_rule<'a>(scene: &Obj<'_>, group: &Obj<'_>, rules: &'a [Assembly]) -> PyResult<Option<&'a Assembly>> {
    let tag = group.getattr("layer")?.extract::<Option<String>>()?;
    let label = if let Some(key) = &tag {
        scene.call_method1("layer", (key,))?.getattr_opt("name")?.and_then(|l| l.extract::<String>().ok())
    } else { None };
    let bound = group.getattr("ext")?.get_item("built.assembly").ok().and_then(|v| v.extract::<String>().ok());
    let class = group.getattr("ifc")?.get_item("class").ok().and_then(|v| v.extract::<String>().ok());
    Ok(resolve(rules, bound.as_deref(), tag.as_deref(), label.as_deref(), class.as_deref()))
}

#[pyfunction]
fn assembly_types<'p>(scene: &Obj<'p>, groups: &Obj<'p>) -> PyResult<Obj<'p>> {
    let rules = model_assemblies(scene)?;
    let out = PyDict::new(scene.py());
    for group in groups.try_iter()? {
        let g = group?;
        if let Some(a) = group_rule(scene, &g, &rules)? {
            out.set_item(g.getattr("uid")?, (&a.key, &a.label))?;
        }
    }
    Ok(out.into_any())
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
        // The world frame: the placement and its parents, and the groups
        // holding it (an assembly's tag or class gives its role).
        let mut m = DMat4::IDENTITY;
        let mut at = k;
        let mut holders = Vec::new();
        let mut extents = HashMap::new();
        let mut root = None;
        while let Some(node) = d.node(at) {
            let Data::Placement(p) = &node.data else {
                if matches!(node.data, Data::Root { .. }) {
                    root = Some(at);
                }
                break;
            };
            if at != k {
                if let (Some(uid), Some(points)) = (&p.uid, &local) {
                    if let Some(bounds) = facts::bounds(points.iter().map(|p| m.transform_point3(*p))) {
                        extents.insert(uid.clone(), bounds);
                    }
                }
            }
            if let Some(x) = &p.xform {
                m = DMat4::from_cols_array(&x.doubles()) * m;
            }
            if at != k {
                let class = node.attr(ifc).and_then(|r| field(r, "class")).and_then(text);
                let bound = node.attr(ext).and_then(|e| field(e, "built.assembly")).and_then(text);
                holders.push((p.uid.clone().unwrap_or_default(), p.tag.clone(), None, class, bound));
            }
            let Some(parent) = node.owners.first() else { break };
            at = *parent;
        }
        // Tag labels, for an assembly named by its tag's label.
        if let Some(r) = root.and_then(|r| d.node(r)) {
            for h in holders.iter_mut().filter(|h| h.1.is_some()) {
                h.2 = r.tags.iter().filter_map(|t| d.node(*t)).find_map(|n| match &n.data {
                    Data::Tag(tag) if tag.key.as_deref().or(tag.name.as_deref()) == h.1.as_deref() => tag.name.clone(),
                    _ => None,
                });
            }
        }
        let tags = match &n.data {
            Data::Placement(p) => p.tag.iter().cloned().chain(p.tag.as_ref().and_then(|key|
                d.node(root?)?.tags.iter().filter_map(|t| d.node(*t)).find_map(|n| match &n.data {
                    Data::Tag(tag) if tag.key.as_ref() == Some(key) => tag.name.clone(), _ => None,
                }))).collect(),
            _ => Vec::new(),
        };
        let length = local.as_ref().map_or(0., |p| p.windows(2).map(|w| m.transform_vector3(w[1]-w[0]).length()*1000.).sum());
        let axis = local
            .filter(|pts| pts.len() >= 2)
            .map(|pts| m.transform_vector3(pts[pts.len() - 1] - pts[0]));
        let marker = n.attr(ext).and_then(|e| field(e, "built.role"));
        let saved_record = |name| marker.and_then(|m| field(m, name)).map(|r|
            ["class", "predefined_type", "object_type"].map(|k| field(r,k).and_then(text)));
        out.push(Member {
            owner: owner.clone(),
            class: record.and_then(|r| field(r, "class")).and_then(text),
            object_type: record.and_then(|r| field(r, "object_type")).and_then(text),
            predefined: record.and_then(|r| field(r, "predefined_type")).and_then(text),
            assembly_filing: n.attr(ext).and_then(|e| field(e, "structure")).and_then(|s| field(s, "node"))
                .and_then(text).is_some_and(|key| key.starts_with("role:")),
            manual: record.and_then(|r| field(r, "role")).and_then(text),
            axis,
            holders, tags, extents, length, place: None,
            source_record: saved_record("source"), previous_output: saved_record("output"),
            unassigned: marker.and_then(|m| field(m, "unassigned")).and_then(text),
            stock: t.stock.get(&row.uid).cloned(),
            template: presets::follower(row).map(str::to_owned),
            row: Some(Arc::clone(row)),
            section: Default::default(),
        });
    }
    out
}

/// The role a member should have under `rule`, and whether the rule
/// applies to it at all (its class is one of the rule's, or a manual role).
pub(crate) fn target<'r>(rule: &'r Rule, m: &Member) -> Option<&'r Role> {
    target_in(rule, m, None)
}

/// As `target`; `also`: classes a member may hold and still follow (the
/// model's, for a member just put in an assembly).
fn target_in<'r>(rule: &'r Rule, m: &Member, also: Option<&Rule>) -> Option<&'r Role> {
    if let Some(key) = &m.manual {
        return rule.by_key(key);
    }
    if also.is_none() && !rule.accepts_class(m.class.as_deref()) {
        return None;
    }
    rule.matching(m)
}

/// The rule deciding a member and the assembly it is in: (rule, assembly
/// holder uid, assembly).
fn decide<'a>(t: &'a LiveTable, m: &Member, model: &'a Rule, rules: &'a [Assembly]) -> Option<(Cow<'a, Rule>, Option<(&'a Assembly, String)>)> {
    let row = &t.rows[&t.owners[&m.owner]];
    let assembly = m.assembly(rules).map(|(a, uid)| (a, uid.to_owned()));
    let rule = rule_in(t, row, m.class.as_deref(), model, assembly.as_ref().map(|a| a.0))?;
    Some((rule, assembly))
}

/// Write `role`'s class (and predefined type, when the class changes) on a
/// placement's record. `manual`: also store (Some) or clear (None) the
/// manual choice; untouched when not given.
fn write(py: Python<'_>, g: &Obj<'_>, role: Option<&Role>, manual: Option<Option<&str>>) -> PyResult<()> {
    write_as(py, g, role, manual, false)
}
/// `retype`: the class changed earlier in this step (a node's recipe wrote
/// it), so the old predefined type is replaced too.
pub(super) fn write_as(py: Python<'_>, g: &Obj<'_>, role: Option<&Role>, manual: Option<Option<&str>>, retype: bool) -> PyResult<()> {
    let old = g.getattr("ifc")?;
    let record = if old.is_none() { PyDict::new(py) } else { old.cast::<PyDict>()?.copy()? };
    if let Some(role) = role {
        let class: Option<String> = record.get_item("class")?.and_then(|c| c.extract().ok());
        let typed = record.get_item("predefined_type")?.is_some_and(|v| !v.is_none());
        if retype || class.as_deref() != Some(role.class.as_str()) || (!typed && role.predefined_type.is_some()) {
            let was_userdefined = record.get_item("predefined_type")?.is_some_and(|v| v.eq("USERDEFINED").unwrap_or(false));
            record.set_item("class", &role.class)?;
            match &role.predefined_type {
                Some(pt) => record.set_item("predefined_type", pt)?,
                None => {
                    if record.contains("predefined_type")? {
                        record.del_item("predefined_type")?;
                    }
                }
            }
            // A role's object type (a Tread) goes with its USERDEFINED type.
            match &role.object_type {
                Some(ot) => record.set_item("object_type", ot)?,
                None if was_userdefined && record.contains("object_type")? => record.del_item("object_type")?,
                None => {}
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

impl Member {
    fn profile(&self) -> Option<&profile::Profile> {
        Some(&self.row.as_ref()?.sweep.as_ref()?.profile)
    }

    fn record_inputs(&self) -> [Option<&str>; 3] {
        let now = [self.class.as_deref(), self.predefined.as_deref(), self.object_type.as_deref()];
        std::array::from_fn(|i| match (&self.source_record, &self.previous_output) {
            (Some(source), Some(output)) if output[i].as_deref() == now[i] => source[i].as_deref(),
            _ => now[i],
        })
    }
}

fn save_role_state(g: &Obj<'_>, m: &Member, reads_record: bool, role: Option<&Role>, unassigned: Option<&str>) -> PyResult<()> {
    if !reads_record && m.source_record.is_none() && m.unassigned.as_deref() == unassigned { return Ok(()); }
    let old = g.getattr("ext")?;
    let ext = if old.is_none() { PyDict::new(g.py()) } else { old.cast::<PyDict>()?.copy()? };
    let mut state = serde_json::json!({});
    if reads_record {
        let source = m.record_inputs();
        let output = role.map_or([m.class.as_deref(), m.predefined.as_deref(), m.object_type.as_deref()], |r|
            [Some(r.class.as_str()), r.predefined_type.as_deref(), r.object_type.as_deref()]);
        for (i,key) in ["class","predefined_type","object_type"].iter().enumerate() {
            state["source"][key] = serde_json::json!(source[i]);
            state["output"][key] = serde_json::json!(output[i]);
        }
    }
    if let Some(uid) = unassigned { state["unassigned"] = serde_json::json!(uid); }
    if state.as_object().unwrap().is_empty() {
        if ext.contains("built.role")? { ext.del_item("built.role")?; }
    } else {
        let value = to_py(g.py(), &state)?;
        if ext.get_item("built.role")?.is_some_and(|v| v.eq(&value).unwrap_or(false)) { return Ok(()); }
        ext.set_item("built.role", value)?;
    }
    g.setattr("ext", ext)
}

pub(super) fn unassigned_owner(t: &LiveTable, r: &Row) -> Option<String> {
    if r.kind != "sweep" { return None; }
    let ext = doc::attr_id("ext").ok()?;
    let d = doc::lock();
    field(field(d.node(*t.groups.get(&r.owner)?)?.attr(ext)?, "built.role")?, "unassigned").and_then(text)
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
    let assemblies = assemblies_in(scene, Some(t))?;
    let mut changed = Vec::new();
    let mut refile: Vec<(Obj<'_>, String)> = Vec::new();
    let mut writes: Vec<(Obj<'_>, Role, bool)> = Vec::new();
    let mut assembly_files = Vec::new();
    let mut holders: Vec<(String, String)> = Vec::new();
    for m in facts::candidates(t, &candidates, &assemblies, true) {
        let Some((rule, assembly)) = decide(t, &m, &model, &assemblies) else { continue };
        let also = assembly.as_ref().map(|_| &model);
        let role = target_in(&rule, &m, also);
        if let Some((a, uid)) = &assembly {
            holders.push((uid.clone(), a.class.clone()));
        }
        let reads_record = rule.roles.iter().any(|r| r.condition.takes.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|w| matches!(w, "class" | "predefined_type" | "object_type")));
        let unassigned = assembly.as_ref().filter(|_| role.is_none()).map(|(_, uid)| uid.as_str());
        if reads_record || m.source_record.is_some() || m.unassigned.as_deref() != unassigned {
            if let Some(g) = group(py, t, &m.owner) { save_role_state(&g, &m, reads_record, role, unassigned)?; }
        }
        let Some(role) = role else {
            if let Some((a, _)) = assembly {
                if let Some(g) = group(py, t, &m.owner) {
                    assembly_files.push((g, a.key.clone(), a.class.clone(), a.node.clone(), None));
                }
            }
            continue;
        };
        // Roles sharing a class (a stair's, all IfcMember) differ by their
        // predefined type.
        let retype = rule.shares_class(&role.class) && role.predefined_type.is_some() && m.predefined != role.predefined_type;
        let reclass = m.class.as_deref() != Some(role.class.as_str());
        if assembly.is_none() && !m.assembly_filing && !reclass && !retype && (m.predefined.is_some() || role.predefined_type.is_none()) {
            continue;
        }
        let Some(g) = group(py, t, &m.owner) else { continue };
        if reclass || retype {
            changed.push(m.owner.clone());
        }
        // Inside an assembly several roles may share a class. A role-only
        // change still needs to update the filing destination.
        if let Some((a, _)) = assembly {
            assembly_files.push((g.clone(), a.key.clone(), a.class.clone(), a.node.clone(), Some(role.clone())));
        } else if reclass || m.assembly_filing {
            refile.push((g.clone(), role.class.clone()));
        }
        writes.push((g, role.clone(), reclass || retype || also.is_some()));
    }
    // The assembly's group takes its class (IfcStair) when it has none, or
    // only a member's or a generic one (a group made under Steel › Beams
    // was filed as IfcBeam): its members aggregate under it in IFC.
    holders.sort();
    holders.dedup();
    let generic: HashSet<&str> = model.roles.iter().map(|r| r.class.as_str())
        .chain(["IfcBuildingElementProxy", "IfcElementAssembly"]).collect();
    for (uid, class) in holders {
        let Some(g) = group(py, t, &uid) else { continue };
        let old = g.getattr("ifc")?;
        let current: Option<String> = if old.is_none() { None } else { old.get_item("class").ok().and_then(|c| c.extract().ok()) };
        let keep = current.as_deref().is_some_and(|c| c == class || !generic.contains(c));
        if !keep {
            let record = if old.is_none() { PyDict::new(py) } else { old.cast::<PyDict>()?.copy()? };
            record.set_item("class", class)?;
            g.setattr("ifc", record)?;
        }
    }
    // Filed first: a node's recipe writes its class; the role then adds
    // its predefined type.
    crate::structure::file_assembly_roles(scene, &assembly_files)?;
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
    let assemblies = model_assemblies(scene)?;
    for m in facts::candidates(t, owners, &assemblies, false) {
        if m.manual.is_some() {
            continue;
        }
        let Some((rule, _)) = decide(t, &m, &model, &assemblies) else { continue };
        let Some(class) = m.class.as_deref() else { continue };
        // Only a record that names one role makes it manual.
        let Some(chosen) = rule.named_by_record(class, m.predefined.as_deref(), m.object_type.as_deref()) else { continue };
        if rule.matching(&m).is_none_or(|derived| chosen.key != derived.key) {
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
    let assemblies = model_assemblies(scene)?;
    let held = facts::candidates(t, owners, &assemblies, false);
    let mut any = false;
    for owner in owners {
        let Some(row) = t.owners.get(owner).and_then(|id| t.rows.get(id)) else { continue };
        if row.kind != "sweep" || row.junction.is_some() {
            continue;
        }
        // A role chosen by hand is one of its assembly's, else the model's
        // (or the preset's own).
        let inside = held.iter().find(|m| &m.owner == owner).and_then(|m| m.assembly(&assemblies)).map(|(a, _)| a.rule.clone());
        let rule = match inside {
            Some(r) => r,
            None => match row.sweep.as_deref().and_then(|_| {
                presets::follower(row).and_then(|id| t.presets.get(id)).and_then(|p| p.values.get("roles").cloned())
            }) {
                Some(v) => serde_json::from_value::<Rule>(v).unwrap_or_else(|_| model.clone()),
                None => model.clone(),
            },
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
    let assemblies = model_assemblies(scene)?;
    // Presets saved when a preset could fix a member's role (Steel column,
    // Timber joist): what they fixed stays as each member's manual role, and
    // the model's copy stops fixing it, so members made later follow the
    // rule and the next open finds nothing to migrate.
    let fixing: HashSet<String> = t
        .presets
        .values()
        .filter(|p| p.locks.get("class").is_some_and(|l| l == "fixed") && !p.values.contains_key("roles"))
        .filter(|p| p.record.get("class").and_then(|c| c.as_str()).is_some_and(|c| model.has_class(c)))
        .map(|p| p.uid.clone())
        .collect();
    let mut derive = Vec::new();
    for m in facts::candidates(&t, &owners, &assemblies, false) {
        if m.manual.is_some() {
            if m.assembly(&assemblies).is_some() {
                derive.push(m.owner.clone());
            }
            continue;
        }
        let row = &t.rows[&t.owners[&m.owner]];
        if presets::follower(row).is_some_and(|id| fixing.contains(id)) && m.assembly(&assemblies).is_none() {
            if let (Some(kept), Some(g)) = (m.class.as_deref().and_then(|c| model.of_class(c)), group(py, &t, &m.owner)) {
                write(py, &g, None, Some(Some(&kept.key)))?;
            }
            continue;
        }
        let Some((rule, assembly)) = decide(&t, &m, &model, &assemblies) else { continue };
        if assembly.is_some() {
            // Inside an assembly: its rule decides (stairs saved before it).
            derive.push(m.owner.clone());
            continue;
        }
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
    if !fixing.is_empty() {
        if let Some(mut t) = current(py, root(scene)?) {
            let presets = Arc::make_mut(&mut t.presets);
            for uid in &fixing {
                if let Some(p) = presets.get_mut(uid) {
                    for key in ["class", "predefined_type", "object_type"] {
                        p.locks.remove(key);
                    }
                }
            }
            put(scene, t)?;
        }
    }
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
    let assemblies = model_assemblies(scene)?;
    let mut rule: Option<Rule> = None;
    let mut shown_roles = std::collections::BTreeSet::new();
    let mut derived_roles = std::collections::BTreeSet::new();
    let mut manual = (0usize, 0usize);
    let mut fixed_by: Option<String> = None;
    let mut eligible = Vec::new();
    let mut inside: std::collections::BTreeSet<Option<String>> = std::collections::BTreeSet::new();
    for m in facts::candidates(&t, &owners, &assemblies, false) {
        let row = &t.rows[&t.owners[&m.owner]];
        let Some((r, assembly)) = decide(&t, &m, &model, &assemblies) else {
            if let Some(p) = presets::follower(row).and_then(|id| t.presets.get(id)) {
                fixed_by.get_or_insert_with(|| p.name.clone());
            }
            continue;
        };
        if assembly.is_none() && m.manual.is_none() && !r.accepts_class(m.class.as_deref()) {
            continue;
        }
        inside.insert(assembly.as_ref().map(|(a, _)| a.label.clone()));
        let from_axis = r.matching(&m).map(|x| x.key.clone());
        let shown = match &m.manual { Some(key) => r.by_key(key).map(|r| r.key.clone()), None => from_axis.clone() };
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
            // The assembly whose rule decides ("Stair"), when all share one.
            "assembly": if inside.len() == 1 { inside.into_iter().next().flatten() } else { None },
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

/// A selected group as an assembly (docs/general-base.md, Member roles):
/// its tag (key and label) and class, the assembly rule it matches (its
/// key, whether it is built in) and the rule deciding its members now. What
/// the inspector shows so a person can give an assembly's members their
/// own roles, by its tag or class, without editing files.
#[pyfunction]
pub(crate) fn assembly_roles<'p>(scene: &Obj<'p>, group: String) -> PyResult<Obj<'p>> {
    roles_of(scene, group, false)
}

/// [`assembly_roles`]; `labels`: with the roles' labels on the geometry
/// (`tags`), which read every member's vertices.
pub(crate) fn roles_of<'p>(scene: &Obj<'p>, group: String, labels: bool) -> PyResult<Obj<'p>> {
    let py = scene.py();
    let none = || Ok(py.None().into_bound(py));
    let Some(t) = current(py, root(scene)?) else { return none() };
    let Some(&k) = t.groups.get(&group) else { return none() };
    let (name, tag, label, class, bound, inside) = {
        let d = doc::lock();
        let Some(n) = d.node(k) else { return none() };
        let Data::Placement(p) = &n.data else { return none() };
        if n.children.is_empty() {
            return none();
        }
        let ifc = doc::attr_id("ifc").ok();
        let class = ifc.and_then(|a| n.attr(a)).and_then(|r| field(r, "class")).and_then(text);
        let mut root = k;
        while let Some(o) = d.node(root).and_then(|n| n.owners.first().copied()) {
            root = o;
        }
        let label = p.tag.as_ref().and_then(|key| {
            d.node(root)?.tags.iter().filter_map(|t| d.node(*t)).find_map(|n| match &n.data {
                Data::Tag(tag) if tag.key.as_deref().or(tag.name.as_deref()) == Some(key.as_str()) => tag.name.clone(),
                _ => None,
            })
        });
        // Swept members anywhere inside it.
        let mut stack = n.children.clone();
        let mut owners = Vec::new();
        while let Some(c) = stack.pop() {
            let Some(cn) = d.node(c) else { continue };
            if let Data::Placement(cp) = &cn.data {
                if let Some(uid) = cp.uid.as_ref().filter(|u| t.owners.get(*u).and_then(|id| t.rows.get(id)).is_some_and(|r| r.kind == "sweep")) {
                    owners.push(uid.clone());
                }
            }
            stack.extend(cn.children.iter().copied());
        }
        let bound = doc::attr_id("ext").ok().and_then(|a| n.attr(a)).and_then(|e| field(e, "built.assembly")).and_then(text);
        (p.name.clone().unwrap_or_default(), p.tag.clone(), label, class, bound, owners)
    };
    let assemblies = model_assemblies(scene)?;
    let matched = resolve(&assemblies, bound.as_deref(), tag.as_deref(), label.as_deref(), class.as_deref());
    let builtin = matched.is_some_and(|a| builtin_assemblies().iter().any(|b| b == a));
    let rule = match matched {
        Some(a) => a.rule.clone(),
        None => model_rule(scene)?,
    };
    let mut role_members: BTreeMap<&str, Vec<String>> = rule.roles.iter().map(|r| (r.key.as_str(), Vec::new())).collect();
    let mut overlaps = BTreeMap::<&str, BTreeMap<&str, Vec<String>>>::new();
    let mut unassigned = Vec::new();
    let mut bands = BTreeMap::<String, &str>::new();
    if let Some(a) = matched {
        for m in facts::candidates(&t, &inside, &assemblies, false) {
            if !m.assembly(&assemblies).is_some_and(|(_, uid)| uid == group) { continue; }
            let row = &t.rows[&t.owners[&m.owner]];
            if rule_in(&t, row, m.class.as_deref(), &rule, Some(a)).is_none() { continue; }
            let role = if let Some(key) = &m.manual {
                rule.by_key(key)
            } else {
                let facts = MemberFacts { member: &m, rule: &rule };
                let mut matches = rule.roles.iter().filter(|r| r.condition.takes(&facts));
                let first = matches.next();
                if let Some(winner) = first {
                    for other in matches {
                        overlaps.entry(&winner.key).or_default().entry(&other.key).or_default().push(m.owner.clone());
                    }
                }
                first
            };
            if let Some(list) = role.and_then(|r| role_members.get_mut(r.key.as_str())) {
                list.push(m.owner);
            } else {
                bands.insert(m.owner.clone(), m.axis.map_or("", |a| band_words(band(a, rule.tolerance))));
                unassigned.push(m.owner);
            }
        }
    }
    let names: BTreeMap<_,_> = unassigned.iter().map(|uid| {
        let name = super::group(py, &t, uid).and_then(|g| g.getattr("name").ok()?.extract::<String>().ok());
        (uid, name)
    }).collect();
    let counts: Vec<_> = rule.roles.iter().map(|r| {
        let members = &role_members[r.key.as_str()];
        serde_json::json!({"key":r.key,"label":r.label,"count":members.len(),"members":members,
                           "words": condition_words(&r.condition.takes)})
    }).collect();
    // Labels on the geometry (board A7): each role on its first member
    // ("Stud · upright"), and every member no role takes ("No role · sloped"),
    // at the top of the member's box in world coordinates (m).
    let top_of = |uid: &str| -> Option<[f64; 3]> {
        let g = super::group(py, &t, uid)?;
        let key = *t.groups.get(uid)?;
        let (lo, hi) = component::extent(&g, world_of(key)?).ok()??;
        Some([(lo.x + hi.x) / 2., (lo.y + hi.y) / 2., hi.z])
    };
    let mut tags = Vec::new();
    for (i, r) in rule.roles.iter().enumerate().filter(|_| labels) {
        let words = condition_words(&r.condition.takes);
        let text = if words.is_empty() { r.label.clone() } else { format!("{} · {words}", r.label) };
        if let Some(at) = role_members[r.key.as_str()].first().and_then(|uid| top_of(uid)) {
            tags.push(serde_json::json!({"text": text, "role": i, "points": [at]}));
        }
    }
    for uid in unassigned.iter().filter(|_| labels) {
        let words = bands.get(uid).copied().unwrap_or("");
        let text = if words.is_empty() { "No role".to_owned() } else { format!("No role · {words}") };
        if let Some(at) = top_of(uid) {
            tags.push(serde_json::json!({"text": text, "role": -1, "member": uid, "points": [at]}));
        }
    }
    to_py(
        py,
        &serde_json::json!({
            "group": group, "name": name, "tag": tag, "tag_label": label, "class": class,
            "members": inside.len(),
            "assembly": matched, "builtin": builtin, "rule": rule, "roles": counts,
            "also_taken_by": overlaps, "unassigned": unassigned, "member_names": names,
            "unassigned_words": bands, "tags": tags,
            // Where its roles file, and the nodes a rule may name (G4).
            "filing": crate::structure::assembly_filing(scene, matched.map_or("IfcElementAssembly", |a| a.class.as_str()), matched.and_then(|a| a.node.as_deref()))?,
        }),
    )
}

/// A member's world matrix: its placement and every placement above it.
fn world_of(mut key: doc::Key) -> Option<DMat4> {
    let d = doc::lock();
    let mut world = DMat4::IDENTITY;
    loop {
        let n = d.node(key)?;
        let Data::Placement(p) = &n.data else { return Some(world) };
        if let Some(m) = p.xform.as_ref().map(|x| DMat4::from_cols_array(&x.doubles())) {
            world = m * world;
        }
        match n.owners.first() {
            Some(&parent) => key = parent,
            None => return Some(world),
        }
    }
}

/// A direction band in words: how a person says it.
fn band_words(band: &str) -> &'static str {
    match band {
        "vertical" => "upright",
        "horizontal" => "level",
        _ => "sloped",
    }
}

/// A role's condition in words for a label ("level, at the bottom or top"):
/// the band and place clauses read as words, any other clause as typed.
pub(crate) fn condition_words(takes: &str) -> String {
    let unquote = |v: &str| v.trim().trim_matches(|c| c == '\'' || c == '"').to_owned();
    let clause = |c: &str| -> String {
        let c = c.trim();
        let parts: Vec<&str> = c.splitn(3, char::is_whitespace).filter(|p| !p.is_empty()).collect();
        match parts.as_slice() {
            ["band", "==", v] => band_words(&unquote(v)).to_owned(),
            ["band", "!=", v] => format!("not {}", band_words(&unquote(v))),
            ["at", "==", v] => format!("at the {}", unquote(v)),
            ["at", "in", list] => {
                let values: Vec<String> = list.trim_matches(|c| c == '(' || c == ')' || c == '[' || c == ']')
                    .split(',').map(unquote).filter(|v| !v.is_empty()).collect();
                format!("at the {}", values.join(" or "))
            }
            _ => c.to_owned(),
        }
    };
    let mut out = String::new();
    let mut rest = takes.trim();
    loop {
        let next = [(" and ", ", "), (" or ", " or ")].into_iter()
            .filter_map(|(w, joined)| rest.find(w).map(|i| (i, w, joined)))
            .min_by_key(|(i, _, _)| *i);
        match next {
            Some((i, w, joined)) => {
                out += &clause(&rest[..i]);
                out += joined;
                rest = &rest[i + w.len()..];
            }
            None => {
                out += &clause(rest);
                return out;
            }
        }
    }
}

#[pyfunction]
fn role_condition_error(source: &str) -> Option<String> {
    if source.trim().is_empty() { return None; }
    expr::Condition::parse(source).err().map(|e| format!("At byte {}: {}", e.at, e.expected))
}

#[pyfunction]
fn template_roles<'p>(scene: &Obj<'p>, assembly: String) -> PyResult<Obj<'p>> {
    roles_of(scene, assembly, true)
}

/// Add or replace one of the model's assembly rules (by key); members
/// inside the assemblies it matches re-derive their roles in the same
/// History step. A built-in rule of the same key is replaced in this model.
#[pyfunction]
pub(crate) fn member_assembly_rule<'p>(history: &Obj<'p>, assembly: &Obj<'p>) -> PyResult<Bound<'p, PyDict>> {
    let assembly: Assembly = json(assembly)?;
    assembly.validate().map_err(PyValueError::new_err)?;
    edit(history, Edit::AssemblyRule(assembly))
}

/// Write one assembly rule into the model's structure registry.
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
    m.add_function(wrap_pyfunction!(member_assembly_rule, m)?)?;
    m.add_function(wrap_pyfunction!(assembly_roles, m)?)?;
    m.add_function(wrap_pyfunction!(assembly_types, m)?)?;
    m.add_function(wrap_pyfunction!(template_roles, m)?)?;
    m.add_function(wrap_pyfunction!(role_condition_error, m)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_condition_reads_as_words_on_its_label() {
        assert_eq!(condition_words("band == 'vertical'"), "upright");
        assert_eq!(condition_words("band == 'horizontal' and at in ('bottom', 'top')"), "level, at the bottom or top");
        assert_eq!(condition_words("band != 'other' or length > 2000"), "not sloped or length > 2000");
        assert_eq!(condition_words(""), "");
    }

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
    fn a_rule_accepts_overlapping_conditions() {
        let mut r = Rule::default();
        assert!(r.validate().is_ok());
        r.roles[2].condition.takes = "band == 'horizontal'".into();
        assert!(r.validate().is_ok());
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
        assert_eq!(timber.named_by_record("IfcMember", Some("STUD"), None).unwrap().key, "stud");
        assert_eq!(timber.named_by_record("IfcColumn", Some("COLUMN"), None).unwrap().key, "post");
        assert!(timber.named_by_record("IfcMember", None, None).is_none());
        let pipes: Rule = serde_json::from_value(serde_json::json!({"roles": [
            {"key": "riser", "label": "Riser", "when": "vertical", "class": "IfcPipeSegment"},
            {"key": "run", "label": "Run", "when": "horizontal", "class": "IfcPipeSegment"},
            {"key": "fall", "label": "Fall", "when": "other", "class": "IfcPipeSegment"}]}))
        .unwrap();
        assert!(pipes.named_by_record("IfcPipeSegment", None, None).is_none());
    }
}
