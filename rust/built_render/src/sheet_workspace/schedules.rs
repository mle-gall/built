//! Schedules on a sheet (docs/documentation.md §4.4, slice K2): the rail's
//! Schedule picks one of the Library's schedules and a click (or a drag)
//! places it; the Library's "Place on this sheet" places one on the sheet
//! in front. A schedule longer than its frame continues beside it, then on
//! new sheets made like this one, in the same step. The inspector's
//! options change the schedule itself (linked files, owner Q4: per
//! schedule); a double-click on a cell edits the model through the
//! schedule's own command (K1), one undo step.
use super::Obj;
use crate::library_host::destinations;
use crate::library_store as store;
use crate::settings_rows::{func, none};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use serde_json::{json, Value};

fn tr(py: Python<'_>, text: &str) -> PyResult<String> {
    py.import("built_core.i18n")?.call_method1("tr", (text,))?.extract()
}

fn win<'p>(ws: &Obj<'p>) -> PyResult<Obj<'p>> {
    let w = ws.getattr("composer")?.getattr("_window")?;
    Ok(w.getattr("_host_window").unwrap_or(w))
}

fn scene<'p>(ws: &Obj<'p>) -> PyResult<Obj<'p>> {
    ws.getattr("composer")?.call_method0("_scene")
}

fn history<'p>(ws: &Obj<'p>) -> PyResult<Obj<'p>> {
    ws.getattr("composer")?.getattr("_window")?.getattr("viewport")?.getattr("history")
}

fn notify(ws: &Obj<'_>, tone: &str, text: &str) -> PyResult<()> {
    let w = win(ws)?;
    if w.hasattr("notify")? {
        w.call_method1("notify", (tone, text))?;
    } else {
        ws.call_method1("flash", (text, 4000))?;
    }
    Ok(())
}

fn to_py<'p>(py: Python<'p>, v: &Value) -> PyResult<Obj<'p>> {
    py.import("json")?.call_method1("loads", (v.to_string(),))
}

fn to_value(v: &Obj<'_>) -> PyResult<Value> {
    let text: String = v.py().import("json")?.call_method1("dumps", (v,))?.extract()?;
    serde_json::from_str(&text).map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))
}

fn item_of<'p>(ws: &Obj<'p>, key: &str) -> PyResult<Option<Obj<'p>>> {
    let Ok(k) = key.parse::<i64>() else { return Ok(None) };
    ws.call_method0("_models")?.get_item(k).map(Some).or(Ok(None))
}

/// The model's schedule an item shows (its Library entry), if any.
fn model_entry(py: Python<'_>, scene: &Obj<'_>, id: &str) -> PyResult<Option<store::Entry>> {
    if id.is_empty() {
        return Ok(None);
    }
    Ok(destinations::model_entries(py, scene, "schedules")?.into_iter().find(|e| e.id == id))
}

// ---- Placing ---------------------------------------------------------------------------------

/// The rail's Schedule: which of the Library's schedules to place (this
/// model's first). A click on the sheet then places it.
pub(super) fn pick(ws: &Obj<'_>) -> PyResult<()> {
    let py = ws.py();
    let scene = scene(ws)?;
    let listed = destinations::entries(py, Some(&scene), &["schedules"])?;
    ws.call_method1("_tool", ("select",))?;
    if listed.is_empty() {
        notify(ws, "info", &tr(py, "No schedules yet: make one in Library › Schedules (New schedule…), or Import pack… to bring an add-on's")?)?;
        return Ok(());
    }
    let mut options: Vec<(String, String)> = Vec::new();
    for l in listed.iter().filter(|l| l.dest.key == "model").chain(listed.iter().filter(|l| l.dest.key != "model")) {
        let key = destinations::item_key(&l.dest.key, "schedules", &l.entry.id);
        if options.iter().any(|o| o.0 == key) {
            continue;
        }
        let place = if l.dest.key == "model" { tr(py, "This model")? } else { l.dest.label.clone() };
        options.push((key, format!("{} · {place}", l.entry.name)));
    }
    let last: Option<String> = ws.getattr_opt("_schedule_choice")?.and_then(|v| v.extract().ok());
    let current = last.filter(|k| options.iter().any(|o| &o.0 == k)).unwrap_or_else(|| options[0].0.clone());
    let forms = py.import("built_render.chrome_forms")?;
    let field = forms.getattr("Field")?;
    let fields = PyList::empty(py);
    let kw = PyDict::new(py);
    kw.set_item("options", options)?;
    fields.append(field.call(("schedule", "choice", tr(py, "Schedule")?, current), Some(&kw))?)?;
    fields.append(field.call1(("help", "text", tr(py, "Then click on the sheet where its top left goes, or drag its frame. Rows that do not fit continue beside it, then on new sheets.")?))?)?;
    let w = ws.clone().unbind();
    let done = func(py, move |py, args| {
        if !args.get_item(0)?.eq("ok")? {
            return Ok(none(py));
        }
        let ws = w.bind(py);
        let key: String = args.get_item(1)?.get_item("schedule")?.extract()?;
        ws.setattr("_schedule_choice", key)?;
        ws.call_method1("_tool", ("tabla",))?;
        Ok(none(py))
    })?;
    let kw = PyDict::new(py);
    kw.set_item("on_done", done)?;
    kw.set_item("buttons", [("cancel", tr(py, "Cancel")?), ("ok", tr(py, "Place…")?)])?;
    let form = forms.getattr("Form")?.call((tr(py, "Place a schedule")?, fields), Some(&kw))?;
    forms.call_method1("show", (win(ws)?, form))?;
    Ok(())
}

/// The sheet's look a new schedule takes: the title block's pens and type.
pub(super) fn sheet_look<'p>(py: Python<'p>, sheet: &Obj<'p>) -> PyResult<Bound<'p, PyDict>> {
    let look = PyDict::new(py);
    let block = sheet.getattr("cajetin")?;
    if !block.is_none() {
        for (from, to) in [("line_color", "color"), ("text_color", "text_color"), ("line_mm", "line_mm"), ("border_mm", "border_mm")] {
            if let Some(v) = block.getattr_opt(from)?.filter(|v| v.is_truthy().unwrap_or(false)) {
                look.set_item(to, v)?;
            }
        }
    }
    Ok(look)
}

/// Where a schedule placed at (x0, y0)…(x1, y1) goes: its frame. A click
/// takes the room down to the margin (above the title block when it is
/// under it), at most 180 mm wide.
fn frame_for(sheet: &Obj<'_>, x0: f64, y0: f64, x1: f64, y1: f64) -> PyResult<(f64, f64, f64, f64)> {
    let (pw, ph): (f64, f64) = sheet.call_method0("page_size_mm")?.extract()?;
    let m: f64 = sheet.getattr("margin_mm")?.extract()?;
    let (w, h) = ((x1 - x0).abs(), (y1 - y0).abs());
    if w > 5.0 && h > 5.0 {
        // Whole millimetres: what the inspector then shows.
        return Ok((x0.min(x1).round(), y0.min(y1).round(), w.round(), h.round()));
    }
    let (x, y) = (x0.clamp(m, pw - m - 20.0).round(), y0.clamp(m, ph - m - 20.0).round());
    let w = 180f64.min(pw - m - x).max(20.0);
    let mut bottom = ph - m;
    let block = sheet.getattr("cajetin")?;
    if !block.is_none() {
        let n = |k: &str| -> PyResult<f64> { block.getattr(k)?.extract() };
        let (bx, by, bw) = (n("x_mm")?, n("y_mm")?, n("w_mm")?);
        if by > y && bx < x + w && bx + bw > x {
            bottom = bottom.min(by - 4.0);
        }
    }
    Ok((x, y, w, (bottom - y).max(20.0)))
}

/// Place a Library schedule (`key`, a saved item's key) on the sheet in
/// front with its frame at (x0, y0)…(x1, y1): kept in the model first when
/// it is from elsewhere, its parts on this sheet and on new ones, one step.
pub(super) fn place(ws: &Obj<'_>, key: &str, x0: f64, y0: f64, x1: f64, y1: f64) -> PyResult<()> {
    let py = ws.py();
    let scene = scene(ws)?;
    let sheet = ws.getattr("composer")?.getattr("comp")?;
    if sheet.is_none() {
        return Ok(());
    }
    let Some((dest, _, id)) = destinations::parse_key(key) else { return Ok(()) };
    let Some(l) = destinations::entries(py, Some(&scene), &["schedules"])?.into_iter().find(|l| l.dest.key == dest && l.entry.id == id) else {
        notify(ws, "warn", &tr(py, "That schedule is no longer in the Library")?)?;
        return Ok(());
    };
    // An issued sheet changes in its next revision: asked once, then this again.
    let again = format!("place_schedule\x1f{key}\x1f{x0}\x1f{y0}\x1f{x1}\x1f{y1}");
    if ws.call_method1("_issued_gate", (&again,))?.is_truthy()? {
        return Ok(());
    }
    let (x, y, w, h) = frame_for(&sheet, x0, y0, x1, y1)?;
    let mut steps: Vec<Obj<'_>> = Vec::new();
    // A schedule of another destination is kept in the model: the sheet
    // shows the model's copy, and the file carries it.
    let held = model_entry(py, &scene, &id)?;
    if dest != "model" && held.is_none() {
        steps.push(destinations::model_put_command(py, &scene, l.entry.clone())?);
    }
    let kw = PyDict::new(py);
    kw.set_item("look", sheet_look(py, &sheet)?)?;
    kw.set_item("data", l.entry.data.to_string())?;
    let (placed, sheets): (Bound<'_, PyList>, Bound<'_, PyList>) = py
        .import("built_core")?
        .getattr("sheet_schedule_parts")?
        .call((&scene, &sheet, &id, &l.entry.name, x, y, w, h), Some(&kw))?
        .extract()?;
    let composition = py.import("built_core.composition")?;
    let hist = py.import("built_core.history")?;
    let here = PyList::empty(py);
    let mut first = None;
    for pair in placed.iter() {
        let (on, item): (Obj<'_>, Obj<'_>) = pair.extract()?;
        if first.is_none() {
            first = Some(item.clone());
        }
        if on.is_none() {
            here.append(composition.call_method1("AddItemCommand", (&sheet, &item))?)?;
        } else {
            on.getattr("schedules")?.call_method1("append", (&item,))?;
        }
    }
    if !here.is_empty() {
        steps.push(hist.call_method1("SheetCommand", (composition.call_method1("CompoundCommand", (here,))?,))?);
    }
    let index: usize = scene.getattr("compositions")?.call_method1("index", (&sheet,))?.extract()?;
    for (i, s) in sheets.iter().enumerate() {
        steps.push(hist.call_method1("InsertSheetCommand", (s, index + 1 + i))?);
    }
    let step = if steps.len() == 1 { steps.pop().unwrap() } else { hist.call_method1("CompoundCommand", (PyList::new(py, steps)?,))? };
    ws.call_method1("_execute", (step,))?;
    destinations::changed();
    ws.setattr("_page", py.None())?;
    ws.call_method1("_tool", ("select",))?;
    if let Some(item) = first {
        if let Some(r) = ws.getattr("view")?.getattr_opt("renderer")?.filter(|r| !r.is_none()) {
            r.call_method1("page_select", (vec![item.getattr("_doc_key")?],))?;
        }
    }
    let parts = placed.len();
    if !sheets.is_empty() {
        notify(ws, "info", &tr(py, "{name} continues on {n} new sheets after this one")?.replace("{name}", &l.entry.name).replace("{n}", &sheets.len().to_string()))?;
    } else if parts > 1 {
        notify(ws, "info", &tr(py, "{name} is in {n} frames side by side")?.replace("{name}", &l.entry.name).replace("{n}", &parts.to_string()))?;
    }
    Ok(())
}

/// Library › Schedules › Place on this sheet: on the sheet in front, in
/// its first free room (reading from the top left) at least 120 × 40 mm,
/// else at the top left inside the margin.
pub(crate) fn place_from_library(ws: &Obj<'_>, key: &str) -> PyResult<()> {
    let py = ws.py();
    let sheet = ws.getattr("composer")?.getattr("comp")?;
    if sheet.is_none() {
        return Ok(());
    }
    let m: f64 = sheet.getattr("margin_mm")?.extract()?;
    let (pw, ph): (f64, f64) = sheet.call_method0("page_size_mm")?.extract()?;
    let core = py.import("built_core")?;
    let mut taken: Vec<[f64; 4]> = Vec::new();
    for item in sheet.call_method0("all_items")?.try_iter()? {
        let item = item?;
        let (w, h): (f64, f64) = core.call_method1("sheet_item_size", (&item,))?.extract()?;
        let (x, y): (f64, f64) = (item.getattr("x_mm")?.extract()?, item.getattr("y_mm")?.extract()?);
        taken.push([x - 4.0, y - 4.0, x + w + 4.0, y + h + 4.0]);
    }
    let fits = |x: f64, y: f64, w: f64, h: f64| !taken.iter().any(|r| x < r[2] && x + w > r[0] && y < r[3] && y + h > r[1]);
    let (min_w, min_h) = (120f64.min(pw - 2.0 * m), 40f64.min(ph - 2.0 * m));
    let mut spot = None;
    let mut y = m;
    'rows: while y + min_h <= ph - m + 1e-6 {
        let mut x = m;
        while x + min_w <= pw - m + 1e-6 {
            if fits(x, y, min_w, min_h) {
                // As wide as the room goes, up to 180 mm.
                let mut w = min_w;
                while w + 5.0 <= 180.0 && x + w + 5.0 <= pw - m && fits(x, y, w + 5.0, min_h) {
                    w += 5.0;
                }
                spot = Some((x, y, w));
                break 'rows;
            }
            x += 5.0;
        }
        y += 5.0;
    }
    match spot {
        // A drag from the spot: the frame takes the room below it.
        Some((x, y, w)) => {
            let mut h = min_h;
            while y + h + 5.0 <= ph - m && fits(x, y, w, h + 5.0) {
                h += 5.0;
            }
            place(ws, key, x, y, x + w, y + h)
        }
        None => place(ws, key, m + 5.0, m + 5.0, m + 5.0, m + 5.0),
    }
}

/// Continue a schedule whose last frame cannot show every line: one more
/// part beside it, or on a new sheet made like its sheet.
fn continue_on(ws: &Obj<'_>, item: &Obj<'_>) -> PyResult<()> {
    let py = ws.py();
    let scene = scene(ws)?;
    let shown = py.import("built_core")?.call_method1("sheet_schedule_shown", (item,))?;
    let more: usize = shown.get_item("more")?.extract()?;
    if more == 0 {
        return Ok(());
    }
    // The last part of the chain, and its sheet.
    let chain: String = item.getattr("chain")?.extract()?;
    let (mut last, mut on) = (item.clone(), None);
    let mut top = 0i64;
    for s in scene.getattr("compositions")?.try_iter()? {
        let s = s?;
        for p in s.getattr("schedules")?.try_iter()? {
            let p = p?;
            let part: i64 = p.getattr("part")?.extract()?;
            if p.getattr("chain")?.extract::<String>()? == chain && part >= top {
                top = part;
                last = p;
                on = Some(s.clone());
            }
        }
    }
    let Some(sheet) = on else { return Ok(()) };
    let n = |k: &str| -> PyResult<f64> { last.getattr(k)?.extract() };
    let (x, y, w) = (n("x_mm")?, n("y_mm")?, n("w_mm")?);
    let (pw, ph): (f64, f64) = sheet.call_method0("page_size_mm")?.extract()?;
    let m: f64 = sheet.getattr("margin_mm")?.extract()?;
    let gap = 6.0;
    let beside = x + 2.0 * w + gap <= pw - m + 1e-6;
    let lines: usize = shown.get_item("live")?.get_item("lines")?.len()?;
    let _ = lines;
    let kw = PyDict::new(py);
    let look = PyDict::new(py);
    for k in ["size_mm", "line_mm", "border_mm", "color", "text_color", "show_title"] {
        look.set_item(k, last.getattr(k)?)?;
    }
    kw.set_item("look", look)?;
    kw.set_item("rows", last.getattr("rows")?)?;
    kw.set_item("first_part", top + 1)?;
    kw.set_item("chain", &chain)?;
    kw.set_item("left", more)?;
    kw.set_item("start_new", !beside)?;
    let schedule: String = last.getattr("schedule")?.extract()?;
    let name: String = last.getattr("name")?.extract()?;
    let (px, py_) = if beside { (x + w + gap, y) } else { (m, m) };
    let (placed, sheets): (Bound<'_, PyList>, Bound<'_, PyList>) = py
        .import("built_core")?
        .getattr("sheet_schedule_parts")?
        .call((&scene, &sheet, &schedule, &name, px, py_, w, ph - m - py_), Some(&kw))?
        .extract()?;
    let composition = py.import("built_core.composition")?;
    let hist = py.import("built_core.history")?;
    let here = PyList::empty(py);
    for pair in placed.iter() {
        let (to, part): (Obj<'_>, Obj<'_>) = pair.extract()?;
        if to.is_none() {
            here.append(composition.call_method1("AddItemCommand", (&sheet, &part))?)?;
        } else {
            to.getattr("schedules")?.call_method1("append", (&part,))?;
        }
    }
    let mut steps = Vec::new();
    if !here.is_empty() {
        steps.push(hist.call_method1("SheetCommand", (composition.call_method1("CompoundCommand", (here,))?,))?);
    }
    let index: usize = scene.getattr("compositions")?.call_method1("index", (&sheet,))?.extract()?;
    for (i, s) in sheets.iter().enumerate() {
        steps.push(hist.call_method1("InsertSheetCommand", (s, index + 1 + i))?);
    }
    if steps.is_empty() {
        return Ok(());
    }
    let step = if steps.len() == 1 { steps.pop().unwrap() } else { hist.call_method1("CompoundCommand", (PyList::new(py, steps)?,))? };
    ws.call_method1("_execute", (step,))?;
    ws.setattr("_page", py.None())?;
    if !sheets.is_empty() {
        notify(ws, "info", &tr(py, "{name} continues on {n} new sheets after this one")?.replace("{name}", &name).replace("{n}", &sheets.len().to_string()))?;
    }
    Ok(())
}

// ---- Options and cells -----------------------------------------------------------------------

/// Linked files listed, or the Source column shown: the schedule's own
/// option (every sheet showing it follows), one step.
fn set_option(ws: &Obj<'_>, item: &Obj<'_>, field: &str, on: bool) -> PyResult<()> {
    let py = ws.py();
    let scene = scene(ws)?;
    let id: String = item.getattr("schedule")?.extract()?;
    let Some(mut e) = model_entry(py, &scene, &id)? else {
        notify(ws, "warn", &tr(py, "This schedule is not in the model's Library: its options are set there")?)?;
        return Ok(());
    };
    if !e.data["scope"].is_object() {
        e.data["scope"] = json!({});
    }
    e.data["scope"][field] = json!(on);
    let step = destinations::model_put_command(py, &scene, e)?;
    ws.call_method1("_execute", (step,))?;
    destinations::changed();
    py.import("built_core")?.call_method1("sheet_schedules_sync", (&scene, history(ws)?, false, false))?;
    ws.setattr("_page", py.None())
}

/// A double-click on a cell: the model's value, edited where it lives
/// (K1's `schedule_cell_set`: the inspector's own command, one undo step);
/// what cannot be edited says why.
pub(super) fn edit_cell(ws: &Obj<'_>, item: &Obj<'_>, element: &str, column: &str) -> PyResult<()> {
    edit_cell_with(ws, item, element, column, None, None)
}

fn edit_cell_with(ws: &Obj<'_>, item: &Obj<'_>, element: &str, column: &str, typed: Option<String>, problem: Option<String>) -> PyResult<()> {
    let py = ws.py();
    let scene = scene(ws)?;
    let id: String = item.getattr("schedule")?.extract()?;
    let Some(e) = model_entry(py, &scene, &id)? else { return Ok(()) };
    let proto = py.import("built_core.command_protocol")?;
    let table = match proto.call_method1("schedule_rows", (&scene, to_py(py, &e.data)?)) {
        Ok(t) => to_value(&t)?,
        Err(err) => {
            notify(ws, "warn", &err.value(py).str()?.to_string())?;
            return Ok(());
        }
    };
    let cols = table["columns"].as_array().cloned().unwrap_or_default();
    let Some(c) = cols.iter().position(|x| x["key"] == column) else { return Ok(()) };
    let row = table["groups"].as_array().into_iter().flatten().flat_map(|g| g["rows"].as_array().cloned().unwrap_or_default()).find(|r| r["elements"][0] == element);
    let Some(row) = row else { return Ok(()) };
    let cell = &row["cells"][c];
    let source = cell["source"].as_str().unwrap_or("");
    let reason = cell["reason"].as_str().or(cols[c]["reason"].as_str()).unwrap_or("").to_owned();
    let title = cols[c]["title"].as_str().unwrap_or(column).to_owned();
    let mark = row["cells"][0]["text"].as_str().unwrap_or("").to_owned();
    if !matches!(source, "copy_value" | "type_value") {
        let why = if reason.is_empty() { tr(py, "This value is worked out: it cannot be typed here")? } else { reason };
        notify(ws, "info", &format!("{title} · {mark}: {why}"))?;
        return Ok(());
    }
    let forms = py.import("built_render.chrome_forms")?;
    let field = forms.getattr("Field")?;
    let fields = PyList::empty(py);
    if let Some(p) = &problem {
        fields.append(field.call1(("problem", "text", p))?)?;
    }
    let unit = cols[c]["unit"].as_str().unwrap_or("");
    let label = if unit.is_empty() { title.clone() } else { format!("{title} ({unit})") };
    let kw = PyDict::new(py);
    kw.set_item("focus", true)?;
    fields.append(field.call(("value", "edit", label, typed.unwrap_or_else(|| cell["text"].as_str().unwrap_or("").to_owned())), Some(&kw))?)?;
    if source == "type_value" {
        // How many copies follow the type: asked of the command (it
        // refuses a type value without saying where it goes).
        let copies = proto
            .call_method1("schedule_cell_set", (history(ws)?, to_py(py, &e.data)?, element, column, cell["text"].as_str().unwrap_or("")))
            .ok()
            .and_then(|r| r.get_item("copies").ok())
            .and_then(|c| c.extract::<usize>().ok())
            .unwrap_or(0);
        let all = if copies > 1 { tr(py, "The type · all {n} copies")?.replace("{n}", &copies.to_string()) } else { tr(py, "The type")? };
        let kw = PyDict::new(py);
        kw.set_item("options", vec![("type", all), ("copy", tr(py, "This copy only")?)])?;
        fields.append(field.call(("to", "choice", tr(py, "Change")?, "type"), Some(&kw))?)?;
    }
    if !reason.is_empty() {
        fields.append(field.call1(("why", "text", reason))?)?;
    }
    fields.append(field.call1(("undo", "text", tr(py, "The model changes: ⌘Z undoes it.")?))?)?;
    let (w, it, el, col, data) = (ws.clone().unbind(), item.clone().unbind(), element.to_owned(), column.to_owned(), e.data.clone());
    let done = func(py, move |py, args| {
        if !args.get_item(0)?.eq("ok")? {
            return Ok(none(py));
        }
        let ws = w.bind(py);
        let a = args.get_item(1)?;
        let value: String = a.get_item("value")?.extract().unwrap_or_default();
        let to: Option<String> = a.get_item("to").ok().and_then(|v| v.extract().ok());
        let kw = PyDict::new(py);
        if let Some(t) = &to {
            kw.set_item("to", t)?;
        }
        let scene = self::scene(ws)?;
        let hist = history(ws)?;
        let proto = py.import("built_core.command_protocol")?;
        let reply = proto.getattr("schedule_cell_set")?.call((&hist, to_py(py, &data)?, &el, &col, &value), Some(&kw));
        let reply = match reply {
            Ok(r) => {
                // Its answer, without the step it ran (not data).
                let text = |k: &str| -> Value { r.get_item(k).ok().and_then(|v| v.extract::<String>().ok()).map_or(Value::Null, Value::String) };
                json!({"ok": r.get_item("ok").is_ok_and(|v| v.is_truthy().unwrap_or(false)), "rejected": text("rejected"), "error": text("error")})
            }
            Err(err) => json!({"ok": false, "rejected": err.value(py).str()?.to_string()}),
        };
        if reply["ok"] == true {
            // Shown at once, not after the settle.
            py.import("built_core")?.call_method1("sheet_schedules_sync", (&scene, &hist, false, false))?;
            ws.setattr("_page", py.None())?;
            ws.call_method0("_touch")?;
        } else {
            let why = reply["rejected"].as_str().or(reply["error"].as_str()).unwrap_or("This value cannot be set").to_owned();
            edit_cell_with(ws, it.bind(py), &el, &col, Some(value), Some(why))?;
        }
        Ok(none(py))
    })?;
    let kw = PyDict::new(py);
    kw.set_item("on_done", done)?;
    kw.set_item("buttons", [("cancel", tr(py, "Cancel")?), ("ok", tr(py, "Change")?)])?;
    let form = forms.getattr("Form")?.call((format!("{} · {mark}", e.name), fields), Some(&kw))?;
    forms.call_method1("show", (win(ws)?, form))?;
    Ok(())
}

/// The workspace's schedule verbs; true when handled.
pub(super) fn action(ws: &Obj<'_>, verb: &str, rest: &str) -> PyResult<bool> {
    let py = ws.py();
    match verb {
        "place_schedule" => {
            let p: Vec<&str> = rest.split('\x1f').collect();
            if p.len() >= 5 {
                let n = |i: usize| p[i].parse::<f64>().unwrap_or(0.0);
                place(ws, p[0], n(1), n(2), n(3), n(4))?;
            }
        }
        "schedopt" => {
            let p: Vec<&str> = rest.split('\x1f').collect();
            if let (Some(item), Some(field), Some(on)) = (item_of(ws, p[0])?, p.get(1), p.get(2)) {
                set_option(ws, &item, field, *on == "1")?;
            }
        }
        "schedcell" => {
            let p: Vec<&str> = rest.split('\x1f').collect();
            if let (Some(item), Some(el), Some(col)) = (item_of(ws, p[0])?, p.get(1), p.get(2)) {
                edit_cell(ws, &item, el, col)?;
            }
        }
        "sched_continue" => {
            if let Some(item) = item_of(ws, rest)? {
                continue_on(ws, &item)?;
            }
        }
        "sched_refresh" => {
            py.import("built_core")?.call_method1("sheet_schedules_sync", (scene(ws)?, history(ws)?, false, true))?;
            ws.setattr("_page", py.None())?;
        }
        "sched_library" => {
            if let Some(item) = item_of(ws, rest)? {
                let name: String = item.getattr("name")?.extract()?;
                py.import("built_render.wgpu_library")?.call_method1("open_library", (win(ws)?, "schedules", name))?;
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}
