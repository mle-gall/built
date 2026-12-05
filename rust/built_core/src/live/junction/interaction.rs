// SPDX-License-Identifier: GPL-3.0-or-later
//! Explicit component/assembly meetings. Stock axes are tested in the zone's
//! coordinates; cut geometry never feeds back into the membership test.
use super::*;
use expr::{Facts, ZoneTest};
use std::borrow::Cow;

struct Zone {
    inverse: DMat4,
    frame: DMat4,
    at: DVec3,
    size: DVec3,
}

impl Zone {
    fn takes(&self, path: &[DVec3], test: ZoneTest, tol: f64) -> bool {
        let local = |p| self.inverse.transform_point3(p) * 1000. - self.at;
        let lo = DVec3::splat(-tol);
        let hi = self.size + tol;
        if test == ZoneTest::Inside {
            return !path.is_empty()
                && path.iter().all(|p| {
                    let v = local(*p);
                    v.cmpge(lo).all() && v.cmple(hi).all()
                });
        }
        path.windows(2).any(|pair| {
            let a = local(pair[0]);
            let delta = local(pair[1]) - a;
            let (mut enter, mut exit) = (0_f64, 1_f64);
            for axis in 0..3 {
                if delta[axis].abs() < 1e-10 {
                    if a[axis] < lo[axis] || a[axis] > hi[axis] {
                        return false;
                    }
                } else {
                    let p = (lo[axis] - a[axis]) / delta[axis];
                    let q = (hi[axis] - a[axis]) / delta[axis];
                    enter = enter.max(p.min(q));
                    exit = exit.min(p.max(q));
                }
            }
            enter <= exit
        })
    }
}

struct Candidate<'a> {
    facts: roles::facts::MemberFacts<'a>,
    role: Option<&'a str>,
    at: &'a str,
    path: &'a [DVec3],
    zones: &'a BTreeMap<String, Zone>,
}

impl Facts for Candidate<'_> {
    fn number(&self, name: &str) -> Option<f64> {
        self.facts.number(name)
    }
    fn text(&self, name: &str) -> Option<Cow<'_, str>> {
        if name == "at" {
            return Some(Cow::Borrowed(self.at));
        }
        if name == "role" {
            return self.role.map(Cow::Borrowed);
        }
        self.facts.text(name)
    }
    fn set(&self, name: &str) -> Option<&[String]> {
        self.facts.set(name)
    }
    fn zone(&self, test: ZoneTest, name: &str, tol: f64) -> Option<bool> {
        Some(self.zones.get(name)?.takes(self.path, test, tol))
    }
}

fn vector(value: &Value, numbers: &expr::Values) -> PyResult<DVec3> {
    let v = value
        .as_array()
        .filter(|v| v.len() == 3)
        .ok_or_else(|| err("Expected three zone coordinates"))?;
    let field = |i: usize| expr::field(&v[i], numbers, &expr::Values::new()).map_err(err);
    Ok(DVec3::new(field(0)?, field(1)?, field(2)?))
}

/// Leaf occurrences, including the stock of a Repeat copy. Exclude our own
/// outputs when measuring the assembly or collecting candidates.
fn leaves(t: &LiveTable, root: &str, junction: &str) -> Vec<String> {
    let d = doc::lock();
    let mut keys: Vec<_> = t.groups.get(root).copied().into_iter().collect();
    let mut leaves = Vec::new();
    while let Some(k) = keys.pop() {
        let Some(n) = d.node(k) else { continue };
        let Data::Placement(p) = &n.data else {
            continue;
        };
        let Some(uid) = &p.uid else { continue };
        if t.owners
            .get(uid)
            .and_then(|id| t.rows.get(id))
            .is_some_and(|r| r.uid == junction || r.junction.as_deref() == Some(junction))
        {
            continue;
        }
        if n.children.is_empty()
            || t.owners
                .get(uid)
                .and_then(|id| t.rows.get(id))
                .is_some_and(|r| matches!(r.kind.as_str(), "cut_stack" | "sweep"))
        {
            leaves.push(uid.clone());
            continue;
        }
        keys.extend(&n.children);
    }
    leaves.sort();
    leaves
}

fn bounds(scene: &Obj<'_>, t: &LiveTable, root: &str, junction: &str) -> PyResult<(DVec3, DVec3)> {
    let inv = reference::frame(t.groups[root]).inverse();
    let mut lo = DVec3::splat(f64::INFINITY);
    let mut hi = -lo;
    for uid in leaves(t, root, junction) {
        let owner_row = t.owners.get(&uid).and_then(|id| t.rows.get(id));
        let stock = owner_row
            .filter(|r| r.kind == "sweep")
            .and_then(|r| t.stock.get(&r.uid));
        let points = if let Some(points) = stock.and_then(|s| s.vertices.get()) {
            points.clone()
        } else {
            let mesh = if owner_row.is_some_and(|r| !r.cuts.is_empty()) {
                uncut_mesh(scene, t, &uid)?
            } else {
                group(scene.py(), t, &uid)
                    .map(|g| g.getattr("mesh"))
                    .transpose()?
            };
            let Some(mesh) = mesh else { continue };
            let store = mesh.getattr("_store")?.cast_into::<PyMeshStore>()?;
            let borrow = store.try_borrow()?;
            let store = &borrow.inner;
            let points: Arc<[DVec3]> = store
                .live_slots(Kind::Vertex)
                .into_iter()
                .map(|slot| {
                    store
                        .state
                        .frame
                        .definition_point(*store.state.vpos.get(slot as usize))
                        .into()
                })
                .collect();
            if let Some(stock) = stock {
                let _ = stock.vertices.set(points.clone());
            }
            points
        };
        let m = inv * reference::frame(t.groups[&uid]);
        for point in points.iter() {
            let p = m.transform_point3(*point);
            lo = lo.min(p);
            hi = hi.max(p);
        }
    }
    Ok(if lo.is_finite() {
        (lo, hi)
    } else {
        (DVec3::ZERO, DVec3::ZERO)
    })
}

pub(super) fn prepare(
    scene: &Obj<'_>,
    t: &mut LiveTable,
    row: &mut Row,
    preset: &presets::Preset,
) -> PyResult<()> {
    let roles = preset.values["roles"]
        .as_object()
        .ok_or_else(|| err("Expected interaction roles"))?;
    let mut main = None;
    row.inputs.clear();
    for (name, role) in roles.iter().filter(|(_, r)| r["count"] != "many") {
        let uid = placement(&row.joint.roles[name])
            .filter(|uid| t.groups.contains_key(*uid))
            .ok_or_else(|| err(format!("Missing placement for {name}")))?;
        row.inputs.push(Reference::Placement {
            placement: uid.into(),
        });
        main.get_or_insert(uid.to_owned());
        if role["attached"] == true {
            main = Some(uid.to_owned());
        }
    }
    ensure_assembly(
        scene,
        t,
        row,
        preset,
        &main.ok_or_else(|| err("Missing component role"))?,
    )?;
    row.joint.detail = json!({"uid":preset.uid,"rev":preset.rev,"name":preset.name});
    row.joint.meeting = Some("interaction".into());
    if row.joint.takes.is_null() {
        row.joint.takes = json!({});
    }
    derive(scene, t, row, preset)
}

pub(in crate::live) fn sync(scene: &Obj<'_>, t: &mut LiveTable) -> PyResult<()> {
    let ids = std::mem::take(&mut t.interactions_dirty);
    for id in &ids {
        let Some(old) = t.rows.get(id).filter(|r| !r.joint.takes.is_null()).cloned() else {
            continue;
        };
        let mut row = (*old).clone();
        let p = detail(t, &row)?;
        derive(scene, t, &mut row, &p)?;
        t.insert(row).map_err(err)?;
        reference::bind_frames(t, id);
    }
    if !ids.is_empty() && !t.pending.is_empty() {
        let more = std::mem::take(&mut t.pending).into_iter().collect();
        run(scene, t, more)?;
    }
    for id in ids {
        let Some(old) = t.rows.get(&id) else { continue };
        let mut contents = old.joint.contents.clone();
        for item in contents.as_array_mut().into_iter().flatten() {
            if let Some(owner) = item["on"]
                .as_str()
                .and_then(|owner| group(scene.py(), t, owner))
            {
                if let Some(map) = item.as_object_mut() {
                    map.remove("kind");
                    map.remove("pieces");
                }
                if let Some(marker) = metadata(&owner)?.get_item(EXT)? {
                    let uid = item["row"].as_str().unwrap_or("");
                    if marker
                        .get_item("left_out")
                        .is_ok_and(|v| v.eq(uid).unwrap_or(false))
                    {
                        item["kind"] = json!("left_out");
                    }
                    if let Ok(pieces) = marker.get_item("piece_count") {
                        item["pieces"] = json!(pieces.extract::<usize>()?);
                    }
                }
            }
        }
        if contents != old.joint.contents {
            Arc::make_mut(t.rows.get_mut(&id).unwrap()).joint.contents = contents;
        }
    }
    Ok(())
}

fn add_member(
    scene: &Obj<'_>,
    t: &mut LiveTable,
    row: &Row,
    key: &str,
    spec: &Value,
    frames: &BTreeMap<String, DMat4>,
    takes: &BTreeMap<String, Vec<String>>,
    numbers: &expr::Values,
) -> PyResult<Value> {
    let into = spec["into"]
        .as_str()
        .and_then(|s| placement(&row.joint.roles[s.trim_start_matches('@')]))
        .ok_or_else(|| err("Choose the assembly for the added member"))?;
    let role = spec["role"]
        .as_str()
        .ok_or_else(|| err("Missing added member role"))?;
    let source = spec["type_of"]
        .as_str()
        .and_then(|s| takes.get(s.trim_start_matches('@')))
        .and_then(|v| v.first())
        .ok_or_else(|| err("No taken member supplies the profile"))?;
    let binding = member_binding(t, source);
    let source_row =
        binding_sweep(scene, t, &binding)?.ok_or_else(|| err("Missing member profile"))?;
    let profile = source_row
        .sweep
        .as_ref()
        .ok_or_else(|| err("Missing member profile"))?;
    let default_frame = frames
        .keys()
        .find(|k| row.joint.roles[*k]["attached"] == true)
        .or_else(|| {
            frames
                .keys()
                .find(|k| placement(&row.joint.roles[*k]) != Some(into))
        });
    let name = spec["frame"]
        .as_str()
        .map(|s| s.trim_start_matches('@'))
        .or(default_frame.map(String::as_str));
    let frame = name
        .and_then(|k| frames.get(k))
        .ok_or_else(|| err("Missing member path frame"))?;
    let local = reference::frame(t.groups[into]).inverse() * *frame;
    let points = spec["path"]
        .as_array()
        .filter(|v| v.len() >= 2)
        .ok_or_else(|| err("Expected a member path"))?;
    let path: Vec<_> = points
        .iter()
        .map(|pt| {
            Ok(local
                .transform_point3(vector(pt, numbers)? / 1000.)
                .to_array())
        })
        .collect::<PyResult<_>>()?;
    let (uid, owner) = content_ids(row, key);
    if t.rows
        .get(&uid)
        .is_some_and(|r| r.junction.as_deref() != Some(&row.uid))
        || (t.groups.contains_key(&owner) && t.owners.get(&owner) != Some(&uid))
    {
        return Err(err("Junction content identity collision"));
    }
    let new = !t.groups.contains_key(&owner);
    if new {
        let g = scene
            .py()
            .import("built_core.group")?
            .getattr("Group")?
            .call0()?;
        g.setattr("uid", &owner)?;
        g.setattr("name", key)?;
        g.setattr("xform", crate::math::Matrix4::from(DMat4::IDENTITY))?;
        let source_group =
            group(scene.py(), t, source).ok_or_else(|| err("Missing profile source"))?;
        let record = source_group.getattr("ifc")?;
        let record = if record.is_none() {
            PyDict::new(scene.py())
        } else {
            record.cast::<PyDict>()?.copy()?
        };
        for id in ["GlobalId", "global_id", "guid"] {
            if record.contains(id)? {
                record.del_item(id)?;
            }
        }
        record.set_item("role", role)?;
        record.set_item("name", key)?;
        g.setattr("ifc", record)?;
        let holder = group(scene.py(), t, into).ok_or_else(|| err("Missing assembly"))?;
        let rules = roles::assemblies_in(scene, Some(t))?;
        if let Some((assembly, filing)) =
            roles::group_rule(scene, &holder, &rules)?.and_then(|a| Some((a, a.rule.by_key(role)?)))
        {
            crate::structure::file_assembly_roles(
                scene,
                &[(
                    g.clone(),
                    assembly.key.clone(),
                    assembly.class.clone(),
                    assembly.node.clone(),
                    Some(filing.clone()),
                )],
            )?;
            roles::write_as(scene.py(), &g, Some(filing), Some(Some(role)), true)?;
        }
        holder.getattr("children")?.call_method1("append", (&g,))?;
        Arc::make_mut(&mut t.groups).insert(owner.clone(), g.getattr("_doc_key")?.extract()?);
    }
    let raw = json!({"uid":uid,"owner":owner,"kind":"sweep","junction":row.uid,"key":key,
        "profile":profile.profile,"rotation":profile.rotation,"attachment":profile.attachment,"mirror":profile.mirror,
        "segments":profile.segments,"path":{"points":path,"definition_space":true}});
    let mut member: Row = serde_json::from_value(raw).map_err(err)?;
    if t.rows
        .get(&uid)
        .is_none_or(|old| json!(old.sweep) != json!(member.sweep))
    {
        if let Some(old) = t.rows.get(&uid) {
            member.cuts.clone_from(&old.cuts);
        }
        t.insert(member).map_err(err)?;
        t.pending.insert(uid.clone());
    }
    Ok(json!({"key":key,"placement":owner,"row":uid,"into":into,"role":role}))
}

/// Added members live under the source assembly, outside the marker group.
pub(in crate::live) fn remove_member(
    scene: &Obj<'_>,
    t: &mut LiveTable,
    j: &Row,
    uid: &str,
) -> PyResult<()> {
    let Some(c) = j
        .joint
        .contents
        .as_array()
        .into_iter()
        .flatten()
        .find(|c| c["row"] == uid && c["into"].is_string())
    else {
        return Ok(());
    };
    let owner = c["placement"]
        .as_str()
        .ok_or_else(|| err("Missing owned placement"))?;
    if let (Some(parent), Some(g)) = (
        group(scene.py(), t, c["into"].as_str().unwrap()),
        group(scene.py(), t, owner),
    ) {
        parent.getattr("children")?.call_method1("remove", (g,))?;
    }
    Arc::make_mut(&mut t.groups).remove(owner);
    Ok(())
}

/// Clip an oversized box to the stock's conservative bounds. Translating
/// a box along a direction it already spans then leaves the cutter unchanged.
fn stock_block(
    scene: &Obj<'_>,
    t: &LiveTable,
    member: &str,
    zone: &Zone,
    frame: DMat4,
) -> PyResult<Value> {
    let (lo, hi) = bounds(scene, t, member, "")?;
    let inverse = frame.inverse();
    let mut min = DVec3::splat(f64::INFINITY);
    let mut max = -min;
    for mask in 0..8 {
        let corner = DVec3::from_array(std::array::from_fn(|i| {
            if mask & (1 << i) == 0 {
                lo[i]
            } else {
                hi[i]
            }
        }));
        let p = inverse.transform_point3(corner) * 1000.;
        min = min.min(p);
        max = max.max(p);
    }
    let lower = zone.at.max(min - 1.);
    let upper = (zone.at + zone.size).min(max + 1.);
    let (lower, size) = if upper.cmpgt(lower).all() {
        (lower, upper - lower)
    } else {
        (zone.at, zone.size)
    };
    let frame = frame * DMat4::from_translation(lower / 1000.);
    Ok(
        json!({"block":{"frame":frame.to_cols_array().map(|n|(n*1e12).round()/1e12),
            "at":[0.,0.,0.],"size":size.to_array().map(|n|(n*1e9).round()/1e9)}}),
    )
}

fn assembly_role(p: &presets::Preset, name: &str) -> bool {
    p.values["roles"]
        .as_object()
        .into_iter()
        .flat_map(|roles| roles.values())
        .any(|role| role["from"].as_str().and_then(|s| s.strip_prefix('@')) == Some(name))
}

fn role_frame(
    scene: &Obj<'_>,
    t: &LiveTable,
    uid: &str,
    junction: &str,
    assembly: bool,
) -> PyResult<(DVec3, DVec3, DVec3, DMat4)> {
    let (lo, hi) = if assembly
        || t.owners
            .get(uid)
            .is_some_and(|id| t.rows[id].sweep.is_some())
    {
        bounds(scene, t, uid, junction)?
    } else {
        let copy = group(scene.py(), t, uid).ok_or_else(|| err("Missing component"))?;
        component::extent(&copy, DMat4::IDENTITY)?.unwrap_or((DVec3::ZERO, DVec3::ZERO))
    };
    let world = reference::frame(t.groups[uid]);
    let scale = DVec3::new(
        world.x_axis.truncate().length(),
        world.y_axis.truncate().length(),
        world.z_axis.truncate().length(),
    );
    if scale.min_element() <= f64::EPSILON {
        return Err(err("Role frame has zero scale"));
    }
    let size = (hi - lo) * scale * 1000.;
    let frame = world * DMat4::from_translation(lo) * DMat4::from_scale(scale.recip());
    Ok((lo, hi, size, frame))
}

fn derive(scene: &Obj<'_>, t: &mut LiveTable, row: &mut Row, p: &presets::Preset) -> PyResult<()> {
    derive_checked(scene, t, row, p)?;
    if row.state != "outside" || row.joint.local.get("choice_values").is_none() {
        return Ok(());
    }
    // Keep the last accepted dimensions and members. Their frames still
    // follow the bound placements while a check is outside its range.
    let mut frames = BTreeMap::new();
    for (name, spec) in p.values["roles"].as_object().into_iter().flatten() {
        if spec["count"] == "many" {
            continue;
        }
        let Some(uid) = placement(&row.joint.roles[name]).filter(|uid| t.groups.contains_key(*uid))
        else {
            return Ok(());
        };
        frames.insert(
            name.clone(),
            role_frame(scene, t, uid, &row.uid, assembly_role(p, name))?.3,
        );
    }
    let frozen = component::Resolved {
        numbers: serde_json::from_value(row.joint.params.clone()).map_err(err)?,
        texts: serde_json::from_value(row.joint.local["choice_values"].clone()).map_err(err)?,
        ..Default::default()
    };
    let takes = serde_json::from_value(row.joint.takes.clone()).map_err(err)?;
    let zones = zones_of(p, &frames, &frozen)?;
    write_contents(scene, t, row, p, &frames, &zones, &takes, &frozen)
}

fn derive_checked(
    scene: &Obj<'_>,
    t: &mut LiveTable,
    row: &mut Row,
    p: &presets::Preset,
) -> PyResult<()> {
    let roles = p.values["roles"]
        .as_object()
        .ok_or_else(|| err("Missing roles"))?;
    let mut dims = expr::Values::new();
    let mut frames = BTreeMap::new();
    let mut extents = BTreeMap::new();
    for (name, spec) in roles.iter().filter(|(_, s)| s["count"] != "many") {
        let Some(uid) = placement(&row.joint.roles[name]).filter(|u| t.groups.contains_key(*u))
        else {
            set_reason(row, "lost", json!({"role":name,"criterion":"placement"}));
            return Ok(());
        };
        let (lo, hi, size, frame) = role_frame(scene, t, uid, &row.uid, assembly_role(p, name))?;
        frames.insert(name.clone(), frame);
        extents.insert(name.clone(), (lo, hi));
        for (k, v) in [
            ("width", size.x),
            ("depth", size.y),
            ("thickness", size.y),
            ("height", size.z),
        ] {
            dims.insert(format!("{name}.{k}"), v);
        }
        let g = group(scene.py(), t, uid).ok_or_else(|| err("Missing role"))?;
        let mut texts = BTreeMap::new();
        if let Ok(class) = g.getattr("ifc")?.get_item("class") {
            texts.insert("class".into(), class.extract::<String>()?);
        }
        if let Some(template) = hosting::template_of(t, &g)? {
            texts.insert("template".into(), template);
        }
        let is_assembly = roles
            .values()
            .any(|r| r["from"].as_str().and_then(|s| s.strip_prefix('@')) == Some(name));
        if is_assembly {
            if let Some(classes) = p
                .values
                .get("rule")
                .and_then(|r| r["assembly"]["classes"].as_array())
            {
                let class = texts.get("class").map(String::as_str).unwrap_or("");
                if !classes.is_empty() && !classes.iter().any(|c| c == class) {
                    set_reason(
                        row,
                        "outside",
                        json!({"role":name,"criterion":"class","words":format!("{name}.class = {class}, requires {classes:?}")}),
                    );
                    return Ok(());
                }
            }
        }
        if let Some(test) = spec["takes"].as_str().filter(|s| !s.is_empty()) {
            if let expr::Verdict::Fail { term, said } = expr::compiled_condition(test)
                .map_err(err)?
                .eval(&expr::MapFacts(&dims, &texts))
            {
                set_reason(
                    row,
                    "outside",
                    json!({"role":name,"criterion":"takes","words":format!("{} ({said})",&test[term])}),
                );
                return Ok(());
            }
        }
    }
    let compiled = if t.presets.get(&p.uid) == Some(p) {
        t.template_cache.get(&t.presets, &p.uid).map_err(err)?
    } else {
        Arc::new(super::super::template::Compiled::new(p).map_err(err)?)
    };
    let overrides = row.joint.overrides.as_object().cloned().unwrap_or_default();
    let mut resolved = compiled
        .resolve_at(p, None, &overrides, &dims)
        .map_err(err)?;
    let zones = zones_of(p, &frames, &resolved)?;
    let assemblies = roles::assemblies_in(scene, Some(t))?;
    let default_rule = roles::Rule::default();
    let mut takes = BTreeMap::<String, Vec<String>>::new();
    let mut candidates = std::collections::BTreeSet::new();
    for (key, spec) in roles.iter().filter(|(_, r)| r["count"] == "many") {
        let from = spec["from"]
            .as_str()
            .and_then(|s| s.strip_prefix('@'))
            .ok_or_else(|| err("Expected a source assembly role"))?;
        let assembly =
            placement(&row.joint.roles[from]).ok_or_else(|| err("Missing source assembly"))?;
        let mut taken = Vec::new();
        for uid in leaves(t, assembly, &row.uid) {
            candidates.insert(uid.clone());
            let source = repeat::copies::address(t, &uid)
                .and_then(|a| {
                    a.part
                        .last()
                        .cloned()
                        .or_else(|| t.rows.get(&a.repeat)?.source.clone())
                })
                .unwrap_or_else(|| uid.clone());
            let path = if let Some((r, sweep)) = t
                .owners
                .get(&source)
                .and_then(|id| t.rows.get(id))
                .and_then(|r| Some((r, r.sweep.as_ref()?)))
            {
                let Some(path) = reference::sweep_path(scene, t, r, &sweep.path)? else {
                    continue;
                };
                path
            } else {
                let Some(mesh) = uncut_mesh(scene, t, &source)? else {
                    continue;
                };
                cut::solid_axis(&mesh)?
            };
            if path.len() < 2 {
                continue;
            }
            let world = reference::frame(t.groups[&uid]);
            let path: Vec<_> = path
                .iter()
                .map(|p| world.transform_point3((*p).into()))
                .collect();
            let member = if let Some(m) = roles::members(t, std::slice::from_ref(&source)).pop() {
                m
            } else {
                let Some(g) = group(scene.py(), t, &source) else {
                    continue;
                };
                roles::plain_member(&g, &uid)?
            };
            let rule = member
                .assembly(&assemblies)
                .map(|(a, _)| &a.rule)
                .unwrap_or(&default_rule);
            let role = member
                .manual
                .as_deref()
                .or_else(|| roles::target(rule, &member).map(|r| r.key.as_str()));
            let assembly_inv = reference::frame(t.groups[assembly]).inverse();
            let (lo, hi) = path
                .iter()
                .map(|pt| assembly_inv.transform_point3(*pt))
                .fold(
                    (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)),
                    |(lo, hi), p| (lo.min(p), hi.max(p)),
                );
            let (min, max) = extents[from];
            // The path is the section centerline. Compare the stock faces
            // when the condition asks for an edge of the assembly.
            let (lo, hi) = if spec["takes"].as_str().is_some_and(|s| {
                s.split(|c: char| !c.is_alphanumeric() && c != '_')
                    .any(|word| word == "at")
            }) {
                let (low, high) = bounds(scene, t, &uid, &row.uid)?;
                let to_assembly = assembly_inv * world;
                (0..8)
                    .map(|mask| {
                        DVec3::from_array(std::array::from_fn(|i| {
                            if mask & (1 << i) == 0 {
                                low[i]
                            } else {
                                high[i]
                            }
                        }))
                    })
                    .map(|v| to_assembly.transform_point3(v))
                    .fold(
                        (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)),
                        |(lo, hi), v| (lo.min(v), hi.max(v)),
                    )
            } else {
                (lo, hi)
            };
            let tol = rule.tolerance_mm / 1000.;
            let side = usize::from(max.y - min.y > max.x - min.x);
            let midpoint = (lo + hi) * 0.5;
            let at = if lo.z <= min.z + tol && midpoint.z < (min.z + max.z) * 0.5 {
                "bottom"
            } else if hi.z >= max.z - tol && midpoint.z > (min.z + max.z) * 0.5 {
                "top"
            } else if hi[side] <= min[side] + tol {
                "start"
            } else if lo[side] >= max[side] - tol {
                "end"
            } else {
                "middle"
            };
            let facts = Candidate {
                at,
                facts: roles::facts::MemberFacts {
                    member: &member,
                    rule,
                },
                role,
                path: &path,
                zones: &zones,
            };
            if let Some(test) = spec["takes"].as_str().filter(|s| !s.is_empty()) {
                if expr::compiled_condition(test).map_err(err)?.eval(&facts) != expr::Verdict::Pass
                {
                    continue;
                }
            }
            for check in p
                .values
                .get("checks")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|c| {
                    c["each"]
                        .as_str()
                        .is_some_and(|s| s.trim_start_matches('@') == key)
                })
            {
                let mut numbers = resolved.numbers.clone();
                for dim in ["width", "height", "length"] {
                    if let Some(v) = facts.number(dim) {
                        numbers.insert(format!("{key}.{dim}"), v);
                    }
                }
                let test = check["test"].as_str().ok_or_else(|| err("Missing check"))?;
                if let expr::Verdict::Fail { term, said } = expr::compiled_condition(test)
                    .map_err(err)?
                    .eval(&expr::MapFacts(&numbers, &resolved.texts))
                {
                    set_reason(
                        row,
                        "outside",
                        json!({"criterion":"check","member":uid,"words":format!("{} · {}: {} ({said})",capture::name_of(scene.py(),t,&uid),check["name"].as_str().unwrap_or(key),&test[term])}),
                    );
                    return Ok(());
                }
            }
            if taken.is_empty() {
                for dim in ["width", "height", "length"] {
                    if let Some(n) = facts.number(dim) {
                        resolved.numbers.insert(format!("{key}.{dim}"), n);
                    }
                }
            }
            taken.push(uid);
        }
        let count = taken.len() as u64;
        if spec["min"].as_u64().is_some_and(|v| count < v)
            || spec["max"].as_u64().is_some_and(|v| count > v)
        {
            set_reason(
                row,
                "outside",
                json!({"role":key,"criterion":"count","value":count,"words":format!("{key}.count = {count}")}),
            );
            return Ok(());
        }
        resolved
            .numbers
            .insert(format!("{key}.count"), count as f64);
        takes.insert(key.clone(), taken);
    }
    if let Err(message) = compiled.checks(&resolved) {
        set_reason(row, "outside", json!({"criterion":"check","words":message}));
        return Ok(());
    }
    for item in p
        .values
        .get("contents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(source) = item["member"]["type_of"]
            .as_str()
            .map(|s| s.trim_start_matches('@'))
        else {
            continue;
        };
        if takes.get(source).is_none_or(Vec::is_empty)
            && component::shown(&item["when"], &resolved).map_err(err)?
        {
            set_reason(
                row,
                "outside",
                json!({"role":source,"criterion":"type_of","words":format!("{source}.count = 0: no member supplies the profile")}),
            );
            return Ok(());
        }
    }
    row.joint.params = json!(resolved.numbers);
    row.joint.local["choice_values"] = json!(resolved.texts);
    write_contents(scene, t, row, p, &frames, &zones, &takes, &resolved)?;
    row.inputs = row
        .joint
        .roles
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(_, b)| placement(b))
        .map(|s| Reference::Placement {
            placement: s.into(),
        })
        .collect();
    for uid in candidates {
        if let Some(id) = t.owners.get(&uid) {
            row.inputs.push(Reference::Axis {
                sweep: id.clone(),
                at: table::Station::End("end".into()),
                point: None,
            });
        } else {
            row.inputs.push(Reference::Placement { placement: uid });
        }
    }
    row.joint.takes = json!(takes);
    set_reason(row, "ok", Value::Null);
    Ok(())
}

fn zones_of(
    p: &presets::Preset,
    frames: &BTreeMap<String, DMat4>,
    resolved: &component::Resolved,
) -> PyResult<BTreeMap<String, Zone>> {
    let mut zones = BTreeMap::new();
    for (key, spec) in p
        .values
        .get("zones")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let frame = *spec["frame"]
            .as_str()
            .and_then(|s| frames.get(s.trim_start_matches('@')))
            .ok_or_else(|| err("Unknown zone frame"))?;
        let at = vector(&spec["at"], &resolved.numbers)?;
        let size = vector(&spec["size"], &resolved.numbers)?;
        if size.min_element() <= 0. {
            return Err(err(format!("{key}: zone size must be positive")));
        }
        zones.insert(
            key.clone(),
            Zone {
                inverse: frame.inverse(),
                frame,
                at,
                size,
            },
        );
    }
    Ok(zones)
}

fn write_contents(
    scene: &Obj<'_>,
    t: &mut LiveTable,
    row: &mut Row,
    p: &presets::Preset,
    frames: &BTreeMap<String, DMat4>,
    zones: &BTreeMap<String, Zone>,
    takes: &BTreeMap<String, Vec<String>>,
    resolved: &component::Resolved,
) -> PyResult<()> {
    let mut keep = HashSet::new();
    let mut contents = Vec::new();
    for item in p
        .values
        .get("contents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if !component::shown(&item["when"], resolved).map_err(err)? {
            continue;
        }
        let key = item["key"]
            .as_str()
            .ok_or_else(|| err("Missing content key"))?;
        if let Some(spec) = item.get("member") {
            let item = add_member(scene, t, row, key, spec, frames, takes, &resolved.numbers)?;
            if !keep.insert(item["row"].as_str().unwrap().to_owned()) {
                return Err(err("Duplicate interaction content"));
            }
            contents.push(item);
            continue;
        }
        if let Some(spec) = item.get("junction") {
            let uid = content_ids(row, key).0;
            if !keep.insert(uid.clone())
                || t.rows
                    .get(&uid)
                    .is_some_and(|r| r.junction.as_deref() != Some(&row.uid))
            {
                return Err(err("Junction content identity collision"));
            }
            let child = prepare_child(
                scene,
                t,
                row,
                key,
                spec,
                &mut Vec::new(),
                Some(takes),
                Some(&resolved.numbers),
            )?;
            contents.push(local_content(&child));
            t.pending.insert(uid);
            continue;
        }
        let on = item["on"]
            .as_str()
            .and_then(|s| takes.get(s.trim_start_matches('@')))
            .ok_or_else(|| err("Missing taken role"))?;
        for member in on {
            if !t.groups.contains_key(member) {
                continue;
            }
            let uid = id(&row.uid, &format!("{key}:{member}"));
            if !keep.insert(uid.clone()) {
                return Err(err("Duplicate interaction content"));
            }
            if t.rows
                .get(&uid)
                .is_some_and(|r| r.junction.as_deref() != Some(&row.uid))
            {
                return Err(err("Junction content identity collision"));
            }
            let mut raw = item["row"].clone();
            if raw["kind"] != "cut" {
                return Err(err("Expected cut content"));
            }
            let zone_key = raw["cutter"]["zone"]
                .as_str()
                .or_else(|| raw["cutter"]["hole"]["zone"].as_str())
                .ok_or_else(|| err("A member cut needs a zone"))?;
            let zone = zones.get(zone_key).ok_or_else(|| err("Unknown cut zone"))?;
            let frame = reference::frame(t.groups[member]).inverse() * zone.frame;
            if let Some(hole) = raw["cutter"].get_mut("hole") {
                let diameter = expr::field(&hole["d"], &resolved.numbers, &expr::Values::new())
                    .map_err(err)?;
                hole["d"] = json!(diameter);
                hole["frame"] = json!((frame
                    * DMat4::from_translation((zone.at + zone.size * 0.5) / 1000.))
                .to_cols_array());
                hole.as_object_mut()
                    .ok_or_else(|| err("Expected a hole recipe"))?
                    .remove("zone");
            } else {
                raw["cutter"] = stock_block(scene, t, member, zone, frame)?;
            }
            raw["local"] =
                json!({"interaction_cut":true, "pieces":row.joint.local["pieces"].get(member)});
            raw["uid"] = json!(uid);
            raw["owner"] = json!(member);
            raw["key"] = json!(format!("{key}:{member}"));
            raw["junction"] = json!(row.uid);
            let mut cut: Row = serde_json::from_value(raw.clone()).map_err(err)?;
            if t.rows.get(&uid).is_none_or(|old| {
                json!(old.cutter) != json!(cut.cutter) || old.joint.local != raw["local"]
            }) {
                cut::attach(scene, t, &mut cut)?;
                t.insert(cut).map_err(err)?;
                t.pending.insert(uid.clone());
                if let Some(target) = t.owners.get(member) {
                    t.pending.insert(target.clone());
                }
            }
            let item = json!({"key":format!("{key}:{member}"),"row":uid,"on":member});
            contents.push(item);
        }
    }
    for old in t.owned.get(&row.uid).cloned().unwrap_or_default() {
        if !keep.contains(&old) {
            if let Some(child) = t.rows.get(&old).filter(|r| r.kind == "junction").cloned() {
                remove_descendants(scene, t, &old)?;
                if let (Some(parent), Some(g)) = (
                    group(scene.py(), t, &row.owner),
                    group(scene.py(), t, &child.owner),
                ) {
                    parent.getattr("children")?.call_method1("remove", (g,))?;
                }
                Arc::make_mut(&mut t.groups).remove(&child.owner);
                t.remove(&old);
                continue;
            }
            remove_member(scene, t, row, &old)?;
            let owner = t
                .rows
                .get(&old)
                .filter(|r| r.kind == "cut")
                .map(|r| r.owner.clone());
            remove_cut(t, &old)?;
            if let Some(owner) = owner {
                along::drop_empty_stack(scene, t, &owner)?;
            }
        }
    }
    row.joint.contents = json!(contents);
    Ok(())
}

/// Keep the cut stock one placement until its owner chooses. A split uses
/// deterministic child placement identities so the next cut can update them.
pub(in crate::live) fn pieces<'p>(
    t: &LiveTable,
    target: &Row,
    owner: &Obj<'p>,
    mesh: Obj<'p>,
    marker: &Bound<'p, PyDict>,
    active: Option<&str>,
) -> PyResult<Obj<'p>> {
    let py = owner.py();
    let cut = target
        .cuts
        .iter()
        .filter_map(|id| t.rows.get(id))
        .find(|c| c.joint.local["interaction_cut"] == true);
    let previous = metadata(owner)?
        .get_item(EXT)?
        .and_then(|m| m.get_item("split_children").ok())
        .map(|v| v.extract::<Vec<String>>())
        .transpose()?
        .unwrap_or_default();
    if cut.is_none() && previous.is_empty() {
        return Ok(mesh);
    }
    let mut current = Vec::new();
    let mut main = mesh;
    if let Some(cut) = cut {
        let store = main.getattr("_store")?.cast_into::<PyMeshStore>()?;
        let parts = store.try_borrow()?.inner.connected_parts().len();
        if parts == 0 {
            marker.set_item("left_out", active.unwrap_or(&cut.uid))?;
        }
        if parts > 1 {
            marker.set_item("piece_count", parts)?;
            if cut.joint.local["pieces"] == "split" {
                let api = py.import("built_core.pieces")?;
                let parts = api.call_method1("connected_parts", (&main,))?;
                for (i, pair) in parts.try_iter()?.enumerate() {
                    let piece = api.call_method(
                        "copy_part",
                        pair?.cast_into::<pyo3::types::PyTuple>()?,
                        None,
                    )?;
                    if i == 0 {
                        main = piece;
                        continue;
                    }
                    let uid = id(&cut.uid, &format!("piece:{i}"));
                    let children = owner.getattr("children")?;
                    let child = children
                        .try_iter()?
                        .filter_map(Result::ok)
                        .find(|c| c.getattr("uid").is_ok_and(|v| v.eq(&uid).unwrap_or(false)));
                    let g = if let Some(g) = child {
                        g
                    } else {
                        let g = py.import("built_core.group")?.getattr("Group")?.call0()?;
                        g.setattr("uid", &uid)?;
                        g.setattr("name", format!("{} · {}", owner.getattr("name")?, i + 1))?;
                        let record = owner.getattr("ifc")?;
                        if !record.is_none() {
                            let record = record.cast::<PyDict>()?.copy()?;
                            for key in ["guid", "GlobalId", "global_id"] {
                                if record.contains(key)? {
                                    record.del_item(key)?;
                                }
                            }
                            g.setattr("ifc", record)?;
                        }
                        children.call_method1("append", (&g,))?;
                        g
                    };
                    g.setattr("mesh", piece)?;
                    current.push(uid);
                }
                marker.set_item("split_children", &current)?;
            }
        }
    }
    for id in previous.into_iter().filter(|id| !current.contains(id)) {
        let children = owner.getattr("children")?;
        if let Some(g) = children
            .try_iter()?
            .filter_map(Result::ok)
            .find(|g| g.getattr("uid").is_ok_and(|v| v.eq(&id).unwrap_or(false)))
        {
            children.call_method1("remove", (g,))?;
        }
    }
    Ok(main)
}
