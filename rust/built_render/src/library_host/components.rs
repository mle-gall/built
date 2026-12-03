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

pub(crate) fn is_template(p: &Value) -> bool {
    p["primitive"] == "component"
}

/// Where a template is hosted: a filling class is placed into a wall.
fn hosted(t: &Value) -> bool {
    t["record"]["class"].as_str().is_some_and(crate::library_collections::is_filling)
        || t["values"]["roles"]["host"].is_object()
}

/// Every component template the Library and the model hold, one item each
/// with its types (board A1: drawn in Built and packs).
pub(crate) fn library_items(ctx: &Bound<'_, PyAny>) -> PyResult<Vec<Value>> {
    let py = ctx.py();
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for f in super::types::found(ctx)? {
        if !is_template(&f.row) {
            continue;
        }
        let row = super::types::merged_row(&f);
        seen.insert(row["uid"].as_str().unwrap_or("").to_owned());
        out.push(item(&row, &f.source, &f.label));
    }
    // The model's own (made here with Make parametric…, or placed from a
    // Library that is not on this machine).
    if let Some(scene) = ctx.getattr_opt("scene")?.filter(|s| !s.is_none() && s.hasattr("_root").unwrap_or(false)) {
        for t in proto(py)?.call_method1("component_templates", (&scene,))?.try_iter()? {
            let t = val(py, &t?)?;
            if seen.insert(t["uid"].as_str().unwrap_or("").to_owned()) {
                out.push(item(&t, "model", "In this model"));
            }
        }
    }
    Ok(out)
}

fn item(t: &Value, source: &str, label: &str) -> Value {
    let table = built_types::Table::from_value(&t["types"]).unwrap_or_default();
    let n = table.rows.len();
    let params: Vec<&str> = t["values"]["params"].as_array().into_iter().flatten().filter_map(|p| p["key"].as_str()).collect();
    let mut sub = if n == 0 { "Custom only".to_owned() } else { format!("{n} type{}", if n == 1 { "" } else { "s" }) };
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
    json!({
        "key": format!("component:{source}:{}", t["uid"].as_str().unwrap_or("")), "name": t["name"],
        "category": if pack.is_empty() { label.to_owned() } else { pack.to_owned() },
        "source": source, "source_label": if matches!(source, "model" | "mine" | "bundled" | "project") { String::new() } else { label.to_owned() },
        "collection": pack, "sub": sub, "types": table.to_value(), "geometry": if stretched { "stretched" } else { "follows" },
        "classes": if class.is_empty() { vec![] } else { vec![class] }, "explicit_class": class,
        "defaults": [["Category", class.trim_start_matches("Ifc"), ""], ["Host", if hosted(t) { "Wall" } else { "Free placement" }, ""],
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
    let detail = if hosted(&t) { hosted_detail(ctx, if class.is_empty() { "IfcDoor" } else { class })? } else { None };
    if let Some(d) = &detail {
        group.getattr("ext")?.set_item("library_host", "wall")?;
        group.getattr("ext")?.set_item("junction", d)?;
    }
    if let Some(id) = &id {
        super::types::remember(py, None, &key, id)?;
    }
    ctx.getattr("win")?.call_method1("_start_place", (group, detail.is_some()))?;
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
        let table = built_types::Table::from_value(&d["table"]).ok();
        let first = d["ids"][0].as_str().map(String::from);
        d["type_label"] = json!(match (&first, &table) {
            (Some(id), Some(t)) => t.find(id).map(|(_, r)| t.key_label(r)).unwrap_or_default(),
            _ => String::new(),
        });
        d["geometry_label"] = json!(crate::library_collections::geometry_label(d["geometry"].as_str().unwrap_or("follows")));
        d["kind"] = json!("component");
        if let Some(tried) = scene.getattr_opt("_component_tried")?.filter(|v| !v.is_none()) {
            let tried = val(py, &tried)?;
            if tried["owners"] == json!(uids) {
                d["tried"] = tried["cases"].clone();
            }
        }
        return obj(py, &d);
    }
    if groups.iter().all(|g| ext_of(g, "library_family_type").ok().flatten().is_some()) {
        return obj(py, &family_info(scene, groups)?);
    }
    // A plain component (one definition, not a recipe's): Make parametric…
    // (board B1). Its copies follow in the same step.
    if groups.len() == 1 && groups[0].call_method0("is_component")?.is_truthy()?
        && ext_of(&groups[0], "built.live")?.is_none() && ext_of(&groups[0], "link")?.is_none()
        && ext_of(&groups[0], "built.repeat")?.is_none()
    {
        let copies = py.import("built_core.kept_components")?.call_method1("copies_of", (scene, groups[0].getattr("mesh")?))?.len()?;
        return obj(py, &json!({"kind": "plain", "owners": [groups[0].getattr("uid")?.extract::<String>()?], "copies": copies}));
    }
    none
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
        let values: Vec<Value> = rfa["parameters"].as_array().into_iter().flatten().take(8).map(|p| {
            let length = p["kind"].as_str().is_some_and(|k| k.eq_ignore_ascii_case("length"));
            json!({"key": p["name"], "label": p["name"], "kind": if length { "length" } else { "text" }, "unit": if length { "mm" } else { "" },
                   "value": p["value"].as_str().map(String::from).unwrap_or_else(|| p["value"].to_string())})
        }).collect();
        d["type_values"] = json!(values);
    }
    let _ = py;
    Ok(d)
}

/// The inspector's answers (`component.<verb>`).
pub(crate) fn action(win: &Bound<'_, PyAny>, verb: &str, v: &Bound<'_, PyAny>) -> PyResult<()> {
    let py = win.py();
    let vp = win.getattr("viewport")?;
    let scene = vp.getattr("scene")?;
    let history = vp.getattr("history")?;
    let v = val(py, v)?;
    let owners: Vec<String> = serde_json::from_value(v["owners"].clone()).unwrap_or_default();
    let groups: Vec<Bound<'_, PyAny>> = owners.iter().map(|o| scene.call_method1("resolve_occurrence", (vec![o.clone()],))).collect::<PyResult<_>>()?;
    if groups.iter().any(|g| g.is_none()) {
        return Ok(());
    }
    let family = groups.iter().all(|g| ext_of(g, "library_family_type").ok().flatten().is_some()) && !groups.iter().any(|g| ext_of(g, "built.component").ok().flatten().is_some());
    let p = proto(py)?;
    match verb {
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
                    super::family_template(&scene, &obj(py, &row)?, class.as_deref(), None)?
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
            win.call_method1("notify", (format!("{} cop{} of the same type", picked.len(), if picked.len() == 1 { "y" } else { "ies" }),)).ok();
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
        "save_type" => {
            // The copy's current column values as a new row of its table.
            let c = ext_of(&groups[0], "built.component")?.unwrap_or_default();
            let raw = p.call_method1("component_template", (&scene, c["preset"].as_str().unwrap_or("")))?;
            if raw.is_none() {
                return Ok(());
            }
            let mut t = val(py, &raw)?;
            let info = val(py, &p.call_method1("component_info", (&scene, owners.clone()))?)?;
            let mut table = built_types::Table::from_value(&t["types"]).unwrap_or_default();
            let mut values = std::collections::BTreeMap::new();
            for tv in info["type_values"].as_array().into_iter().flatten() {
                let n: Option<f64> = tv["value"].as_str().and_then(|s| s.replace('\u{2009}', "").parse().ok());
                values.insert(tv["key"].as_str().unwrap_or("").to_owned(), n.map(|n| json!(n)).unwrap_or_else(|| tv["value"].clone()));
            }
            let mut row = built_types::TypeRow { values, ..Default::default() };
            let mut id = table.key_label(&row);
            while table.find(&id).is_some() {
                id.push('′');
            }
            row.id = id.clone();
            table.rows.push(row);
            t["types"] = table.to_value();
            p.call_method1("component_template_set", (&history, obj(py, &t)?))?;
            p.call_method1("component_set", (&history, owners.clone(), py.None(), id.clone(), true, false))?;
            win.call_method1("notify", (format!("Saved as type {id}"),)).ok();
        }
        "make" => {
            let reply = p.call_method1("component_make_parametric", (&history, owners[0].clone()))?;
            if reply.get_item("ok")?.is_truthy()? {
                win.call_method1("notify", ("Parametric: Width, Depth and Height with a stretch plane each · its size is the first type",)).ok();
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
            win.call_method1("notify", (format!("Not saved · {}", failures.join(" · ")),))?;
            return Ok(none(py));
        }
        crate::library_collections::set_stretch(&source, &stem, Some(json!({"planes": planes, "master": index})))?;
        // Placed definitions are cached per type: the next placement re-reads.
        if let Ok(scene) = win.getattr("viewport").and_then(|v| v.getattr("scene")) {
            scene.getattr("__dict__")?.call_method1("pop", ("_library_family_templates", py.None()))?;
        }
        win.call_method1("notify", (format!("{n} types tried · stretch planes saved with the family"),))?;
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
