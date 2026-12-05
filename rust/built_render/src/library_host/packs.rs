// SPDX-License-Identifier: GPL-3.0-or-later
//! Junction details in Library › Presets: the rule in words, what a detail
//! adds, its pack, revision, author and licence, what it still needs;
//! Apply… on the selection in one step; Share pack…; Import pack… into a
//! Library destination with every file checked first; updates offered,
//! never applied by themselves. The pack format is `built_core`'s
//! (`live/pack.rs`); this side only lists, asks and stores.
use super::*;
use crate::library_store as store;
use pyo3::exceptions::PyValueError;
use serde_json::{json, Value};
use std::collections::HashMap;

fn err(text: impl Into<String>) -> PyErr {
    PyValueError::new_err(text.into())
}
fn proto(py: Python<'_>) -> PyResult<Bound<'_, PyModule>> {
    py.import("built_core.command_protocol")
}
fn val(py: Python<'_>, v: &Bound<'_, PyAny>) -> PyResult<Value> {
    serde_json::from_str(&dumps(py, v)?).map_err(|e| err(e.to_string()))
}
fn obj_of<'py>(py: Python<'py>, v: &Value) -> PyResult<Bound<'py, PyAny>> {
    json(py)?.call_method1("loads", (v.to_string(),))
}
fn text(v: &Value) -> String {
    v.as_str().map(str::to_owned).unwrap_or_else(|| if v.is_null() { String::new() } else { v.to_string() })
}

/// How many junctions of the model follow each detail.
pub(super) fn uses(py: Python<'_>, scene: Option<&Bound<'_, PyAny>>) -> PyResult<HashMap<String, usize>> {
    let mut out = HashMap::new();
    let Some(scene) = scene else { return Ok(out) };
    for row in val(py, &proto(py)?.call_method1("live_rows", (scene,))?)?.as_array().into_iter().flatten() {
        if row["kind"] == "junction" {
            if let Some(uid) = row["detail"]["uid"].as_str() {
                *out.entry(uid.to_owned()).or_default() += 1;
            }
        }
    }
    Ok(out)
}

/// The model's own presets by uid (to offer a newer pack revision).
pub(super) fn model_presets(py: Python<'_>, scene: Option<&Bound<'_, PyAny>>) -> PyResult<HashMap<String, Value>> {
    let catalog = proto(py)?.call_method1("preset_catalog", (scene.cloned(),))?;
    let rows: Vec<(Value, String)> = serde_json::from_value(val(py, &catalog)?).map_err(|e| err(e.to_string()))?;
    Ok(rows.into_iter().filter(|(_, s)| s == "model").map(|(p, _)| (text(&p["uid"]), p)).collect())
}

fn pack_rev(p: &Value) -> u64 {
    p["source"]["rev"].as_u64().or_else(|| p["rev"].as_u64()).unwrap_or(1)
}

/// A newer revision of a model detail, from a pack in the Library.
pub(super) fn update_offer(p: &Value, model: &HashMap<String, Value>) -> Option<(u64, u64)> {
    let here = model.get(&text(&p["uid"]))?;
    let source = &here["source"];
    if source.is_null() || p["source"]["pack"].is_null() || source["pack"] != p["source"]["pack"] {
        return None;
    }
    let (old, new) = (pack_rev(here), pack_rev(p));
    (new > old && source["hash"] != p["source"]["hash"]).then_some((old, new))
}

/// The details pane of a junction detail and its thumbnail key.
pub(super) fn describe(py: Python<'_>, p: &Value, used: usize, offer: Option<(u64, u64)>) -> PyResult<(Vec<Value>, String)> {
    let words = val(py, &proto(py)?.call_method1("junction_words", (obj_of(py, p)?,))?)?;
    let mut rows = Vec::new();
    if !text(&words["rule"]).is_empty() {
        rows.push(json!(["Meeting", words["rule"], ""]));
    }
    if !text(&words["adds"]).is_empty() {
        rows.push(json!(["Adds", words["adds"], ""]));
    }
    if let Some(needs) = p["needs"].as_array().filter(|n| !n.is_empty()) {
        let list: Vec<String> = needs.iter().map(text).collect();
        rows.push(json!(["Needs", list.join(", "), "warn"]));
    }
    if let Some((old, new)) = offer {
        rows.push(json!(["Update available", format!("rev {old} → {new} · {}", built_types::words::counted(used as usize, "use")), "warn"]));
    }
    for d in p["values"]["params"].as_array().into_iter().flatten() {
        if d["hidden"] == true {
            continue;
        }
        let name = d["name"].as_str().or(d["key"].as_str()).unwrap_or("");
        let unit = match d["unit"].as_str() {
            Some("mm") => " mm",
            Some("deg") => "°",
            _ => "",
        };
        let expr = text(&d["expr"]);
        let shown = if expr.parse::<f64>().is_ok() { format!("{expr}{unit}") } else { format!("= {expr}") };
        rows.push(json!([name, shown, if d["lock"] == "fixed" { "fixed" } else { "" }]));
    }
    let class = p["record"]["class"].as_str().unwrap_or("IfcElementAssembly");
    rows.push(json!(["Files as", match p["record"]["predefined_type"].as_str() {
        Some(t) => format!("{class} · {t}"),
        None => class.to_owned(),
    }, ""]));
    rows.push(json!(["Used", if used == 0 { "not in this model".to_owned() } else { format!("{used} in this model") }, ""]));
    let source = &p["source"];
    let pack = source["name"].as_str().or(p["pack"].as_str()).unwrap_or("");
    if !pack.is_empty() {
        let version = source["version"].as_str().map(|v| format!(" {v}")).unwrap_or_default();
        rows.push(json!(["Pack", format!("{pack}{version}"), ""]));
    }
    rows.push(json!(["Detail revision", pack_rev(p).to_string(), ""]));
    for (key, label) in [("author", "Author"), ("licence", "Licence")] {
        let v = if p[key].is_null() { &p["source"][key] } else { &p[key] };
        let shown = v["name"].as_str().map(str::to_owned).unwrap_or_else(|| text(v));
        if !shown.is_empty() {
            rows.push(json!([label, shown, ""]));
        }
    }
    if let Some(from) = p["provenance"]["derived_from"]["uid"].as_str() {
        rows.push(json!(["Derived from", from, ""]));
    }
    Ok((rows, text(&words["thumb"])))
}

/// A detail's thumbnail key.
pub(super) fn junction_thumb(py: Python<'_>, p: &Value) -> PyResult<String> {
    let words = val(py, &proto(py)?.call_method1("junction_words", (obj_of(py, p)?,))?)?;
    Ok(text(&words["thumb"]))
}

/// Every preset row the Library lists, with what each one is (for the
/// definitions a detail needs and for Share pack).
pub(super) fn all_rows(ctx: &Bound<'_, PyAny>) -> PyResult<Vec<Value>> {
    let py = ctx.py();
    let mut out: Vec<Value> = super::presets::listed(ctx)?.into_iter().map(|(p, _)| p).collect();
    let scene = ctx.getattr_opt("scene")?.filter(|s| s.hasattr("_root").unwrap_or(false));
    for row in super::destinations::items(py, scene.as_ref(), &["presets"])? {
        let p = row["preset"].clone();
        if !out.iter().any(|o| o["uid"] == p["uid"]) {
            out.push(p);
        }
    }
    Ok(out)
}

/// Older Library imports stored the verified component in the component
/// entry's files. Supply those bytes with the definition on Apply as well.
fn definitions<'p>(ctx: &Bound<'p, PyAny>, p: &Value, rows: &[Value]) -> PyResult<Bound<'p, PyAny>> {
    let py = ctx.py();
    let defs = proto(py)?.call_method1("junction_definitions", (obj_of(py, p)?, obj_of(py, &json!(rows))?))?;
    let mut catalog = None;
    for row in defs.try_iter()? {
        let row = row?;
        let mut value = val(py, &row)?;
        let parts = value["values"]["contents"].as_array().cloned().unwrap_or_default();
        for item in parts {
            let Some(id) = item["part"]["component"].as_str() else { continue };
            if value["source"]["components"][id].is_object() { continue; }
            if catalog.is_none() {
                let scene = ctx.getattr_opt("scene")?;
                catalog = Some(super::destinations::entries(py, scene.as_ref(), &["components"])?);
            }
            for entry in catalog.iter().flatten().filter(|l| l.entry.id == id) {
                let Some(root) = &entry.dest.root else { continue };
                let path = store::files_dir(root, "components", id).join("component.built");
                if !path.is_file() { continue; }
                let data = pyo3::types::PyBytes::new(py, &std::fs::read(path)?);
                let hash = py.import("hashlib")?.call_method1("sha256", (&data,))?
                    .call_method0("hexdigest")?.extract::<String>()?;
                let hash = format!("sha256:{hash}");
                let dependency = value["depends"].as_array().and_then(|d| d.iter().find(|v| v["key"] == id));
                if dependency.and_then(|d| d["hash"].as_str()).is_some_and(|want| want != hash) {
                    continue;
                }
                let rev = dependency.and_then(|d| d["rev"].as_u64()).unwrap_or(1);
                let encoded: String = py.import("base64")?.call_method1("b64encode", (data,))?
                    .call_method1("decode", ("ascii",))?.extract()?;
                value["source"]["components"][id] = json!({"hash":hash,"rev":rev,"data":encoded});
                row.set_item("source", obj_of(py, &value["source"])?)?;
                break;
            }
        }
    }
    Ok(defs)
}

fn ask_pieces(
    ctx: &Bound<'_, PyAny>,
    mut members: Vec<(String,String, String, u64)>,
) -> PyResult<()> {
    let Some((id, uid, name, count)) = members.pop() else {
        return Ok(());
    };
    let py = ctx.py();
    let held = ctx.clone().unbind();
    let done = func(py, move |py, args| {
        let choice = args.get_item(0)?.extract::<Option<String>>()?;
        if let Some(choice) = choice {
            let ctx = held.bind(py);
            let kw = PyDict::new(py);
            kw.set_item("junction", &id)?;
            kw.set_item("member", &uid)?;
            kw.set_item(
                "choice",
                if choice == crate::ui::tr("Split into separate elements") {
                    "split"
                } else {
                    "keep"
                },
            )?;
            let reply = core(ctx, "interaction_pieces", &kw)?;
            if !reply.get_item("ok")?.is_truthy()? {
                flash(ctx, &reason(&reply, "The pieces changed")?)?;
            }
            notify(&ctx.getattr("vp")?)?;
            ask_pieces(ctx, members.clone())?;
        }
        Ok(none(py))
    })?;
    let kw = PyDict::new(py);
    kw.set_item("done", done)?;
    py.import("built_render.chrome_forms")?.call_method(
        "ask_choice",
        (
            ctx.getattr("win")?,
            crate::ui::tr("Cut member"),
            format!("{name} has {count} pieces"),
            vec![crate::ui::tr("Keep as one element"), crate::ui::tr("Split into separate elements")],
        ),
        Some(&kw),
    )?;
    Ok(())
}

/// A new disconnection can follow placement, a move, a resize or an edit
/// to the assembly. Ask once for each unresolved member in this window.
pub(crate) fn prompt_pieces(view: &Bound<'_, PyAny>, win: &Bound<'_, PyAny>, scene: &Bound<'_, PyAny>) -> PyResult<()> {
    let Some(version) = scene.getattr_opt("version")? else { return Ok(()) };
    let token = (scene.as_ptr() as usize, version.extract::<u64>()?);
    if view.getattr_opt("_piece_question_version")?.is_some_and(|v| v.extract().ok() == Some(token)) {
        return Ok(());
    }
    let py = scene.py();
    let questions: Vec<(String, String, String, u64)> =
        proto(py)?.call_method1("interaction_questions", (scene,))?.extract()?;
    let old: Vec<(String, String, String, u64)> = view.getattr_opt("_piece_questions")?.and_then(|v| v.extract().ok()).unwrap_or_default();
    let new: Vec<_> = questions.iter().filter(|q| !old.contains(q)).cloned().collect();
    view.setattr("_piece_questions", questions)?;
    view.setattr("_piece_question_version", token)?;
    if !new.is_empty() {
        // The native form host can acquire input only after the paint ends.
        let ctx = ctx_of(py, win, view)?.unbind();
        let show = func(py, move |py, _| {
            let ctx = ctx.bind(py);
            if ctx.getattr("win")?.getattr("viewport")?.getattr("scene")?.is(&ctx.getattr("scene")?) {
                ask_pieces(ctx, new.clone())?;
            }
            Ok(none(py))
        })?;
        py.import("views.wgpu_ui")?.call_method1("later", (view, 0, show))?;
    }
    Ok(())
}

/// Apply… a detail to the selected members (main first), embedding the
/// detail and what it needs in the same step.
pub(super) fn apply(ctx: &Bound<'_, PyAny>, p: &Value) -> PyResult<()> {
    let py = ctx.py();
    if let Some(needs) = p["needs"].as_array().filter(|n| !n.is_empty()) {
        let list: Vec<String> = needs.iter().map(text).collect();
        return flash(ctx, &format!("{} needs {}", text(&p["name"]), list.join(", ")));
    }
    let scene = ctx.getattr("scene")?;
    let mut picks = Vec::new();
    for g in scene.getattr("selection")?.try_iter()? {
        if let Some(uid) = g?.getattr_opt("uid")? {
            picks.push(uid.extract::<String>()?);
        }
    }
    let api = proto(py)?;
    // A Repeat picked (its assembly or one of its copies): the detail goes
    // along it, on every copy (docs/junctions.md §2.8), bound to its source.
    let mut along = None;
    if super::presets::template_use(p) != Some("interaction") {
        let groups = scene.call_method0("groups_by_uid")?;
        let mut sources = std::collections::HashMap::new();
        for r in api.call_method1("live_rows", (&scene,))?.try_iter()? {
            let r = r?;
            if r.get_item("kind")?.eq("repeat")? {
                sources.insert(r.get_item("uid")?.extract::<String>()?, (r.get_item("owner")?.extract::<String>()?, r.get_item("source")?.extract::<Option<String>>()?));
            }
        }
        for pick in picks.iter_mut() {
            let by_owner = sources.values().find(|(owner, _)| owner == pick).and_then(|(_, s)| s.clone());
            let by_copy = || -> Option<String> {
                let g = groups.call_method1("get", (pick.as_str(),)).ok().filter(|g| !g.is_none())?;
                let row: String = g.getattr("ext").ok()?.get_item("built.repeat").ok()?.get_item("row").ok()?.extract().ok()?;
                sources.get(&row)?.1.clone()
            };
            if let Some(source) = by_owner.or_else(by_copy) {
                *pick = source;
                along = Some(json!({"end": "both"}));
            }
        }
    }
    let bindings = match api.call_method1("junction_bind", (&scene, obj_of(py, p)?, picks)) {
        Ok(b) => b,
        Err(e) => return flash(ctx, &e.value(py).str()?.to_string()),
    };
    let rows = all_rows(ctx)?;
    let definitions = match definitions(ctx, p, &rows) {
        Ok(d) => d,
        Err(e) => return flash(ctx, &e.value(py).str()?.to_string()),
    };
    let kw = PyDict::new(py);
    kw.set_item("detail", text(&p["uid"]))?;
    kw.set_item("bindings", bindings)?;
    kw.set_item("definitions", definitions)?;
    if let Some(a) = &along {
        kw.set_item("along", obj_of(py, a)?)?;
    }
    let reply = core(ctx, "junction_apply", &kw)?;
    if !reply.get_item("ok")?.is_truthy()? {
        return flash(ctx, &reason(&reply, "The detail does not apply here")?);
    }
    notify(&ctx.getattr("vp")?)?;
    if super::presets::template_use(p)==Some("interaction") {
        cs(py)?.call_method1("close",(ctx.getattr("win")?,))?;

    }
    flash(ctx, &if along.is_some() { format!("{} applied along the Repeat, on every copy", text(&p["name"])) } else { format!("{} applied", text(&p["name"])) })
}

/// Update the model's copy of a detail to the Library's newer revision: its
/// uses follow in one step.
pub(super) fn update_model(ctx: &Bound<'_, PyAny>, p: &Value) -> PyResult<()> {
    let py = ctx.py();
    let rows = all_rows(ctx)?;
    let defs = match definitions(ctx, p, &rows) {
        Ok(d) => d,
        Err(e) => return flash(ctx, &e.value(py).str()?.to_string()),
    };
    let args = PyDict::new(py);
    args.set_item("rows", defs)?;
    let reply = core(ctx, "preset_update", &args)?;
    if !reply.get_item("ok")?.is_truthy()? {
        return flash(ctx, &reason(&reply, "Update failed")?);
    }
    notify(&ctx.getattr("vp")?)?;
    flash(ctx, &format!("{} updated to revision {}", text(&p["name"]), pack_rev(p)))
}

fn slug(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect();
    let s = s.split('-').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
    if s.is_empty() { "pack".into() } else { s }
}

/// Write a pack: `details` and what they need, to `dest`.
pub(crate) fn export(py: Python<'_>, scene: Option<&Bound<'_, PyAny>>, details: &[Value], rows: &[Value], meta: &Value, dest: &str) -> PyResult<Value> {
    if dest.trim().is_empty() {
        return Err(err("Choose where to write the pack"));
    }
    let report = proto(py)?.call_method1(
        "pack_export",
        (obj_of(py, &json!(details))?, obj_of(py, meta)?, dest.trim(), obj_of(py, &json!(rows))?, scene.cloned()),
    )?;
    val(py, &report)
}

/// Share pack…: the pack's name, version, author and licence (no default
/// licence), where to write it, and whether only this detail goes.
pub(super) fn share(ctx: &Bound<'_, PyAny>, p: &Value) -> PyResult<()> {
    let py = ctx.py();
    let forms = py.import("built_render.chrome_forms")?;
    let field = forms.getattr("Field")?;
    let pack = p["source"]["name"].as_str().or(p["pack"].as_str()).filter(|s| !s.is_empty()).unwrap_or("My details").to_owned();
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let dest = home.join(format!("{}.builtpack", slug(&pack)));
    let fields = PyList::empty(py);
    fields.append(field.call1(("name", "edit", "Pack name", &pack))?)?;
    fields.append(field.call1(("version", "edit", "Version", "1.0.0"))?)?;
    fields.append(field.call1(("author", "edit", "Author", ""))?)?;
    fields.append(field.call1(("licence", "edit", "Licence (SPDX id)", ""))?)?;
    fields.append(field.call1(("dest", "edit", "Write to", dest.to_string_lossy().to_string()))?)?;
    fields.append(field.call1(("only", "check", format!("Only {}", text(&p["name"])), false))?)?;
    let c = ctx.clone().unbind();
    let detail = p.clone();
    let done = func(py, move |py, args| {
        if !args.get_item(0)?.eq("ok")? {
            return Ok(none(py));
        }
        let vals = args.get_item(1)?;
        let get = |k: &str| -> PyResult<String> { Ok(vals.get_item(k)?.extract::<String>().unwrap_or_default()) };
        let ctx = c.bind(py);
        let rows = all_rows(ctx)?;
        let name = get("name")?;
        let details: Vec<Value> = if vals.get_item("only")?.is_truthy()? {
            vec![detail.clone()]
        } else {
            let pack_of = |r: &Value| r["source"]["name"].as_str().or(r["pack"].as_str()).unwrap_or("").to_owned();
            let wanted = pack_of(&detail);
            rows.iter().filter(|r| r["primitive"] == detail["primitive"] && pack_of(r) == wanted).cloned().collect()
        };
        let mut meta = json!({"name": name, "version": get("version")?, "author": get("author")?, "licence": get("licence")?});
        if let Some(id) = detail["source"]["pack"].as_str().filter(|_| detail["source"]["name"] == name.as_str()) {
            meta["id"] = json!(id);
        }
        let scene = ctx.getattr_opt("scene")?.filter(|s| s.hasattr("_root").unwrap_or(false));
        match export(py, scene.as_ref(), &details, &rows, &meta, &get("dest")?) {
            Ok(report) => flash(ctx, &format!("Pack written: {} detail{} to {}", report["rows"], if report["rows"] == 1 { "" } else { "s" }, text(&report["path"])))?,
            Err(e) => flash(ctx, &e.value(py).str()?.to_string())?,
        }
        Ok(none(py))
    })?;
    let kw = PyDict::new(py);
    kw.set_item("on_done", done)?;
    kw.set_item("buttons", [("cancel", "Cancel"), ("ok", "Write pack")])?;
    let form = forms.getattr("Form")?.call(("Share pack", fields), Some(&kw))?;
    forms.call_method1("show", (ctx.getattr("win")?, form))?;
    Ok(())
}

/// What the Library holds already, for dependency resolution: preset uid →
/// hash, and `component:<id>` for saved components.
fn known(py: Python<'_>, ctx: &Bound<'_, PyAny>) -> PyResult<Value> {
    let mut out = serde_json::Map::new();
    for r in all_rows(ctx)? {
        out.insert(text(&r["uid"]).to_lowercase(), json!(text(&r["hash"])));
    }
    let scene = ctx.getattr_opt("scene")?.filter(|s| s.hasattr("_root").unwrap_or(false));
    for l in super::destinations::entries(py, scene.as_ref(), &["components"])? {
        out.insert(format!("component:{}", l.entry.id), json!(""));
    }
    Ok(Value::Object(out))
}

/// Read and check a pack, then store it at a Library destination: every
/// row or none. Rows that need something missing are stored listed with
/// what they need (they cannot be applied); "This model" takes only the
/// rows that are complete. Returns {"ok", "needs", "skipped", "destination"}.
pub(crate) fn import(py: Python<'_>, ctx: &Bound<'_, PyAny>, path: &str, destination: &str) -> PyResult<Value> {
    let known = known(py, ctx)?;
    let plan = proto(py)?.call_method1("pack_read", (path, obj_of(py, &known)?))?;
    let rows: Vec<Value> = serde_json::from_value(val(py, &plan.get_item("rows")?)?).map_err(|e| err(e.to_string()))?;
    let pack = val(py, &plan.get_item("pack")?)?;
    let tag = pack["name"].as_str().unwrap_or("").to_owned();
    // Library items (schedules, set recipes, view templates, title
    // blocks) go where the rows go, as Library entries tagged by the pack.
    let mut entries: Vec<store::Entry> = Vec::new();
    for item in val(py, &plan.get_item("items")?)?.as_array().into_iter().flatten() {
        let mut e: store::Entry = serde_json::from_value(item.clone()).map_err(|e| err(e.to_string()))?;
        e.saved = store::now();
        if !tag.is_empty() {
            e.tags = vec![tag.clone()];
        }
        if e.description.is_empty() {
            e.description = text(&pack["description"]);
        }
        e.check().map_err(err)?;
        entries.push(e);
    }
    let components = plan.get_item("components")?;
    let scene = ctx.getattr_opt("scene")?.filter(|s| s.hasattr("_root").unwrap_or(false));
    let dest = super::destinations::all(py, scene.as_ref())?
        .into_iter()
        .find(|d| d.key == destination)
        .ok_or_else(|| err(format!("No Library destination “{destination}”")))?;
    if !dest.writable {
        return Err(err(if dest.reason.is_empty() { format!("{} cannot be written", dest.label) } else { dest.reason.clone() }));
    }
    let (ready, needing): (Vec<Value>, Vec<Value>) = rows.into_iter().partition(|r| r.get("needs").is_none());
    if dest.key == "model" {
        if ready.is_empty() && entries.is_empty() {
            return Err(err("Nothing in this pack can be applied yet: every detail needs something missing"));
        }
        let vp = ctx.getattr("vp")?;
        let mut stepped = false;
        if !ready.is_empty() {
            let args = PyDict::new(py);
            args.set_item("rows", obj_of(py, &json!(ready))?)?;
            let reply = core(ctx, "preset_update", &args)?;
            if !reply.get_item("ok")?.is_truthy()? {
                return Err(err(reason(&reply, "Import failed")?));
            }
            stepped = true;
        }
        if !entries.is_empty() {
            let scene = vp.getattr("scene")?;
            if let Err(e) = super::destinations::model_put_entries(py, &vp, &scene, entries.clone()) {
                // All or none: the rows' step goes too.
                if stepped {
                    vp.getattr("history")?.call_method0("undo")?;
                }
                return Err(e);
            }
        }
        notify(&vp)?;
        let mut out = json!({"ok": ready.len() + entries.len(), "needs": 0, "skipped": needing.len(), "destination": dest.label});
        if !entries.is_empty() {
            out["items"] = json!(entries.len());
        }
        return Ok(out);
    }
    let root = dest.root.clone().ok_or_else(|| err("Not a folder destination"))?;
    store::probe_writable(&root).map_err(|e| err(format!("{} cannot be written: {e}", dest.label)))?;
    // Every write is undone if one fails: nothing is half-imported.
    let mut written: Vec<(String, String, Option<store::Entry>)> = Vec::new();
    let result = (|| -> PyResult<()> {
        let tmp = py.import("tempfile")?.call_method0("mkdtemp")?.extract::<PathBuf>()?;
        for item in components.call_method0("items")?.try_iter()? {
            let item = item?;
            let uid: String = item.get_item(0)?.extract()?;
            let bytes: Vec<u8> = item.get_item(1)?.extract()?;
            let id = uid.to_lowercase();
            if !store::valid_id(&id) {
                return Err(err(format!("Invalid component id {uid}")));
            }
            let file = tmp.join(format!("{id}.built"));
            std::fs::write(&file, &bytes)?;
            let mut e = store::Entry::new("components", &id, &format!("Component {uid}"), json!({"file": "component.built", "uid": uid}));
            e.tags = vec![tag.clone()];
            e.saved = store::now();
            let old = store::read(&root, "components", &id);
            written.push(("components".into(), id.clone(), old.clone()));
            e.rev = store::next_revision(old.as_ref(), 1);
            store::write(&root, &e, None, &[("component.built".into(), file)]).map_err(|e| err(e.to_string()))?;
        }
        let _ = std::fs::remove_dir_all(&tmp);
        for row in ready.iter().chain(&needing) {
            let id = text(&row["uid"]).to_lowercase();
            if !store::valid_id(&id) {
                return Err(err("A detail has an invalid id"));
            }
            let mut e = store::Entry::new("presets", &id, &text(&row["name"]), row.clone());
            e.tags = vec![if tag.is_empty() { text(&row["pack"]) } else { tag.clone() }];
            e.description = text(&pack["description"]);
            e.saved = store::now();
            let old = store::read(&root, "presets", &id);
            written.push(("presets".into(), id.clone(), old.clone()));
            e.rev = store::next_revision(old.as_ref(), row["rev"].as_u64().unwrap_or(1));
            e.check().map_err(err)?;
            store::write(&root, &e, None, &[]).map_err(|e| err(e.to_string()))?;
        }
        for e in &entries {
            let mut e = e.clone();
            let old = store::read(&root, &e.kind, &e.id);
            written.push((e.kind.clone(), e.id.clone(), old.clone()));
            e.rev = store::next_revision(old.as_ref(), e.rev);
            store::write(&root, &e, None, &[]).map_err(|e| err(e.to_string()))?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        for (kind, id, old) in written.iter().rev() {
            match old {
                Some(entry) => {
                    let _ = store::write(&root, entry, None, &[]);
                }
                None => {
                    let _ = store::remove(&root, kind, id);
                }
            }
        }
        return Err(e);
    }
    super::destinations::changed();
    let mut out = json!({"ok": ready.len() + entries.len(), "needs": needing.len(), "skipped": 0, "destination": dest.label});
    if !entries.is_empty() {
        out["items"] = json!(entries.len());
    }
    Ok(out)
}

/// Import pack…: the path, then where to keep it.
pub(super) fn ask_import(ctx: &Bound<'_, PyAny>) -> PyResult<()> {
    let py = ctx.py();
    let c = ctx.clone().unbind();
    let done = func(py, move |py, args| {
        let path = args.get_item(0)?;
        if path.is_none() {
            return Ok(none(py));
        }
        let path: String = path.extract()?;
        let ctx = c.bind(py);
        // Format 1 files keep their old behaviour: into this model.
        let plan = match proto(py)?.call_method1("pack_read", (&path,)) {
            Ok(p) => p,
            Err(e) => {
                flash(ctx, &e.value(py).str()?.to_string())?;
                return Ok(none(py));
            }
        };
        if plan.get_item("v")?.extract::<u64>()? == 1 {
            let rows = val(py, &plan.get_item("rows")?)?;
            super::presets::import_v1(ctx, rows)?;
            return Ok(none(py));
        }
        let scene = ctx.getattr_opt("scene")?.filter(|s| s.hasattr("_root").unwrap_or(false));
        let dests: Vec<(String, String)> = super::destinations::all(py, scene.as_ref())?
            .into_iter()
            .filter(|d| d.writable)
            .map(|d| (d.key, d.label))
            .collect();
        let rows = val(py, &plan.get_item("rows")?)?;
        let count = rows.as_array().map_or(0, Vec::len) + val(py, &plan.get_item("items")?)?.as_array().map_or(0, Vec::len);
        let needs = rows.as_array().into_iter().flatten().filter(|r| r.get("needs").is_some()).count();
        let name = val(py, &plan.get_item("pack")?)?["name"].as_str().unwrap_or("").to_owned();
        let forms = py.import("built_render.chrome_forms")?;
        let field = forms.getattr("Field")?;
        let fields = PyList::empty(py);
        let summary = if needs > 0 {
            format!("{} · {needs} need something this Library lacks and will be listed, not applied", built_types::words::counted(count as usize, "item"))
        } else {
            format!("{}, all ready", built_types::words::counted(count as usize, "item"))
        };
        fields.append(field.call1(("summary", "text", if name.is_empty() { "Pack".to_owned() } else { name }, summary))?)?;
        let options: Vec<(String, String)> = dests.clone();
        let first = dests.iter().find(|d| d.0 == "mine").or(dests.first()).map(|d| d.0.clone()).unwrap_or_default();
        let kw = PyDict::new(py);
        kw.set_item("options", options)?;
        fields.append(field.call(("dest", "choice", "Keep in", first), Some(&kw))?)?;
        let c2 = ctx.clone().unbind();
        let path2 = path.clone();
        let finish = func(py, move |py, args| {
            if !args.get_item(0)?.eq("ok")? {
                return Ok(none(py));
            }
            let ctx = c2.bind(py);
            let dest: String = args.get_item(1)?.get_item("dest")?.extract()?;
            match import(py, ctx, &path2, &dest) {
                Ok(r) => flash(ctx, &format!("Imported {} item{} into {}{}", r["ok"], if r["ok"] == 1 { "" } else { "s" }, text(&r["destination"]),
                    if r["needs"].as_u64().unwrap_or(0) > 0 { format!(" · {} need something missing", r["needs"]) } else { String::new() }))?,
                Err(e) => flash(ctx, &e.value(py).str()?.to_string())?,
            }
            Ok(none(py))
        })?;
        let kw = PyDict::new(py);
        kw.set_item("on_done", finish)?;
        kw.set_item("buttons", [("cancel", "Cancel"), ("ok", "Import")])?;
        let form = forms.getattr("Form")?.call(("Import pack", fields), Some(&kw))?;
        forms.call_method1("show", (ctx.getattr("win")?, form))?;
        Ok(none(py))
    })?;
    py.import("built_render.chrome_forms")?
        .getattr("ask_text")?
        .call((ctx.getattr("win")?, "Import pack", "Pack folder, pack.json or .builtpack"), Some(&[("done", done)].into_py_dict(py)?))?;
    Ok(())
}

/// Import a pack without the dialogs (scripts and tests).
#[pyfunction]
#[pyo3(signature=(win, path, destination="mine"))]
fn import_pack<'py>(win: &Bound<'py, PyAny>, path: &str, destination: &str) -> PyResult<Bound<'py, PyAny>> {
    let py = win.py();
    let ctx = ctx_of(py, win, &win.getattr("view")?)?;
    obj_of(py, &import(py, &ctx, path, destination)?)
}

/// Share pack without the dialog: details by uid from everything the
/// Library lists.
#[pyfunction]
#[pyo3(signature=(win, uids, dest, meta=None))]
fn share_pack<'py>(win: &Bound<'py, PyAny>, uids: Vec<String>, dest: &str, meta: Option<&Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyAny>> {
    let py = win.py();
    let ctx = ctx_of(py, win, &win.getattr("view")?)?;
    let rows = all_rows(&ctx)?;
    let details: Vec<Value> = uids
        .iter()
        .map(|u| rows.iter().find(|r| r["uid"] == u.as_str()).cloned().ok_or_else(|| err(format!("Unknown detail {u}"))))
        .collect::<PyResult<_>>()?;
    let meta = match meta {
        Some(m) => val(py, m)?,
        None => json!({"name": "My details"}),
    };
    let scene = win.getattr("viewport")?.getattr("scene")?;
    obj_of(py, &export(py, Some(&scene), &details, &rows, &meta, dest)?)
}

pub(super) fn register(sub: &Bound<'_, PyModule>) -> PyResult<()> {
    sub.add_function(wrap_pyfunction!(import_pack, sub)?)?;
    sub.add_function(wrap_pyfunction!(share_pack, sub)?)
}

/// Why a protocol reply failed: its error, else what rejected it, else
/// `fallback` (a reply carries `error: None` beside its `rejected` reason).
pub(super) fn reason(reply: &Bound<'_, PyAny>, fallback: &str) -> PyResult<String> {
    for key in ["error", "rejected"] {
        let v = reply.call_method1("get", (key,))?;
        if !v.is_none() && v.is_truthy()? {
            return Ok(v.str()?.to_string());
        }
    }
    Ok(fallback.to_owned())
}
