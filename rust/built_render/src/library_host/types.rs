// SPDX-License-Identifier: GPL-3.0-or-later
//! Types in the Library (docs/general-base.md, Types; docs/library.md):
//! one item per series with its type table, from every source (packs in a
//! Library destination, the model's embedded copies, Built's generic
//! examples); the additions a user saved beside an item's own rows (kind
//! `types`: `{"item": uid, "rows": [...], "hidden": [ids]}` at a
//! destination); placing a type; duplicating a pack item to edit it; CSV.
use super::*;
use crate::library_store as store;
use built_types::{show_number, Table, TypeRow};
use pyo3::exceptions::PyValueError;
use serde_json::{json, Value};
use std::collections::HashMap;

fn err(text: impl Into<String>) -> PyErr {
    PyValueError::new_err(text.into())
}
fn val(py: Python<'_>, v: &Bound<'_, PyAny>) -> PyResult<Value> {
    serde_json::from_str(&dumps(py, v)?).map_err(|e| err(e.to_string()))
}
fn obj_of<'py>(py: Python<'py>, v: &Value) -> PyResult<Bound<'py, PyAny>> {
    json(py)?.call_method1("loads", (v.to_string(),))
}

/// An item with a type table: a preset row marked `profile_item`, or any
/// row with `types`.
pub(crate) fn is_item(p: &Value) -> bool {
    p["types"].is_object() && (p["profile_item"] == true || p["source"]["profile_item"] == true || p["types"]["rows"].is_array())
}

/// One typed item as the Library found it.
pub(crate) struct Found {
    pub row: Value,
    pub table: Table,
    /// Where it lives: model, project, mine, shared:<name>, bundled.
    pub source: String,
    pub label: String,
    pub writable: bool,
}

/// The additions saved for each item, merged over every destination:
/// item uid → (rows with their origin, hidden ids).
fn additions(py: Python<'_>, scene: Option<&Bound<'_, PyAny>>) -> PyResult<HashMap<String, (Vec<TypeRow>, Vec<String>)>> {
    let mut out: HashMap<String, (Vec<TypeRow>, Vec<String>)> = HashMap::new();
    for l in destinations::entries(py, scene, &["types"])? {
        let Some(item) = l.entry.data["item"].as_str() else { continue };
        let slot = out.entry(item.to_owned()).or_default();
        for r in l.entry.data["rows"].as_array().into_iter().flatten() {
            if let Ok(mut row) = serde_json::from_value::<TypeRow>(r.clone()) {
                row.origin = l.dest.key.clone();
                slot.0.push(row);
            }
        }
        slot.1.extend(l.entry.data["hidden"].as_array().into_iter().flatten().filter_map(|h| h.as_str().map(String::from)));
    }
    Ok(out)
}

/// The presets of a destination folder. Each file is read once and kept
/// until it changes (a listing with five steel packs reads 64 tables).
fn folder_presets(root: &std::path::Path) -> Vec<Value> {
    use std::sync::{Arc, Mutex, OnceLock};
    type Cache = HashMap<std::path::PathBuf, (std::time::SystemTime, u64, Option<Arc<Value>>)>;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let dir = root.join("presets");
    let Ok(files) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut paths: Vec<std::path::PathBuf> = files.flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json") && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')))
        .collect();
    paths.sort();
    let mut out = Vec::new();
    let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
    for path in paths {
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        let stamp = (meta.modified().unwrap_or(std::time::UNIX_EPOCH), meta.len());
        let hit = c.get(&path).filter(|(m, l, _)| (*m, *l) == stamp).map(|(_, _, v)| v.clone());
        let data = match hit {
            Some(v) => v,
            None => {
                let v = std::fs::read_to_string(&path).ok().and_then(|t| store::Entry::parse(&t).ok())
                    .filter(|e| e.kind == "presets" && path.file_stem().is_some_and(|s| s == e.id.as_str()))
                    .map(|e| e.data).map(Arc::new);
                c.insert(path.clone(), (stamp.0, stamp.1, v.clone()));
                v
            }
        };
        if let Some(v) = data {
            out.push((*v).clone());
        }
    }
    out
}

/// Every saved preset of every destination with its destination key, the
/// folders read through the cache.
pub(crate) fn saved_presets(py: Python<'_>, scene: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<(Value, String)>> {
    destinations::ensure_migrated(py)?;
    let mut out = Vec::new();
    for dest in destinations::all(py, scene)? {
        if dest.key == "model" {
            if let Some(sc) = scene.filter(|s| s.hasattr("plugin_data").unwrap_or(false) && s.hasattr("_root").unwrap_or(false)) {
                out.extend(destinations::model_entries(py, sc, "presets")?.into_iter().map(|e| (e.data, dest.key.clone())));
            }
        } else if let Some(root) = dest.root.as_deref().filter(|_| dest.writable || dest.key.starts_with("shared:")) {
            out.extend(folder_presets(root).into_iter().map(|v| (v, dest.key.clone())));
        }
    }
    Ok(out)
}

/// Every typed item of the Library and the model, additions merged in.
pub(crate) fn found(ctx: &Bound<'_, PyAny>) -> PyResult<Vec<Found>> {
    let py = ctx.py();
    let scene = ctx.getattr_opt("scene")?.filter(|s| !s.is_none() && s.hasattr("_root").unwrap_or(false));
    let mut out = Vec::new();
    for (p, source) in presets::listed(ctx)? {
        if is_item(&p) {
            let label = if source == "model" { "In this model" } else { "Bundled" }.to_owned();
            out.push((p, source, label, false));
        }
    }
    destinations::ensure_migrated(py)?;
    for dest in destinations::all(py, scene.as_ref())? {
        let rows: Vec<Value> = if dest.key == "model" {
            match scene.as_ref() {
                Some(sc) if sc.hasattr("plugin_data")? => destinations::model_entries(py, sc, "presets")?.into_iter().map(|e| e.data).filter(is_item).collect(),
                _ => Vec::new(),
            }
        } else if let Some(root) = dest.root.as_deref().filter(|_| dest.writable || dest.key.starts_with("shared:")) {
            folder_presets(root).into_iter().filter(is_item).collect()
        } else {
            Vec::new()
        };
        for data in rows {
            let pack = data["source"]["pack"].is_string();
            out.push((data, dest.key.clone(), dest.label.clone(), dest.writable && !pack));
        }
    }
    let adds = additions(py, scene.as_ref())?;
    let mut items = Vec::new();
    for (row, source, label, writable) in out {
        let Some(mut table) = Table::from_value(&row["types"]).ok() else { continue };
        let uid = row["uid"].as_str().unwrap_or("").to_owned();
        if let Some((rows, hidden)) = adds.get(&uid) {
            for r in rows {
                if !table.rows.iter().any(|x| x.id == r.id) {
                    table.rows.push(r.clone());
                }
            }
            for r in table.rows.iter_mut() {
                if hidden.contains(&r.id) {
                    r.hidden = true;
                }
            }
        }
        items.push(Found { row, table, source, label, writable });
    }
    Ok(items)
}

/// The item's row with the merged table: what a placement embeds.
pub(crate) fn merged_row(f: &Found) -> Value {
    let mut row = f.row.clone();
    row["types"] = f.table.to_value();
    if let Some(m) = row.as_object_mut() {
        m.remove("hash");
    }
    row
}

/// The item's row without its table (the listing carries the table once,
/// in `types`; a placement re-reads the merged row).
fn skeleton(f: &Found) -> Value {
    let mut row = f.row.clone();
    if let Some(m) = row.as_object_mut() {
        m.remove("types");
        m.remove("hash");
    }
    row
}

fn group_of(row: &Value) -> String {
    row["provenance"]["group"].as_str().unwrap_or("").to_owned()
}

/// The Library's items for Profiles (one per series).
pub(crate) fn library_items(py: Python<'_>, ctx: &Bound<'_, PyAny>) -> PyResult<Vec<Value>> {
    let mut out = Vec::new();
    for f in found(ctx)? {
        let uid = f.row["uid"].as_str().unwrap_or("").to_owned();
        let name = f.row["name"].as_str().unwrap_or("").to_owned();
        let pack = f.row["source"]["name"].as_str().or_else(|| f.row["pack"].as_str()).unwrap_or("").to_owned();
        let t = &f.table;
        let mut sub = format!("{} type{}", t.rows.len(), if t.rows.len() == 1 { "" } else { "s" });
        if t.picks().len() > 1 {
            sub = format!("{sub} · {}", t.key_header());
        } else if let Some((lo, hi)) = t.columns.iter().find(|c| c.drives == "height").and_then(|c| t.span(&c.key)) {
            sub = format!("{sub} · h {} – {} mm", show_number(lo), show_number(hi));
        }
        if t.rows.is_empty() {
            sub = "Custom only".into();
        }
        if t.provisional() > 0 {
            sub.push_str(" · provisional");
        }
        let about = [f.row["provenance"]["standard"].as_str().unwrap_or(""), &group_of(&f.row)]
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .collect::<Vec<_>>()
            .join(" · ");
        let mut verbs = vec!["apply"];
        if f.writable {
            verbs.push("typeedit");
        } else {
            verbs.push("typedup");
        }
        if !t.rows.is_empty() {
            verbs.push("typecsv");
            verbs.push("typehide");
        }
        let profile = &f.row["values"]["profile"];
        let category = if f.source == "bundled" { "Generic examples".to_owned() } else { pack.clone() };
        out.push(json!({
            "key": format!("type:{}:{uid}", f.source), "name": name, "category": category, "group": group_of(&f.row),
            "source": f.source, "source_label": if matches!(f.source.as_str(), "model" | "mine" | "bundled" | "project") { String::new() } else { f.label.clone() },
            "collection": uid, "sub": sub, "types": t.to_value(),
            "defaults": [["Pack", pack, ""], ["About", about, ""]],
            "verbs": verbs, "thumb": presets::profile_thumb(profile), "type_item": skeleton(&f),
        }));
    }
    let _ = py;
    Ok(out)
}

/// The item a Library key names, with its merged table.
pub(crate) fn find_item(ctx: &Bound<'_, PyAny>, key: &str) -> PyResult<Option<Found>> {
    let uid = key.rsplit(':').next().unwrap_or(key);
    let source = key.strip_prefix("type:").and_then(|k| k.rsplit_once(':')).map(|(s, _)| s.to_owned());
    let mut all = found(ctx)?;
    let at = all.iter().position(|f| f.row["uid"] == uid && source.as_deref().is_none_or(|s| s == f.source)).or_else(|| all.iter().position(|f| f.row["uid"] == uid));
    Ok(at.map(|i| all.swap_remove(i)))
}

/// The type state the sheet keeps (`st["types"]`), created on first use.
pub(crate) fn state<'py>(st: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let py = st.py();
    let cur = st.call_method1("get", ("types",))?;
    if !cur.is_none() {
        return Ok(cur);
    }
    let d = PyDict::new(py);
    for k in ["cursor", "filters", "field"] {
        d.set_item(k, PyDict::new(py))?;
    }
    d.set_item("last", settings_json(py, "library/type_last", PyDict::new(py).into_any())?)?;
    d.set_item("all", false)?;
    d.set_item("reveal", false)?;
    d.set_item("editing", "")?;
    d.set_item("column", "")?;
    st.set_item("types", &d)?;
    Ok(d.into_any())
}

/// The last type placed from an item, if any.
pub(crate) fn last_type(py: Python<'_>, item_uid: &str) -> PyResult<Option<String>> {
    settings_json(py, "library/type_last", PyDict::new(py).into_any())?.call_method1("get", (item_uid,))?.extract()
}

/// Remember the last type placed from an item (preselected next time).
pub(crate) fn remember(py: Python<'_>, st: Option<&Bound<'_, PyAny>>, item_uid: &str, id: &str) -> PyResult<()> {
    let last = settings_json(py, "library/type_last", PyDict::new(py).into_any())?;
    last.set_item(item_uid, id)?;
    store_json(py, "library/type_last", &last)?;
    if let Some(st) = st {
        state(st)?.set_item("last", last)?;
    }
    Ok(())
}

/// Arm Sweep with a type of an item: the Library's Place, the type list's
/// Enter.
pub(crate) fn place(ctx: &Bound<'_, PyAny>, f: &Found, id: &str) -> PyResult<()> {
    let py = ctx.py();
    let win = ctx.getattr("win")?;
    win.call_method1("_activate_tool", ("sweep",))?;
    let machine = win.getattr("_tools")?.get_item("sweep")?.getattr("_machine")?;
    let arg = obj_of(py, &json!({"item": merged_row(f), "id": id}))?;
    if !machine.call_method1("set", ("type", arg))?.is_truthy()? {
        return Err(err(format!("{} cannot be drawn", f.table.find(id).map(|(_, r)| f.table.type_name(f.row["name"].as_str().unwrap_or(""), r)).unwrap_or_default())));
    }
    remember(py, None, f.row["uid"].as_str().unwrap_or(""), id)
}

/// The sheet's answers for the type list and the item's verbs. True when
/// handled.
pub(crate) fn act(ctx: &Bound<'_, PyAny>, st: &Bound<'_, PyAny>, verb: &str, args: &[String]) -> PyResult<bool> {
    let py = ctx.py();
    let ts = state(st)?;
    let cursor_key: Option<String> = st.call_method1("get", ("cursor",))?.extract().ok();
    let arg = args.first().cloned().unwrap_or_default();
    match verb {
        "typepick" => {
            if let Some(k) = &cursor_key {
                ts.get_item("cursor")?.set_item(k, &arg)?;
                ts.set_item("reveal", false)?;
            }
        }
        "typeplace" => {
            let Some(k) = &cursor_key else { return Ok(true) };
            let Some(f) = find_item(ctx, k)? else { return Ok(true) };
            ts.get_item("cursor")?.set_item(k, &arg)?;
            place(ctx, &f, &arg)?;
            remember(py, Some(st), f.row["uid"].as_str().unwrap_or(""), &arg)?;
            cs(py)?.call_method1("close", (ctx.getattr("win")?,))?;
        }
        "typefilter" => {
            let Some(k) = &cursor_key else { return Ok(true) };
            let text = args.get(1).cloned().unwrap_or_default();
            if arg.is_empty() {
                ts.get_item("field")?.set_item(k, text)?;
            } else {
                let filters = ts.get_item("filters")?;
                let mine = filters.call_method1("setdefault", (k, PyDict::new(py)))?;
                mine.set_item(&arg, text)?;
            }
            ts.set_item("reveal", true)?;
        }
        "typecell" | "typerow" | "typecolset" => {
            let Some(k) = &cursor_key else { return Ok(true) };
            let Some(f) = find_item(ctx, k)?.filter(|f| f.writable) else { return Ok(true) };
            let mut t = Table::from_value(&f.row["types"]).map_err(err)?;
            let a1 = args.get(1).cloned().unwrap_or_default();
            let a2 = args.get(2).cloned().unwrap_or_default();
            match verb {
                "typecell" => {
                    let Some(c) = t.column(&a1).cloned() else { return Ok(true) };
                    if let Some(r) = t.rows.iter_mut().find(|r| r.id == arg) {
                        if a2.trim().is_empty() {
                            r.values.remove(&a1);
                        } else if c.kind.numeric() {
                            r.values.insert(a1, a2.trim().replace(',', ".").parse::<f64>().map(|n| json!(n)).unwrap_or(json!(a2.trim())));
                        } else {
                            r.values.insert(a1, json!(a2.trim()));
                        }
                    }
                }
                "typerow" => edit_row(&mut t, &arg, &a1),
                _ => {
                    if a1.is_empty() {
                        // A header click opens (or closes) the column's settings.
                        let open = ts.get_item("column")?.extract::<String>().ok().as_deref() == Some(arg.as_str());
                        ts.set_item("column", if open { "" } else { arg.as_str() })?;
                        return Ok(true);
                    }
                    edit_column(&mut t, &arg, &a1, &a2).map_err(err)?;
                    if a1 == "key" {
                        ts.set_item("column", &a2)?;
                    }
                }
            }
            write_table(ctx, &f, t)?;
        }
        "typemore" => {
            let all = ts.get_item("all")?.is_truthy()?;
            ts.set_item("all", !all)?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// The highlighted type of the focused item (for the detail's verbs).
fn highlighted(ctx: &Bound<'_, PyAny>, st: &Bound<'_, PyAny>, f: &Found) -> PyResult<Option<String>> {
    let key: Option<String> = st.call_method1("get", ("cursor",))?.extract().ok();
    let ts = state(st)?;
    if let Some(k) = key {
        if let Ok(id) = ts.get_item("cursor")?.get_item(&k).and_then(|v| v.extract::<String>()) {
            return Ok(Some(id));
        }
    }
    // A search lands on its type (the list shows it highlighted).
    let query: String = st.call_method1("get", ("filter", ""))?.extract().unwrap_or_default();
    if !query.trim().is_empty() && !query.starts_with("is:") {
        let name = f.row["name"].as_str().unwrap_or("");
        if let Some(i) = built_types::item_hit(name, &[], Some(&f.table), &query).and_then(|h| h.row) {
            return Ok(Some(f.table.rows[i].id.clone()));
        }
    }
    let last: Option<String> = ts.get_item("last")?.call_method1("get", (f.row["uid"].as_str().unwrap_or(""),))?.extract().ok();
    let _ = ctx;
    let sorted = f.table.sorted();
    Ok(last.or_else(|| sorted.get(sorted.len() / 2).map(|&i| f.table.rows[i].id.clone())))
}

/// The detail's verbs on a typed item.
pub(crate) fn run(ctx: &Bound<'_, PyAny>, st: &Bound<'_, PyAny>, verb: &str, key: &str) -> PyResult<bool> {
    let py = ctx.py();
    // `typeplace|<id>`: the detail's Place names its type.
    let (verb, named) = match verb.split_once('|') {
        Some((v, id)) => (v, Some(id.to_owned())),
        None => (verb, None),
    };
    // Enter or a double-click on the item places its highlighted type.
    let verb = if verb == "apply" { "typeplace" } else { verb };
    if !matches!(verb, "typeplace" | "typedup" | "typecsv" | "typehide" | "typeedit" | "typeimport" | "typenew" | "typerowadd" | "typerowdup" | "typecoladd" | "typedone") {
        return Ok(false);
    }
    let Some(f) = find_item(ctx, key)? else { return Ok(true) };
    let name = f.row["name"].as_str().unwrap_or("").to_owned();
    match verb {
        "typeplace" => {
            if let Some(id) = named.or(highlighted(ctx, st, &f)?) {
                place(ctx, &f, &id)?;
                remember(py, Some(st), f.row["uid"].as_str().unwrap_or(""), &id)?;
                cs(py)?.call_method1("close", (ctx.getattr("win")?,))?;
            }
        }
        "typedup" => {
            let copy = duplicate(&f);
            let id = save(ctx, "mine", "presets", copy["name"].as_str().unwrap_or(""), &copy, copy["uid"].as_str())?;
            flash(ctx, &format!("{} (copy) is in My library: its table can be edited", name))?;
            st.set_item("cursor", format!("type:mine:{id}"))?;
            st.set_item("force_focus", true)?;
        }
        "typecsv" => ask_path(ctx, &f, "export")?,
        "typeimport" => ask_path(ctx, &f, "import")?,
        "typehide" => {
            if let Some(id) = highlighted(ctx, st, &f)? {
                let hidden = f.table.find(&id).is_some_and(|(_, r)| r.hidden);
                set_hidden(ctx, &f, &id, !hidden)?;
                let tn = f.table.find(&id).map(|(_, r)| f.table.type_name(&name, r)).unwrap_or(id.clone());
                flash(ctx, &if hidden { format!("{tn} is back in the pickers") } else { format!("{tn} is hidden in pickers · placed members keep it") })?;
            }
        }
        "typeedit" => {
            state(st)?.set_item("editing", key)?;
        }
        "typenew" => {
            // A typed copy of a generic item, editable in My library.
            let copy = duplicate(&f);
            let id = save(ctx, "mine", "presets", copy["name"].as_str().unwrap_or(""), &copy, copy["uid"].as_str())?;
            let k = format!("type:mine:{id}");
            st.set_item("cursor", &k)?;
            st.set_item("force_focus", true)?;
            state(st)?.set_item("editing", k)?;
        }
        "typedone" => {
            state(st)?.set_item("editing", "")?;
            state(st)?.set_item("column", "")?;
        }
        "typerowadd" | "typerowdup" | "typecoladd" if f.writable => {
            let mut t = Table::from_value(&f.row["types"]).map_err(err)?;
            match verb {
                "typerowadd" => edit_row(&mut t, "add", ""),
                "typerowdup" => {
                    let id = highlighted(ctx, st, &f)?.unwrap_or_default();
                    edit_row(&mut t, "dup", &id)
                }
                _ => {
                    let mut n = t.columns.len() + 1;
                    while t.column(&format!("c{n}")).is_some() {
                        n += 1;
                    }
                    t.columns.push(built_types::Column { key: format!("c{n}"), label: format!("Column {n}"), ..Default::default() });
                    state(st)?.set_item("column", format!("c{n}"))?;
                }
            }
            write_table(ctx, &f, t)?;
        }
        _ => {}
    }
    Ok(true)
}

/// A pack item as a My library item of its own whose rows can be edited:
/// a new uid, the rows' ids kept (they are what placed members name), the
/// pack it came from as provenance.
pub(crate) fn duplicate(f: &Found) -> Value {
    let mut copy = merged_row(f);
    let uid = store::new_id();
    let name = format!("{} (copy)", f.row["name"].as_str().unwrap_or(""));
    copy["copied_from"] = json!({"uid": f.row["uid"], "pack": f.row["source"]["name"], "rev": f.row["rev"]});
    copy["uid"] = json!(uid);
    copy["name"] = json!(name);
    copy["rev"] = json!(1);
    if let Some(m) = copy.as_object_mut() {
        m.remove("source");
    }
    copy
}

/// Save without the drawer (an item, an addition).
fn save(ctx: &Bound<'_, PyAny>, dest: &str, kind: &str, name: &str, data: &Value, id: Option<&str>) -> PyResult<String> {
    let py = ctx.py();
    let id = id.map(str::to_lowercase).filter(|i| store::valid_id(i)).unwrap_or_else(store::new_id);
    let e = store::Entry::new(kind, &id, name, data.clone());
    destinations::save(py, &ctx.getattr("win")?, dest, e, None, Vec::new())?;
    Ok(id)
}

/// The additions entry of an item at a destination (created when missing).
fn additions_at(ctx: &Bound<'_, PyAny>, dest: &str, item: &str) -> PyResult<Value> {
    let py = ctx.py();
    let scene = ctx.getattr_opt("scene")?.filter(|s| !s.is_none() && s.hasattr("_root").unwrap_or(false));
    Ok(destinations::entries(py, scene.as_ref(), &["types"])?
        .into_iter()
        .find(|l| l.dest.key == dest && l.entry.id == item.to_lowercase())
        .map(|l| l.entry.data)
        .unwrap_or_else(|| json!({"item": item, "rows": [], "hidden": []})))
}

fn set_hidden(ctx: &Bound<'_, PyAny>, f: &Found, id: &str, hide: bool) -> PyResult<()> {
    let item = f.row["uid"].as_str().unwrap_or("").to_owned();
    let dest = if f.writable { f.source.clone() } else { "mine".into() };
    let mut data = additions_at(ctx, &dest, &item)?;
    let mut hidden: Vec<String> = data["hidden"].as_array().into_iter().flatten().filter_map(|h| h.as_str().map(String::from)).filter(|h| h != id).collect();
    if hide {
        hidden.push(id.to_owned());
    }
    data["hidden"] = json!(hidden);
    save(ctx, &dest, "types", &format!("{} types", f.row["name"].as_str().unwrap_or("")), &data, Some(&item.to_lowercase()))?;
    Ok(())
}

/// Save a type beside an item's rows at a destination (Save as type…).
/// Returns the new type's id.
pub(crate) fn add_type(ctx: &Bound<'_, PyAny>, f: &Found, dest: &str, mut row: TypeRow) -> PyResult<String> {
    let item = f.row["uid"].as_str().unwrap_or("").to_owned();
    let mut probe = f.table.clone();
    if row.id.is_empty() {
        row.id = probe.make_id(&row);
    }
    let label = probe.key_label(&row);
    if probe.rows.iter().any(|r| built_types::norm(&probe.key_label(r)) == built_types::norm(&label)) {
        return Err(err(format!("{} {label} already exists", f.row["name"].as_str().unwrap_or(""))));
    }
    probe.rows.push(row.clone());
    if let Some(p) = probe.validate().into_iter().find(|p| p.row == Some(probe.rows.len() - 1)) {
        return Err(err(p.message));
    }
    row.origin = String::new();
    if f.writable && dest == f.source {
        // A user's own item: the row goes into its table.
        let mut data = merged_row(f);
        let mut t = Table::from_value(&f.row["types"]).map_err(err)?;
        t.rows.push(row.clone());
        data["types"] = t.to_value();
        data["rev"] = json!(f.row["rev"].as_u64().unwrap_or(1) + 1);
        save(ctx, dest, "presets", f.row["name"].as_str().unwrap_or(""), &data, Some(&item))?;
    } else {
        let mut data = additions_at(ctx, dest, &item)?;
        data["rows"].as_array_mut().unwrap().push(json!(row));
        save(ctx, dest, "types", &format!("{} types", f.row["name"].as_str().unwrap_or("")), &data, Some(&item.to_lowercase()))?;
    }
    Ok(row.id)
}

/// Export CSV… / Import CSV…: a path field (no file picker), then the
/// import's preview with every problem named.
fn ask_path(ctx: &Bound<'_, PyAny>, f: &Found, what: &str) -> PyResult<()> {
    let py = ctx.py();
    let key = format!("type:{}:{}", f.source, f.row["uid"].as_str().unwrap_or(""));
    let c = ctx.clone().unbind();
    let what2 = what.to_owned();
    let done = func(py, move |py, args| {
        let path = args.get_item(0)?;
        if path.is_none() {
            return Ok(none(py));
        }
        let path: String = path.extract()?;
        let ctx = c.bind(py);
        let Some(f) = find_item(ctx, &key)? else { return Ok(none(py)) };
        let r = if what2 == "export" { export_csv(&f, &path).map(|n| format!("Exported {n} types to {path}")) } else { import_csv(ctx, &f, &path, false) };
        match r {
            Ok(text) => flash(ctx, &text)?,
            Err(e) => flash(ctx, &e.value(py).str()?.to_string())?,
        }
        Ok(none(py))
    })?;
    let (title, prompt) = if what == "export" { ("Export CSV", "CSV file to write") } else { ("Import CSV", "CSV file to read") };
    py.import("built_render.chrome_forms")?
        .getattr("ask_text")?
        .call((ctx.getattr("win")?, title, prompt), Some(&[("done", done)].into_py_dict(py)?))?;
    Ok(())
}

pub(crate) fn export_csv(f: &Found, path: &str) -> PyResult<usize> {
    std::fs::write(path, f.table.to_csv()).map_err(|e| err(format!("{path}: {e}")))?;
    Ok(f.table.rows.len())
}

/// Read a CSV into a writable item's table: ready rows are added (or
/// replace the table), every problem is named; nothing is written when no
/// row is ready.
pub(crate) fn import_csv(ctx: &Bound<'_, PyAny>, f: &Found, path: &str, replace: bool) -> PyResult<String> {
    if !f.writable {
        return Err(err("A pack table is read-only: Duplicate to edit makes a copy you can import into"));
    }
    let text = std::fs::read_to_string(path).map_err(|e| err(format!("{path}: {e}")))?;
    let own = Table::from_value(&f.row["types"]).map_err(err)?;
    let imp = own.import_csv(&text, replace);
    let mut words = imp.summary();
    if !imp.problems.is_empty() {
        let list: Vec<&str> = imp.problems.iter().map(|p| p.message.as_str()).collect();
        words.push_str(&format!(" · {}", list.join(" · ")));
    }
    if imp.ready == 0 {
        return Err(err(words));
    }
    let mut t = own;
    t.merge(&imp, replace);
    let mut data = merged_row(f);
    data["types"] = t.to_value();
    data["rev"] = json!(f.row["rev"].as_u64().unwrap_or(1) + 1);
    save(ctx, &f.source, "presets", f.row["name"].as_str().unwrap_or(""), &data, f.row["uid"].as_str())?;
    Ok(words)
}

/// A row added (empty key), duplicated (" 2" after its key) or deleted.
fn edit_row(t: &mut Table, op: &str, id: &str) {
    match op {
        "del" => t.rows.retain(|r| r.id != id),
        "dup" | "add" => {
            let mut row = if op == "dup" { t.find(id).map(|(_, r)| r.clone()).unwrap_or_default() } else { TypeRow::default() };
            row.origin.clear();
            row.aliases.clear();
            if let Some(c) = t.picks().first().map(|c| c.key.clone()) {
                let v = row.values.get(&c).map(built_types::show).unwrap_or_default();
                row.values.insert(c, json!(if op == "dup" { format!("{v} copy") } else { "new".into() }));
            }
            row.id = t.make_id(&row);
            t.rows.push(row);
        }
        _ => {}
    }
}

/// A column setting changed (D2): key (renames its values), label, unit,
/// kind, pick, drives; or the column deleted.
fn edit_column(t: &mut Table, key: &str, field: &str, value: &str) -> Result<(), String> {
    if field == "delete" {
        t.columns.retain(|c| c.key != key);
        for r in &mut t.rows {
            r.values.remove(key);
        }
        return Ok(());
    }
    if field == "key" && (value.trim().is_empty() || t.column(value.trim()).is_some()) {
        return Err(format!("“{value}” is not a new column key"));
    }
    let next_pick = t.columns.iter().map(|c| c.pick).max().unwrap_or(0) + 1;
    let Some(c) = t.columns.iter_mut().find(|c| c.key == key) else { return Ok(()) };
    match field {
        "key" => {
            let new = value.trim().to_owned();
            c.key = new.clone();
            for r in &mut t.rows {
                if let Some(v) = r.values.remove(key) {
                    r.values.insert(new.clone(), v);
                }
            }
        }
        "label" => c.label = value.to_owned(),
        "unit" => c.unit = value.to_owned(),
        "kind" => c.kind = built_types::Kind::parse(value).ok_or("Unknown kind")?,
        "pick" => c.pick = if value == "1" { next_pick } else { 0 },
        "drives" => c.drives = value.to_owned(),
        "choices" => c.choices = value.split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect(),
        _ => {}
    }
    Ok(())
}

/// A writable item's table saved where it lives (a new revision).
fn write_table(ctx: &Bound<'_, PyAny>, f: &Found, t: Table) -> PyResult<()> {
    let mut data = f.row.clone();
    // The item's own rows only: additions stay in their own entries.
    let mut t = t;
    t.rows.retain(|r| r.origin.is_empty());
    data["types"] = t.to_value();
    data["rev"] = json!(f.row["rev"].as_u64().unwrap_or(1) + 1);
    save(ctx, &f.source, "presets", f.row["name"].as_str().unwrap_or(""), &data, f.row["uid"].as_str())?;
    Ok(())
}

/// Scripts and tests: the typed items as the Library lists them.
#[pyfunction]
fn type_items<'py>(win: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let py = win.py();
    let ctx = ctx_of(py, win, &win.getattr("view")?)?;
    obj_of(py, &json!(library_items(py, &ctx)?))
}

/// Scripts and tests: Save as type at a destination; the new type's id.
#[pyfunction]
fn save_type(win: &Bound<'_, PyAny>, item: &str, destination: &str, row: &Bound<'_, PyAny>) -> PyResult<String> {
    let py = win.py();
    let ctx = ctx_of(py, win, &win.getattr("view")?)?;
    let f = find_item(&ctx, item)?.ok_or_else(|| err("Unknown item"))?;
    let row: TypeRow = serde_json::from_value(val(py, row)?).map_err(|e| err(e.to_string()))?;
    add_type(&ctx, &f, destination, row)
}

/// Scripts and tests: CSV into a writable item (`replace` the table or add).
#[pyfunction]
#[pyo3(signature = (win, item, path, replace=false))]
fn type_import_csv(win: &Bound<'_, PyAny>, item: &str, path: &str, replace: bool) -> PyResult<String> {
    let py = win.py();
    let ctx = ctx_of(py, win, &win.getattr("view")?)?;
    let f = find_item(&ctx, item)?.ok_or_else(|| err("Unknown item"))?;
    import_csv(&ctx, &f, path, replace)
}

pub(super) fn register(sub: &Bound<'_, PyModule>) -> PyResult<()> {
    sub.add_function(wrap_pyfunction!(type_items, sub)?)?;
    sub.add_function(wrap_pyfunction!(save_type, sub)?)?;
    sub.add_function(wrap_pyfunction!(type_import_csv, sub)?)
}

// ---- the selection: the inspector's Type section -----------------------------------------

/// One selected member's type: (owner uid, item index in `found`, type id,
/// its profile params).
struct Member {
    owner: String,
    item: usize,
    id: String,
    params: std::collections::BTreeMap<String, f64>,
    type_ref: Option<built_types::TypeRef>,
}

/// The inspector's Type section for the selected members (board B1, B3,
/// C1): which item and types they are, the values with their spread, Custom.
/// None when no selected member has a type (or an older catalogue size a
/// Library item names).
pub(crate) fn selection<'py>(scene: &Bound<'py, PyAny>, groups: &[Bound<'py, PyAny>]) -> PyResult<Bound<'py, PyAny>> {
    let py = scene.py();
    let none = Ok(py.None().into_bound(py));
    if groups.is_empty() || groups.len() > 2000 {
        return none;
    }
    let proto = py.import("built_core.command_protocol")?;
    let mut rows = Vec::new();
    for g in groups {
        let uid = g.getattr("uid")?;
        let row = proto.call_method1("live_sweep", (scene, &uid))?;
        if row.is_none() {
            return none;
        }
        let profile = val(py, &row.get_item("profile")?)?;
        rows.push((uid.extract::<String>()?, profile, row.get_item("uid")?.extract::<String>()?));
    }
    let ctx = py.import("types")?.getattr("SimpleNamespace")?.call0()?;
    ctx.setattr("scene", scene)?;
    let items = found(&ctx)?;
    let mut members = Vec::new();
    for (owner, profile, _) in &rows {
        let params: std::collections::BTreeMap<String, f64> = serde_json::from_value(profile["params"].clone()).unwrap_or_default();
        let r: Option<built_types::TypeRef> = serde_json::from_value(profile["type"].clone()).ok();
        let hit = match &r {
            Some(r) => items.iter().position(|f| f.row["uid"] == r.item.as_str()).map(|i| (i, r.id.clone())),
            None => {
                let key = profile["library"].as_str().unwrap_or("");
                let name = profile["catalogue"]["name"].as_str().unwrap_or("");
                items.iter().enumerate().find_map(|(i, f)| f.table.find_legacy(f.row["name"].as_str().unwrap_or(""), key, name).map(|(_, row)| (i, row.id.clone())))
            }
        };
        let Some((item, id)) = hit else { return none };
        members.push(Member { owner: owner.clone(), item, id, params, type_ref: r });
    }
    let first = members[0].item;
    let one_item = members.iter().all(|m| m.item == first);
    let f = &items[first];
    let item_name = f.row["name"].as_str().unwrap_or("").to_owned();
    let mut ids: Vec<String> = Vec::new();
    for m in &members {
        if !ids.contains(&m.id) {
            ids.push(m.id.clone());
        }
    }
    let label_of = |f: &Found, id: &str| f.table.find(id).map(|(_, r)| f.table.key_label(r)).unwrap_or_else(|| id.to_owned());
    let custom = members.iter().filter(|m| m.type_ref.as_ref().is_some_and(|r| r.custom(&m.params))).count();
    let shown = if !one_item {
        format!("{} items", members.iter().map(|m| m.item).collect::<std::collections::BTreeSet<_>>().len())
    } else if ids.len() == 1 {
        let l = label_of(f, &ids[0]);
        if custom > 0 && members.len() == 1 { format!("from {l}") } else { l }
    } else if ids.len() <= 3 {
        format!("Mixed · {}", ids.iter().map(|i| label_of(f, i)).collect::<Vec<_>>().join(", "))
    } else {
        format!("Mixed · {} types", ids.len())
    };
    let counts: Vec<Value> = ids.iter().map(|i| json!([i, label_of(f, i), members.iter().filter(|m| &m.id == i).count()])).collect();
    // The values, with their spread over the selection: driven ones from
    // each member's own parameters, data as listed.
    let mut values = Vec::new();
    if one_item {
        for c in f.table.columns.iter().filter(|c| c.pick == 0 && !c.more) {
            let mut seen: Vec<String> = Vec::new();
            let mut listed: Vec<String> = Vec::new();
            for m in &members {
                let listed_v = f.table.find(&m.id).and_then(|(_, r)| r.values.get(&c.key).cloned());
                let now = if c.drives.is_empty() { listed_v.clone() } else { m.params.get(&c.drives).map(|v| json!(v)).or(listed_v.clone()) };
                let s = now.as_ref().map(built_types::show).unwrap_or_default();
                if !seen.contains(&s) {
                    seen.push(s);
                }
                let l = listed_v.as_ref().map(built_types::show).unwrap_or_default();
                if !listed.contains(&l) {
                    listed.push(l);
                }
            }
            let edited = members.len() == 1 && seen != listed;
            values.push(json!({"key": c.key, "label": c.shown(), "unit": c.unit, "value": seen.join(" · "), "listed": listed.join(" · "),
                               "driven": !c.drives.is_empty(), "param": c.drives, "computed": c.computed, "edited": edited, "mixed": seen.len() > 1}));
        }
    }
    let one = &members[0];
    let suggested = one.type_ref.as_ref().map(|r| r.suggested_key(&one.params)).unwrap_or_default();
    Ok(obj_of(py, &json!({
        "owners": members.iter().map(|m| &m.owner).collect::<Vec<_>>(),
        "one_item": one_item, "item_key": format!("type:{}:{}", f.source, f.row["uid"].as_str().unwrap_or("")),
        "item_uid": f.row["uid"], "item_name": item_name, "shown": shown, "ids": ids, "counts": counts,
        "custom": custom, "values": values, "suggested": suggested, "legacy": members.iter().any(|m| m.type_ref.is_none()),
        "table": if one_item { f.table.to_value() } else { Value::Null },
        "siblings": items.iter().filter(|o| o.row["source"]["name"] == f.row["source"]["name"] && o.row["provenance"]["group"] == f.row["provenance"]["group"])
            .map(|o| json!([format!("type:{}:{}", o.source, o.row["uid"].as_str().unwrap_or("")), o.row["name"]])).collect::<Vec<_>>(),
        "writable_dests": Value::Null,
    }))?)
}

/// The inspector's answers: swap (one or many, keep edits or not), revert,
/// select the same type or item, save as type.
pub(crate) fn inspector_action(win: &Bound<'_, PyAny>, verb: &str, v: &Bound<'_, PyAny>) -> PyResult<()> {
    let py = win.py();
    let vp = win.getattr("viewport")?;
    let scene = vp.getattr("scene")?;
    let history = vp.getattr("history")?;
    let proto = py.import("built_core.command_protocol")?;
    let ctx = ctx_of(py, win, &win.getattr("view")?)?;
    let v = val(py, v)?;
    let owners: Vec<String> = serde_json::from_value(v["owners"].clone()).unwrap_or_default();
    match verb {
        "swap" => {
            let key = v["item"].as_str().unwrap_or("");
            let f = find_item(&ctx, key)?.ok_or_else(|| err("The type's item is not in the Library"))?;
            let id = v["id"].as_str().unwrap_or("");
            let before = junction_states(py, &scene)?;
            proto.call_method1("type_swap", (&history, owners.clone(), obj_of(py, &merged_row(&f))?, id, v["keep"] == true))?;
            vp.call_method0("notify_scene_changed")?;
            remember(py, None, f.row["uid"].as_str().unwrap_or(""), id)?;
            let after = junction_states(py, &scene)?;
            let outside = after.iter().filter(|(k, s)| s.as_str() == "outside" && before.get(*k).is_none_or(|b| b != "outside")).count();
            let name = f.table.find(id).map(|(_, r)| f.table.type_name(f.row["name"].as_str().unwrap_or(""), r)).unwrap_or_default();
            let n = owners.len();
            let mut text = format!("{} → {name}", if n == 1 { "1 member".to_owned() } else { format!("{n} members") });
            if outside > 0 {
                text.push_str(&format!(" · {outside} junction{} outside {} detail", if outside == 1 { "" } else { "s" }, if outside == 1 { "its" } else { "their" }));
            }
            vp.call_method1("flash_status", (text,))?;
        }
        "edit" => {
            // One type value edited on a member: its parameter, the type kept
            // (the member reads Custom · from 200).
            let param = v["param"].as_str().unwrap_or("");
            let value = v["value"].as_f64().ok_or_else(|| err("Expected a number"))?;
            let mut rows = Vec::new();
            for o in &owners {
                let row = proto.call_method1("live_sweep", (&scene, o))?;
                if row.is_none() {
                    continue;
                }
                let mut r = val(py, &row)?;
                r["profile"]["params"][param] = json!(value);
                for k in ["cut_rows", "parent_frame", "profile_name", "resolved_points", "owner_frame"] {
                    if let Some(m) = r.as_object_mut() {
                        m.remove(k);
                    }
                }
                rows.push(r);
            }
            let kw = PyDict::new(py);
            kw.set_item("row", obj_of(py, &json!(rows))?)?;
            proto.getattr("run")?.call((&history, "live_set"), Some(&kw))?;
            vp.call_method0("notify_scene_changed")?;
        }
        "retarget" => {
            // The item part: HEA → HEB keeps the size when HEB has it.
            let key = v["item"].as_str().unwrap_or("");
            let f = find_item(&ctx, key)?.ok_or_else(|| err("The item is not in the Library"))?;
            let want = built_types::norm(v["label"].as_str().unwrap_or(""));
            let sorted = f.table.sorted();
            let id = f.table.rows.iter().find(|r| built_types::norm(&f.table.key_label(r)) == want).map(|r| r.id.clone())
                .or_else(|| sorted.get(sorted.len() / 2).map(|&i| f.table.rows[i].id.clone()))
                .ok_or_else(|| err("The item has no types"))?;
            proto.call_method1("type_swap", (&history, owners.clone(), obj_of(py, &merged_row(&f))?, &id, false))?;
            vp.call_method0("notify_scene_changed")?;
        }
        "library" => {
            // Open the Library on the item (Profiles).
            open_library(py, win, Some("profiles".into()), None, Some("s:all".into()), None)?;
            if let Some(view) = opt(win, "_doc").and_then(|d| opt(&d, "stand_in")) {
                let st = _state(&view)?;
                st.set_item("cursor", v["item"].as_str().unwrap_or(""))?;
                st.set_item("force_focus", true)?;
            }
        }
        "revert" => {
            proto.call_method1("type_revert", (&history, owners))?;
            vp.call_method0("notify_scene_changed")?;
        }
        "select" => {
            // Select every member of the same type (or of the same item).
            let want_item = v["item_uid"].as_str().unwrap_or("").to_owned();
            let want: Vec<String> = serde_json::from_value(v["ids"].clone()).unwrap_or_default();
            let same_item = v["same"] == "item";
            let rows = val(py, &proto.call_method1("live_rows", (&scene,))?)?;
            let mut uids = Vec::new();
            for r in rows.as_array().into_iter().flatten().filter(|r| r["kind"] == "sweep") {
                let t = &r["profile"]["type"];
                if t["item"] == want_item.as_str() && (same_item || want.iter().any(|w| t["id"] == w.as_str())) {
                    if let Some(o) = r["owner"].as_str() {
                        uids.push(o.to_owned());
                    }
                }
            }
            let by_uid = scene.call_method0("groups_by_uid")?;
            let picked = PyList::empty(py);
            for u in &uids {
                let g = by_uid.call_method1("get", (u,))?;
                if !g.is_none() {
                    picked.append(g)?;
                }
            }
            scene.setattr("selection", picked)?;
            vp.call_method0("notify_scene_changed")?;
            vp.call_method1("flash_status", (format!("{} selected", uids.len()),))?;
        }
        "save" => {
            // Save as type…: {owners, item, key, aliases, dest, use: "this" | "all"}.
            let key = v["item"].as_str().unwrap_or("");
            let f = find_item(&ctx, key)?.ok_or_else(|| err("The type's item is not in the Library"))?;
            let owner = owners.first().cloned().unwrap_or_default();
            let row = proto.call_method1("live_sweep", (&scene, &owner))?;
            let profile = val(py, &row.get_item("profile")?)?;
            let params: std::collections::BTreeMap<String, f64> = serde_json::from_value(profile["params"].clone()).unwrap_or_default();
            let from: Option<built_types::TypeRef> = serde_json::from_value(profile["type"].clone()).ok();
            let mut t = TypeRow::default();
            if let Some(r) = &from {
                t.values = r.effective(&params);
            }
            // The pick key is what was typed ("200 tf12"); other pick keys keep theirs.
            let picks = f.table.picks();
            if let Some(c) = picks.first() {
                t.values.insert(c.key.clone(), json!(v["key"].as_str().unwrap_or("").trim()));
            }
            for c in f.table.columns.iter().filter(|c| c.computed) {
                t.values.remove(&c.key);
            }
            t.aliases = v["aliases"].as_str().unwrap_or("").split([',', ';']).map(str::trim).filter(|a| !a.is_empty()).map(String::from).collect();
            let dest = v["dest"].as_str().unwrap_or("mine");
            let id = add_type(&ctx, &f, dest, t)?;
            let f = find_item(&ctx, key)?.ok_or_else(|| err("The type's item is not in the Library"))?;
            let mut targets = vec![owner];
            if v["use"] == "all" {
                if let Some(r) = &from {
                    let rows = val(py, &proto.call_method1("live_rows", (&scene,))?)?;
                    for r2 in rows.as_array().into_iter().flatten().filter(|x| x["kind"] == "sweep") {
                        if r2["profile"]["type"]["item"] == r.item.as_str() && r2["profile"]["type"]["id"] == r.id.as_str() {
                            if let Some(o) = r2["owner"].as_str().filter(|o| !targets.iter().any(|t| t == o)) {
                                targets.push(o.to_owned());
                            }
                        }
                    }
                }
            }
            proto.call_method1("type_swap", (&history, targets.clone(), obj_of(py, &merged_row(&f))?, &id, false))?;
            vp.call_method0("notify_scene_changed")?;
            let name = f.table.find(&id).map(|(_, r)| f.table.type_name(f.row["name"].as_str().unwrap_or(""), r)).unwrap_or_default();
            vp.call_method1("flash_status", (format!("{name} saved in {} · {} member{} use it", super::destinations::all(py, Some(&scene))?.into_iter().find(|d| d.key == dest).map(|d| d.label).unwrap_or_default(), targets.len(), if targets.len() == 1 { "" } else { "s" }),))?;
        }
        _ => {}
    }
    Ok(())
}

/// Every junction's state (to say which ones a swap pushed outside).
fn junction_states(py: Python<'_>, scene: &Bound<'_, PyAny>) -> PyResult<HashMap<String, String>> {
    let rows = val(py, &py.import("built_core.command_protocol")?.call_method1("live_rows", (scene,))?)?;
    Ok(rows
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["kind"] == "junction")
        .filter_map(|r| Some((r["uid"].as_str()?.to_owned(), r["state"].as_str().unwrap_or("ok").to_owned())))
        .collect())
}
