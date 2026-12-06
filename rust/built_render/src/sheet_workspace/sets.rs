//! Sheet sets in the Sheets workspace (docs/documentation.md §1.3, §6;
//! slice G1): the dock's Sheet set buttons (Generate set…, Update), the
//! sheet inspector's Update set, and the Library's Use on a set recipe.
//! Each runs `sheet_set_generate` / `sheet_set_update` (one undo step) and
//! says what it did; the drawers with ghost pages are U2.
use super::Obj;
use crate::library_host::destinations;
use pyo3::prelude::*;
use pyo3::types::PyDict;
use serde_json::{json, Value};

fn tr(py: Python<'_>, text: &str) -> PyResult<String> {
    py.import("built_core.i18n")?.call_method1("tr", (text,))?.extract()
}

fn scene<'p>(ws: &Obj<'p>) -> PyResult<Obj<'p>> {
    ws.getattr("composer")?.call_method0("_scene")
}

fn history<'p>(ws: &Obj<'p>) -> PyResult<Obj<'p>> {
    ws.getattr("composer")?.getattr("_window")?.getattr("viewport")?.getattr("history")
}

fn win<'p>(ws: &Obj<'p>) -> PyResult<Obj<'p>> {
    let w = ws.getattr("composer")?.getattr("_window")?;
    Ok(w.getattr("_host_window").unwrap_or(w))
}

fn notify(ws: &Obj<'_>, tone: &str, text: &str) -> PyResult<()> {
    let w = win(ws)?;
    if w.hasattr("notify")? {
        w.call_method1("notify", (tone, text))?;
    } else {
        ws.call_method1("flash", (text, 5000))?;
    }
    Ok(())
}

fn to_py<'p>(py: Python<'p>, v: &Value) -> PyResult<Obj<'p>> {
    py.import("json")?.call_method1("loads", (v.to_string(),))
}

/// The model's sets: (key, name).
fn sets(scene: &Obj<'_>) -> PyResult<Vec<(String, String)>> {
    let mut out = Vec::new();
    for s in scene.py().import("built_core")?.call_method1("sheet_sets", (scene,))?.try_iter()? {
        let s = s?;
        out.push((s.get_item("key")?.extract()?, s.get_item("name")?.extract()?));
    }
    Ok(out)
}

/// The set the sheet in front belongs to, else the model's only one.
fn current_set(ws: &Obj<'_>) -> PyResult<Option<(String, String)>> {
    let all = sets(&scene(ws)?)?;
    let sheet = ws.getattr("composer")?.getattr("comp")?;
    if !sheet.is_none() {
        let key: String = sheet.getattr("set")?.extract()?;
        if let Some(s) = all.iter().find(|(k, _)| *k == key) {
            return Ok(Some(s.clone()));
        }
    }
    Ok(if all.len() == 1 { all.into_iter().next() } else { None })
}

/// The sheet record's words: the set's name and what made the page.
pub(super) fn record_words(ws: &Obj<'_>, sheet: &Obj<'_>) -> PyResult<(String, String)> {
    ws.py().import("built_core")?.call_method1("sheet_made_by_words", (scene(ws)?, sheet))?.extract()
}

/// The page points of `sheet`'s lost annotation ends (red marks on the
/// paper), made again only when the model or the sheet changed.
pub(super) fn lost_marks(ws: &Obj<'_>, sheet: &Obj<'_>, scene: &Obj<'_>) -> PyResult<Vec<(f64, f64)>> {
    let py = ws.py();
    if sheet.is_none() {
        return Ok(Vec::new());
    }
    let core = py.import("built_core")?;
    let sig = (scene.getattr("version")?, sheet.getattr("_doc_key")?, sheet.call_method0("all_items")?.len()?,
               core.call_method0("sheet_lost_generation")?).into_pyobject(py)?;
    if let Some(c) = ws.getattr_opt("_lost_marks")?.filter(|c| !c.is_none()) {
        if c.get_item(0)?.eq(&sig)? {
            return c.get_item(1)?.extract();
        }
    }
    let marks: Vec<(f64, f64)> = core.call_method1("sheet_lost_marks", (scene, sheet))?.extract()?;
    ws.setattr("_lost_marks", (sig, marks.clone()))?;
    Ok(marks)
}

/// The dock's Sheet set buttons: (id, label, enabled).
pub(super) fn rows(ws: &Obj<'_>) -> PyResult<Vec<(String, String, bool)>> {
    let py = ws.py();
    let mut out = Vec::new();
    if let Some((key, name)) = current_set(ws)? {
        out.push((format!("update\x1f{key}"), tr(py, "Update {name}")?.replace("{name}", &name), true));
        out.push(("generate".to_owned(), tr(py, "New set…")?, true));
    } else {
        out.push(("generate".to_owned(), tr(py, "Generate set…")?, true));
    }
    Ok(out)
}

/// Every Library entry `data` (a recipe) names, from any destination
/// (the model's first), as entries the command keeps in the model.
fn named_entries(py: Python<'_>, scene: &Obj<'_>, data: &Value) -> PyResult<Value> {
    let mut wanted: Vec<(String, String)> = Vec::new();
    for r in data["rules"].as_array().into_iter().flatten() {
        if let Some(t) = r["template"].as_str().filter(|t| !t.is_empty()) {
            wanted.push(("scenes".into(), t.into()));
        }
        for i in r["for_each"]["items"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            wanted.push(("schedules".into(), i.into()));
        }
    }
    if let Some(b) = data["title_block"].as_str().filter(|b| !b.is_empty()) {
        wanted.push(("title_blocks".into(), b.into()));
    }
    let mut out = Vec::new();
    if wanted.is_empty() {
        return Ok(json!(out));
    }
    for l in destinations::entries(py, Some(scene), &["scenes", "schedules", "title_blocks"])? {
        if wanted.iter().any(|(k, id)| *k == l.entry.kind && *id == l.entry.id) && !out.iter().any(|e: &Value| e["id"] == l.entry.id.as_str() && e["kind"] == l.entry.kind.as_str()) {
            out.push(serde_json::to_value(&l.entry).unwrap_or(Value::Null));
        }
    }
    Ok(json!(out))
}

/// Say what a run did, and show its first new page.
fn report(ws: &Obj<'_>, reply: &Obj<'_>, name: &str) -> PyResult<()> {
    let py = ws.py();
    if !reply.get_item("ok")?.is_truthy()? {
        let why = reply.get_item("rejected")?;
        let why = if why.is_none() { reply.get_item("error")?.str()?.to_string() } else { why.str()?.to_string() };
        return notify(ws, "warn", &format!("{}: {why}", tr(py, "The sheet set was not made")?));
    }
    let made: usize = reply.get_item("made")?.extract()?;
    let updated: Vec<String> = reply.get_item("updated")?.extract()?;
    let waiting: Vec<String> = reply.get_item("waiting")?.extract()?;
    let left: Vec<String> = reply.get_item("left_out_words")?.extract()?;
    let mut words = Vec::new();
    if made > 0 {
        words.push(tr(py, if made == 1 { "1 page made" } else { "{n} pages made" })?.replace("{n}", &made.to_string()));
    }
    if !updated.is_empty() {
        words.push(tr(py, "{numbers} brought up to date")?.replace("{numbers}", &updated.join(", ")));
    }
    if !left.is_empty() {
        words.push(tr(py, "{pages}: deleted by hand, left out from now on")?.replace("{pages}", &left.join(", ")));
    }
    if !waiting.is_empty() {
        words.push(tr(py, "{numbers} issued: they wait for their next revision")?.replace("{numbers}", &waiting.join(", ")));
    }
    if words.is_empty() {
        words.push(tr(py, "every page is up to date")?);
    }
    let notes: Vec<String> = reply.get_item("notes")?.extract()?;
    let mut text = format!("{name}: {}", words.join(" · "));
    if let Some(n) = notes.first() {
        text = format!("{text}. {n}");
    }
    notify(ws, if made > 0 || !updated.is_empty() { "success" } else { "info" }, &text)?;
    // The first new page in front.
    let new: Vec<String> = reply.get_item("sheets")?.extract()?;
    if let Some(uid) = new.first() {
        let sheets = scene(ws)?.getattr("compositions")?;
        for (i, s) in sheets.try_iter()?.enumerate() {
            if s?.getattr("uid")?.extract::<String>()? == *uid {
                ws.getattr("composer")?.call_method1("show_sheet", (i as isize,))?;
                break;
            }
        }
    }
    ws.setattr("_page", py.None())?;
    ws.call_method0("sheet_changed")?;
    if !new.is_empty() {
        // The new page whole in the window once the Library it may come
        // from has closed and the dock has slid back in.
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
        ws.setattr("_fit_soon", now + 0.7)?;
    }
    Ok(())
}

/// Generate a set from recipe `data` (the plain one when None).
pub(super) fn generate(ws: &Obj<'_>, entry: Option<&Value>) -> PyResult<()> {
    let py = ws.py();
    let scene = scene(ws)?;
    let core = py.import("built_core")?;
    let recipe = match entry {
        Some(e) => e.clone(),
        None => {
            let plain: String = core.call_method0("set_recipe_plain")?.extract()?;
            let mut data: Value = serde_json::from_str(&plain).unwrap_or_default();
            // Its words in the reader's language (literals, so the
            // translation sources list them).
            data["name"] = json!(tr(py, "Drawing set")?);
            for r in data["rules"].as_array_mut().into_iter().flatten() {
                let (name, title) = match r["key"].as_str().unwrap_or("") {
                    "plans" => (tr(py, "Plans")?, tr(py, "{storey} plan")?),
                    "elevations" => (tr(py, "Elevations")?, "{facade}".to_owned()),
                    _ => (tr(py, "Sections")?, tr(py, "Section {plane}")?),
                };
                r["name"] = json!(name);
                r["title"] = json!(title);
            }
            data
        }
    };
    let data = if recipe["data"].is_object() { recipe["data"].clone() } else { recipe.clone() };
    let name = recipe["name"].as_str().or(data["name"].as_str()).unwrap_or("Sheet set").to_owned();
    let kw = PyDict::new(py);
    kw.set_item("recipe", to_py(py, &recipe)?)?;
    kw.set_item("entries", to_py(py, &named_entries(py, &scene, &data)?)?)?;
    let reply = py.import("built_core.command_protocol")?.getattr("run")?.call((history(ws)?, "sheet_set_generate"), Some(&kw))?;
    report(ws, &reply, &name)
}

/// Run set `key` again.
pub(super) fn update(ws: &Obj<'_>, key: &str) -> PyResult<()> {
    let py = ws.py();
    let name = sets(&scene(ws)?)?.into_iter().find(|(k, _)| k == key).map(|(_, n)| n).unwrap_or_default();
    let kw = PyDict::new(py);
    kw.set_item("set", key)?;
    let reply = py.import("built_core.command_protocol")?.getattr("run")?.call((history(ws)?, "sheet_set_update"), Some(&kw))?;
    report(ws, &reply, &name)
}

/// The dock's and the inspector's set actions: `generate`, `update\x1f<key>`
/// (empty key: the sheet in front's set).
pub(super) fn action(ws: &Obj<'_>, rest: &str) -> PyResult<()> {
    let py = ws.py();
    let (verb, arg) = rest.split_once('\x1f').unwrap_or((rest, ""));
    match verb {
        "update" => {
            let key = if arg.is_empty() { current_set(ws)?.map(|s| s.0).unwrap_or_default() } else { arg.to_owned() };
            if key.is_empty() {
                return notify(ws, "info", &tr(py, "This sheet is in no set: Generate set… makes one")?);
            }
            update(ws, &key)
        }
        _ => {
            // A recipe from the Library when it holds any; else the plain one.
            let recipes = destinations::entries(py, Some(&scene(ws)?), &["recipes"])?;
            if recipes.is_empty() {
                generate(ws, None)
            } else {
                let w = win(ws)?;
                py.import("built_render")?.getattr("wgpu_library")?.call_method1("open_library", (&w, "recipes"))?;
                notify(ws, "info", &tr(py, "Choose a set recipe: Generate set makes its pages")?)
            }
        }
    }
}

/// The Library's Use on a set recipe: Generate set from it, in the Sheets
/// workspace (opened when it is not).
pub(crate) fn generate_from_library(win: &Obj<'_>, entry: &Value) -> PyResult<()> {
    let py = win.py();
    let find = || -> PyResult<Obj<'_>> {
        Ok(match win.getattr_opt("view")?.filter(|v| !v.is_none()) {
            Some(view) => py.import("built_render.sheet_workspace")?.call_method1("workspace_of", (view,))?,
            None => py.None().into_bound(py),
        })
    };
    let mut ws = find()?;
    if ws.is_none() && win.hasattr("_ensure_composer")? {
        win.call_method0("_ensure_composer")?.call_method0("show")?;
        ws = find()?;
    }
    if ws.is_none() {
        win.call_method1("notify", ("info", tr(py, "Open the Sheets workspace to generate a set")?))?;
        return Ok(());
    }
    generate(&ws, Some(entry))
}
