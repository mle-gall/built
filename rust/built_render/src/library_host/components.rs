// SPDX-License-Identifier: GPL-3.0-or-later
//! Parametric components in the Library and the inspector (UX pass 8,
//! docs/components.md): component templates (presets of primitive
//! `component`, from packs, My library or the model) listed in Components
//! with their types; placing a type; the inspector's Component section for
//! parametric copies and imported family copies, and its actions.
use super::*;
use serde_json::{json, Value};

fn proto<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    Ok(py.import("built_core.command_protocol")?.into_any())
}

fn val(py: Python<'_>, v: &Bound<'_, PyAny>) -> PyResult<Value> {
    serde_json::from_str(&dumps(py, v)?).map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))
}

fn obj<'py>(py: Python<'py>, v: &Value) -> PyResult<Bound<'py, PyAny>> {
    json(py)?.call_method1("loads", (v.to_string(),))
}

/// The host classes an action names (`hosts`, or one `host` from older
/// callers). The host matcher resolves IFC subtypes at placement.
pub(crate) fn host_classes_of(v: &Value) -> Vec<String> {
    let mut hosts: Vec<String> = match v["hosts"].as_array() {
        Some(a) => a.iter().filter_map(|h| h.as_str().map(str::to_owned)).collect(),
        None => v["host"].as_str().filter(|h| !h.is_empty()).map(|h| vec![h.to_owned()]).unwrap_or_default(),
    };
    let selected = hosts.clone();
    hosts.retain(|h| !selected.iter().any(|base| base != h && built_types::hosting::is_class(h, base)));
    hosts.dedup();
    hosts
}

pub(crate) fn is_template(p: &Value) -> bool {
    super::presets::template_use(p) == Some("component")
}

/// A template's hosted role (`values.roles.host`): it is placed into a
/// face of the hosts it names. Hosted is a role, never a class.
fn host_role(t: &Value) -> Option<&Value> {
    Some(&t["values"]["roles"]["host"]).filter(|r| r.is_object())
}

/// Every component template the Library and the model hold, one item each
/// with its types (board A1: drawn in Built and packs).
pub(crate) fn library_items(ctx: &Bound<'_, PyAny>) -> PyResult<Vec<Value>> {
    let py = ctx.py();
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let scene = ctx.getattr_opt("scene")?.filter(|s| !s.is_none() && s.hasattr("_root").unwrap_or(false));
    let counts = match &scene {
        Some(s) => copy_counts(s)?.0,
        None => Default::default(),
    };
    let uses = |t: &Value| counts.get(t["uid"].as_str().unwrap_or("")).copied().unwrap_or(0);
    for f in super::types::found(ctx)? {
        if !is_template(&f.row) {
            continue;
        }
        let row = super::types::merged_row(&f);
        seen.insert(row["uid"].as_str().unwrap_or("").to_owned());
        let mut it = item(&row, &f.source, &f.label);
        it["uses"] = json!(uses(&row));
        out.push(it);
    }
    // The model's own (made here with Make parametric…, or placed from a
    // Library that is not on this machine).
    if let Some(scene) = &scene {
        for t in proto(py)?.call_method1("component_templates", (scene,))?.try_iter()? {
            let t = val(py, &t?)?;
            if seen.insert(t["uid"].as_str().unwrap_or("").to_owned()) {
                let mut it = match t["linked_source"].as_str() {
                    Some(label) => {
                        let mut it = item(&t, "linked", label);
                        it["file"] = t["linked_file"].clone();
                        it
                    }
                    None => item(&t, "model", "In this model"),
                };
                it["uses"] = json!(uses(&t));
                out.push(it);
            }
        }
    }
    Ok(out)
}

/// How many placed copies each component template and each imported
/// family type has in the model: by template uid (`built.component`) and
/// by family type key (`library_family_type`). One walk per model version;
/// the Library's table and its usage facet read the same counts.
pub(crate) fn copy_counts(scene: &Bound<'_, PyAny>) -> PyResult<(std::collections::HashMap<String, u64>, std::collections::HashMap<String, u64>)> {
    let py = scene.py();
    let version = scene.getattr("version")?;
    if let Some(cached) = scene.getattr_opt("_component_copy_counts")?.filter(|c| !c.is_none()) {
        if cached.get_item(0)?.eq(&version)? {
            let v = val(py, &cached.get_item(1)?)?;
            return Ok((serde_json::from_value(v[0].clone()).unwrap_or_default(), serde_json::from_value(v[1].clone()).unwrap_or_default()));
        }
    }
    let mut templates: std::collections::HashMap<String, u64> = Default::default();
    let mut families: std::collections::HashMap<String, u64> = Default::default();
    for g in py.import("built_core")?.call_method1("purge_iter_groups", (scene.getattr("groups")?,))?.try_iter()? {
        let g = g?;
        let ext = g.getattr("ext")?;
        if ext.is_none() {
            continue;
        }
        let c = ext.call_method1("get", ("built.component",))?;
        if !c.is_none() {
            if let Ok(Some(uid)) = c.call_method1("get", ("preset",)).and_then(|u| u.extract::<Option<String>>()) {
                *templates.entry(uid).or_default() += 1;
            }
            continue;
        }
        if let Ok(Some(key)) = ext.call_method1("get", ("library_family_type",)).and_then(|k| k.extract::<Option<String>>()) {
            *families.entry(key).or_default() += 1;
        }
    }
    scene.setattr("_component_copy_counts", (version, obj(py, &json!([templates, families]))?))?;
    Ok((templates, families))
}

/// Templates by their thumbnail key (`template:<uid>:<rev>`), filled as
/// the Library lists them, read when a thumbnail is drawn.
static THUMB_TEMPLATES: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, Value>>> =
    std::sync::LazyLock::new(Default::default);

/// A pack or Library component's thumbnail (`template:<uid>:<rev>`): its
/// middle type built in a scratch scene (nothing reaches the model) and
/// drawn as a placed component's is. Straight-alpha RGBA, `px` square.
pub(crate) fn template_thumbnail(py: Python<'_>, scene: Option<&Bound<'_, PyAny>>, key: &str, px: u32) -> PyResult<Option<Vec<u8>>> {
    let Some(t) = THUMB_TEMPLATES.lock().unwrap().get(key).cloned() else { return Ok(None) };
    let table = built_types::Table::from_value(&t["types"]).ok();
    let id = table.as_ref().and_then(|tb| tb.sorted().get(tb.rows.len() / 2).map(|&i| tb.rows[i].id.clone()));
    // A drawn component's master lives in its model: built there (a
    // detached copy, nothing filed); pack templates in a scratch scene.
    let scratch = match scene.filter(|_| t["values"]["master"].is_string() || t["linked_template"].is_object()) {
        Some(s) => s.clone(),
        None => py.import("built_core.scene")?.getattr("Scene")?.call0()?,
    };
    let Ok(def) = proto(py)?.call_method1("component_copy", (&scratch, obj(py, &t)?, id)) else { return Ok(None) };
    let raster = crate::model_panels::component_preview::component_raster(&def, px)?;
    Ok(Some(raster.pixels.into_raw()))
}

fn item(t: &Value, source: &str, label: &str) -> Value {
    let table = built_types::Table::from_value(&t["types"]).unwrap_or_default();
    let n = table.rows.len();
    let params: Vec<&str> = t["values"]["params"].as_array().into_iter().flatten().filter_map(|p| p["key"].as_str()).collect();
    let mut sub = if n == 0 { "Custom only".to_owned() } else { built_types::words::counted(n as usize, "type") };
    let keys: Vec<String> = table.picks().iter().map(|c| c.shown().to_owned()).collect();
    if !keys.is_empty() && n > 0 {
        sub.push_str(&format!(" · {}", keys.join(" × ")));
    }
    let class = t["record"]["class"].as_str().unwrap_or("");
    let stretched = t["values"]["master"].is_string() && t["values"]["stretch"].as_array().is_some_and(|a| !a.is_empty());
    let pack = t["source"]["name"].as_str().or_else(|| t["pack"].as_str()).unwrap_or("");
    let columns: Vec<String> = table.columns.iter().map(|c| if c.drives.is_empty() { c.key.clone() } else { c.drives.clone() }).collect();
    let param_rows: Vec<Value> = t["values"]["params"].as_array().into_iter().flatten().map(|p| {
        let key = p["key"].as_str().unwrap_or("");
        let range = if let Some(ch) = p["choices"].as_array() {
            ch.iter().filter_map(|c| c.as_str()).collect::<Vec<_>>().join(" · ")
        } else if let Some([lo, hi]) = p["limits"]["range"].as_array().and_then(|a| <[Value; 2]>::try_from(a.clone()).ok()) {
            format!("{}–{} {}", lo, hi, p["unit"].as_str().unwrap_or("")).trim().to_owned()
        } else if p["expr"].as_str().is_some_and(|e| e.chars().any(|c| c.is_ascii_alphabetic())) && p["kind"].as_str().is_none_or(|k| !matches!(k, "choice" | "material" | "text")) {
            format!("= {}", p["expr"].as_str().unwrap_or(""))
        } else {
            String::new()
        };
        json!([p["name"].as_str().unwrap_or(key), if columns.iter().any(|c| c == key) { "Type" } else { "Each copy" }, range])
    }).collect();
    let thumb = format!("template:{}:{}", t["uid"].as_str().unwrap_or(""), t["rev"]);
    THUMB_TEMPLATES.lock().unwrap().entry(thumb.clone()).or_insert_with(|| t.clone());
    json!({
        "key": format!("component:{source}:{}", t["uid"].as_str().unwrap_or("")), "name": t["name"], "thumb": thumb,
        "category": if pack.is_empty() { label.to_owned() } else { pack.to_owned() },
        "source": source, "source_label": if matches!(source, "model" | "mine" | "bundled" | "project") { String::new() } else { label.to_owned() },
        "collection": pack, "sub": sub, "types": table.to_value(), "geometry": if stretched { "stretched" } else { "follows" },
        "classes": if class.is_empty() { vec![] } else { vec![class] }, "explicit_class": class,
        "defaults": [["Category", class.trim_start_matches("Ifc"), ""], ["Host", crate::library_collections::host_label(host_role(t)), ""],
                     ["Parameters", params.join(", "), ""]],
        "verbs": ["typeplace"], "template": t, "uses": 0, "hex": "", "params": param_rows,
    })
}

/// Place a type of a component item: its copy is built for that type and
/// armed; a filling is hosted by the detail whose rule takes its class.
pub(crate) fn place(ctx: &Bound<'_, PyAny>, verb: &str, item: &Bound<'_, PyAny>) -> PyResult<()> {
    let py = ctx.py();
    if !matches!(verb.split('|').next(), Some("apply" | "typeplace")) {
        return Ok(());
    }
    let key: String = item.get_item("key")?.extract()?;
    let t = val(py, &item.get_item("template")?)?;
    let table = built_types::Table::from_value(&t["types"]).ok();
    let id = match verb.split_once('|') {
        Some((_, id)) => Some(id.to_owned()),
        None => {
            let st = state(&ctx.getattr("view")?)?;
            let cursor = super::types::state(&st)?.get_item("cursor")?.get_item(&key).and_then(|v| v.extract::<String>()).ok();
            cursor.or(super::types::last_type(py, &key)?).filter(|l| table.as_ref().is_some_and(|t| t.find(l).is_some()))
                .or_else(|| table.as_ref().and_then(|t| t.sorted().get(t.rows.len() / 2).map(|&i| t.rows[i].id.clone())))
        }
    };
    let scene = ctx.getattr("scene")?;
    let group = proto(py)?.call_method1("component_copy", (&scene, obj(py, &t)?, id.clone()))?;
    let class = t["record"]["class"].as_str().unwrap_or("");
    // The copy carries its role (`ext.host_role`, from component_copy); the
    // detail whose rule takes it and its hosts is chosen here when the
    // Library holds one, else when it meets its host.
    let role = host_role(&t);
    if let Some(role) = role {
        if let Some(d) = hosted_detail(ctx, class, role)? {
            let ext = group.getattr("ext")?;
            ext.set_item("junction", d)?;
            ext.set_item("junction_picked", false)?;
        }
    }
    if let Some(id) = &id {
        super::types::remember(py, None, &key, id)?;
    }
    ctx.getattr("win")?.call_method1("_start_place", (group, role.is_some()))?;
    if verb.starts_with("typeplace") {
        cs(py)?.call_method1("close", (ctx.getattr("win")?,))?;
    }
    Ok(())
}

// ---- the inspector -------------------------------------------------------------------------------

fn ext_of(g: &Bound<'_, PyAny>, key: &str) -> PyResult<Option<Value>> {
    let ext = g.getattr("ext")?;
    if ext.is_none() {
        return Ok(None);
    }
    let v = ext.call_method1("get", (key,))?;
    if v.is_none() {
        return Ok(None);
    }
    Ok(Some(val(g.py(), &v)?))
}

/// The inspector's Component data for a selection of copies, or None.
pub(crate) fn selection<'py>(scene: &Bound<'py, PyAny>, groups: &[Bound<'py, PyAny>]) -> PyResult<Bound<'py, PyAny>> {
    let py = scene.py();
    let none = Ok(py.None().into_bound(py));
    if groups.is_empty() || groups.len() > 2000 {
        return none;
    }
    if groups.iter().all(|g| ext_of(g, "built.component").ok().flatten().is_some()) {
        let uids: Vec<String> = groups.iter().map(|g| g.getattr("uid").and_then(|u| u.extract())).collect::<PyResult<_>>()?;
        let info = proto(py)?.call_method1("component_info", (scene, uids.clone()))?;
        if info.is_none() {
            return none;
        }
        let mut d = val(py, &info)?;
        if let Some(problems) = scene.getattr_opt("_linked_template_problems")? {
            let mut messages = Vec::new();
            for (reason, affected) in problems.cast::<PyDict>()? {
                if groups.iter().any(|g| affected.contains(g).unwrap_or(false)) {
                    messages.push(reason.extract::<String>()?);
                }
            }
            d["linked_problems"] = json!(messages);
        }
        let table = built_types::Table::from_value(&d["table"]).ok();
        let first = d["ids"][0].as_str().map(String::from);
        d["type_label"] = json!(match (&first, &table) {
            (Some(id), Some(t)) => t.find(id).map(|(_, r)| t.key_label(r)).unwrap_or_default(),
            _ => String::new(),
        });
        d["geometry_label"] = json!(crate::library_collections::geometry_label(d["geometry"].as_str().unwrap_or("follows")));
        d["kind"] = json!("component");
        d["can_swap"] = json!(!d["repeat"].is_object());
        if let Some(swap) = scene.getattr_opt("_component_swap")?.filter(|v| !v.is_none()) {
            let swap = val(py, &swap)?;
            if swap["owners"] == json!(uids) {
                d["swap"] = swap["choices"].clone();
                d["swap_whole"] = swap["whole"].clone();
            }
        }
        if let Some(tried) = scene.getattr_opt("_component_tried")?.filter(|v| !v.is_none()) {
            let tried = val(py, &tried)?;
            if tried["owners"] == json!(uids) {
                d["tried"] = tried["cases"].clone();
            }
        }
        d["host_classes"] = host_classes(scene)?;
        d["hosted"] = hosted(scene, groups)?;
        if groups.len() == 1 && !d["repeat"].is_object() {
            let parts = proto(py)?.call_method1("component_parts", (scene, &groups[0]))?;
            d["parts"] = if parts.is_none() { Value::Null } else { val(py, &parts)? };
        }
        return obj(py, &d);
    }
    if groups.iter().all(|g| ext_of(g, "library_family_type").ok().flatten().is_some()) {
        let mut d = family_info(scene, groups)?;
        d["hosted"] = hosted(scene, groups)?;
        return obj(py, &d);
    }
    // A plain component (one definition, not a recipe's): Make parametric…
    // (board B1). Its copies follow in the same step.
    if groups.len() == 1 && groups[0].call_method0("is_component")?.is_truthy()?
        && ext_of(&groups[0], "built.live")?.is_none() && ext_of(&groups[0], "link")?.is_none()
        && ext_of(&groups[0], "built.repeat")?.is_none()
    {
        let copies = py.import("built_core.kept_components")?.call_method1("copies_of", (scene, groups[0].getattr("mesh")?))?.len()?;
        return obj(py, &json!({"kind": "plain", "owners": [groups[0].getattr("uid")?.extract::<String>()?], "copies": copies, "hosted":hosted(scene, groups)?}));
    }
    none
}

/// A hosted copy's detail choice (`hosted_details`): the details its host
/// and class take, what each cuts, the one it has. One copy at a time.
fn hosted(scene: &Bound<'_, PyAny>, groups: &[Bound<'_, PyAny>]) -> PyResult<Value> {
    let py = scene.py();
    if groups.len() != 1 {
        return Ok(Value::Null);
    }
    let v = proto(py)?.call_method1("hosted_details", (scene, &groups[0]))?;
    if v.is_none() { Ok(Value::Null) } else { val(py, &v) }
}

/// The classes the model's elements have, most used first, with their
/// counts: the Hosted in picker's first rows. Counted once per model
/// version (a selection change does not walk the model again).
fn host_classes(scene: &Bound<'_, PyAny>) -> PyResult<Value> {
    let py = scene.py();
    let version = scene.getattr("version")?;
    if let Some(cached) = scene.getattr_opt("_host_class_counts")?.filter(|c| !c.is_none()) {
        if cached.get_item(0)?.eq(&version)? {
            return val(py, &cached.get_item(1)?);
        }
    }
    let mut counts: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    let all = py.import("built_core")?.call_method1("purge_iter_groups", (scene.getattr("groups")?,))?;
    for (i, g) in all.try_iter()?.enumerate() {
        if i > 200_000 {
            break;
        }
        let record = g?.getattr("ifc")?;
        if record.is_none() {
            continue;
        }
        if let Ok(Some(class)) = record.call_method1("get", ("class",))?.extract::<Option<String>>() {
            if class.starts_with("Ifc") && class != "IfcElementAssembly" {
                *counts.entry(class).or_default() += 1;
            }
        }
    }
    let mut rows: Vec<(String, u64)> = counts.into_iter().collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let v = json!(rows);
    scene.setattr("_host_class_counts", (version, obj(py, &v)?))?;
    Ok(v)
}

/// Concrete and abstract host classes in the generated IFC vocabulary.
pub(crate) fn ifc_classes() -> &'static [String] {
    static CLASSES: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
        let mut classes: Vec<_> = built_types::hosting::vocabulary().map(str::to_owned).collect();
        classes.sort();
        classes
    });
    &CLASSES
}

/// The family types a model carries: definitions of the same family file
/// (placed copies and kept definitions), one per type key (board E3).
fn model_family_types<'py>(scene: &Bound<'py, PyAny>, file: &str, family: &str) -> PyResult<Vec<(String, Bound<'py, PyAny>)>> {
    let py = scene.py();
    let mut out: Vec<(String, Bound<'py, PyAny>)> = Vec::new();
    let all = py.import("built_core")?.call_method1("purge_iter_groups", (scene.getattr("groups")?,))?;
    let kept = scene.getattr("kept_components")?;
    for g in all.try_iter()?.chain(kept.try_iter()?) {
        let g = g?;
        let (Some(key), Some(rfa)) = (ext_of(&g, "library_family_type")?, ext_of(&g, "rfa")?) else { continue };
        let Some(key) = key.as_str().map(String::from) else { continue };
        if rfa["source"]["file_name"].as_str().unwrap_or("") == file && rfa["family"]["name"].as_str().unwrap_or("") == family
            && !out.iter().any(|(k, _)| *k == key)
        {
            out.push((key, g));
        }
    }
    Ok(out)
}

/// The Library's item holding a family type: by its key (old keys are
/// type ids verbatim), else by the pair (file, type name) as a model made
/// on another machine names it (decision 9).
fn library_family(key: &str, file: &str, type_name: &str) -> PyResult<Option<(Value, String)>> {
    let items = crate::library_collections::family_items(&crate::library_collections::manifests()?);
    for it in &items {
        if it["family_rows"].get(key).is_some() {
            return Ok(Some((it.clone(), key.to_owned())));
        }
    }
    for it in items {
        let hit = it["family_rows"].as_object().into_iter().flatten().find(|(_, r)| {
            r["name"].as_str() == Some(type_name)
                && r["relative"].as_str().or(r["file"].as_str()).is_some_and(|f| f.rsplit(['/', '\\']).next() == file.rsplit(['/', '\\']).next())
        });
        if let Some((id, _)) = hit {
            let id = id.clone();
            return Ok(Some((it, id)));
        }
    }
    Ok(None)
}

fn family_info(scene: &Bound<'_, PyAny>, groups: &[Bound<'_, PyAny>]) -> PyResult<Value> {
    let py = scene.py();
    let mut keys: Vec<String> = Vec::new();
    for g in groups {
        let k = ext_of(g, "library_family_type")?.and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
    let rfa = ext_of(&groups[0], "rfa")?.unwrap_or_default();
    let family = rfa["family"]["name"].as_str().unwrap_or("Family").to_owned();
    let file = rfa["source"]["file_name"].as_str().unwrap_or("").to_owned();
    let type_name: String = groups[0].getattr("name")?.extract::<Option<String>>()?.unwrap_or_default();
    let owners: Vec<String> = groups.iter().map(|g| g.getattr("uid").and_then(|u| u.extract())).collect::<PyResult<_>>()?;
    let source = rfa["geometry_source"].as_str().unwrap_or("as_saved");
    // Stretch planes saved with the family moved this copy's mesh (board D2).
    let stretched = ext_of(&groups[0], "rfa_stretched")?.is_some_and(|v| v == true);
    let facet = crate::library_collections::geometry_facet(&[source], stretched);
    let mut d = json!({"kind": "family", "owners": owners, "name": family, "custom": 0, "geometry": facet,
        "geometry_label": crate::library_collections::geometry_label(facet), "failures": [],
        "readonly": "Values from an .rfa are read-only here: nothing in the geometry would follow them. Another type swaps the definition."});
    // Library first; else the types this model carries.
    let found = library_family(&keys[0], &file, &type_name)?;
    let (table, current) = if let Some((it, id)) = &found {
        d["template"] = it["key"].clone();
        d["library"] = json!(true);
        (built_types::Table::from_value(&it["types"]).unwrap_or_default(), id.clone())
    } else {
        use built_types::{Column, Table, TypeRow};
        let mut t = Table { label: "Type".into(), columns: vec![Column { key: "type".into(), label: "Type".into(), pick: 1, ..Default::default() }], ..Default::default() };
        for (key, g) in model_family_types(scene, &file, &family)? {
            let name: String = g.getattr("name")?.extract::<Option<String>>()?.unwrap_or_default();
            t.rows.push(TypeRow { id: key, values: std::collections::BTreeMap::from([("type".into(), json!(name))]), ..Default::default() });
        }
        d["template"] = json!(format!("family:model:{file}:{family}"));
        d["notice"] = json!(format!("{family} is not in your Library. The {} type{} used here travel{} with the model and can be swapped between; the others need its folder.",
            t.rows.len(), if t.rows.len() == 1 { "" } else { "s" }, if t.rows.len() == 1 { "s" } else { "" }));
        d["find_folder"] = json!(true);
        (t, keys[0].clone())
    };
    let shown = if keys.len() > 1 {
        format!("Mixed · {} types", keys.len())
    } else {
        table.find(&current).map(|(_, r)| table.key_label(r)).unwrap_or(type_name)
    };
    d["shown"] = json!(shown);
    d["ids"] = json!(if keys.len() == 1 { vec![current] } else { keys.clone() });
    d["table"] = table.to_value();
    d["list_sub"] = json!(if found.is_some() { format!("Imported .rfa · {} types", table.rows.len()) } else { format!("{} types in this model", table.rows.len()) });
    if keys.len() == 1 {
        // Decision 4: Custom only for what the family's stretch planes
        // follow; every other value stays read-only data.
        let followed: Vec<String> = match (&found, stretched) {
            (Some((it, id)), true) => {
                let row = &it["family_rows"][id];
                let stem = std::path::Path::new(row["file"].as_str().unwrap_or("")).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                crate::library_collections::stretch_of(it["source"].as_str().unwrap_or(""), &stem)?
                    .map(|s| s["planes"].as_array().into_iter().flatten().filter_map(|p| p["param"].as_str().map(String::from)).collect())
                    .unwrap_or_default()
            }
            _ => Vec::new(),
        };
        // Each selected copy's own overrides: a value that differs across
        // them reads mixed (and an edit patches that field on each copy).
        let customs: Vec<Value> = groups.iter().map(|g| ext_of(g, "rfa_custom").map(|c| c.unwrap_or_default())).collect::<PyResult<_>>()?;
        let count = |c: &Value| c.as_object().map_or(0, |m| m.values().filter(|v| !v.is_null()).count());
        // Every override counts and stays reachable (with its Revert),
        // wherever it sits in the family's order: the followed and edited
        // values first, the rest of the data behind "more". Several copies
        // count the copies that have one.
        let n_custom = if groups.len() == 1 { count(&customs[0]) } else { customs.iter().filter(|c| count(c) > 0).count() };
        let mut values: Vec<Value> = rfa["parameters"].as_array().into_iter().flatten().map(|p| {
            let length = p["kind"].as_str().is_some_and(|k| k.eq_ignore_ascii_case("length"));
            let name = p["name"].as_str().unwrap_or("");
            let given = p["value"].as_str().map(String::from).unwrap_or_else(|| p["value"].to_string());
            let mut shown: Vec<String> = Vec::new();
            for c in &customs {
                let v = c.get(name).and_then(Value::as_f64).map(built_types::show_number).unwrap_or_else(|| given.clone());
                if !shown.contains(&v) {
                    shown.push(v);
                }
            }
            let edited = customs.iter().any(|c| c.get(name).and_then(Value::as_f64).is_some());
            json!({"key": p["name"], "label": p["name"], "kind": if length { "length" } else { "text" }, "unit": if length { "mm" } else { "" },
                   "value": shown.join(" · "), "mixed": shown.len() > 1, "editable": length && followed.iter().any(|f| f == name), "custom": edited})
        }).collect();
        values.sort_by_key(|v| !(v["editable"] == true || v["custom"] == true));
        let lead = values.iter().filter(|v| v["editable"] == true || v["custom"] == true).count().max(8);
        for (i, v) in values.iter_mut().enumerate() {
            v["more"] = json!(i >= lead);
        }
        d["type_values"] = json!(values);
        d["custom"] = json!(n_custom);
        if !followed.is_empty() {
            d["readonly"] = json!(format!("{} follow{} its stretch planes and can be edited here; the other values from the .rfa are read-only data.",
                followed.join(" and "), if followed.len() == 1 { "s" } else { "" }));
        }
    }
    let _ = py;
    Ok(d)
}

/// Open the Swap preview for parametric copies (the inspector's Swap
/// component… and the viewport's Replace component…, decision E16): each
/// other component item with what its parameters carry and lose, and the
/// explicit choice to replace the whole definition.
pub(crate) fn open_swap(win: &Bound<'_, PyAny>, owners: &[String]) -> PyResult<()> {
    let py = win.py();
    let scene = win.getattr("viewport")?.getattr("scene")?;
    let p = proto(py)?;
    let Some(first) = owners.first() else { return Ok(()) };
    let g = scene.call_method1("resolve_occurrence", (vec![first.clone()],))?;
    if g.is_none() {
        return Ok(());
    }
    let c = ext_of(&g, "built.component")?.unwrap_or_default();
    let ctx = py.import("types")?.getattr("SimpleNamespace")?.call0()?;
    ctx.setattr("scene", &scene)?;
    let mut choices = Vec::new();
    for it in library_items(&ctx)? {
        if it["template"]["uid"] == c["preset"] {
            continue;
        }
        let pre = p.call_method1("component_swap_preview", (&scene, first.clone(), obj(py, &it["template"])?))?;
        if pre.is_none() {
            continue;
        }
        let pre = val(py, &pre)?;
        choices.push(json!({"key": it["key"], "name": it["name"], "category": it["category"], "type_label": pre["type_label"],
            "carry": pre["carry"], "lose": pre["lose"]}));
    }
    scene.setattr("_component_swap", obj(py, &json!({"owners": owners, "choices": choices, "whole": true}))?)?;
    win.getattr("view")?.setattr("_panel_selection_sig", py.None())?;
    Ok(())
}

/// Whether every selected placement is a parametric copy (Replace
/// component… then opens the Swap preview).
pub(crate) fn parametric_owners(groups: &Bound<'_, PyAny>) -> PyResult<Option<Vec<String>>> {
    let mut out = Vec::new();
    for g in groups.try_iter()? {
        let g = g?;
        if ext_of(&g, "built.component")?.is_none() {
            return Ok(None);
        }
        out.push(g.getattr("uid")?.extract()?);
    }
    Ok((!out.is_empty()).then_some(out))
}

/// A placement's box in its own frame: its mesh and its children's.
fn local_box(g: &Bound<'_, PyAny>, m: glam::DMat4, lo: &mut glam::DVec3, hi: &mut glam::DVec3) -> PyResult<()> {
    let xyz = |v: &Bound<'_, PyAny>| -> PyResult<glam::DVec3> {
        Ok(glam::DVec3::new(v.call_method0("x")?.extract()?, v.call_method0("y")?.extract()?, v.call_method0("z")?.extract()?))
    };
    for v in g.getattr("mesh")?.getattr("vertices")?.try_iter()? {
        let p = m.transform_point3(xyz(&v?.getattr("position")?)?);
        *lo = lo.min(p);
        *hi = hi.max(p);
    }
    for c in g.getattr("children")?.try_iter()? {
        let c = c?;
        if c.getattr("hidden")?.is_truthy()? {
            continue;
        }
        let x = c.getattr("xform")?;
        let cm = if x.is_none() { glam::DMat4::IDENTITY } else { glam::DMat4::from_cols_array(&x.call_method0("data")?.extract()?) };
        local_box(&c, m * cm, lo, hi)?;
    }
    Ok(())
}

/// The inspector's answers (`component.<verb>`).
pub(crate) fn action(win: &Bound<'_, PyAny>, verb: &str, v: &Bound<'_, PyAny>) -> PyResult<()> {
    let py = win.py();
    let vp = win.getattr("viewport")?;
    let scene = vp.getattr("scene")?;
    let history = vp.getattr("history")?;
    let v = val(py, v)?;
    let owners: Vec<String> = serde_json::from_value(v["owners"].clone()).unwrap_or_default();
    let mut groups: Vec<Bound<'_, PyAny>> = owners.iter().map(|o| scene.call_method1("resolve_occurrence", (vec![o.clone()],))).collect::<PyResult<_>>()?;
    if groups.iter().any(|g| g.is_none()) {
        let placed = scene.call_method0("groups_by_uid")?;
        for (uid, g) in owners.iter().zip(&mut groups) {
            if g.is_none() { *g = placed.call_method1("get", (uid,))?; }
        }
    }
    if groups.iter().any(|g| g.is_none()) {
        return Ok(());
    }
    let family = groups.iter().all(|g| ext_of(g, "library_family_type").ok().flatten().is_some()) && !groups.iter().any(|g| ext_of(g, "built.component").ok().flatten().is_some());
    let p = proto(py)?;
    match verb {
        "duplicate_locally" => {
            p.call_method1("component_duplicate_locally", (&history, &owners))?;
        }
        "follow" if owners.len() == 1 => {
            let row = p.call_method1("live_repeat", (&scene, &owners[0]))?;
            if !row.is_none() {
                row.set_item("driven_edit", obj(py, &json!({"follow": owners[0]}))?)?;
                p.call_method1("live_set", (&history, row))?;
            }
        }
        "set" | "revert" if family => {
            // A stretched family's Custom values (decision 4): each copy's
            // own values with the edited field patched (a bulk edit of Width
            // keeps every copy's Travel), onto a definition stretched to
            // them; copies with equal results share one. One step.
            let mut built: std::collections::HashMap<String, Bound<'_, PyAny>> = std::collections::HashMap::new();
            let mut sources = Vec::new();
            for g in &groups {
                let mut custom = if verb == "revert" { serde_json::Map::new() } else { ext_of(g, "rfa_custom")?.and_then(|c| c.as_object().cloned()).unwrap_or_default() };
                for (k, val) in v["values"].as_object().into_iter().flatten() {
                    if val.is_null() { custom.remove(k); } else { custom.insert(k.clone(), val.clone()); }
                }
                let key = ext_of(g, "library_family_type")?.and_then(|k| k.as_str().map(String::from)).unwrap_or_default();
                let rfa = ext_of(g, "rfa")?.unwrap_or_default();
                let type_name: String = g.getattr("name")?.extract::<Option<String>>()?.unwrap_or_default();
                let Some((it, id)) = library_family(&key, rfa["source"]["file_name"].as_str().unwrap_or(""), &type_name)? else {
                    win.call_method1("notify", ("info", "The family's folder is needed to change its stretched values")).ok();
                    return Ok(());
                };
                let custom = Value::Object(custom);
                let at = format!("{}\0{id}\0{custom}", it["key"]);
                let source = match built.get(&at) {
                    Some(s) => s.clone(),
                    None => {
                        let row = obj(py, &it["family_rows"][&id])?;
                        let class = it["family_rows"][&id]["class"].as_str().map(String::from);
                        let s = super::family_template_with(&scene, &row, class.as_deref(), None, None, Some(&custom))?;
                        built.insert(at, s.clone());
                        s
                    }
                };
                sources.push(source);
            }
            p.call_method1("family_swap", (&history, owners.clone(), PyList::new(py, sources)?))?;
        }
        "set" => {
            p.call_method1("component_set", (&history, owners.clone(), obj(py, &v["values"])?))?;
        }
        "revert" => {
            let info = val(py, &p.call_method1("component_info", (&scene, owners.clone()))?)?;
            let mut values = serde_json::Map::new();
            for t in info["type_values"].as_array().into_iter().flatten() {
                values.insert(t["key"].as_str().unwrap_or("").to_owned(), Value::Null);
            }
            p.call_method1("component_set", (&history, owners.clone(), obj(py, &Value::Object(values))?))?;
        }
        "swap" if family => {
            let id = v["id"].as_str().unwrap_or("");
            let rfa = ext_of(&groups[0], "rfa")?.unwrap_or_default();
            let file = rfa["source"]["file_name"].as_str().unwrap_or("");
            let fam = rfa["family"]["name"].as_str().unwrap_or("");
            let source = match model_family_types(&scene, file, fam)?.into_iter().find(|(k, _)| k == id) {
                Some((_, g)) => g,
                None => {
                    let items = crate::library_collections::family_items(&crate::library_collections::manifests()?);
                    let Some(row) = items.iter().find_map(|it| it["family_rows"].get(id).cloned()) else {
                        return Ok(());
                    };
                    let class = row["class"].as_str().map(String::from);
                    super::family_template(&scene, &obj(py, &row)?, class.as_deref(), None, None)?
                }
            };
            p.call_method1("family_swap", (&history, owners.clone(), source))?;
        }
        "swap" => {
            let id = v["id"].as_str().map(String::from);
            p.call_method1("component_set", (&history, owners.clone(), py.None(), id, true, v["keep"] == true))?;
        }
        "select" => {
            let all = py.import("built_core")?.call_method1("purge_iter_groups", (scene.getattr("groups")?,))?;
            let want: Vec<(Value, Value)> = groups.iter().map(|g| {
                let c = ext_of(g, "built.component").ok().flatten().unwrap_or_default();
                (if c.is_null() { ext_of(g, "library_family_type").ok().flatten().unwrap_or_default() } else { c["preset"].clone() }, c["type"].clone())
            }).collect();
            let mut picked = Vec::new();
            for g in all.try_iter()? {
                let g = g?;
                let c = ext_of(&g, "built.component")?.unwrap_or_default();
                let key = if c.is_null() { ext_of(&g, "library_family_type")?.unwrap_or_default() } else { c["preset"].clone() };
                if !key.is_null() && want.iter().any(|(k, t)| *k == key && (c.is_null() || *t == c["type"])) {
                    picked.push(g);
                }
            }
            let sel = scene.getattr("selection")?;
            sel.call_method0("clear")?;
            for g in &picked {
                sel.call_method1("add", (g,))?;
            }
            win.call_method1("notify", ("info", format!("{} of the same type", built_types::words::count(picked.len(), "copy", "copies")))).ok();
        }
        "try" => {
            let c = ext_of(&groups[0], "built.component")?.unwrap_or_default();
            let t = p.call_method1("component_template", (&scene, c["preset"].as_str().unwrap_or("")))?;
            if !t.is_none() {
                let cases = p.call_method1("component_try", (t, c["type"].as_str(), obj(py, &c["values"])?))?;
                scene.setattr("_component_tried", obj(py, &json!({"owners": owners, "cases": val(py, &cases)?}))?)?;
                // The result is not a document change: refresh the inspector.
                win.getattr("view")?.setattr("_panel_selection_sig", py.None())?;
            }
        }
        "swap_item" => {
            // Swap component… (board C3): every other component item, with
            // what its parameters carry and lose, listed before the swap.
            let open = scene.getattr_opt("_component_swap")?.filter(|v| !v.is_none()).map(|v| val(py, &v)).transpose()?
                .is_some_and(|v| v["owners"] == json!(owners));
            // A second click closes the list.
            if open {
                scene.setattr("_component_swap", py.None())?;
                win.getattr("view")?.setattr("_panel_selection_sig", py.None())?;
            } else {
                open_swap(win, &owners)?;
            }
        }
        "replace_definition" => {
            // The explicit other choice (decision E16): every copy of the
            // definition takes another component's whole definition, its
            // record and data included; nothing is carried by key.
            scene.setattr("_component_swap", py.None())?;
            win.getattr("view")?.setattr("_panel_selection_sig", py.None())?;
            crate::component_replacement::ask_replacement(win)?;
            return Ok(());
        }
        "swap_to" => {
            let ctx = py.import("types")?.getattr("SimpleNamespace")?.call0()?;
            ctx.setattr("scene", &scene)?;
            let Some(it) = library_items(&ctx)?.into_iter().find(|it| it["key"] == v["key"]) else { return Ok(()) };
            scene.setattr("_component_swap", py.None())?;
            let reply = p.call_method1("component_swap", (&history, owners.clone(), obj(py, &it["template"])?))?;
            if reply.get_item("ok")?.is_truthy()? {
                win.call_method1("notify", ("info", format!("Swapped to {}", it["name"].as_str().unwrap_or("")))).ok();
            }
        }
        "host" => {
            // The template's hosted role: the host classes, any of the
            // model's or the IFC vocabulary's, several at once (a wall
            // takes its standard-case class too), its default sill kept;
            // none is free placement. One step, every copy follows.
            let c = ext_of(&groups[0], "built.component")?.unwrap_or_default();
            let raw = p.call_method1("component_template", (&scene, c["preset"].as_str().unwrap_or("")))?;
            if raw.is_none() {
                return Ok(());
            }
            let mut t = val(py, &raw)?;
            let hosts = host_classes_of(&v);
            if !t["values"]["roles"].is_object() {
                t["values"]["roles"] = json!({});
            }
            if hosts.is_empty() {
                if let Some(r) = t["values"]["roles"].as_object_mut() {
                    r.remove("host");
                }
            } else {
                let mut role = t["values"]["roles"]["host"].as_object().cloned().unwrap_or_default();
                role.insert("class".into(), json!(hosts));
                role.entry("optional").or_insert(json!(true));
                t["values"]["roles"]["host"] = Value::Object(role);
            }
            p.call_method1("component_template_set", (&history, obj(py, &t)?))?;
            let names: Vec<String> = hosts.iter().map(|h| crate::inspector::class_words(h).to_lowercase()).collect();
            let word = if names.is_empty() { "placed freely".to_owned() } else { format!("hosted in: {}", names.join(", ")) };
            win.call_method1("notify", ("info", format!("{} is {word} · place it from Library › Components", t["name"].as_str().unwrap_or("The component")))).ok();
        }
        "drive" => {
            // Drive from… (board B3): one step, every copy re-evaluated.
            let expr = obj(py, &v["expr"])?;
            let reply = p.call_method1("component_drive", (&history, &groups[0], v["part"].as_str().unwrap_or(""), v["field"].as_str().unwrap_or(""), expr));
            match reply {
                Ok(_) if v["expr"].is_null() => { win.call_method1("notify", ("info", "A plain number again")).ok(); }
                Ok(_) => { win.call_method1("notify", ("info", format!("Driven from {}", v["expr"].as_str().unwrap_or("")))).ok(); }
                Err(e) => { win.call_method1("notify", ("warning", e.value(py).str()?.to_string())).ok(); }
            }
        }
        "interaction_pieces" => {
            p.call_method1("interaction_pieces", (&history,v["junction"].as_str(),v["member"].as_str(),v["choice"].as_str()))?;
            win.getattr("view")?.setattr("_panel_selection_sig",py.None())?;
        }
        "interaction_default" => {
            p.call_method1("interaction_default", (&history,v["fill"].as_str(),v["host"].as_str(),v["detail"].as_str()))?;
            win.getattr("view")?.setattr("_panel_selection_sig",py.None())?;
        }
        "hosted_detail" => {
            // Another hosted detail for this copy: what it cuts in its host
            // (an opening, a recess, nothing) is the detail's.
            let reply = p.call_method1("set_hosted_detail", (&history, &groups[0], v["detail"].as_str().unwrap_or("")));
            // The panel reads the copy's new detail at once.
            win.getattr("view")?.setattr("_panel_selection_sig", py.None())?;
            if let Err(e) = reply {
                win.call_method1("notify", ("warning", e.value(py).str()?.to_string())).ok();
            }
        }
        "stretch_tool" => {
            // The stretch-plane tool (board B2): the Section Plane gesture on
            // this copy, its axes and box so the plane is drawn across it.
            let g = &groups[0];
            let world = py.import("built_core.outliner")?.call_method1("world_matrix", (scene.getattr("groups")?, g))?;
            let m = if world.is_none() { glam::DMat4::IDENTITY } else { glam::DMat4::from_cols_array(&world.call_method0("data")?.extract()?) };
            let mut lo = glam::DVec3::splat(f64::INFINITY);
            let mut hi = -lo;
            local_box(g, glam::DMat4::IDENTITY, &mut lo, &mut hi)?;
            if !lo.is_finite() {
                return Ok(());
            }
            let corners: Vec<[f64; 3]> = (0..8).map(|i| m.transform_point3(glam::DVec3::new(
                if i & 1 == 0 { lo.x } else { hi.x }, if i & 2 == 0 { lo.y } else { hi.y }, if i & 4 == 0 { lo.z } else { hi.z })).to_array()).collect();
            let axes: Vec<[f64; 3]> = [m.x_axis, m.y_axis, m.z_axis].iter().map(|a| a.truncate().normalize_or_zero().to_array()).collect();
            let tool = py.import("tools.section")?.getattr("SectionPlaneTool")?.call0()?;
            tool.setattr("_stretch", true)?;
            tool.setattr("vcb_label", "Offset")?;
            tool.getattr("_machine")?.call_method1("set", ("stretch", obj(py, &json!({"placement": owners[0], "axes": axes, "corners": corners}))?))?;
            crate::file_placement::activate(win, &tool, "Stretch plane")?;
            win.call_method1("notify", ("info", "Click a face of the copy, then click or type how far in the plane goes · Tab: which side moves · S: symmetric")).ok();
            return Ok(());
        }
        "save_type" => {
            // The copy's exact values as a new row of its table, cloned from
            // its type's (data columns kept), by the columns that drive each
            // parameter; the copy moved onto it in one History step.
            let reply = p.call_method1("component_save_type", (&history, owners[0].clone()))?;
            let name = reply.get_item("name").and_then(|n| n.extract::<String>()).unwrap_or_default();
            win.call_method1("notify", ("info", format!("Saved as type {name}"))).ok();
        }
        "make" => {
            let reply = p.call_method1("component_make_parametric", (&history, owners[0].clone()))?;
            if reply.get_item("ok")?.is_truthy()? {
                win.call_method1("notify", ("info", "Parametric: Width, Depth and Height with a stretch plane each · its size is the first type")).ok();
            }
        }
        "find_folder" => {
            super::collection_form(win)?;
        }
        _ => {}
    }
    vp.call_method0("notify_scene_changed")?;
    Ok(())
}

// ---- stretch planes on an imported family (board D2) -------------------------------------------

fn number_of(p: &Value) -> Option<f64> {
    match &p["value"] {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().replace(',', ".").parse().ok(),
        _ => None,
    }
}

/// A family type's length parameters (mm) by name, from its definition.
pub(crate) fn family_values(template: &Bound<'_, PyAny>) -> PyResult<Value> {
    let rfa = ext_of(template, "rfa")?.unwrap_or_default();
    let mut out = serde_json::Map::new();
    for p in rfa["parameters"].as_array().into_iter().flatten() {
        if p["kind"].as_str().is_some_and(|k| k.eq_ignore_ascii_case("length")) {
            if let (Some(name), Some(v)) = (p["name"].as_str(), number_of(p)) {
                out.insert(name.to_owned(), json!(v));
            }
        }
    }
    Ok(Value::Object(out))
}

/// The proposal (board D2): Width through the middle, both sides moving;
/// Height a fifth of the saved height below the head, the top moving.
/// The saved values are the type the file was saved at (`saved_instance`),
/// else the middle type's.
fn propose(rows: &[Value], ext: (DVec3, DVec3), width: &str, height: &str, saved_w: f64, saved_h: f64) -> Value {
    let (lo, hi) = ext;
    let mid = (lo + hi) * 500.;
    let mut planes = vec![json!({"param": width, "at": [mid.x, mid.y, mid.z], "normal": [1, 0, 0], "saved": saved_w, "side": "both"})];
    if !height.is_empty() {
        planes.push(json!({"param": height, "at": [mid.x, mid.y, hi.z * 1000. - saved_h / 5.], "normal": [0, 0, 1], "saved": saved_h, "side": "far"}));
    }
    let _ = rows;
    json!(planes)
}
use glam::DVec3;

/// Add stretch planes… on a family item: proposed from its Width and
/// Height, tried on every type, saved with the Library item.
pub(crate) fn stretch_form(ctx: &Bound<'_, PyAny>, item: &Bound<'_, PyAny>) -> PyResult<()> {
    let py = ctx.py();
    let win = ctx.getattr("win")?;
    let it = val(py, item)?;
    let rows: Vec<Value> = it["family_rows"].as_object().map(|m| m.values().cloned().collect()).unwrap_or_default();
    let Some(master_row) = rows.iter().find(|r| r["geometry_source"] == "saved_instance").or_else(|| rows.iter().find(|r| r["geometry_source"] != "none")).cloned() else {
        return flash(ctx, "This family has no saved geometry to stretch");
    };
    let scene = ctx.getattr("scene")?;
    // The master as saved, never the cached (maybe stretched) one.
    let file = master_row["file"].as_str().unwrap_or("").to_owned();
    let index = master_row["index"].as_u64().unwrap_or(0) as usize;
    let payload = json(py)?.call_method1("loads", (std::fs::read_to_string(&file)?,))?;
    let all_types = val(py, &payload.get_item("types")?)?;
    payload.set_item("types", PyList::new(py, [payload.get_item("types")?.get_item(index)?])?)?;
    let master = py.import("built_core")?.call_method1("rfa_library_definitions", (&payload,))?.get_item(0)?;
    let values = family_values(&master)?;
    let lengths: Vec<String> = values.as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
    if lengths.is_empty() {
        return flash(ctx, "This family has no length parameters to stretch by");
    }
    let width = lengths.iter().find(|k| k.eq_ignore_ascii_case("Width")).cloned().unwrap_or_else(|| lengths[0].clone());
    let height = lengths.iter().find(|k| k.eq_ignore_ascii_case("Height")).cloned().unwrap_or_default();
    let forms = py.import("built_render.chrome_forms")?;
    let field = forms.getattr("Field")?;
    let mut choices = lengths.clone();
    choices.sort();
    let opts = |list: &[String]| -> PyResult<Bound<'_, PyList>> { PyList::new(py, list.iter().map(|s| s.as_str())) };
    let w_at = choices.iter().position(|c| *c == width).unwrap_or(0);
    let mut h_choices = vec!["None".to_owned()];
    h_choices.extend(choices.iter().cloned());
    let h_at = h_choices.iter().position(|c| *c == height).unwrap_or(0);
    let kw = |options: Bound<'_, PyList>| -> PyResult<Bound<'_, PyDict>> { let d = PyDict::new(py); d.set_item("options", options)?; Ok(d) };
    let fields = PyList::new(py, [
        field.call(("w", "choice", "Width plane follows", choices[w_at].as_str()), Some(&kw(opts(&choices)?)?))?,
        field.call(("h", "choice", "Height plane follows", h_choices[h_at].as_str()), Some(&kw(opts(&h_choices)?)?))?,
    ])?;
    let saved_name = master_row["name"].as_str().unwrap_or("").to_owned();
    let n = rows.len();
    let note = format!("The mesh saved in the file is the {saved_name} type. Planes bound to the family's own parameters move it to each type's values: Width through the middle (both sides move), Height a fifth below the head (the top moves). Every type is tried before saving. Saved with the family in the Library; the .rfa is never rewritten. Wrong for anything whose detail count changes with size (grilles, balusters).");
    let source = it["source"].as_str().unwrap_or("").to_owned();
    let stem = std::path::Path::new(it["family_file"].as_str().unwrap_or("")).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = {
        let raw = py.import("built_core.command_protocol")?;
        let _ = raw;
        // The extent of the saved mesh (m), from its vertices.
        let mut lo = DVec3::splat(f64::MAX);
        let mut hi = DVec3::splat(f64::MIN);
        fn walk(g: &Bound<'_, PyAny>, m: glam::DMat4, lo: &mut DVec3, hi: &mut DVec3) -> PyResult<()> {
            let x = g.getattr("xform")?;
            let m = if x.is_none() { m } else { m * crate::library_host::components::mat4(&x)? };
            for v in g.getattr("mesh")?.getattr("vertices")?.try_iter()? {
                let p = v?.getattr("position")?;
                let p = m.transform_point3(DVec3::new(p.call_method0("x")?.extract()?, p.call_method0("y")?.extract()?, p.call_method0("z")?.extract()?));
                *lo = lo.min(p);
                *hi = hi.max(p);
            }
            let kids = g.getattr("children")?;
            if !kids.is_none() {
                for c in kids.try_iter()? {
                    walk(&c?, m, lo, hi)?;
                }
            }
            Ok(())
        }
        for c in master.getattr("children")?.try_iter()? {
            walk(&c?, glam::DMat4::IDENTITY, &mut lo, &mut hi)?;
        }
        (lo, hi)
    };
    let all_rows = rows.clone();
    let w = win.clone().unbind();
    let master_p = master.clone().unbind();
    let done = func(py, move |py, args| {
        if !args.get_item(0)?.eq("ok")? {
            return Ok(none(py));
        }
        let vals = args.get_item(1)?;
        // A choice field answers with its option's key: the parameter's name.
        let wname: String = vals.get_item("w")?.extract().unwrap_or_else(|_| choices[0].clone());
        let hname: String = vals.get_item("h")?.extract::<String>().ok().filter(|h| h != "None" && h_choices.contains(h)).unwrap_or_default();
        let saved = |k: &str| values[k].as_f64().unwrap_or(1000.);
        let planes = propose(&all_rows, ext, &wname, &hname, saved(&wname), if hname.is_empty() { 0. } else { saved(&hname) });
        // Tried on every type: a type smaller than what lies beyond a plane fails.
        let proto = py.import("built_core.command_protocol")?;
        let mut failures = Vec::new();
        for t in all_types.as_array().into_iter().flatten() {
            let mut tv = serde_json::Map::new();
            for p in t["parameters"].as_array().into_iter().flatten() {
                if let (Some(name), Some(v)) = (p["name"].as_str(), number_of(p)) {
                    tv.insert(name.to_owned(), json!(v));
                }
            }
            let failure: String = proto.call_method1("stretch_check", (master_p.bind(py), obj(py, &planes)?, obj(py, &Value::Object(tv))?))?.extract()?;
            if !failure.is_empty() {
                failures.push(format!("{}: {failure}", t["name"].as_str().unwrap_or("")));
            }
        }
        let win = w.bind(py);
        if !failures.is_empty() {
            win.call_method1("notify", ("info", format!("Not saved · {}", failures.join(" · "))))?;
            return Ok(none(py));
        }
        crate::library_collections::set_stretch(&source, &stem, Some(json!({"planes": planes, "master": index})))?;
        // Placed definitions are cached per type: the next placement re-reads.
        if let Ok(scene) = win.getattr("viewport").and_then(|v| v.getattr("scene")) {
            scene.getattr("__dict__")?.call_method1("pop", ("_library_family_templates", py.None()))?;
        }
        win.call_method1("notify", ("info", format!("{n} types tried · stretch planes saved with the family")))?;
        Ok(none(py))
    })?;
    let fkw = PyDict::new(py);
    fkw.set_item("buttons", [("cancel", "Cancel"), ("ok", "Try every type and save")])?;
    fkw.set_item("note", note)?;
    fkw.set_item("on_done", done)?;
    let form = forms.getattr("Form")?.call((format!("Stretch planes · {}", it["name"].as_str().unwrap_or("")), fields), Some(&fkw))?;
    form.setattr("placement", "drawer")?;
    forms.call_method1("show", (&win, form))?;
    let _ = scene;
    Ok(())
}

pub(crate) fn mat4(x: &Bound<'_, PyAny>) -> PyResult<glam::DMat4> {
    let a: [f64; 16] = x.call_method0("data")?.extract()?;
    Ok(glam::DMat4::from_cols_array(&a))
}
