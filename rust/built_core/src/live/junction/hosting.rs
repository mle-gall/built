// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;

/// What a hosted detail cuts in its host (docs/components.md §2a): its
/// contents' `hosted_opening` item cuts an opening through the host, or a
/// recess `depth` deep (an expression, mm) from the face the copy sits on;
/// a detail with no such item cuts nothing (a hanger on a beam, a bracket
/// on a column, a fitting on a face). A property of the detail the rule
/// picks, never of the component.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum HostedCut {
    Opening,
    Recess(Value),
    Nothing,
}

impl HostedCut {
    pub(crate) fn of(p: &presets::Preset) -> Self {
        let item = p
            .values
            .get("contents")
            .and_then(Value::as_array)
            .and_then(|a| a.iter().find(|c| c["hosted_opening"] == true));
        match item {
            None => Self::Nothing,
            Some(c) if !c["depth"].is_null() => Self::Recess(c["depth"].clone()),
            Some(_) => Self::Opening,
        }
    }
    pub(crate) fn word(&self) -> &'static str {
        match self {
            Self::Opening => "opening",
            Self::Recess(_) => "recess",
            Self::Nothing => "none",
        }
    }
}

/// A rule's class list for a role: `None` names none (takes any).
fn rule_classes(p: &presets::Preset, role: &str) -> Option<Vec<String>> {
    p.values.get("rule")?["roles"][role]["class"]
        .as_array()
        .map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_owned)).collect::<Vec<_>>())
        .filter(|a| !a.is_empty())
}

fn may_choose(p: &presets::Preset, host: &str) -> bool {
    let role = &p.values.get("rule").unwrap_or(&Value::Null)["roles"]["host"];
    built_types::hosting::host_rank(role, "may_be_chosen_on", host).is_some()
}

/// The unmet applicability term, its allowed classes and the class actually found.
fn failed_role<'a, 'b>(p: &'a presets::Preset, fill: &'b str, host: &'b str) -> Option<(&'static str, &'a [Value], &'b str)> {
    let roles = &p.values.get("rule").unwrap_or(&Value::Null)["roles"];
    if let Some(fills) = roles["hosted"]["class"].as_array() {
        if !fills.is_empty() && !fills.iter().any(|c| c == fill) {
            return Some(("hosted", fills, fill));
        }
    }
    if !may_choose(p, host) {
        let classes = built_types::hosting::host_classes(&roles["host"], "may_be_chosen_on")?;
        return Some(("host", classes, host));
    }
    None
}

/// The bound component and assembly of a hosted interaction. A crossing
/// without an attached role is applied through the Junction tool.
pub(in crate::live) fn hosted_roles(p: &presets::Preset) -> Option<(&str, &str)> {
    let roles = p.values.get("roles")?.as_object()?;
    let component = roles
        .iter()
        .find(|(_, s)| s["attached"] == true && s["count"] != "many")?
        .0
        .as_str();
    let assembly = roles
        .values()
        .filter(|s| s["count"] == "many")
        .find_map(|s| s["from"].as_str()?.strip_prefix('@'))?;
    Some((component, assembly))
}

fn interaction_fits(p: &presets::Preset, fill: &str, host: &str) -> bool {
    interaction_terms(p, fill, host, None, None)
}

fn interaction_terms(
    p: &presets::Preset,
    fill: &str,
    host: &str,
    fill_template: Option<&str>,
    host_template: Option<&str>,
) -> bool {
    let Some((component, assembly)) = hosted_roles(p) else {
        return false;
    };
    if p.values
        .get("rule")
        .and_then(|r| r["assembly"]["classes"].as_array())
        .is_some_and(|classes| !classes.is_empty() && !classes.iter().any(|c| c == host))
    {
        return false;
    }
    for (name, class, template) in [
        (component, fill, fill_template),
        (assembly, host, host_template),
    ] {
        let term = &p.values["roles"][name];
        let mut texts = BTreeMap::from([("class".to_owned(), class.to_owned())]);
        if let Some(template) = template {
            texts.insert("template".into(), template.into());
        }
        if let Some(test) = term["takes"].as_str().filter(|s| !s.is_empty()) {
            if !expr::condition(test, &expr::Values::new(), &texts).unwrap_or(false) {
                return false;
            }
        }
        let rule = &p.values.get("rule").unwrap_or(&Value::Null)["roles"][name];
        if built_types::hosting::host_rank(rule, "may_be_chosen_on", class).is_none() {
            return false;
        }
    }
    true
}

pub(super) fn template_of(t: &LiveTable, g: &Obj<'_>) -> PyResult<Option<String>> {
    let ext = metadata(g)?;
    if let Some(key) = ext
        .get_item("built.assembly")?
        .and_then(|s| s.extract::<String>().ok())
    {
        return Ok(Some(
            t.presets
                .values()
                .find(|p| {
                    p.values
                        .get("rule")
                        .is_some_and(|r| r["assembly"]["key"] == key)
                })
                .map(|p| p.uid.clone())
                .unwrap_or(key),
        ));
    }
    Ok(ext
        .get_item(component::EXT_COMPONENT)?
        .and_then(|s| s.get_item("preset").ok())
        .and_then(|s| s.extract().ok()))
}

fn hosted_details(t: &LiveTable) -> Vec<presets::Preset> {
    let mut model: Vec<presets::Preset> = t.presets.values().cloned().collect();
    model.sort_by(|a, b| a.uid.cmp(&b.uid));
    model
        .into_iter()
        .chain(
            presets::builtins()
                .filter(|b| !t.presets.contains_key(&b.uid))
                .cloned(),
        )
        .filter(|p| {
            p.primitive == "junction"
                && (p.values.get("meeting") == Some(&json!("hosted")) || hosted_roles(p).is_some())
        })
        .collect()
}

/// A stored opening from an older file keeps a cutting detail even if its
/// host would now default to a fitting.
pub(in crate::live) fn detail_for(t: &LiveTable, fill: &str, host: &str, generic_only: bool, cutting: bool) -> Option<presets::Preset> {
    if !generic_only && !cutting {
        if let Some(p) = t.prefs.interactions.get(fill).and_then(|hosts|hosts.get(host)).and_then(|id|presets::lookup(t,id))
            .filter(|p| interaction_fits(p,fill,host)) {return Some(p)}
    }
    standard_detail(t,fill,host,generic_only,cutting)
}

fn standard_detail(t: &LiveTable, fill:&str, host:&str, generic_only:bool, cutting:bool) -> Option<presets::Preset> {
    let details = hosted_details(t);
    let preferred = details.iter()
        .filter(|p| super::super::template::Template(p).use_kind() != "interaction")
        .filter(|p| !cutting || HostedCut::of(p) != HostedCut::Nothing)
        .filter_map(|p| {
            let rule = p.values.get("rule").unwrap_or(&Value::Null);
            Some((built_types::hosting::default_rank(rule, fill, host, generic_only)?, p))
        })
        .min_by_key(|(rank, _)| *rank);
    if let Some((_, p)) = preferred {
        return Some(p.clone());
    }
    if generic_only && cutting {
        return details.into_iter().find(|p| rule_classes(p, "hosted").is_none()
            && may_choose(p, host) && HostedCut::of(p) == HostedCut::Opening);
    }
    None
}

fn class_of(g: &Obj<'_>) -> PyResult<String> {
    let ifc = g.getattr("ifc")?;
    Ok(if ifc.is_none() { String::new() } else { ifc.call_method1("get", ("class", ""))?.extract().unwrap_or_default() })
}

/// The hosted details a copy of class `fill` may take in a host of class
/// `host`, in the order the rule tries them (the inspector's choice).
pub(in crate::live) fn details_taking(t: &LiveTable, fill: &str, host: &str) -> Vec<presets::Preset> {
    let all = hosted_details(t);
    let mut out: Vec<presets::Preset> = Vec::new();
    let mut add = |p: &presets::Preset| {
        if !out.iter().any(|q| q.uid == p.uid) {
            out.push(p.clone());
        }
    };
    if let Some(p) = detail_for(t, fill, host, false, false) {
        add(&p); // default_rank already checks both roles and availability.
    }
    for p in &all {
        if if super::super::template::Template(p).use_kind() == "interaction" { interaction_fits(p,fill,host) } else { failed_role(p, fill, host).is_none() } {
            add(p);
        }
    }
    out
}

/// The hosted detail a copy takes in its host: the one it names
/// (`ext.junction`, the Library's or the person's choice) while that
/// detail's rule takes the host's class, else the rule's (`detail_for`).
pub(in crate::live) fn chosen(t: &LiveTable, named: Option<&str>, fill: &str, host: &str, explicit: bool) -> Option<presets::Preset> {
    named.filter(|_| explicit).and_then(|id| presets::lookup(t, id))
        .filter(|p| if super::super::template::Template(p).use_kind() == "interaction" {interaction_fits(p,fill,host)} else {p.values.get("meeting") == Some(&json!("hosted")) && failed_role(p, fill, host).is_none()})
        .or_else(|| detail_for(t, fill, host, false, false))
}

fn selected(
    t: &LiveTable,
    fill: &Obj,
    host: &Obj,
    junction: &str,
) -> PyResult<Option<presets::Preset>> {
    let named = crate::hosted_openings::picked_detail(&fill.getattr("ext")?)?;
    let current = t
        .rows
        .get(junction)
        .and_then(|row| row.joint.detail["uid"].as_str());
    let fill_class = class_of(fill)?;
    let host_class = class_of(host)?;
    let model = t
        .prefs
        .interactions
        .get(&fill_class)
        .and_then(|hosts| hosts.get(&host_class));
    let preferred = named.as_deref().or(current).or(model.map(String::as_str));
    if let Some(p) = preferred
        .and_then(|id| presets::lookup(t, id))
        .filter(|p| hosted_roles(p).is_some())
    {
        if interaction_terms(
            &p,
            &fill_class,
            &host_class,
            template_of(t, fill)?.as_deref(),
            template_of(t, host)?.as_deref(),
        ) {
            return Ok(Some(p));
        }
    }
    Ok(preferred
        .and_then(|id| presets::lookup(t, id))
        .filter(|p| {
            p.values.get("meeting") == Some(&json!("hosted"))
                && failed_role(p, &fill_class, &host_class).is_none()
        })
        .or_else(|| standard_detail(t, &fill_class, &host_class, false, false)))
}

fn hosted_id(host: &Obj, fill: &Obj) -> PyResult<String> {
    let owner: String = host.getattr("uid")?.extract()?;
    let fill: String = fill.getattr("uid")?.extract()?;
    Ok(eid::derived_uid(&format!("built:junction:v1:hosted:{owner}:{fill}")))
}

fn table(scene: &Obj<'_>) -> PyResult<LiveTable> {
    if !scene.hasattr("_root")? {
        return Ok(LiveTable::default());
    }
    let document = root(scene)?;
    Ok(current(scene.py(), document).unwrap_or_else(|| LiveTable {
        groups: Arc::new(index(document)),
        ..Default::default()
    }))
}

/// What the hosted detail of `fill` in `host` cuts, and that detail's uid.
pub(crate) fn hosted_cut(scene: &Obj<'_>, host: &Obj<'_>, fill: &Obj<'_>) -> PyResult<(HostedCut, Option<String>)> {
    if metadata(fill)?.get_item("interaction_none")?.is_some_and(|v|v.is_truthy().unwrap_or(false)) {
        return Ok((HostedCut::Nothing,None));
    }
    let t = table(scene)?;
    // The detail the copy names, else the one its junction has (an older
    // file keeps the generic opening it had), else the rule's.
    let p = selected(&t, fill, host, &hosted_id(host, fill)?)?;
    Ok(match p {
        Some(p) => (HostedCut::of(&p), Some(p.uid)),
        None => (HostedCut::Opening, None),
    })
}

/// The nearest assembly behind a picked face that the pending copy can
/// interact with. An ordinary hosted component keeps its normal face picker.
pub(crate) fn placement_interactions<'p>(
    scene: &Obj<'p>,
    face: &Obj<'p>,
    copy: &Obj<'p>,
    hosts: &[String],
) -> PyResult<Option<(Obj<'p>, Value)>> {
    if !scene.hasattr("_root")? || !face.hasattr("_doc_key")? {
        return Ok(None);
    }
    let Some(t) = current(scene.py(), root(scene)?) else {
        return Ok(None);
    };
    let interactions: Vec<_> = t
        .presets
        .values()
        .filter(|p| hosted_roles(p).is_some())
        .collect();
    if interactions.is_empty() {
        return Ok(None);
    }
    let mut ancestor = Some(face.getattr("_doc_key")?.extract()?);
    let fill = class_of(copy)?;
    let fill_template = template_of(&t, copy)?;
    while let Some(k) = ancestor {
        let uid = {
            let d = doc::lock();
            let Some(n) = d.node(k) else { break };
            ancestor = n.owners.first().copied();
            match &n.data {
                Data::Placement(p) if !n.children.is_empty() => p.uid.clone(),
                _ => None,
            }
        };
        let Some(g) = uid.as_deref().and_then(|u| group(scene.py(), &t, u)) else {
            continue;
        };
        if g.getattr("locked")?.is_truthy()? {
            return Ok(None);
        }
        let class = class_of(&g)?;
        if !hosts
            .iter()
            .any(|c| built_types::hosting::is_class(&class, c))
        {
            continue;
        }
        let template = template_of(&t, &g)?;
        let mut choices: Vec<_> = interactions
            .iter()
            .filter(|p| {
                interaction_terms(
                    p,
                    &fill,
                    &class,
                    fill_template.as_deref(),
                    template.as_deref(),
                )
            })
            .map(|p| json!({"uid":p.uid,"name":p.name}))
            .collect();
        choices.sort_by(|a, b| {
            a["name"]
                .as_str()
                .cmp(&b["name"].as_str())
                .then_with(|| a["uid"].as_str().cmp(&b["uid"].as_str()))
        });
        if choices.is_empty() {
            continue;
        }
        let default = t.prefs.interactions.get(&fill).and_then(|m| m.get(&class));
        let scope = json!([
            fill_template.as_deref().unwrap_or(&fill),
            template.as_deref().unwrap_or(&class),
            default
        ]).to_string();
        let remembered: Option<String> = scene.getattr_opt("_interaction_picks")?
            .and_then(|picks| picks.get_item(&scope).ok())
            .and_then(|v| v.extract().ok());
        let ext = metadata(copy)?;
        let picked = crate::hosted_openings::picked_detail(&ext)?;
        let none = remembered.as_deref() == Some("") || (remembered.is_none()
            && ext.get_item("interaction_none")?.is_some_and(|v| v.is_truthy().unwrap_or(false)));
        let active = if none { None } else {
            [remembered.as_ref(), picked.as_ref(), default].into_iter().flatten()
                .find_map(|id| choices.iter().find(|c| c["uid"] == *id)).cloned()
        };
        return Ok(Some((g, json!({"details":choices,"selected":active,"none":none,"scope":scope}))));
    }
    Ok(None)
}

/// What a copy of class `class` (naming detail `named`) would cut in a host
/// of class `host` (the place tool's preview, before anything is placed).
pub(crate) fn cut_for(scene: &Obj<'_>, named: Option<&str>, class: &str, host: &str) -> PyResult<HostedCut> {
    let t = table(scene)?;
    Ok(chosen(&t, named, class, host, named.is_some()).map(|p| HostedCut::of(&p)).unwrap_or(HostedCut::Opening))
}

/// A placed template can acquire its meeting after placement. Locate that
/// explicit use through the copy's placement dependency as well.
pub(crate) fn applied_interaction(
    scene: &Obj<'_>,
    fill: &Obj<'_>,
) -> PyResult<Option<(String, String)>> {
    if !scene.hasattr("_root")? {
        return Ok(None);
    }
    let Some(t) = current(scene.py(), root(scene)?) else {
        return Ok(None);
    };
    let uid: String = fill.getattr("uid")?.extract()?;
    for id in t.users(&Key::Placement(uid.clone())) {
        let j = &t.rows[id];
        if j.joint.takes.is_null() {
            continue;
        }
        let p = detail(&t, j)?;
        if let Some((component, assembly)) = hosted_roles(&p) {
            if placement(&j.joint.roles[component]) == Some(&uid) {
                if let Some(host) = placement(&j.joint.roles[assembly]) {
                    return Ok(Some((id.clone(), host.to_owned())));
                }
            }
        }
    }
    Ok(None)
}

/// The hosted details a placed copy may take in its host, with what each
/// cuts, and the one it has (the inspector's Hosted detail choice).
pub(crate) fn hosted_choices(scene: &Obj<'_>, host: &Obj<'_>, fill: &Obj<'_>) -> PyResult<Value> {
    let t = table(scene)?;
    let (fill_class, host_class) = (class_of(fill)?, class_of(host)?);
    let ext = metadata(fill)?;
    let named = ext.get_item("junction")?.and_then(|v| v.extract::<String>().ok());
    let picked = ext.get_item("junction_picked")?.map(|v| v.is_truthy()).transpose()?;
    // The Library can suggest a detail before the host is known. Show the
    // junction it actually produced. An invalid saved choice, including an
    // unmarked choice in an older model, stays visible until replaced.
    let requested = named.filter(|uid| match picked {
        Some(flag) => flag,
        None => presets::lookup(&t, uid).is_none_or(|p| failed_role(&p, &fill_class, &host_class).is_some()),
    });
    let juid=applied_interaction(scene,fill)?.map(|(id,_)|id).unwrap_or(hosted_id(host,fill)?);
    let linked=t.rows.get(&juid).and_then(|j|j.joint.detail["uid"].as_str()).map(str::to_owned);
    let interaction_none = ext.get_item("interaction_none")?.map(|v| v.is_truthy()).transpose()?.unwrap_or(false)
        && requested.is_none() && linked.is_none();
    let now = requested.or(linked).or_else(|| {
        if interaction_none { None } else { detail_for(&t, &fill_class, &host_class, false, false).map(|p| p.uid) }
    });
    let saved = now.as_ref().and_then(|uid| presets::lookup(&t, uid));
    let problem = match &saved {
        Some(p) => failed_role(p, &fill_class, &host_class).map(|(role, allowed, actual)| {
            let classes = allowed.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
            if classes.is_empty() {
                format!("{} allows no classes for {role}; this element is {actual}", p.name)
            } else {
                format!("{} requires {classes} for {role}; this element is {actual}", p.name)
            }
        }),
        None if now.is_some() => Some("The saved detail is missing".into()),
        _ => None,
    };
    let fill_template = template_of(&t,fill)?;
    let host_template = template_of(&t,host)?;
    let mut choices = details_taking(&t, &fill_class, &host_class);
    choices.retain(|p|hosted_roles(p).is_none());
    choices.extend(hosted_details(&t).into_iter().filter(|p|interaction_terms(p,&fill_class,&host_class,fill_template.as_deref(),host_template.as_deref())));
    let list: Vec<Value> = choices.iter()
        .map(|p| json!({"uid": p.uid, "name": p.name, "cuts": if hosted_roles(p).is_some() {"interaction"} else {HostedCut::of(p).word()}}))
        .collect();
    let mut questions = Vec::new();
    if let Some(j) = t.rows.get(&juid).filter(|r|!r.joint.takes.is_null()) {
        for c in j.joint.contents.as_array().into_iter().flatten() {
            if let Some(uid) = c["on"].as_str().filter(|uid|j.joint.local["pieces"][*uid].is_null() && c["pieces"].as_u64().unwrap_or(0)>1) {
                questions.push(json!({"junction":juid,"uid":uid,"name":capture::name_of(scene.py(),&t,uid),"count":c["pieces"]}));
            }
        }
    }
    Ok(json!({"junction":juid,"interaction_none":interaction_none,"piece_questions":questions,"fill_class":fill_class,"host_class":host_class,"default_interaction":t.prefs.interactions.get(&fill_class).and_then(|hosts|hosts.get(&host_class)),"details": list, "detail": now,"detail_name":saved.map(|p|p.name),"problem":problem}))
}

/// A recess's depth (mm): the detail's `depth` expression, over its own
/// parameters and the meeting's dimensions (`host.thickness`,
/// `hosted.depth`, `hosted.width`, `hosted.height`, mm).
pub(crate) fn recess_depth(scene: &Obj<'_>, detail: &str, depth: &Value, dims: &[(&str, f64)]) -> PyResult<f64> {
    let t = table(scene)?;
    let dims: expr::Values = dims.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect();
    let defs = presets::lookup(&t, detail)
        .and_then(|p| p.values.get("params").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    let (params, _) = expr::resolve(&defs, &Value::Null, &dims).map_err(err)?;
    expr::field(depth, &params, &dims).map_err(|e| err(format!("Recess depth: {e}")))
}

/// Older fittings stored their relative and face matrices without the box's modelling axes.
pub(in crate::live) fn migrate_anchor(t: &mut LiveTable, uid: &str) {
    let row = &t.rows[uid];
    let binding = &row.joint.roles["hosted"];
    if binding["anchored"] != true || binding.get("carry_axes").is_some() { return; }
    let Some(host) = placement(&row.joint.roles["host"]) else { return };
    let (Some(old), Some(new)) = (host_anchor(t, host, false), host_anchor(t, host, true)) else { return };
    let change = new.inverse() * old;
    let binding = &mut Arc::make_mut(t.rows.get_mut(uid).unwrap()).joint.roles["hosted"];
    for field in ["relative", "face"] {
        if let Ok(matrix) = serde_json::from_value::<[f64; 16]>(binding[field].clone()) {
            binding[field] = json!((change * DMat4::from_cols_array(&matrix)).to_cols_array());
        }
    }
    binding["carry_axes"] = json!(true);
}

/// The frame a linked copy rides on: its host's placement and, for a swept
/// host, its path's own frame (a member is moved by its path as often as
/// by its placement). Linked copies keep their pose in this frame.
pub(in crate::live) fn host_anchor(t: &LiveTable, host: &str, carry_axes: bool) -> Option<DMat4> {
    let key = *t.groups.get(host)?;
    let pose = reference::frame(key);
    let Some(path) = t.owners.get(host).and_then(|id| t.rows.get(id)).and_then(|r| r.sweep.as_ref()).map(|s| &s.path) else {
        let axes = if carry_axes {
            let d = doc::lock();
            match &d.node(key)?.data {
                Data::Placement(p) => p.axes.as_ref().map(|a| DMat4::from_cols_array(&a.doubles())),
                _ => None,
            }
        } else { None };
        return Some(pose * axes.unwrap_or(DMat4::IDENTITY));
    };
    let [a, b] = match path.points.as_slice() {
        [a, b, ..] => [DVec3::from(*a), DVec3::from(*b)],
        _ => return Some(pose),
    };
    let Some(axis) = (b - a).try_normalize() else { return Some(pose) };
    let across = DVec3::Z.cross(axis).try_normalize().unwrap_or(DVec3::X);
    let up = axis.cross(across);
    let frame = DMat4::from_cols(axis.extend(0.), across.extend(0.), up.extend(0.), a.extend(1.));
    // Points in the placement's own frame, or in its parent's.
    let base = if path.definition_space {
        pose
    } else {
        doc::lock().node(key).and_then(|n| n.owners.first().copied()).map(reference::frame).unwrap_or(DMat4::IDENTITY)
    };
    Some(base * frame)
}

/// A linked copy follows its host when the host's path moved it (no
/// placement moved: `sync_poses` does not see it).
pub(in crate::live) fn follow(scene: &Obj<'_>, t: &LiveTable, j: &Row) -> PyResult<bool> {
    let binding = &j.joint.roles["hosted"];
    if binding["anchored"] != true && station_of(&j.joint.roles["host"]).is_none() {
        return Ok(false);
    }
    let (Some(host), Some(fill)) = (placement(&j.joint.roles["host"]), placement(binding)) else { return Ok(false) };
    let (Some(anchor), Some(fill_key)) = (host_anchor(t, host, binding["carry_axes"] == true), t.groups.get(fill).copied()) else { return Ok(false) };
    let Ok(relative) = serde_json::from_value::<[f64; 16]>(binding["relative"].clone()) else { return Ok(false) };
    let base = if binding["anchored"] == true { anchor } else { reference::frame(t.groups[host]) };
    let target = base * DMat4::from_cols_array(&relative);
    if target.abs_diff_eq(reference::frame(fill_key), 1e-9) {
        return Ok(false);
    }
    let Some(g) = group(scene.py(), t, fill) else { return Ok(false) };
    let parent = doc::lock().node(fill_key).and_then(|n| n.owners.first().copied());
    let local = parent.map(reference::frame).unwrap_or(DMat4::IDENTITY).inverse() * target;
    g.setattr("xform", crate::math::Matrix4::from(local))?;
    note_moved(scene, &g)?;
    Ok(true)
}

/// A placement the evaluator moved (a hosted copy following its host):
/// the viewport's resident rows read it with the step (`resident`).
pub(in crate::live) fn note_moved(scene: &Obj<'_>, g: &Obj<'_>) -> PyResult<()> {
    let set = match scene.getattr_opt("_live_moved")?.filter(|s| !s.is_none()) {
        Some(s) => s,
        None => {
            let s = pyo3::types::PySet::empty(scene.py())?.into_any();
            scene.setattr("_live_moved", &s)?;
            s
        }
    };
    set.call_method1("add", (g,))?;
    Ok(())
}

/// The detail the junction linking `fill` to `host` has now, if any.
pub(crate) fn linked_detail(scene: &Obj<'_>, host: &Obj<'_>, fill: &Obj<'_>) -> PyResult<Option<String>> {
    let Some(t) = current(scene.py(), root(scene)?) else {
        return Ok(None);
    };
    let owner: String = host.getattr("uid")?.extract()?;
    let fill: String = fill.getattr("uid")?.extract()?;
    let uid = eid::derived_uid(&format!("built:junction:v1:hosted:{owner}:{fill}"));
    Ok(t.rows.get(&uid).and_then(|j| j.joint.detail["uid"].as_str().map(str::to_owned)))
}

/// Remove a hosted junction row, its contents and its assembly group.
pub(in crate::live) fn remove_junction(scene: &Obj<'_>, t: &mut LiveTable, uid: &str) -> PyResult<()> {
    let Some(j) = t.rows.get(uid).cloned() else {
        return Ok(());
    };
    // Its parts' placements go with their assembly: a detail put back with
    // the same part keys (another detail, a swapped item) makes them anew.
    let mut parts = Vec::new();
    let mut pending = vec![j.uid.clone()];
    while let Some(parent) = pending.pop() {
        for child in t.owned.get(&parent).cloned().unwrap_or_default() {
            if let Some(r) = t.rows.get(&child).filter(|r| r.kind != "cut") {
                parts.push(r.owner.clone());
            }
            pending.push(child);
        }
    }
    remove_descendants(scene, t, &j.uid)?;
    for owner in parts.iter().filter(|o| **o != j.owner) {
        Arc::make_mut(&mut t.groups).remove(owner);
    }
    if let Some(g) = group(scene.py(), t, &j.owner) {
        let parent = doc::lock()
            .node(t.groups[&j.owner])
            .and_then(|n| n.owners.first().copied());
        let siblings = parent
            .and_then(|k| doc::lock().handle_ref(scene.py(), k))
            .and_then(|p| p.bind(scene.py()).getattr("children").ok())
            .unwrap_or(scene.getattr("groups")?);
        siblings.call_method1("remove", (g,))?;
    }
    t.remove(&j.uid);
    Arc::make_mut(&mut t.groups).remove(&j.owner);
    Ok(())
}

/// A hosted copy whose detail cuts nothing: the junction row alone links
/// it to its host (it follows the host; the host is never touched). `face`
/// is the copy's outline frame in the world (x along the face, y into it,
/// z up it, scaled to the outline), kept in the host's anchor frame
/// (`host_anchor`); `None` unlinks.
fn host_binding(fill: &Obj, uid: &str) -> PyResult<Value> {
    let link = fill.getattr("ext")?.get_item("wall_host")?;
    if let Ok(address) = link.get_item("address") {
        let address: Value = super::super::json(&address)?;
        return Ok(json!({"placement":uid, "row":address["repeat"], "station":address["copy"], "part":address["part"]}));
    }
    let path = link.get_item("path").ok().and_then(|v| v.extract::<Vec<String>>().ok());
    Ok(match path {
        Some(path) if path.len() > 1 => json!({"placement":path}),
        _ => json!({"placement":uid}),
    })
}

pub(crate) fn hosted_link(scene: &Obj<'_>, host: &Obj<'_>, fill: &Obj<'_>, face: Option<DMat4>, thickness: f64) -> PyResult<()> {
    let mut t = table(scene)?;
    let owner: String = host.getattr("uid")?.extract()?;
    let fill_uid: String = fill.getattr("uid")?.extract()?;
    let groups = Arc::make_mut(&mut t.groups);
    groups.insert(owner.clone(), host.getattr("_doc_key")?.extract()?);
    groups.insert(fill_uid.clone(), fill.getattr("_doc_key")?.extract()?);
    let uid = eid::derived_uid(&format!("built:junction:v1:hosted:{owner}:{fill_uid}"));
    let Some(face) = face else {
        remove_junction(scene, &mut t, &uid)?;
        return put(scene, t);
    };
    let anchor = host_anchor(&t, &owner, true).unwrap_or(DMat4::IDENTITY);
    let relative = (anchor.inverse() * reference::frame(t.groups[&fill_uid])).to_cols_array();
    let face = anchor.inverse() * face;
    let p = selected(&t, fill, host, &uid)?
        .filter(|p| HostedCut::of(p) == HostedCut::Nothing)
        .ok_or_else(|| err("Missing hosted detail"))?;
    if t.rows.get(&uid).is_some_and(|j| j.joint.detail["uid"] != json!(p.uid)) {
        remove_junction(scene, &mut t, &uid)?;
    }
    if let Some(existing) = t.rows.get(&uid) {
        if existing.kind != "junction" || existing.joint.roles["hosted"]["placement"] != fill_uid {
            return Err(err("Hosted junction identity collision"));
        }
        let j = Arc::make_mut(t.rows.get_mut(&uid).unwrap());
        j.joint.reason = Value::Null;
        j.joint.roles["hosted"]["relative"] = json!(relative);
        j.joint.roles["hosted"]["face"] = json!(face.to_cols_array());
        j.joint.roles["hosted"]["thickness"] = json!(thickness);
        j.joint.roles["hosted"]["anchored"] = json!(true);
        j.joint.roles["hosted"]["carry_axes"] = json!(true);
        t.pending.insert(uid);
        return put(scene, t);
    }
    let mut j: Row = serde_json::from_value(json!({"kind":"junction","uid":uid,"detail":{"uid":p.uid},
        "roles":{"host":host_binding(fill, &owner)?,"hosted":{"placement":fill_uid,"attached":true,"relative":relative,
        "face":face.to_cols_array(),"thickness":thickness,"anchored":true,"carry_axes":true}}}))
    .map_err(err)?;
    if let Some((component,assembly)) = hosted_roles(&p) {
        let fill = j.joint.roles["hosted"].clone();
        let host = j.joint.roles["host"].clone();
        j.joint.roles[component] = fill;
        j.joint.roles[assembly] = host;
    }
    prepare(scene, &mut t, &mut j, &p)?;
    Arc::make_mut(&mut t.presets).insert(p.uid.clone(), p);
    t.insert(j).map_err(err)?;
    t.pending.insert(uid);
    put(scene, t)
}

pub(in crate::live) fn adopt(
    scene: &Obj<'_>,
    t: &mut LiveTable,
    cut: &Row,
    fill: &str,
    migration: bool,
) -> PyResult<()> {
    let uid = eid::derived_uid(&format!("built:junction:v1:hosted:{}:{fill}", cut.owner));
    let wall_key = t.groups[&cut.owner];
    let fill_key = t.groups[fill];
    let relative =
        (reference::frame(wall_key).inverse() * reference::frame(fill_key)).to_cols_array();
    if let Some(existing) = t.rows.get(&uid) {
        if existing.kind != "junction" || existing.joint.roles["hosted"]["placement"] != fill {
            return Err(err("Hosted junction identity collision"));
        }
        let mut row = cut.clone();
        row.junction = Some(uid.clone());
        row.key = Some("opening".into());
        row.inputs.clear();
        t.insert(row).map_err(err)?;
        let j = Arc::make_mut(t.rows.get_mut(&uid).unwrap());
        j.joint.reason = Value::Null;
        j.joint.roles["hosted"]["relative"] = json!(relative);
        t.pending.insert(uid);
        return Ok(());
    }
    let hosted = group(scene.py(), t, fill).ok_or_else(|| err("Missing hosted placement"))?;
    let host_class = match group(scene.py(), t, &cut.owner) {
        Some(h) => class_of(&h)?,
        None => String::new(),
    };
    let fill_class = class_of(&hosted)?;
    // The detail that decided to cut (`hosted_cut`): the copy's own choice
    // or the rule's; an older file keeps the generic opening it had.
    let p = if migration {
        detail_for(t, &fill_class, &host_class, true, true)
    } else {
        let host = group(scene.py(), t, &cut.owner).ok_or_else(|| err("Missing host"))?;
        selected(t, &hosted, &host, &uid)?
            .filter(|p| HostedCut::of(p) != HostedCut::Nothing)
            .or_else(|| detail_for(t, &fill_class, &host_class, false, true))
    }
    .filter(|p| p.values.get("meeting") == Some(&json!("hosted")))
    .ok_or_else(|| err("Missing hosted detail"))?;
    let mut j: Row =
        serde_json::from_value(json!({"kind":"junction","uid":uid,"detail":{"uid":p.uid},
        "roles":{"host":host_binding(&hosted, &cut.owner)?,"hosted":{"placement":fill,"attached":true,"relative":relative}}}))
        .map_err(err)?;
    prepare(scene, t, &mut j, &p)?;
    if migration {
        // Opening a file only establishes ownership and reads the saved stock.
        // Leave its evaluated geometry and every existing element id intact.
        if let Some((frames, dims)) = geometry(t, &j) {
            let defs = p.values["params"]
                .as_array()
                .ok_or_else(|| err("Missing opening parameters"))?;
            let (params, _) = expr::resolve(defs, &Value::Null, &dims).map_err(err)?;
            j.frames = frames;
            j.joint.params = json!(params);
            j.state = "ok".into();
        }
    }
    Arc::make_mut(&mut t.presets).insert(p.uid.clone(), p);
    t.insert(j).map_err(err)?;
    if migration {
        reference::bind_frames(t, &uid);
        let g = group(scene.py(), t, &t.rows[&uid].owner)
            .ok_or_else(|| err("Missing hosted assembly"))?;
        let ext = metadata(&g)?;
        ext.set_item(
            EXT,
            to_py(scene.py(), &json!({"row":uid,"stamp":repeat::stamp(&g)?}))?,
        )?;
        g.setattr("ext", ext)?;
    } else {
        t.pending.insert(uid);
    }
    Ok(())
}

pub(super) fn geometry(t: &LiveTable, j: &Row) -> Option<(Frames, expr::Values)> {
    let host = placement(&j.joint.roles["host"])?;
    let fill = placement(&j.joint.roles["hosted"])?;
    let owner = reference::frame(*t.groups.get(&j.owner)?);
    let host_pose = reference::frame(*t.groups.get(host)?);
    let fill_pose = reference::frame(*t.groups.get(fill)?);
    // A detail that cuts nothing: the copy's outline frame on the host's
    // face, saved on the binding when it was linked.
    if let Ok(face) = serde_json::from_value::<[f64; 16]>(j.joint.roles["hosted"]["face"].clone()) {
        let base = if j.joint.roles["hosted"]["anchored"] == true { host_anchor(t, host, j.joint.roles["hosted"]["carry_axes"] == true)? } else { host_pose };
        let a = base * DMat4::from_cols_array(&face);
        let x = a.x_axis.truncate().try_normalize()?;
        let y = a.z_axis.truncate().try_normalize()?;
        let z = x.cross(y).try_normalize()?;
        let origin = a.w_axis.truncate();
        let meet = owner.inverse() * DMat4::from_cols(x.extend(0.), y.extend(0.), z.extend(0.), origin.extend(1.));
        let frames = ["meet", "host.contact", "host.at", "hosted.at"]
            .into_iter()
            .map(|k| (k.into(), meet.to_cols_array()))
            .collect();
        let binding = &j.joint.roles["hosted"];
        let dims = [
            ("host.thickness", binding["thickness"].as_f64().unwrap_or(0.)),
            ("hosted.width", a.x_axis.truncate().length()),
            ("hosted.height", a.z_axis.truncate().length()),
            ("hosted.depth", a.y_axis.truncate().length()),
            ("hosted.sill", 0.),
            ("hosted.offset", (fill_pose.w_axis.truncate() - origin).dot(-z)),
        ]
        .map(|(k, v)| (k.into(), v * 1000.))
        .into();
        return Some((frames, dims));
    }
    let entry = j
        .joint
        .contents
        .as_array()?
        .iter()
        .find(|v| v["row"].as_str().and_then(|r| t.rows.get(r)).is_some_and(|r| matches!(r.cutter, Some(cut::Cutter::Opening(_)))))?;
    let cut = t.rows.get(entry["row"].as_str()?)?;
    let cut::Cutter::Opening(open) = cut.cutter.as_ref()? else {
        return None;
    };
    let f = host_pose * DMat4::from_cols_array(&open.frame);
    let aperture = host_pose * open.pose();
    let x = f.x_axis.truncate().try_normalize()?;
    let y = f.z_axis.truncate().try_normalize()?;
    let z = x.cross(y).try_normalize()?;
    let mut origin = aperture.w_axis.truncate();
    let front = if f.inverse().transform_point3(fill_pose.w_axis.truncate()).y > 0.5 {
        1.
    } else {
        0.
    };
    origin += front * f.y_axis.truncate();
    let meet = owner.inverse()
        * DMat4::from_cols(x.extend(0.), y.extend(0.), z.extend(0.), origin.extend(1.));
    let frames = ["meet", "host.contact", "host.at", "hosted.at"]
        .into_iter()
        .map(|k| (k.into(), meet.to_cols_array()))
        .collect();
    let dims = [
        ("host.thickness", f.y_axis.truncate().length()),
        ("hosted.width", aperture.x_axis.truncate().length()),
        ("hosted.height", aperture.z_axis.truncate().length()),
        // How deep it cuts: a recess's depth, else the host's.
        ("hosted.depth", aperture.y_axis.truncate().length()),
        ("hosted.sill", open.rect[1] * f.z_axis.truncate().length()),
        (
            "hosted.offset",
            (fill_pose.w_axis.truncate() - origin).dot(-z),
        ),
    ]
    .map(|(k, v)| (k.into(), v * 1000.))
    .into();
    Some((frames, dims))
}

pub(in crate::live) fn sync_poses(
    scene: &Obj<'_>,
    t: &LiveTable,
    moved: &HashSet<doc::Key>,
) -> PyResult<bool> {
    let mut affected: HashSet<_> = moved
        .iter()
        .filter_map(|k| t.frames.get(k))
        .flatten()
        .filter(|uid| t.junctions.contains(*uid))
        .collect();
    // A host bound by its member's row (a swept beam) is not in the frame
    // index: find its linked copies by the host's placement.
    for uid in t.junctions.iter() {
        let Some(j) = t.rows.get(uid) else { continue };
        if j.joint.meeting.as_deref() == Some("hosted")
            && placement(&j.joint.roles["host"]).and_then(|h| t.groups.get(h)).is_some_and(|k| moved.contains(k))
        {
            affected.insert(uid);
        }
    }
    let mut recut = false;
    for uid in affected {
        let j = &t.rows[uid];
        if j.joint.meeting.as_deref() != Some("hosted") && j.joint.roles["hosted"]["anchored"] != true {
            continue;
        }
        let binding = &j.joint.roles["hosted"];
        let Some(fill) = placement(binding).and_then(|id| group(scene.py(), t, id)) else {
            continue;
        };
        let Some(host_key) = placement(&j.joint.roles["host"]).and_then(|id| t.groups.get(id))
        else {
            continue;
        };
        let fill_key: doc::Key = fill.getattr("_doc_key")?.extract()?;
        if moved.contains(&fill_key) {
            crate::hosted_openings::place(scene, &fill)?;
            recut = true;
        } else if let Ok(relative) =
            serde_json::from_value::<[f64; 16]>(binding["relative"].clone())
        {
            let parent = doc::lock()
                .node(fill_key)
                .and_then(|n| n.owners.first().copied());
            let base = match placement(&j.joint.roles["host"]).filter(|_| binding["anchored"] == true) {
                Some(h) => host_anchor(t, h, binding["carry_axes"] == true).unwrap_or_else(|| reference::frame(*host_key)),
                None => reference::frame(*host_key),
            };
            let local = parent
                .map(reference::frame)
                .unwrap_or(DMat4::IDENTITY)
                .inverse()
                * base
                * DMat4::from_cols_array(&relative);
            fill.setattr("xform", crate::math::Matrix4::from(local))?;
            note_moved(scene, &fill)?;
        }
    }
    Ok(recut)
}

/// A stock edit can move the reference face without changing the wall placement.
/// Preserve metric jamb and sill distances from the reference corner.
pub(super) fn resize(
    scene: &Obj<'_>,
    t: &mut LiveTable,
    j: &mut Row,
) -> PyResult<Result<bool, &'static str>> {
    let host = &j.joint.roles["host"];
    let Some(row) = host["row"].as_str().and_then(|id| t.rows.get(id)) else {
        return Ok(Ok(false));
    };
    if !kind::is_wall(t, row) {
        return Ok(Ok(false));
    }
    let Some(s) = row.sweep.as_ref() else {
        return Ok(Ok(false));
    };
    let Some(path) = reference::sweep_path(scene, t, row, &s.path)? else {
        return Ok(Err("wall_path"));
    };
    let [start, end] = path.as_slice() else {
        return Ok(Err("wall_path"));
    };
    let Some(entry) = j.joint.contents.as_array().and_then(|a| {
        a.iter().find(|v| {
            v["row"].as_str().and_then(|r| t.rows.get(r)).is_some_and(|r| matches!(r.cutter, Some(cut::Cutter::Opening(_))))
        })
    }) else {
        return Ok(Ok(false));
    };
    let cut_id = entry["row"]
        .as_str()
        .ok_or_else(|| err("Missing opening"))?;
    let Some(cut) = t.rows.get(cut_id) else {
        return Ok(Ok(false));
    };
    let Some(cut::Cutter::Opening(open)) = &cut.cutter else {
        return Ok(Ok(false));
    };
    let old = DMat4::from_cols_array(&open.frame);
    let run = DVec3::from(*end) - DVec3::from(*start);
    let Some(axis) = run.try_normalize() else {
        return Ok(Err("wall_path"));
    };
    let across = DVec3::Z.cross(axis).try_normalize().unwrap_or(DVec3::X);
    let up = axis.cross(across);
    let section = s.profile.outline(s.segments).map_err(err)?;
    let attachment = s.origin(&section).map_err(err)?;
    let section_point = |u: f64, v: f64| {
        let mut p = (glam::DVec2::new(u, v) - attachment) / 1000.;
        if s.mirror {
            p.x = -p.x
        }
        p = glam::DVec2::from_angle(s.rotation.to_radians()).rotate(p);
        DVec3::from(*start) + across * p.x + up * p.y
    };
    let mut base = section_point(0., 0.);
    let stock = [run, section_point(section.width, 0.) - base, section_point(0., section.height) - base];
    // Keep the selected face when the sweep changes direction or section.
    // The opening's depth axis can be any of the three stock axes.
    let saved = serde_json::from_value::<[i8; 3]>(j.joint.roles["hosted"]["stock_axes"].clone())
        .ok().filter(|axes| axes.iter().all(|i| (1..=3).contains(&i.unsigned_abs())));
    let axes = saved.unwrap_or_else(|| {
        let previous = [old.x_axis, old.y_axis, old.z_axis].map(|v| v.truncate().normalize());
        let directions = stock.map(|v| v.normalize());
        let mut order = [0, 1, 2];
        let mut best = f64::NEG_INFINITY;
        for assignment in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            let score = (0..3).map(|i| previous[i].dot(directions[assignment[i]]).abs()).sum();
            if score > best { best = score; order = assignment; }
        }
        std::array::from_fn(|i| {
            let j = order[i];
            (j as i8 + 1) * if directions[j].dot(previous[i]) < 0. { -1 } else { 1 }
        })
    });
    if saved.is_none() {
        j.joint.roles["hosted"]["stock_axes"] = json!(axes);
    }
    let cols = axes.map(|axis| {
        let v = stock[axis.unsigned_abs() as usize - 1];
        if axis < 0 { base += v; -v } else { v }
    });
    let next = DMat4::from_cols(
        cols[0].extend(0.),
        cols[1].extend(0.),
        cols[2].extend(0.),
        base.extend(1.),
    );
    if old.abs_diff_eq(next, 1e-8) {
        return Ok(Ok(saved.is_none()));
    }
    let [x, z, r, h] = open.rect;
    let wx = old.x_axis.truncate().length() / cols[0].length();
    let wz = old.z_axis.truncate().length() / cols[2].length();
    let rect = [x * wx, z * wz, r * wx, h * wz];
    if rect[0] <= 0. || rect[1] < -1e-7 || rect[2] >= 1. || rect[3] >= 1. {
        return Ok(Err("wall_edge"));
    }
    let fill_uid = open.fill.clone();
    let Some(wall) = group(scene.py(), t, &row.owner) else {
        return Ok(Ok(false));
    };
    let Some(fill) = group(scene.py(), t, &fill_uid) else {
        return Ok(Ok(false));
    };
    let basis = |m: DMat4| {
        DMat4::from_cols(
            m.x_axis.truncate().normalize().extend(0.),
            m.y_axis.truncate().normalize().extend(0.),
            m.z_axis.truncate().normalize().extend(0.),
            m.w_axis,
        )
    };
    let delta = basis(next) * basis(old).inverse();
    let binding = &mut j.joint.roles["hosted"];
    let relative: [f64; 16] = serde_json::from_value(binding["relative"].clone()).map_err(err)?;
    let relative = delta * DMat4::from_cols_array(&relative);
    let wall_pose = reference::frame(t.groups[&row.owner]);
    let parent = doc::lock()
        .node(t.groups[&fill_uid])
        .and_then(|n| n.owners.first().copied());
    let local = parent
        .map(reference::frame)
        .unwrap_or(DMat4::IDENTITY)
        .inverse()
        * wall_pose
        * relative;
    fill.setattr("xform", crate::math::Matrix4::from(local))?;
    note_moved(scene, &fill)?;
    binding["relative"] = json!(relative.to_cols_array());
    let fill_host = fill.getattr("ext")?.get_item("wall_host")?;
    fill_host.set_item("relative", relative.to_cols_array())?;
    for entry in wall.getattr("ifc")?.get_item("openings")?.try_iter()? {
        let entry = entry?;
        if entry
            .get_item("fill_uid")
            .is_ok_and(|v| v.eq(&fill_uid).unwrap_or(false))
        {
            entry.set_item("frame", next.to_cols_array())?;
            entry.set_item("wall_rect", rect)?;
        }
    }
    let cut = Arc::make_mut(t.rows.get_mut(cut_id).unwrap());
    if let Some(cut::Cutter::Opening(open)) = &mut cut.cutter {
        open.frame = next.to_cols_array();
        open.rect = rect;
    }
    Ok(Ok(true))
}

pub(crate) fn wall_faces_changed(wall: &Obj<'_>) -> PyResult<bool> {
    let Some(expected) = metadata(wall)?
        .get_item(EXT)?
        .and_then(|m| m.get_item("stamp").ok())
        .and_then(|s| s.extract::<String>().ok())
    else {
        return Ok(false);
    };
    let mesh = wall
        .getattr("mesh")?
        .getattr("_store")?
        .cast_into::<PyMeshStore>()?;
    let actual = super::super::geometry::stamp(&mesh.try_borrow()?.inner);
    Ok(expected != actual)
}

pub(crate) fn opening_conflict(
    scene: &Obj<'_>,
    wall: &Obj<'_>,
    fill: &Obj<'_>,
    criterion: &str,
) -> PyResult<bool> {
    let Some(mut t) = current(scene.py(), root(scene)?) else {
        return Ok(false);
    };
    let wall: String = wall.getattr("uid")?.extract()?;
    let fill: String = fill.getattr("uid")?.extract()?;
    let uid = eid::derived_uid(&format!("built:junction:v1:hosted:{wall}:{fill}"));
    let Some(row) = t.rows.get_mut(&uid) else {
        return Ok(false);
    };
    let row = Arc::make_mut(row);
    row.state = "failed".into();
    row.joint.reason = serde_json::json!({"criterion":criterion,"role":if criterion=="wall_faces" {"host"} else {"hosted"}});
    put(scene, t)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn name(p: Option<presets::Preset>) -> String {
        p.map(|p| p.name).unwrap_or_default()
    }
    #[test]
    fn the_rule_picks_what_a_host_gets_cut_by_its_class() {
        let t = LiveTable::default();
        // A copy no detail names: walls, plates and coverings get the
        // generic opening; a beam or a column gets the fitting (nothing cut).
        for host in ["IfcWall", "IfcPlate", "IfcCovering", "IfcSlab"] {
            let p = detail_for(&t, "IfcOutlet", host, false, false).unwrap();
            assert_eq!((p.name.as_str(), HostedCut::of(&p)), ("Hosted opening", HostedCut::Opening), "{host}");
        }
        for host in ["IfcBeam", "IfcColumn", "IfcMember"] {
            let p = detail_for(&t, "IfcDiscreteAccessory", host, false, false).unwrap();
            assert_eq!((p.name.as_str(), HostedCut::of(&p)), ("Hosted fitting", HostedCut::Nothing), "{host}");
        }
        // A door names its detail; an older file's cut keeps a cutting one.
        assert_eq!(name(detail_for(&t, "IfcDoor", "IfcWall", false, false)), "Door opening");
        assert_eq!(name(detail_for(&t, "IfcDoor", "IfcBeam", true, true)), "Hosted opening");
        // The recess is the bundled choice beside the opening, never the rule's.
        let recess = presets::builtin("e3c5a0f1b2d40017").unwrap();
        assert!(matches!(HostedCut::of(&recess), HostedCut::Recess(_)));
        let names: Vec<String> = details_taking(&t, "IfcOutlet", "IfcWall").into_iter().map(|p| p.name).collect();
        assert_eq!(names, ["Hosted opening", "Hosted recess", "Hosted fitting"]);
        let door = detail_for(&t, "IfcDoor", "IfcWall", false, false).unwrap();
        assert_ne!(name(chosen(&t, Some(&door.uid), "IfcSensor", "IfcWall", true)), door.name);
        // A named detail holds only while its rule takes the actual host.
        assert_eq!(name(chosen(&t, Some("8ccdd727386a50c6"), "IfcOutlet", "IfcBeam", false)), "Hosted fitting");
        assert_eq!(name(chosen(&t, Some("e3c5a0f1b2d40017"), "IfcOutlet", "IfcWall", true)), "Hosted recess");
    }
}
