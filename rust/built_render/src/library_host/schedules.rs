// SPDX-License-Identifier: GPL-3.0-or-later
//! Schedules in the Library (docs/documentation.md §4).
//!
//! A **schedule** (`built.schedule`) lists the model's elements that meet
//! a condition, one row per copy or per type, with columns named by field
//! (`copy.name`, `type.name`, `param.W`, `pset.Pset_DoorCommon.FireRating`,
//! …), grouped, sorted and totalled. It is a Library item of kind
//! `schedules`; add-on packs ship them as items, so no trade schedule is
//! written in the app.
use super::destinations;
use super::views::{line_drawing, rows_with};
use super::*;
use crate::library_view::{block, verb, PRIMARY};
use serde_json::{json, Value};

pub(crate) const FORMAT: &str = "built.schedule";

/// What a schedule lists and shows, in words.
pub(crate) fn schedule_rows(data: &Value) -> Vec<(String, String, String)> {
    let lists = data["lists"].as_str().map(str::trim).filter(|l| !l.is_empty()).unwrap_or("Every element with a record");
    let per = if data["rows"] == "type" { "One row per type" } else { "One row per copy" };
    let titles: Vec<&str> = data["columns"].as_array().into_iter().flatten().filter_map(|c| c["title"].as_str().or(c["field"].as_str())).collect();
    let shown: Vec<&str> = titles.iter().take(6).copied().collect();
    let more = if titles.len() > shown.len() { "…" } else { "" };
    vec![
        ("Lists".to_owned(), lists.to_owned(), String::new()),
        ("Rows".to_owned(), per.to_owned(), String::new()),
        ("Columns".to_owned(), if shown.is_empty() { "None yet".to_owned() } else { format!("{}{more}", shown.join(", ")) }, String::new()),
    ]
}

/// A schedule's tile: a table, its header ruled heavier, a column per
/// field (at most five).
pub(crate) fn schedule_picture(data: &Value) -> Value {
    let cols = data["columns"].as_array().map_or(1, Vec::len).clamp(1, 5);
    let (w, h) = (90.0, 54.0);
    let mut lines = vec![[0.0, 0.0, w, 0.0], [w, 0.0, w, h], [w, h, 0.0, h], [0.0, h, 0.0, 0.0], [0.0, h - 11.0, w, h - 11.0], [0.0, h - 12.0, w, h - 12.0]];
    for r in 1..5 {
        let y = (h - 12.0) * r as f64 / 5.0;
        lines.push([0.0, y, w, y]);
    }
    for c in 1..cols {
        let x = w * c as f64 / cols as f64;
        lines.push([x, 0.0, x, h]);
    }
    line_drawing(&lines)
}

// ---- the table in the detail pane -------------------------------------------------------------

fn val(py: Python<'_>, v: &Bound<'_, PyAny>) -> PyResult<Value> {
    serde_json::from_str(&dumps(py, v)?).map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))
}

fn obj_of<'py>(py: Python<'py>, v: &Value) -> PyResult<Bound<'py, PyAny>> {
    json(py)?.call_method1("loads", (v.to_string(),))
}

/// The schedule under the sheet's cursor: its item key and saved entry.
fn focused(py: Python<'_>, ctx: &Bound<'_, PyAny>, st: &Bound<'_, PyAny>) -> PyResult<Option<(String, destinations::Listed)>> {
    let Ok(key) = st.call_method1("get", ("cursor",))?.extract::<String>() else { return Ok(None) };
    let Some((dest, kind, id)) = destinations::parse_key(&key) else { return Ok(None) };
    if kind != "schedules" {
        return Ok(None);
    }
    let scene = ctx.getattr_opt("scene")?.filter(|s| !s.is_none() && s.hasattr("_root").unwrap_or(false));
    let found = destinations::entries(py, scene.as_ref(), &["schedules"])?.into_iter().find(|l| l.dest.key == dest && l.entry.id == id);
    Ok(found.map(|l| (key, l)))
}

/// This model's table for a schedule, kept until the model or the
/// schedule changes.
fn table(py: Python<'_>, ctx: &Bound<'_, PyAny>, st: &Bound<'_, PyAny>, key: &str, l: &destinations::Listed) -> PyResult<Result<Value, String>> {
    let scene = ctx.getattr("scene")?;
    let stamp = (key.to_owned(), l.entry.rev, l.entry.data.to_string().len(), scene.getattr("content_version")?.extract::<i64>().unwrap_or(0));
    let stamp_text = format!("{stamp:?}");
    if let Some(hit) = st.call_method1("get", ("schedule_table",))?.extract::<Option<(String, String)>>()? {
        if hit.0 == stamp_text {
            return Ok(serde_json::from_str(&hit.1).map_err(|e| e.to_string()));
        }
    }
    let proto = py.import("built_core.command_protocol")?;
    let result = match proto.call_method1("schedule_rows", (&scene, obj_of(py, &l.entry.data)?)) {
        Ok(t) => Ok(val(py, &t)?),
        Err(e) if e.is_instance_of::<pyo3::exceptions::PyValueError>(py) => Err(e.value(py).str()?.to_string()),
        Err(e) => return Err(e),
    };
    if let Ok(t) = &result {
        st.set_item("schedule_table", (stamp_text, t.to_string()))?;
    }
    Ok(result)
}

/// The detail pane's blocks after a schedule's facts: its table for this
/// model, a type value waiting for where it goes, its settings.
pub(crate) fn detail_blocks(py: Python<'_>, ctx: &Bound<'_, PyAny>, st: &Bound<'_, PyAny>) -> PyResult<Vec<Value>> {
    let Some((key, l)) = focused(py, ctx, st)? else { return Ok(Vec::new()) };
    let mut out = Vec::new();
    let t = match table(py, ctx, st, &key, &l)? {
        Ok(t) => t,
        Err(why) => {
            out.push(block("text", json!({"text": format!("This schedule does not read: {why}"), "tone": "warn"})));
            return Ok(out);
        }
    };
    let n = t["count"].as_u64().unwrap_or(0);
    let rows = t["rows"].as_u64().unwrap_or(0);
    let right = if t["per_type"] == true { format!("{n} {} · {}", built_types::words::noun(n as usize, "copy", "copies"), built_types::words::counted(rows as usize, "type")) } else { built_types::words::counted(n as usize, "element") };
    out.push(block("caption", json!({"text": "In this model", "right": right})));
    let mut spec = t.clone();
    spec["selected"] = json!(st.call_method1("get", ("schedule_selected",))?.extract::<Option<String>>()?.unwrap_or_default());
    spec["empty"] = json!("Nothing in this model meets its condition yet.");
    if t["footer"]["totals"] == false {
        spec["totals"] = json!([]);
    }
    out.push(json!({"kind": "schedule_table", "schedule": spec}));
    if let Some(p) = st.call_method1("get", ("schedule_pending",))?.extract::<Option<String>>()? {
        let p: Value = serde_json::from_str(&p).unwrap_or_default();
        out.push(block("text", json!({"text": p["reason"], "tone": "warn"})));
        let n = p["copies"].as_u64().unwrap_or(1);
        out.push(block("buttons", json!({"buttons": [
            verb("schedtype:type", &format!("Change the type · {n} {}", built_types::words::noun(n as usize, "copy", "copies")), "", PRIMARY),
            verb("schedtype:copy", "This copy only", "", 0), verb("schedtype:cancel", "Cancel", "", 0)], "align": "fill"})));
    }
    // What the last double-click or edit could not do, and why.
    if let Some(note) = st.call_method1("get", ("schedule_note",))?.extract::<Option<String>>()? {
        out.push(block("text", json!({"text": note, "tone": "warn"})));
    }
    let writable = l.dest.writable;
    let data = &l.entry.data;
    // As the core read them (its default for linked files filled in).
    let linked = t["scope"]["linked"] == true;
    let source = t["scope"]["source"] == true;
    let per_type = data["rows"] == "type";
    // Its settings as chips (they wrap in a narrow pane), on when set.
    let mut settings = vec![
        json!({"id": "schedset:rows", "label": if per_type { "Rows per type" } else { "Rows per copy" }, "on": per_type}),
        json!({"id": "schedset:linked", "label": if linked { "Linked files listed" } else { "Linked files left out" }, "on": linked}),
    ];
    if linked {
        settings.push(json!({"id": "schedset:source", "label": "Source column", "on": source}));
    }
    if writable {
        settings.push(json!({"id": "schedset:edit", "label": "Edit…", "on": false}));
        out.push(json!({"kind": "chips", "items": settings}));
    }
    out.push(block("text", json!({"text": "Double-click a value to edit it · blue values belong to a type · grey ones are worked out, formulas or linked", "tone": "faint"})));
    Ok(out)
}

/// The detail pane's answers. True when handled.
pub(crate) fn act(ctx: &Bound<'_, PyAny>, st: &Bound<'_, PyAny>, verb: &str, args: &[String]) -> PyResult<bool> {
    let py = ctx.py();
    let arg = args.first().cloned().unwrap_or_default();
    let (verb, arg) = if verb == "verb" { (arg.clone(), String::new()) } else { (verb.to_owned(), arg) };
    if verb == "undo" {
        // The cells' edits are model steps: undone as any edit.
        st.del_item("schedule_pending").ok();
        st.del_item("schedule_note").ok();
        let vp = ctx.getattr("vp")?;
        vp.getattr("history")?.call_method0("undo")?;
        notify(&vp)?;
        return Ok(true);
    }
    if !verb.starts_with("sched") {
        return Ok(false);
    }
    // A note says what the last action could not do; any next one clears it.
    st.del_item("schedule_note").ok();
    let Some((key, l)) = focused(py, ctx, st)? else { return Ok(true) };
    let scene = ctx.getattr("scene")?;
    match verb.as_str() {
        "schedsel" => {
            st.set_item("schedule_selected", &arg)?;
            let path: Vec<&str> = arg.split('/').collect();
            let g = scene.call_method1("resolve_occurrence", (path,))?;
            if !g.is_none() {
                scene.call_method1("select", (vec![g],))?;
                notify(&ctx.getattr("vp")?)?;
            }
        }
        "schedwhy" => st.set_item("schedule_note", &arg)?,
        "schedcell" => {
            st.del_item("schedule_pending").ok();
            let column = args.get(1).cloned().unwrap_or_default();
            let value = args.get(2).cloned().unwrap_or_default();
            set_cell(ctx, st, &l.entry.data, &arg, &column, &value, None)?;
        }
        v if v.starts_with("schedtype:") => {
            let pending = st.call_method1("get", ("schedule_pending",))?.extract::<Option<String>>()?;
            st.del_item("schedule_pending").ok();
            let to = &v["schedtype:".len()..];
            if let (Some(p), true) = (pending, to != "cancel") {
                let p: Value = serde_json::from_str(&p).unwrap_or_default();
                let text = |k: &str| p[k].as_str().unwrap_or("").to_owned();
                set_cell(ctx, st, &l.entry.data, &text("element"), &text("column"), &text("value"), Some(to))?;
            }
        }
        "schedset:rows" | "schedset:linked" | "schedset:source" => {
            let mut data = l.entry.data.clone();
            match verb.as_str() {
                "schedset:rows" => data["rows"] = json!(if data["rows"] == "type" { "copy" } else { "type" }),
                "schedset:linked" | "schedset:source" => {
                    // Flip what the table was made with.
                    let field = if verb == "schedset:linked" { "linked" } else { "source" };
                    let shown = table(py, ctx, st, &key, &l)?.ok().is_some_and(|t| t["scope"][field] == true);
                    data["scope"][field] = json!(!shown);
                }
                _ => {}
            }
            destinations::resave(&ctx.getattr("win")?, &key, &l.entry.name, data)?;
        }
        "schedset:edit" => form(ctx, Some((&key, &l.entry.name, &l.entry.data)), None)?,
        _ => {}
    }
    Ok(true)
}

/// One cell's edit through the core command; a type value asks where it
/// goes first, anything refused says why.
fn set_cell(ctx: &Bound<'_, PyAny>, st: &Bound<'_, PyAny>, data: &Value, element: &str, column: &str, value: &str, to: Option<&str>) -> PyResult<()> {
    let py = ctx.py();
    let kw = PyDict::new(py);
    kw.set_item("schedule", obj_of(py, data)?)?;
    kw.set_item("element", element)?;
    kw.set_item("column", column)?;
    kw.set_item("value", value)?;
    if let Some(to) = to {
        kw.set_item("to", to)?;
    }
    let reply = match core(ctx, "schedule_cell_set", &kw) {
        Ok(r) => r,
        Err(e) if e.is_instance_of::<pyo3::exceptions::PyValueError>(py) || e.is_instance_of::<pyo3::exceptions::PyKeyError>(py) => {
            st.set_item("schedule_note", e.value(py).str()?.to_string().trim_matches('\''))?;
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    let reply = val(py, &reply)?;
    if reply["ok"] == true {
        st.set_item("schedule_selected", element)?;
        notify(&ctx.getattr("vp")?)?;
    } else if reply["needs"] == "type" {
        let pending = json!({"element": element, "column": column, "value": value, "reason": reply["rejected"], "copies": reply["copies"], "type": reply["type"]});
        st.set_item("schedule_pending", pending.to_string())?;
    } else {
        st.set_item("schedule_note", reply["rejected"].as_str().or(reply["error"].as_str()).unwrap_or("This value cannot be set"))?;
    }
    Ok(())
}

// ---- On a sheet ------------------------------------------------------------------------------

/// Place on this sheet: the schedule on the sheet in front (its top left
/// inside the margin; a longer one continues beside it, then on new
/// sheets). From the model, Sheets opens on its sheet (a first sheet is
/// made when the model has none).
pub(crate) fn place_on_sheet(win: &Bound<'_, PyAny>, key: &str, name: &str) -> PyResult<()> {
    let py = win.py();
    let find = || -> PyResult<Bound<'_, PyAny>> {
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
        win.call_method1("notify", ("info", format!("Open a sheet first: {name} goes on the sheet in front")))?;
        return Ok(());
    }
    if ws.getattr("composer")?.getattr("comp")?.is_none() {
        ws.call_method1("action", ("add",))?;
        ws.call_method1("_tool", ("select",))?;
    }
    crate::sheet_workspace::place_schedule(&ws, key)
}

// ---- New schedule…, Edit… ---------------------------------------------------------------------

/// A schedule's data from the form's answers.
pub(crate) fn from_form(name: &str, lists: &str, rows: &str, columns: &str, old: Option<&Value>) -> Value {
    let mut data = old.cloned().unwrap_or_else(|| json!({"format": FORMAT, "v": 1}));
    data["format"] = json!(FORMAT);
    data["name"] = json!(name.trim());
    data["lists"] = json!(lists.trim());
    data["rows"] = json!(if rows == "type" { "type" } else { "copy" });
    let before: Vec<Value> = data["columns"].as_array().cloned().unwrap_or_default();
    let fields: Vec<&str> = columns.split(',').map(str::trim).filter(|f| !f.is_empty()).collect();
    let cols: Vec<Value> = fields
        .iter()
        .map(|f| match before.iter().find(|c| c["field"] == *f) {
            // A column kept keeps its title, sort and total.
            Some(c) => c.clone(),
            None => json!({"key": f, "field": f}),
        })
        .collect();
    // A new schedule reads in order of its first column, counted.
    let mut cols = cols;
    if old.is_none() {
        if let Some(first) = cols.first_mut() {
            first["sort"] = json!("asc");
            first["total"] = json!("count");
        }
    }
    data["columns"] = json!(cols);
    let keys: Vec<&str> = cols.iter().filter_map(|c| c["key"].as_str()).collect();
    if let Some(g) = data["group"].as_array().cloned() {
        data["group"] = json!(g.into_iter().filter(|k| k.as_str().is_some_and(|k| keys.contains(&k))).collect::<Vec<_>>());
    }
    data
}

/// New schedule… (or Edit… on one): its name, what it lists, rows per
/// copy or per type, its columns by field. A schedule that does not read
/// says why and stays open.
pub(crate) fn form(ctx: &Bound<'_, PyAny>, editing: Option<(&str, &str, &Value)>, problem: Option<&str>) -> PyResult<()> {
    let py = ctx.py();
    let forms = py.import("built_render.chrome_forms")?;
    let field = forms.getattr("Field")?;
    let (name, data) = match editing {
        Some((_, n, d)) => (n.to_owned(), d.clone()),
        None => (String::new(), json!({"lists": "", "rows": "copy", "columns": [{"field": "copy.name"}, {"field": "type.name"}, {"field": "storey"}]})),
    };
    let columns: Vec<&str> = data["columns"].as_array().into_iter().flatten().filter_map(|c| c["field"].as_str()).collect();
    let fields = PyList::empty(py);
    if let Some(why) = problem {
        // Said in the form, where the fix is typed.
        fields.append(field.call1(("problem", "text", format!("This schedule does not read yet: {why}")))?)?;
    }
    let kw = PyDict::new(py);
    kw.set_item("focus", true)?;
    fields.append(field.call(("name", "edit", "Name", &name), Some(&kw))?)?;
    let kw = PyDict::new(py);
    kw.set_item("tip", "A condition on class, type, tag, storey or a parameter: class == 'IfcBeam' and not tag has 'Demolition'. Empty lists every element with a record.")?;
    fields.append(field.call(("lists", "edit", "Lists", data["lists"].as_str().unwrap_or("")), Some(&kw))?)?;
    fields.append(field.call1(("lists_help", "text", "A condition, as in a template's Show when: class == 'IfcBeam' and not tag has 'Demolition'. Empty lists every element with a record."))?)?;
    let kw = PyDict::new(py);
    kw.set_item("options", vec![("copy", "One row per copy"), ("type", "One row per type")])?;
    fields.append(field.call(("rows", "choice", "Rows", if data["rows"] == "type" { "type" } else { "copy" }), Some(&kw))?)?;
    let kw = PyDict::new(py);
    kw.set_item("tip", "Fields, separated by commas: copy.name, type.name, template.name, param.<key>, storey, tag, class, pset.<set>.<property>, ifc.<attribute>, qty.area_m2, host.copy.name, count")?;
    fields.append(field.call(("columns", "edit", "Columns", columns.join(", ")), Some(&kw))?)?;
    fields.append(field.call1(("columns_help", "text", "Fields, by commas: copy.name, type.name, param.<key>, storey, tag, class, pset.<set>.<property>, ifc.description, qty.area_m2, host.copy.name, count"))?)?;
    let c = ctx.clone().unbind();
    let editing_key = editing.map(|e| e.0.to_owned());
    let old = editing.map(|e| e.2.clone());
    let done = func(py, move |py, args| {
        if !args.get_item(0)?.eq("ok")? {
            return Ok(none(py));
        }
        let ctx = c.bind(py);
        let a = args.get_item(1)?;
        let get = |k: &str| -> PyResult<String> { Ok(a.get_item(k)?.extract::<String>().unwrap_or_default()) };
        let name = get("name")?;
        let data = from_form(&name, &get("lists")?, &get("rows")?, &get("columns")?, old.as_ref());
        let problem: Option<String> = py.import("built_core.command_protocol")?.call_method1("schedule_check", (obj_of(py, &data)?,))?.extract()?;
        if let Some(why) = problem {
            let key = editing_key.clone().unwrap_or_default();
            form(ctx, Some((key.as_str(), &name, &data)), Some(&why))?;
            return Ok(none(py));
        }
        let win = ctx.getattr("win")?;
        match &editing_key {
            Some(key) if !key.is_empty() => {
                destinations::resave(&win, key, if name.trim().is_empty() { "Schedule" } else { name.trim() }, data)?;
                lib(py)?.call_method1("refresh", (&win,))?;
            }
            _ => {
                let id = crate::library_store::new_id();
                // The sheet's own view (the Library's state), not the window's.
                _state(&ctx.getattr("view")?)?.set_item("focus_new", &id)?;
                destinations::save_to_library(&win, "schedules", if name.trim().is_empty() { "Schedule" } else { name.trim() }, &data.to_string(), Some(id), 1, "", None, None, None, None, Some("Save schedule".into()))?;
            }
        }
        Ok(none(py))
    })?;
    let kw = PyDict::new(py);
    kw.set_item("on_done", done)?;
    kw.set_item("buttons", [("cancel", "Cancel"), ("ok", if editing.is_some_and(|e| !e.0.is_empty()) { "Save" } else { "Next…" })])?;
    let form = forms.getattr("Form")?.call((if editing.is_some_and(|e| !e.0.is_empty()) { "Edit schedule" } else { "New schedule" }, fields), Some(&kw))?;
    forms.call_method1("show", (ctx.getattr("win")?, form))?;
    Ok(())
}

/// Schedules: kept, listed and described here; the focused one's table
/// for this model in the detail pane.
#[pyclass(module = "built_render.wgpu_library", extends = LibraryProvider, dict)]
pub struct SchedulesProvider;

#[pymethods]
impl SchedulesProvider {
    #[new]
    pub(crate) fn new() -> PyClassInitializer<Self> {
        PyClassInitializer::from(LibraryProvider).add_subclass(SchedulesProvider)
    }

    #[classattr]
    fn id() -> &'static str {
        "schedules"
    }

    #[classattr]
    fn label() -> &'static str {
        "Schedules"
    }

    fn items<'py>(&self, py: Python<'py>, ctx: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        rows_with(py, ctx, "schedules", schedule_rows, schedule_picture)
    }

    /// The header's New schedule… and Import pack….
    fn type_action(&self, ctx: &Bound<'_, PyAny>, action: &str) -> PyResult<()> {
        match action {
            "new" => form(ctx, None, None),
            // Add-on packs bring schedules as items.
            "import" => super::packs::ask_import(ctx),
            _ => Ok(()),
        }
    }
}

pub(super) fn register(sub: &Bound<'_, PyModule>) -> PyResult<()> {
    sub.add_class::<SchedulesProvider>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_schedule_reads_in_words() {
        let data = json!({"format": FORMAT, "v": 1, "name": "Members", "lists": "class == 'IfcBeam'", "rows": "type",
            "columns": [{"key": "mark", "title": "Mark", "field": "copy.name"}, {"key": "len", "field": "param.L"}]});
        let rows = schedule_rows(&data);
        assert_eq!(rows[0].1, "class == 'IfcBeam'");
        assert_eq!(rows[1].1, "One row per type");
        assert_eq!(rows[2].1, "Mark, param.L");
        assert_eq!(schedule_rows(&json!({"columns": []}))[0].1, "Every element with a record");
        assert_eq!(schedule_picture(&data)["curves"].as_array().unwrap().len(), 11);
    }
}
