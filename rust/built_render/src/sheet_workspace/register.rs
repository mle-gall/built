//! The sheet register in the Sheets dock (docs/documentation.md §6, option
//! A; P6 slice U1): the model's sheets grouped by set, each with its number,
//! title, derived status and last issued revision, its views and schedules
//! under it, and a banner for what waits (sets Update would change, sheets
//! changed since their issue). Sent to the dock as JSON (ui/sheets.rs
//! `Register`); the dock owns only expansion, the filter and the pointer.
use super::Obj;
use pyo3::prelude::*;
use serde_json::{json, Value};

fn tr(py: Python<'_>, text: &str) -> PyResult<String> {
    crate::settings_rows::tr(py, text)
}

/// The last revision a sheet issued (`P02`), or "".
fn last_issued(sheet: &Obj<'_>) -> PyResult<String> {
    let mut last = String::new();
    for r in sheet.getattr("revisions")?.try_iter()? {
        let r = r?;
        let issue: String = r.get_item("issue").and_then(|v| v.extract()).unwrap_or_default();
        if !issue.is_empty() {
            last = r.get_item("rev").and_then(|v| v.extract()).unwrap_or_default();
        }
    }
    Ok(last)
}

/// A view's line in the register: its title on the paper (typed, else what
/// a following view shows, as `template.rs` `view_title` names it), else its view.
fn frame_label(py: Python<'_>, frame: &Obj<'_>, targets: &[(String, String, String)]) -> PyResult<String> {
    let title: String = frame.getattr("title_text")?.extract().unwrap_or_default();
    if !title.trim().is_empty() {
        return Ok(title.trim().to_owned());
    }
    let template: String = frame.getattr("template")?.extract().unwrap_or_default();
    if !template.is_empty() {
        let target = frame.getattr("target")?;
        let get = |k: &str| -> String { target.get_item(k).and_then(|v| v.extract()).unwrap_or_default() };
        let (kind, key) = (get("kind"), get("key"));
        if let Some((_, _, label)) = targets.iter().find(|(k, kk, _)| *k == kind && *kk == key) {
            return Ok(match kind.as_str() {
                "storey" => tr(py, "{name} plan")?.replace("{name}", label),
                "plane" => tr(py, "Section {name}")?.replace("{name}", label),
                _ => label.clone(),
            });
        }
    }
    py.import("built_core.composition")?.call_method1("frame_view_name", (frame,))?.extract()
}

/// What waits, cached by the model's version: the sets Update would change.
fn pending_sets(ws: &Obj<'_>, scene: &Obj<'_>) -> PyResult<Vec<(String, String, usize, usize)>> {
    let py = ws.py();
    let version = scene.getattr("version")?;
    if let Some(c) = ws.getattr_opt("_register_pending")?.filter(|c| !c.is_none()) {
        if c.get_item(0)?.eq(&version)? {
            return c.get_item(1)?.extract();
        }
    }
    let mut out = Vec::new();
    match py.import("built_core")?.call_method1("sheet_set_pending", (scene,)) {
        Ok(list) => {
            for d in list.try_iter()? {
                let d = d?;
                out.push((d.get_item("key")?.extract()?, d.get_item("name")?.extract()?,
                          d.get_item("new")?.len()?, d.get_item("gone")?.len()?));
            }
        }
        Err(e) => e.print(py),
    }
    ws.setattr("_register_pending", (version, out.clone()))?;
    Ok(out)
}

/// The register as the dock reads it.
pub(super) fn register(ws: &Obj<'_>) -> PyResult<String> {
    let py = ws.py();
    let composer = ws.getattr("composer")?;
    let cur = composer.getattr("comp")?;
    let scene = composer.call_method0("_scene")?;
    let view = ws.getattr("view")?;
    let core = py.import("built_core")?;
    // What changes only with the model: its targets and its sets.
    let version = scene.getattr("version")?;
    let cached = ws.getattr_opt("_register_static")?.filter(|c| !c.is_none());
    let (targets, sets): (Vec<(String, String, String)>, Vec<(String, String, Vec<String>)>) =
        match cached.filter(|c| c.get_item(0).and_then(|v| v.eq(&version)).unwrap_or(false)) {
            Some(c) => c.get_item(1)?.extract()?,
            None => {
                let targets: Vec<(String, String, String)> = core.call_method1("sheet_view_targets", (&scene,))?.extract()?;
                let mut sets = Vec::new();
                for s in core.call_method1("sheet_sets", (&scene,))?.try_iter()? {
                    let s = s?;
                    let left: Vec<(String, String)> = s.get_item("left_out")?.extract()?;
                    let words = left.iter().map(|(_, object)| object_words(object, &targets)).collect();
                    sets.push((s.get_item("key")?.extract()?, s.get_item("name")?.extract()?, words));
                }
                ws.setattr("_register_static", (&version, (targets.clone(), sets.clone())))?;
                (targets, sets)
            }
        };
    let mut groups: Vec<(String, Vec<Value>)> = Vec::new();
    let mut changed: Vec<(usize, String)> = Vec::new();
    for (i, c) in scene.getattr("compositions")?.try_iter()?.enumerate() {
        let c = c?;
        let set: String = c.getattr("set")?.extract().unwrap_or_default();
        let set = if sets.iter().any(|(k, _, _)| *k == set) { set } else { String::new() };
        let number: String = c.getattr("number")?.extract().unwrap_or_default();
        let title = c.getattr("name")?.str()?.to_string();
        let hand = c.getattr("made_by")?.is_none();
        let (mut key, mut word, mut lost, mut missing) = ("up_to_date".to_owned(), String::new(), 0usize, false);
        if !view.is_none() {
            if let Ok(st) = crate::sheet_redraw::record::sheet_status(&view, &c) {
                let st = st.as_any();
                key = st.get_item("key")?.extract()?;
                word = st.get_item("word")?.extract()?;
                lost = st.get_item("lost")?.extract().unwrap_or(0);
                missing = st.get_item("missing")?.is_truthy()?;
            }
        }
        let rev = last_issued(&c)?;
        // The status column: a short word, the whole one as its tip.
        let (short, tip, tone) = if missing {
            (tr(py, "Missing")?, tr(py, "Issued drawing missing")?, "error")
        } else if key == "changed" {
            let r = word.strip_prefix("Changed since ").unwrap_or("").to_owned();
            changed.push((i, r.clone()));
            (tr(py, "Changed")?, tr(py, "Changed since {rev}")?.replace("{rev}", &r), "warn")
        } else if key == "out_of_date" {
            (tr(py, "Updating")?, tr(py, "Out of date: its views are being drawn again")?, "dim")
        } else if lost > 0 {
            (tr(py, "Lost {n}")?.replace("{n}", &lost.to_string()),
             tr(py, "{n} annotations lost their model point")?.replace("{n}", &lost.to_string()), "error")
        } else if hand {
            (tr(py, "Hand")?, tr(py, "Made by hand: no sheet set updates it")?, "hand")
        } else {
            (String::new(), String::new(), "")
        };
        let mut children = Vec::new();
        for (n, f) in c.getattr("frames")?.try_iter()?.enumerate() {
            let f = f?;
            children.push(json!({"key": f.getattr("_doc_key")?.extract::<u64>()?, "kind": "frame",
                                 "label": format!("{} · {}", n + 1, frame_label(py, &f, &targets)?)}));
        }
        if let Some(list) = c.getattr("schedules").ok().filter(|l| !l.is_none()) {
            for t in list.try_iter()? {
                let t = t?;
                let name: String = t.getattr("name")?.extract().unwrap_or_default();
                let name = if name.is_empty() { tr(py, "Schedule")? } else { name };
                children.push(json!({"key": t.getattr("_doc_key")?.extract::<u64>()?, "kind": "schedule", "label": name}));
            }
        }
        let row = json!({"i": i, "key": c.getattr("_doc_key")?.extract::<u64>()?, "uid": c.getattr("uid")?.extract::<String>()?,
            "number": number, "title": title, "status": key, "short": short, "tip": tip, "tone": tone, "rev": rev,
            "current": c.is(&cur), "children": children});
        match groups.iter_mut().find(|(k, _)| *k == set) {
            Some((_, rows)) => rows.push(row),
            None => groups.push((set, vec![row])),
        }
    }
    let count: usize = groups.iter().map(|(_, r)| r.len()).sum();
    // Sets first in the order they come, then the sheets in none.
    groups.sort_by_key(|(k, _)| k.is_empty());
    let mut out_groups = Vec::new();
    for (key, rows) in groups {
        let (name, sub, left) = match sets.iter().find(|(k, _, _)| *k == key) {
            Some((_, name, left)) => (name.clone(), tr(py, "from recipe")?, left.clone()),
            None => (tr(py, "Not in a set")?, String::new(), Vec::new()),
        };
        let n = rows.len();
        out_groups.push(json!({"key": key, "name": name, "sub": sub,
            "count": tr(py, if n == 1 { "1 sheet" } else { "{n} sheets" })?.replace("{n}", &n.to_string()),
            "sheets": rows, "left_out": left}));
    }
    // What waits: sheets changed since their issue, sets Update would change.
    let mut banner = Vec::new();
    if !changed.is_empty() {
        let n = changed.len();
        let same = changed.iter().all(|(_, r)| *r == changed[0].1);
        let text = match (n, same) {
            (1, _) => tr(py, "1 sheet changed since {rev}")?.replace("{rev}", &changed[0].1),
            (_, true) => tr(py, "{n} sheets changed since {rev}")?.replace("{rev}", &changed[0].1),
            _ => tr(py, "{n} sheets changed since their issue")?,
        }.replace("{n}", &n.to_string());
        let ids: Vec<String> = changed.iter().map(|(i, _)| i.to_string()).collect();
        banner.push(json!({"tone": "warn", "text": text, "label": tr(py, "Show")?,
                           "tip": tr(py, "Open the next changed sheet: issue it, or start its next revision")?,
                           "action": format!("changed\u{1f}{}", ids.join(","))}));
    }
    // A page deleted by hand needs nothing: the set leaves it out anyway.
    for (key, name, new, _) in pending_sets(ws, &scene)?.into_iter().filter(|p| p.2 > 0) {
        let what = tr(py, if new == 1 { "1 new page" } else { "{n} new pages" })?.replace("{n}", &new.to_string());
        banner.push(json!({"tone": "info", "text": format!("{name}: {what}"), "label": tr(py, "Update")?,
                           "tip": tr(py, "Run the set's recipe again: new pages are made, hand work is kept")?,
                           "action": format!("sheetset\u{1f}update\u{1f}{key}")}));
    }
    Ok(json!({"count": count, "groups": out_groups, "banner": banner,
              "has_sets": !sets.is_empty()}).to_string())
}

/// A left-out page's words (`storey:L1` → `Level 1`).
fn object_words(object: &str, targets: &[(String, String, String)]) -> String {
    let (kind, key) = object.split_once(':').unwrap_or(("", object));
    let key = key.split('#').next().unwrap_or(key);
    targets.iter().find(|(k, kk, _)| k == kind && kk == key).map_or_else(|| key.to_owned(), |t| t.2.clone())
}
