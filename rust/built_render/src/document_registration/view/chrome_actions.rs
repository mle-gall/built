// SPDX-License-Identifier: GPL-3.0-or-later
//! The chrome's actions (`views.wgpu_ui._run`): what egui queued during a
//! frame ("kind:arg"), run after it; the settings forms that mirror a
//! panel's controls; and the command search.
use super::chrome_frame::{attr, own, render, ui};
use super::*;
use pyo3::exceptions::{PyException, PyKeyError, PyOSError, PyRuntimeError, PyValueError};

fn partition(text: &str) -> (&str, &str) {
    text.split_once(':').unwrap_or((text, ""))
}
fn empty<'py>(py: Python<'py>) -> Bound<'py, PyList> {
    PyList::empty(py)
}
/// `getattr(getattr(win, "_doc", None), "stand_in", None)`.
fn stand_in<'py>(win: &Obj<'py>) -> Reply<'py> {
    attr(&attr(win, "_doc")?, "stand_in")
}
fn flash(viewport: &Obj<'_>, message: &Obj<'_>) -> PyResult<()> {
    viewport.call_method1("flash_status", (message.str()?,)).map(drop)
}
pub(super) fn prompt<'py>(view: &Obj<'py>, title: impl IntoPyObject<'py>, body: impl IntoPyObject<'py>, yes: impl IntoPyObject<'py>) -> PyResult<()> {
    let py = view.py();
    let buttons = PyList::new(py, [("yes", yes.into_bound_py_any(py)?), ("no", "Cancel".into_bound_py_any(py)?)])?;
    view.getattr("renderer")?.call_method1("ui_set_prompt", (title, body, buttons)).map(drop)
}

/// Where the model is seen, in device coordinates (ui.rs `free_ndc`): the
/// window minus the rail, dock and bars showing. None without the chrome.
pub(super) fn free_area<'py>(a: &Args<'py>) -> Reply<'py> {
    let view = stand_in(&a.get_item(0)?)?;
    if view.is_none() || !attr_flag(&view, "_ui_attached", false)? {
        return Ok(none(a.py()));
    }
    view.getattr("renderer")?.call_method0("ui_free_ndc")
}

/// Review frames the model into the window the panels left (B8); leaving
/// it, the camera goes back to where it was if Review's framing is
/// untouched.
pub(super) fn review_camera<'py>(a: &Args<'py>) -> Reply<'py> {
    let py = a.py();
    let win = a.get_item(0)?;
    let state = win.getattr("__dict__")?;
    if a.get_item(1)?.is_truthy()? {
        let before = win.call_method0("_camera_pose")?;
        win.call_method0("_on_zoom_extents")?;
        state.set_item("_review_back", (before, win.call_method0("_camera_pose")?))?;
        return Ok(none(py));
    }
    let back = state.call_method1("pop", ("_review_back", py.None()))?;
    if !back.is_none() && back.get_item(1)?.eq(win.call_method0("_camera_pose")?)? {
        let viewport = win.getattr("viewport")?;
        let camera = viewport.getattr("camera")?;
        let [x, y, z, distance, yaw, pitch] = unpack::<6>(&back.get_item(0)?)?;
        camera.setattr("distance", distance)?;
        camera.setattr("yaw", yaw)?;
        camera.setattr("pitch", pitch)?;
        camera.setattr("target", (x, y, z))?;
        viewport.call_method0("update")?;
    }
    Ok(none(py))
}

pub(super) fn run<'py>(a: &Args<'py>) -> Reply<'py> {
    let py = a.py();
    let (win, source_view) = (a.get_item(0)?, a.get_item(2)?);
    if win.is_none() {
        return Ok(none(py));
    }
    for action in a.get_item(1)?.try_iter()? {
        run_one(&win, &action?, &source_view)?;
    }
    Ok(none(py))
}

fn run_one<'py>(win: &Obj<'py>, action: &Obj<'py>, source_view: &Obj<'py>) -> PyResult<()> {
    let py = win.py();
    let module = ui(py)?;
    let glue = render(py)?;
    let dialogs = glue.getattr("chrome_dialogs")?;
    let library = || glue.getattr("wgpu_library");
    let text: String = action.extract()?;
    let (kind, arg) = partition(&text);
    let viewport = || win.getattr("viewport");
    match kind {
        "extension" => return win.call_method1("run_command", (action,)).map(drop),
        "jreview" => return crate::junction_review::action(win, arg),
        "jcapture" => return crate::junction_capture::action(win, arg),
        "scenephoto" => {
            let view = dialogs.call_method1("view_of", (win,))?;
            if !view.is_none() {
                let (pixels, failure) = match glue.call_method1("render_scene_photo", (win, arg)) {
                    Ok(pixels) => (pixels, None),
                    // The visible row retries a missed frame.
                    Err(error) if error.is_instance_of::<PyRuntimeError>(py) || error.is_instance_of::<PyValueError>(py) || error.is_instance_of::<PyOSError>(py) => (none(py), None),
                    Err(error) => (none(py), Some(error)),
                };
                view.getattr("renderer")?.call_method1("ui_finish_scene_photo", (arg, pixels))?;
                if let Some(error) = failure {
                    return Err(error);
                }
            }
            return Ok(());
        }
        "scenephotomode" => return glue.call_method1("save_thumbnail_mode", (arg == "1",)).map(drop),
        "font" => return glue.getattr("font_picker")?.call_method1("answer", (win, arg, source_view)).map(drop),
        "review" => return direct(py, review_camera, (win, arg == "1")).map(drop),
        "sheet" => return dialogs.call_method1("answer", (win, arg)).map(drop),
        "job" => {
            let (verb, job) = partition(arg);
            let job = dialogs.call_method1("find_job", (win, job))?;
            if verb == "cancel" && !job.is_none() {
                job.call_method0("cancel")?;
            }
            return Ok(());
        }
        "dlg" => {
            if dialogs.call_method1("current_sheet", (win,))?.is_none() {
                glue.getattr("chrome_forms")?.call_method1("action", (win, arg))?;
            }
            return Ok(());
        }
        _ => {}
    }
    if dialogs.call_method1("modal", (win,))?.is_truthy()? {
        return Ok(()); // a click queued before the sheet came up
    }
    match kind {
        "plugin" => return crate::plugin_panels::dispatch(win, pyo3::types::PyString::new(py, arg).as_any()),
        "task" => return crate::tasks_host::task_action(win, arg),
        "activity" | "activity2" | "dismiss" | "pause-toast" | "resume-toast" => {
            for row in dialogs.call_method1("history", (win,))?.try_iter()? {
                let row = row?;
                if row.getattr("id")?.eq(arg)? {
                    match kind {
                        "pause-toast" | "resume-toast" => { row.call_method1("hover", (kind == "pause-toast",))?; }
                        _ => {
                            row.setattr("toast", false)?;
                            let cb = row.getattr(if kind == "activity2" { "second_action" } else { "action" })?;
                            if kind != "dismiss" && cb.is_callable() { cb.call0()?; }
                        }
                    }
                    break;
                }
            }
            return Ok(());
        }
        "linkbanner" => {
            if arg == "locate" {
                let links = py.import("built_core.links")?;
                let scene = viewport()?.getattr("scene")?;
                for group in links.call_method1("linked_groups", (&scene,))?.try_iter()? {
                    let group = group?;
                    let path = links.call_method1("link_of", (&group,))?.get_item("path")?;
                    if links.call_method1("link_state", (&scene, path))?.eq("missing")? {
                        if group.is_truthy()? {
                            module.call_method1("_link_action", (win, dialogs.call_method1("view_of", (win,))?, group, "linkrelink"))?;
                        }
                        break;
                    }
                }
                dialogs.call_method1("update_link_banner", (win,))?;
            } else {
                win.getattr("_doc")?.setattr("_missing_link_banner", "")?;
            }
            return dialogs.call_method1("_repaint", (win,)).map(drop);
        }
        "lsheet" => return glue.getattr("chrome_sheet")?.call_method1("action", (win, arg)).map(drop),
        "start" => return glue.getattr("wgpu_start")?.call_method1("action", (win, arg)).map(drop),
        "sheets" => return py.import("built_render.sheet_workspace")?.call_method1("action", (win, arg)).map(drop),
        "sketch" => return crate::sketch_workspace::action(win, arg),
        "tab" if arg == "scene:editcamera" => {
            return win.call_method1("edit_scene_camera", (glue.call_method1("marked_view", (win,))?,)).map(drop);
        }
        _ => {}
    }
    if kind == "panel" || (kind == "act" && arg == "camera") || (kind == "tab" && arg == "scene:camera") {
        let payload = if kind == "panel" { arg } else { "[\"camera.open\",null]" };
        return glue.call_method1("inspector_action", (win, win.getattr("_doc")?.getattr("stand_in")?, payload)).map(drop);
    }
    let view = stand_in(win)?;
    match kind {
        "drawer" => { crate::plugin_panels::open_panel(win, &arg.into_bound_py_any(py)?)?; }
        "tool" => {
            let run = match view.getattr_opt("_ui_palette_runs")? {
                Some(runs) => runs.call_method1("get", (arg,))?,
                None => none(py),
            };
            if run.is_none() {
                win.call_method1("_activate_tool", (arg,))?;
            } else {
                run.call0()?;
            }
        }
        "opt" => {
            if view.is_truthy()? {
                for option in module.call_method1("_options", (&view,))?.try_iter()? {
                    let [key, _, _, _, toggle] = unpack::<5>(&option?)?;
                    if key.eq(arg)? && toggle.is_truthy()? {
                        toggle.call0()?;
                        view.call_method0("update")?;
                        break;
                    }
                }
            }
        }
        "tree" => {
            module.call_method1("_tree_action", (win, &view, arg))?;
        }
        "pal" => {
            library()?.call_method1("paint_from_strip", (win, arg))?;
        }
        "libsheet" => {
            library()?.call_method1("open_library", (win, if arg.is_empty() { None } else { Some(arg) }))?;
        }
        "lib" => {
            library()?.call_method1("action", (win, &view, arg))?;
        }
        "dockw" => {
            module.call_method1("keep_dock_width", (&view, arg))?;
        }
        "cmdscope" | "cmdq" | "cmdrun" | "cmdshortcut" => {
            if !view.is_none() {
                module.call_method1("command_action", (&view, win, kind, arg))?;
                view.call_method0("update")?;
            }
        }
        "proj" => {
            module.call_method1("_project_action", (win, arg))?;
        }
        "ptab" => {
            py.import("views.wgpu_tabs")?.call_method1("action", (win, &view, arg))?;
        }
        "ctx" => {
            py.import("plugins._context_menu")?.call_method1("context_menu_action", (win, &view, arg))?;
        }
        "tab" => tab(win, &view, arg)?,
        "deliver" => {
            let data = match attr(&view, "_ui_tree")? {
                data if data.is_truthy()? => data,
                _ => PyDict::new(py).into_any(),
            };
            if arg == "unfiled" || arg == "problems" {
                library()?.call_method1("set_mode", (&view, win, "problems"))?;
            } else if arg == "active" && data.call_method1("get", ("active",))?.is_truthy()? {
                module.call_method1("_select", (win, direct(py, super::chrome_tree::tree_groups, (&view, data.get_item("active")?))?))?;
            } else {
                glue.call_method1("delivery_action", (win, &view, arg))?;
            }
        }
        "act" if arg == "organise-scenes" => {
            view.getattr("renderer")?.call_method0("ui_organise_scenes")?;
            view.call_method0("update")?;
        }
        "act" if matches!(arg, "form-style" | "form-shadows") => {
            win.call_method("open_preferences", (), Some(&fields!(py; "page" => "appearance")))?;
        }
        "act" if arg.starts_with("form-") => {
            if !view.is_none() {
                direct(py, open_form, (&view, &arg[5..]))?;
            }
        }
        "form" => {
            if !view.is_none() {
                direct(py, form_apply, (win, &view, arg))?;
            }
        }
        "act" if arg.into_bound_py_any(py)?.call_method0("isdecimal")?.is_truthy()? => {
            // The Sheets workspace retains its composer actions.
            let shown = if source_view.is_truthy()? { source_view.clone() } else { attr(&win.getattr("_doc")?, "stand_in")? };
            let workspace = py.import("built_render.sheet_workspace")?.call_method1("workspace_of", (shown,))?;
            if !workspace.is_none() {
                let index = py.get_type::<pyo3::types::PyInt>().call1((arg,))?;
                let actions = workspace.getattr("_actions")?;
                if index.lt(actions.len()?)? {
                    actions.get_item(index)?.call_method0("trigger")?;
                }
            }
        }
        "act" => {
            py.import("views.view_commands")?.call_method1("run", (win, arg))?;
        }
        "cmd" => {
            let selection = py.get_type::<PyList>().call1((viewport()?.getattr("scene")?.getattr("selection")?,))?;
            for verb in direct(py, super::chrome_frame::commands, (win, selection))?.try_iter()? {
                let [key, _, _, run, enabled, _] = unpack::<6>(&verb?)?;
                if key.eq(arg)? && enabled.is_truthy()? {
                    if !run.is_none() {
                        run.call0()?;
                    }
                    break;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// The bottom bar: the workspaces, the visibility sets and the scenes.
fn tab<'py>(win: &Obj<'py>, view: &Obj<'py>, arg: &str) -> PyResult<()> {
    let py = win.py();
    let module = ui(py)?;
    let viewport = win.getattr("viewport")?;
    let scene_tree = || py.import("built_core")?.getattr("scene_tree");
    let mark: String = module.getattr("ED")?.extract()?;
    let field = |name: &str, value: &str| format!("{mark}edit{mark}{name}{mark}{value}");
    if arg == "model" {
        win.call_method0("_show_model")?;
    } else if arg == "sheet" {
        win.call_method0("_to_sheets")?;
    } else if let Some(rest) = arg.strip_prefix("visibility:") {
        let (operation, key) = partition(rest);
        if ["save", "rename", "delete"].contains(&operation) {
            let mut label = String::new();
            if let Some(cache) = view.getattr_opt("_ui_visibility_cache")? {
                let wanted = format!("visibility:apply:{key}");
                for row in cache.get_item(2)?.try_iter()? {
                    let row = row?;
                    if row.get_item(0)?.eq(&wanted)? {
                        label = row.get_item(1)?.str()?.extract()?;
                        break;
                    }
                }
            }
            let (title, body) = match operation {
                "save" => ("Save visibility set".to_owned(), field("name", &label)),
                "rename" => ("Rename visibility set".to_owned(), field("name", &label)),
                _ => (format!("Delete “{label}”?"), String::new()),
            };
            view.setattr("_ui_pending", ("visibility_set", (viewport.getattr("scene")?, operation, key)))?;
            prompt(view, title, body, operation.into_bound_py_any(py)?.call_method0("capitalize")?)?;
        } else if super::chrome_tree_action::core_command(&viewport, "edit_visibility_set".into_bound_py_any(py)?.as_any(), Some(&fields!(py; "verb" => operation, "key" => key)))?.get_item("ok")?.is_truthy()? {
            viewport.call_method0("notify_scene_changed")?;
            view.call_method0("update")?;
        }
    } else if arg.starts_with("scenedelete:") {
        let targets = match scene_tree()?.call_method1("menu_selection", (viewport.getattr("scene")?, partition(arg).1)) {
            Ok(targets) => targets,
            Err(error) if error.is_instance_of::<PyValueError>(py) => return flash(&viewport, error.value(py)),
            Err(error) => return Err(error),
        };
        let count = targets.len()?;
        view.setattr("_ui_pending", ("scene_delete", targets))?;
        prompt(view, format!("Delete {count} scenes?"), "", "Delete")?;
    } else if arg.starts_with("scenefolders:") {
        let edited = (|| -> PyResult<()> {
            let add = attr(&win.getattr("tray")?.getattr("scenes")?, "add_scene_in_folder")?;
            scene_tree()?.call_method1("edit_menu_folder", (viewport.getattr("history")?, partition(arg).1, add))?;
            viewport.call_method0("notify_scene_changed")?;
            view.setattr("_ui_tabs", py.None())?;
            view.call_method0("update").map(drop)
        })();
        match edited {
            Err(error) if error.is_instance_of::<PyValueError>(py) => flash(&viewport, error.value(py))?,
            other => other?,
        }
    } else if ["scene:add", "scene:update", "scene:up", "scene:down", "scene:delete", "scene:rename", "scene:duplicate"].contains(&arg) {
        let panel = attr(&win.getattr("tray")?, "scenes")?;
        let row = attr(&attr(win, "_scene_tabs")?, "tabs")?;
        let marked = if row.is_none() { none(py) } else { row.call_method0("marked_view")? };
        if !panel.is_none() {
            let name = || -> PyResult<String> { marked.getattr("name")?.str()?.extract() };
            if arg == "scene:add" {
                panel.call_method0("add_scene")?;
            } else if marked.is_none() {
            } else if arg == "scene:duplicate" {
                panel.call_method1("duplicate_view", (&marked,))?;
            } else if arg == "scene:update" {
                panel.call_method1("update_view", (&marked,))?;
                viewport.call_method1("flash_status", (format!("Updated “{}” from the view", name()?),))?;
            } else if arg == "scene:up" || arg == "scene:down" {
                if scene_tree()?.call_method1("move_among_siblings", (viewport.getattr("history")?, &marked, arg == "scene:up"))?.is_truthy()? {
                    viewport.call_method0("notify_scene_changed")?;
                }
            } else if arg == "scene:rename" {
                view.setattr("_ui_pending", ("scene_rename", &marked))?;
                prompt(view, "Rename scene", field("scene", &name()?), "Rename")?;
            } else if arg == "scene:delete" {
                view.setattr("_ui_pending", ("scene_delete", PyList::new(py, [&marked])?))?;
                prompt(view, format!("Delete “{}”?", name()?), "The scene goes; the model does not change.", "Delete")?;
            }
            view.setattr("_ui_tabs", py.None())?;
        }
    } else if arg == "scene:prev" || arg == "scene:next" {
        win.call_method1("step_scene", (if arg == "scene:next" { 1 } else { -1 },))?;
    } else if let Some(index) = arg.strip_prefix("scene:") {
        let index = index.into_bound_py_any(py)?;
        if index.call_method0("isdecimal")?.is_truthy()? {
            let views = view.getattr_opt("_ui_scene_views")?.unwrap_or_else(|| empty(py).into_any());
            render(py)?.call_method1("show_listed_scene", (win, views, py.get_type::<pyo3::types::PyInt>().call1((index,))?))?;
        }
    }
    Ok(())
}

// ---- Settings forms ---------------------------------------------------------
// A form mirrors an existing panel's controls, so its logic (live apply,
// daylight range, the style library) stays the panel's.

/// A field's words: fixed, or read off the panel.
#[derive(Clone, Copy)]
enum Words {
    Plain(&'static str),
    /// The text of a label of the panel.
    Label(&'static str),
    /// A control's value and a suffix.
    Value(&'static str, &'static str),
    /// A control's value in `:g` and a suffix.
    Short(&'static str, &'static str),
    Date,
    SunTimes,
}
#[derive(Clone, Copy)]
enum Colour {
    /// A colour of the style as shown (`panel._shown_color`).
    Style(&'static str),
    Dimension,
}
#[derive(Clone, Copy)]
struct Field {
    kind: &'static str,
    /// The panel's control (or, for a button, its handler).
    control: Option<&'static str>,
    label: Words,
    /// A slider's value in words.
    shown: Option<Words>,
    colour: Option<Colour>,
    /// A button shows only while this control is enabled.
    gate: Option<&'static str>,
    scale: f64,
}
const fn field(kind: &'static str, control: Option<&'static str>, label: Words) -> Field {
    Field { kind, control, label, shown: None, colour: None, gate: None, scale: 1.0 }
}
const fn named(kind: &'static str, control: &'static str, label: &'static str) -> Field {
    field(kind, Some(control), Words::Plain(label))
}
const fn caption(label: &'static str) -> Field {
    field("caption", None, Words::Plain(label))
}
const fn colour(control: &'static str, label: &'static str, colour: Colour) -> Field {
    Field { colour: Some(colour), ..named("color", control, label) }
}
const fn slider(control: &'static str, label: &'static str, shown: Words) -> Field {
    Field { shown: Some(shown), ..named("slider", control, label) }
}

/// (title, the window's panel, its fields) of a form.
fn form(name: &str) -> Option<(&'static str, &'static str, &'static [Field])> {
    const STYLE: &[Field] = &[
        named("choice", "_combo", "Style"),
        named("choice", "_mode", "Faces"),
        caption("Edges"),
        named("check", "_edges", "Edges"),
        colour("_edge_c", "Edge colour", Colour::Style("edge_color")),
        named("check", "_profiles", "Profiles"),
        named("check", "_back_edges", "Back edges, dashed"),
        caption("Faces and background"),
        colour("_front_c", "Front colour", Colour::Style("front_color")),
        colour("_back_c", "Back colour", Colour::Style("back_color")),
        named("check", "_sky", "Sky"),
        colour("_sky_c", "Sky colour", Colour::Style("sky_color")),
        colour("_ground_c", "Ground", Colour::Style("ground_color")),
        colour("_bg_c", "Background", Colour::Style("background")),
        named("check", "_fill", "Section fill"),
        colour("_fill_c", "Section fill colour", Colour::Style("section_fill_color")),
        named("button", "_on_save", "Save style…"),
        Field { gate: Some("_del_btn"), ..named("button", "_on_delete", "Delete style") },
    ];
    const DIMENSIONS: &[Field] = &[
        named("choice", "_units", "Unit"),
        slider("_decimals", "Decimals", Words::Value("_decimals", "")),
        named("check", "_show_unit", "Show the unit"),
        slider("_font", "Text size", Words::Value("_font", " pt")),
        field("button", None, Words::Plain("Font family…")),
        colour("_color_btn", "Colour", Colour::Dimension),
        named("choice", "_ends", "Ends"),
        Field { scale: 2.0, ..slider("_base_step", "Baseline step", Words::Short("_base_step", " mm")) },
        field("text", None, Words::Plain("Applies to every dimension in the document.")),
    ];
    const SHADOWS: &[Field] = &[
        named("check", "_enable", "Show shadows"),
        slider("_doy", "Date", Words::Date),
        slider("_time", "Time", Words::Label("_time_lbl")),
        field("text", None, Words::SunTimes),
        slider("_dark", "Darkness", Words::Value("_dark", " %")),
        named("choice", "_tz", "Time zone"),
        caption("Site"),
        field("text", None, Words::Label("_site")),
        named("button", "_on_north_tool", "Set north on screen"),
        named("button", "_on_add_location", "Add location…"),
    ];
    match name {
        "style" => Some(("Style", "styles_panel", STYLE)),
        "dimstyle" => Some(("Dimension style", "dimstyle_panel", DIMENSIONS)),
        "shadows" => Some(("Shadows and sun", "shadows_panel", SHADOWS)),
        _ => None,
    }
}
fn form_named(name: &Obj<'_>) -> PyResult<Option<(&'static str, &'static str, &'static [Field])>> {
    Ok(match name.extract::<String>() {
        Ok(name) => form(&name),
        Err(_) => None,
    })
}

fn words(panel: &Obj<'_>, words: Words) -> PyResult<String> {
    let py = panel.py();
    let said = |name: &str| -> PyResult<String> { panel.getattr(name)?.call_method0("text")?.str()?.extract() };
    Ok(match words {
        Words::Plain(text) => text.to_owned(),
        Words::Label(name) => said(name)?,
        Words::Value(name, suffix) => format!("{}{suffix}", panel.getattr(name)?.call_method0("value")?.str()?),
        Words::Short(name, suffix) => {
            let value = panel.getattr(name)?.call_method0("value")?;
            format!("{}{suffix}", py.import("builtins")?.call_method1("format", (value, "g"))?.str()?)
        }
        Words::Date => panel.getattr("_date")?.call_method0("date")?.call_method1("toString", ("d MMMM",))?.str()?.extract()?,
        Words::SunTimes => {
            let sunrise = said("_sunrise_lbl")?;
            if sunrise.is_empty() { String::new() } else { format!("Sunrise {sunrise} · sunset {}", said("_sunset_lbl")?) }
        }
    })
}

pub(super) fn open_form<'py>(a: &Args<'py>) -> Reply<'py> {
    let py = a.py();
    let (view, name) = (a.get_item(0)?, a.get_item(1)?);
    let module = ui(py)?;
    let win = module.call_method1("_window", (&view,))?;
    view.setattr("_ui_form", &name)?;
    view.setattr("_ui_form_sig", py.None())?;
    let panel = if win.is_none() { none(py) } else { direct(py, form_panel, (win, name))? };
    if !panel.is_none() && panel.hasattr("refresh")? {
        panel.call_method0("refresh")?;
    }
    view.call_method0("update")?;
    Ok(none(py))
}

pub(super) fn form_panel<'py>(a: &Args<'py>) -> Reply<'py> {
    match form_named(&a.get_item(1)?)? {
        Some((_, panel, _)) => attr(&a.get_item(0)?, panel),
        None => Ok(none(a.py())),
    }
}

/// Send the open form's fields (only when they changed).
pub(super) fn form_fields<'py>(a: &Args<'py>) -> Reply<'py> {
    let py = a.py();
    let (view, win) = (a.get_item(0)?, a.get_item(1)?);
    let Some(name) = own(&view, "_ui_form")?.filter(|name| name.is_truthy().unwrap_or(false)) else {
        return Ok(none(py));
    };
    let panel = direct(py, form_panel, (&win, &name))?;
    let renderer = view.getattr("renderer")?;
    let Some((title, _, spec)) = form_named(&name)?.filter(|_| !panel.is_none()) else {
        view.setattr("_ui_form", py.None())?;
        renderer.call_method1("ui_set_form", ("", empty(py)))?;
        return Ok(none(py));
    };
    let fields = empty(py);
    let number = |value: Obj<'py>| -> PyResult<f64> { py.get_type::<pyo3::types::PyFloat>().call1((value,))?.extract() };
    for (at, entry) in spec.iter().enumerate() {
        let id = at.to_string();
        let label = words(&panel, entry.label)?;
        let none_yet = empty(py);
        match entry.kind {
            "caption" => {
                fields.append((id, entry.kind, label, "", 0.0, 0.0, 0.0, none_yet))?;
                continue;
            }
            "text" => {
                if !label.is_empty() {
                    fields.append((id, entry.kind, "", label, 0.0, 0.0, 0.0, none_yet))?;
                }
                continue;
            }
            "button" => {
                let shown = match entry.gate {
                    Some(gate) => panel.getattr(gate)?.call_method0("isEnabled")?.is_truthy()?,
                    None => true,
                };
                if shown {
                    fields.append((id, entry.kind, label, "", 0.0, 0.0, 0.0, none_yet))?;
                }
                continue;
            }
            _ => {}
        }
        let control = match entry.control {
            Some(control) => attr(&panel, control)?,
            None => none(py),
        };
        if control.is_none() || control.call_method0("isHidden")?.is_truthy()? || !control.call_method0("isEnabled")?.is_truthy()? {
            continue;
        }
        match entry.kind {
            "check" => {
                let on = control.call_method0("isChecked")?.is_truthy()?;
                fields.append((id, entry.kind, label, "", if on { 1.0 } else { 0.0 }, 0.0, 1.0, none_yet))?;
            }
            "slider" => {
                let shown = match entry.shown {
                    Some(shown) => words(&panel, shown)?,
                    None => control.call_method0("value")?.str()?.extract()?,
                };
                let scaled = |name: &str| -> PyResult<f64> { Ok(number(control.call_method0(name)?)? * entry.scale) };
                fields.append((id, entry.kind, label, shown, scaled("value")?, scaled("minimum")?, scaled("maximum")?, none_yet))?;
            }
            "choice" => {
                let count: usize = control.call_method0("count")?.extract()?;
                for item in 0..count {
                    none_yet.append(control.call_method1("itemText", (item,))?)?;
                }
                let current = number(control.call_method0("currentIndex")?)?;
                fields.append((id, entry.kind, label, control.call_method0("currentText")?, current, 0.0, count as f64, none_yet))?;
            }
            "color" => {
                let read = match entry.colour {
                    Some(Colour::Style(name)) => panel.call_method1("_shown_color", (name,)),
                    Some(Colour::Dimension) => (|| {
                        let levels = empty(py);
                        for channel in panel.call_method0("_style")?.call_method1("get", ("color", [45, 55, 75]))?.try_iter()? {
                            levels.append(channel?.div(255)?)?;
                        }
                        Ok(levels.into_any())
                    })(),
                    None => Ok(none(py)),
                };
                let shown = match read {
                    Ok(colour) if colour.is_truthy()? => direct(py, super::chrome_tree::hex, (colour,))?,
                    Ok(_) => "".into_bound_py_any(py)?,
                    Err(error) if error.is_instance_of::<PyException>(py) => "".into_bound_py_any(py)?,
                    Err(error) => return Err(error),
                };
                fields.append((id, entry.kind, label, shown, 0.0, 0.0, 0.0, none_yet))?;
            }
            _ => {}
        }
    }
    let sig = (&name, fields.to_tuple()).into_bound_py_any(py)?;
    if !own(&view, "_ui_form_sig")?.is_some_and(|sent| sent.eq(&sig).unwrap_or(false)) {
        view.setattr("_ui_form_sig", sig)?;
        renderer.call_method1("ui_set_form", (title, fields))?;
    }
    Ok(none(py))
}

pub(super) fn form_apply<'py>(a: &Args<'py>) -> Reply<'py> {
    let py = a.py();
    let (win, view) = (a.get_item(0)?, a.get_item(1)?);
    let arg: String = a.get_item(2)?.extract()?;
    if arg == "close" {
        view.setattr("_ui_form", py.None())?;
        view.setattr("_ui_form_sig", py.None())?;
        return Ok(none(py));
    }
    let name = match own(&view, "_ui_form")? {
        Some(name) => name,
        None => none(py),
    };
    let panel = direct(py, form_panel, (&win, &name))?;
    if panel.is_none() {
        return Ok(none(py));
    }
    let Some((_, _, spec)) = form_named(&name)? else {
        return Err(PyKeyError::new_err(name.unbind()));
    };
    let (id, value) = partition(&arg);
    let int = py.get_type::<pyo3::types::PyInt>();
    let index: isize = int.call1((id,))?.extract()?;
    let at = if index < 0 { index + spec.len() as isize } else { index };
    let Some(entry) = usize::try_from(at).ok().and_then(|at| spec.get(at)) else {
        return Err(pyo3::exceptions::PyIndexError::new_err("list index out of range"));
    };
    match (entry.kind, entry.control) {
        ("button", None) => {
            render(py)?.getattr("font_picker")?.call_method1("annotation", (&win,))?;
        }
        ("button", Some(handler)) => {
            panel.call_method0(handler)?;
        }
        (kind, control) => {
            let control = panel.getattr(control.unwrap_or(""))?;
            match kind {
                "check" => {
                    control.call_method1("setChecked", (value == "1",))?;
                }
                "slider" => {
                    let moved: f64 = py.get_type::<pyo3::types::PyFloat>().call1((value,))?.extract::<f64>()? / entry.scale;
                    if entry.scale != 1.0 {
                        control.call_method1("setValue", (moved,))?;
                    } else {
                        control.call_method1("setValue", (int.call1((moved,))?,))?;
                    }
                }
                "choice" => {
                    let chosen = int.call1((value,))?;
                    control.call_method1("setCurrentIndex", (&chosen,))?;
                    control.getattr("activated")?.call_method1("emit", (chosen,))?;
                }
                "color" => {
                    control.call_method0("click")?;
                }
                _ => {}
            }
        }
    }
    if panel.hasattr("refresh")? && entry.kind != "slider" {
        panel.call_method0("refresh")?;
    }
    view.setattr("_ui_form_sig", py.None())?;
    view.setattr("_ui_cluster_sig", py.None())?;
    view.call_method0("update")?;
    Ok(none(py))
}

fn all_commands<'py>(a: &Args<'py>) -> Reply<'py> {
    let py = a.py();
    let rows = empty(py);
    for command in render(py)?.getattr("command_metadata")?.call_method1("commands", (a.get_item(0)?,))?.try_iter()? {
        let command = command?;
        rows.append((command.getattr("name")?, command.getattr("path")?, command.getattr("keys")?, command.getattr("action")?))?;
    }
    Ok(rows.into_any())
}

fn command_action<'py>(a: &Args<'py>) -> Reply<'py> {
    let py = a.py();
    let (view, win, arg) = (a.get_item(0)?, a.get_item(1)?, a.get_item(3)?);
    let verb: String = a.get_item(2)?.extract()?;
    match verb.as_str() {
        "cmdscope" => {
            view.setattr("_ui_command_scope", arg)?;
            view.setattr("_ui_command_owner", py.None())?;
        }
        "cmdq" => {
            direct(py, command_query, (&view, &win, arg))?;
        }
        "cmdrun" | "cmdshortcut" => {
            let hits = view.getattr_opt("_ui_cmd_hits")?.unwrap_or_else(|| PyTuple::empty(py).into_any());
            let index: i64 = py.get_type::<pyo3::types::PyInt>().call1((arg,))?.extract()?;
            if 0 <= index && (index as usize) < hits.len()? {
                let action = hits.get_item(index)?;
                let cut=attr(&view, "_ui_command_scope")?.eq("Cut presets")?;
                if attr(&view, "_ui_command_scope")?.eq("Junction details")? {
                    if verb == "cmdrun" {
                        if action.get_item("use_kind").is_ok_and(|kind| kind.eq("interaction").unwrap_or(false)) {
                            let library = py.import("built_render.wgpu_library")?;
                            let ctx = library.getattr("Ctx")?.call1((&win, &view))?;
                            library.getattr("PresetsProvider")?.call0()?.call_method1("run", (ctx, "apply", &action))?;
                        } else if let Ok(preset)=action.get_item("preset"){
                            win.call_method1("_activate_tool",("junction",))?;
                            let machine=win.getattr("_tools")?.get_item("junction")?.getattr("_machine")?;
                            machine.call_method1("set",("preset",&preset))?;
                            view.setattr("_junction_detail", preset.get_item("uid")?)?;
                            win.getattr("viewport")?.setattr("_junction_detail", preset.get_item("uid")?)?;
                        }
                        view.call_method0("update")?;
                    }
                } else if cut || attr(&view, "_ui_command_scope")?.eq("Sweep presets")? || attr(&view, "_ui_command_scope")?.eq("Sweep types")? {
                    if verb == "cmdrun" {
                        let tool=win.getattr("_tools")?.get_item(if cut {"cut"} else {"sweep"})?;
                        let machine=tool.getattr("_machine")?;
                        if let Ok(source)=action.get_item("source_command"){
                            // Other sources: draw or import a profile, or pick a face.
                            match source.extract::<String>()?.as_str(){
                                "draw"=>{crate::sketch_workspace::enter(&win,"sweep","")?;}
                                "import"=>{render(py)?.getattr("shell_files")?.call_method1("command",(&win,"import:sweep_sketch"))?;}
                                _=>{win.call_method1("notify",("info",crate::settings_rows::tr(py,"Alt-click a face in the model: its outline becomes the profile")?))?;}
                            }
                        }else if let Ok(t)=action.get_item("type_pick"){
                            // A type of the armed item, or another item (its last used type).
                            if !machine.call_method1("set",(if cut {"type"} else {"picker:type"},&t))?.is_truthy()? {
                                win.call_method1("notify",("info",crate::settings_rows::tr(py,"This type cannot be drawn")?))?;
                            }
                        }else if let Ok(on)=action.get_item("upright"){
                            machine.call_method1("set",("upright",on))?;
                        }else if let Ok(typed)=action.get_item("other_items"){
                            let typed=typed.extract::<String>().unwrap_or_default();
                            view.getattr("renderer")?.call_method1("ui_open_commands",(typed, "Sweep presets"))?;
                        }else if let Ok(preset)=action.get_item("preset"){
                            machine.call_method1("set",("preset",preset))?;
                            py.import("built_render.wgpu_library")?.call_method1("_remember",(&view,action.get_item("key")?))?;
                        }else if let Ok(size)=action.get_item("profile_preset"){
                            machine.call_method1("set",(if cut {"dimensions"} else {"picker:dimensions"},size.get_item("values")?.get_item("profile")?))?;
                        }else if let Ok(sketch)=action.get_item("sketch"){
                            if !machine.call_method1("set",(if cut {"sketch"} else {"picker:sketch"},sketch))?.is_truthy()? {
                                win.call_method1("notify", ("info",crate::settings_rows::tr(py,"Close the drawing before placing it")?))?;
                            }
                        }else{
                            machine.call_method1("set",(if cut {"profile"} else {"picker:profile"},action.get_item("key")?))?;
                        }
                        view.call_method0("update")?;
                    }
                } else if verb == "cmdrun" {
                    render(py)?.getattr("command_metadata")?.call_method1("run", (action,))?;
                } else if action.call_method0("isVisible")?.is_truthy()? {
                    let owner = if win.hasattr("open_preferences")? { win } else { win.call_method0("parentWidget")? };
                    if !owner.is_none() {
                        owner.call_method("open_preferences", (), Some(&fields!(py; "shortcut_of" => action)))?;
                    }
                }
            }
        }
        _ => {}
    }
    Ok(none(py))
}

fn detail_word_match(name: &str, query: &str) -> bool {
    let needle = query.split_whitespace().collect::<String>().to_lowercase();
    let mut starts = vec![0];
    for word in name.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        let mut next = starts.clone();
        for start in starts {
            for ((i,c), w) in needle[start..].char_indices().zip(word.chars()) {
                if c != w { break; }
                let end = start+i+c.len_utf8();
                if end == needle.len() { return true; }
                next.push(end);
            }
        }
        next.sort_unstable();
        next.dedup();
        starts = next;
    }
    needle.is_empty()
}

pub(super) fn command_query<'py>(a: &Args<'py>) -> Reply<'py> {
    let py = a.py();
    let (view, win, query) = (a.get_item(0)?, a.get_item(1)?, a.get_item(2)?);
    let cut=attr(&view,"_ui_command_scope")?.eq("Cut presets")?;
    let junction=attr(&view,"_ui_command_scope")?.eq("Junction details")?;
    if attr(&view,"_ui_command_scope")?.eq("Sweep types")? {
        return sweep_types(py, &view, &win, &query.extract::<String>()?);
    }
    if cut || junction || attr(&view,"_ui_command_scope")?.eq("Sweep presets")? {
        let provider=py.import("built_render.wgpu_library")?.getattr("ProfilesProvider")?.call0()?;
        let ctx=py.import("types")?.getattr("SimpleNamespace")?.call((),Some(&fields!(py;"scene"=>win.getattr("viewport")?.getattr("scene")?)))?;
        let needle=query.extract::<String>()?.to_lowercase();
        let (actions, results)=(empty(py), empty(py));
        let presets=py.import("built_render.wgpu_library")?.getattr("PresetsProvider")?.call0()?;
        let recent:Vec<String>=py.import("built_render.wgpu_library")?.call_method1("_state",(&view,))?.get_item("recent")?.extract()?;
        let mut matches=Vec::new();
        for entry in presets.call_method1("items",(&ctx,))?.try_iter()?{
            let entry=entry?;
            let p=entry.get_item("preset")?;
            if p.call_method1("get", ("source",))?.call_method1("get", ("profile_size", false)).is_ok_and(|v| v.is_truthy().unwrap_or(false)) {continue;}
            if !p.get_item("primitive")?.eq(if junction {"junction"} else if cut {"cut"}else{"sweep"})?{continue;}
            let name=entry.get_item("name")?.str()?.to_string();
            let pack=entry.get_item("category")?.str()?.to_string();
            let record=p.get_item("record")?;
            let profile=if junction {p.get_item("values")?.call_method1("get",("meeting","junction"))?.str()?.to_string().replace('_'," ")} else if cut {p.get_item("values")?.get_item("cutter_kind")?.str()?.to_string()} else {match p.get_item("values")?.call_method1("get",("profile",))? {
                pr if pr.is_none() => crate::settings_rows::tr(py,"profile in hand")?,
                // The profile by its name (its type, catalogue size or the
                // size's label), never the catalogue key.
                pr => {
                    let named=|path:&[&str]|->Option<String>{let mut v=pr.clone();for k in path{v=v.call_method1("get",(*k,)).ok().filter(|x|!x.is_none())?;}v.extract::<String>().ok().filter(|n|!n.is_empty())};
                    named(&["type","name"]).or_else(||named(&["catalogue","name"])).or_else(||named(&["drawing","name"]))
                        .or_else(||named(&["library"]).map(|k|crate::junction_capture::profile_label(&k)))
                        .unwrap_or_else(||"Drawn profile".into())
                }
            }};
            let class=record.call_method1("get",("class",""))?.str()?.to_string();
            let subtype=record.call_method1("get",("predefined_type",""))?.str()?.to_string();
            let detail=format!("{} · {} · {} {}",profile,record.call_method1("get",("material",""))?.str()?,class,subtype);
            // What was typed, as a name, comes first: "slab" is Slab before
            // Raft slab, and "timb" a Timber stud before a trim whose
            // material is timber (council FL10).
            let rank=built_types::search_rank(&name,&format!("{pack} {detail}"),&needle)
                .or_else(||(junction && detail_word_match(&name,&needle)).then_some(4));
            if let Some(rank)=rank{
                let id:String=p.get_item("uid")?.extract()?;
                let source:String=entry.get_item("source")?.extract()?;
                let at=recent.iter().position(|r|r==&id);
                let group=if at.is_some(){"Recent".to_string()}else{match source.as_str(){"model"=>"This project".into(),"mine"=>"My presets".into(),_=>pack}};
                let hovered = view.getattr_opt("_junction_picker_kind")?.and_then(|v| v.extract::<String>().ok()).unwrap_or_default();
                let (rank,group) = if junction && !hovered.is_empty() {
                    if profile == hovered { (rank, "At this meeting".into()) } else { (rank + 5, "Other details".into()) }
                } else { (rank,group) };
                matches.push((rank,at.unwrap_or(usize::MAX),group,name,detail,entry));
            }
        }
        // What was typed first, then recent, the project's own, the user's, packs.
        let place=|group:&str|match group{"Recent"=>0,"This project"=>1,"My presets"=>2,_=>3};
        matches.sort_by(|a,b|(&a.0,&a.1,place(&a.2),&a.2,&a.3).cmp(&(&b.0,&b.1,place(&b.2),&b.2,&b.3)));
        // Presets and profiles in one ranking: a name hit in either list
        // above a hit in the other's description (the presets first within
        // a rank, as before).
        let mut ranked:Vec<(u8,Bound<'_,PyAny>,Bound<'_,PyAny>)>=Vec::new();
        for (rank,_,group,name,detail,entry) in matches{
            ranked.push((rank,(name,group,detail,true).into_bound_py_any(py)?,entry));
        }
        if !junction {
        let mut profiles = provider.call_method1("items", (&ctx,))?.try_iter()?.collect::<PyResult<Vec<_>>>()?;
        let preferred = if cut { "cut" } else { "sweep" };
        profiles.sort_by_key(|row| !row.get_item("base").is_ok_and(|tag| tag.eq(preferred).unwrap_or(false)));
        for profile in profiles {
            // A typed item: picked as its last used type (L then lists its types).
            if let Ok(item)=profile.get_item("type_item"){
                let name:String=profile.get_item("name")?.extract()?;
                let pack:String=profile.get_item("category")?.extract()?;
                let sub:String=profile.get_item("sub")?.extract().unwrap_or_default();
                let table:built_types::Table=serde_json::from_str(&py.import("json")?.call_method1("dumps",(profile.get_item("types")?,))?.extract::<String>()?).unwrap_or_default();
                let item_rank=built_types::search_rank(&name,&pack,&needle)
                    .or_else(||built_types::norm(&name).starts_with(&built_types::norm(&needle)).then_some(1));
                let item_hit=item_rank.is_some();
                if !item_hit && !needle.trim().is_empty() {
                    // A size of the item ("hea200"): a name hit of its type.
                    let (rows,picks)=(empty(py),empty(py));
                    let ranks=typed_sizes(py, &profile, &item, &table, &needle, rows.as_any(), picks.as_any())?;
                    for ((row,pick),rank) in rows.try_iter()?.zip(picks.try_iter()?).zip(ranks){
                        ranked.push((rank,row?,pick?));
                    }
                    continue;
                }
                let rank=item_rank.unwrap_or(4);
                if item_hit && table.rows.is_empty() {
                    ranked.push((rank,(name,pack,sub,true).into_bound_py_any(py)?,fields!(py;"profile_preset"=>item).into_any()));
                } else if item_hit {
                    let uid:String=item.get_item("uid")?.extract()?;
                    let item=py.import("builtins")?.getattr("dict")?.call1((&item,))?;
                    item.set_item("types",profile.get_item("types")?)?;
                    let last=crate::library_host::types::last_type(py,&uid)?;
                    let sorted=table.sorted();
                    let id=last.filter(|l|table.find(l).is_some()).or_else(||sorted.get(sorted.len()/2).map(|&i|table.rows[i].id.clone()));
                    if let Some(id)=id{
                        let pick=py.import("json")?.call_method1("loads",(serde_json::json!({"item":serde_json::Value::Null,"id":id}).to_string(),))?;
                        pick.set_item("item",&item)?;
                        ranked.push((rank,(name,pack,sub,true).into_bound_py_any(py)?,fields!(py;"type_pick"=>pick).into_any()));
                    }
                }
                continue;
            }
            let verbs:Vec<String>=profile.get_item("verbs").ok().and_then(|v|v.extract().ok()).unwrap_or_default();
            if !verbs.iter().any(|v|v=="apply") {continue;}
            let name:String=profile.get_item("name")?.extract()?;
            let family:String=profile.get_item("category")?.extract()?;
            // A profile says nothing about use (the role comes from the
            // rule): the row reads its shape and where it is from, never a class.
            let source:String=profile.get_item("source").ok().and_then(|v|v.extract().ok()).unwrap_or_default();
            let detail=profile.get_item("source_label").ok().and_then(|v|v.extract::<String>().ok()).unwrap_or_else(||match source.as_str(){
                "bundled"=>"Built".into(),"model"=>"This model".into(),"local"=>"My library".into(),_=>String::new()});
            if let Some(rank)=built_types::search_rank(&name,&family,&needle){
                ranked.push((rank,(name,family,detail,true).into_bound_py_any(py)?,profile));
            }
        }
        }
        ranked.sort_by_key(|r|r.0);
        for (_,row,action) in ranked{
            results.append(row)?;
            actions.append(action)?;
        }
        if !junction {
        // How to place: upright (a column, a post, a pile) or two points.
        if !cut && !junction {
            let tool=win.getattr("_tools")?.get_item("sweep")?;
            let chip:String=tool.call_method1("_state",("chip",))?.extract().unwrap_or_default();
            let armed=chip.split(" · ").next().unwrap_or("").to_owned();
            upright_row(py,&tool,&needle,&armed,results.as_any(),actions.as_any())?;
        }
        if !cut {
        // The bottom rows: where else a profile comes from (pass-5 picker).
        for (id,label,key) in [("face","Pick a face in the model","Alt-click"),("draw","Draw a profile…","D"),("import","Import DXF, DWG, SVG…","")]{
            results.append((label,"Other sources",key,true))?;
            actions.append(fields!(py;"source_command"=>id))?;
        }
        }
        }
        view.setattr("_ui_cmd_hits",actions)?;
        let renderer=view.getattr("renderer")?;
        renderer.call_method1("ui_set_command_results",(&results,))?;
        // The rows' material swatches: each material's own colour (this
        // model's material of that name, else Built's), never a guess by name.
        let swatches=attr(&renderer,"ui_set_material_colours")?;
        if swatches.is_truthy()? {
            swatches.call1((material_colours(py,&ctx,&results)?,))?;
        }
        return Ok(none(py));
    }
    let metadata = render(py)?.getattr("command_metadata")?;
    let workspace = py.import("built_render.sheet_workspace")?.call_method1("workspace_of", (&view,))?;
    let owner = if workspace.is_none() { win } else { render(py)?.call_method1("sheet_command_scope", (&win,))? };
    if !query.is_truthy()? || !attr(&view, "_ui_command_owner")?.is(&owner) {
        let scope = view.getattr_opt("_ui_command_scope")?.unwrap_or("".into_bound_py_any(py)?);
        view.setattr("_ui_command_pool", metadata.call_method1("commands", (&owner, scope))?)?;
        view.setattr("_ui_command_owner", &owner)?;
    }
    let live = empty(py);
    for command in view.getattr("_ui_command_pool")?.try_iter()? {
        let command = command?;
        if command.getattr("action")?.call_method0("isVisible")?.is_truthy()? {
            live.append(command)?;
        }
    }
    let hits = metadata.call_method("search", (&owner, &query), Some(&fields!(py; "pool" => live)))?;
    let (actions, results, details) = (empty(py), empty(py), empty(py));
    for command in hits.try_iter()? {
        let command = command?;
        let action = command.getattr("action")?;
        results.append((command.getattr("name")?, command.getattr("path")?, command.getattr("keys")?, action.call_method0("isEnabled")?))?;
        actions.append(action)?;
    }
    view.setattr("_ui_cmd_hits", actions)?;
    let renderer = view.getattr("renderer")?;
    renderer.call_method1("ui_set_command_results", (results,))?;
    let detail = attr(&renderer, "ui_set_command_details")?;
    if detail.is_truthy()? {
        for command in hits.try_iter()? {
            let command = command?;
            let action = command.getattr("action")?;
            let checkable = action.hasattr("isChecked")?;
            let checked = checkable && action.call_method0("isChecked")?.is_truthy()?;
            details.append((command.getattr("tip")?, checked, checkable))?;
        }
        detail.call1((details,))?;
    }
    Ok(none(py))
}

#[rustfmt::skip]
pub(super) const FUNCTIONS: &[Method] = &[
    ("_run", Mode::Function, run, &["win", "actions", "source_view=None"], "", ""),
    ("_all_commands", Mode::Function, all_commands, &["win"], "", ""),
    ("command_action", Mode::Function, command_action, &["view", "win", "verb", "arg"], "", ""),
];

/// Sweep › L: the armed item's types in the palette (board B6): typing
/// filters at once ("2" keeps 200–280; sizes, ranges, aliases), the current
/// type first in its place, then Other item… (L L).
/// A size typed with its series ("hea2", "ipe 240"): the item's types the
/// table's search finds, best first, as rows that pick that type.
fn typed_sizes<'py>(py: Python<'py>, profile: &Bound<'py, PyAny>, item: &Bound<'py, PyAny>, table: &built_types::Table, needle: &str,
                    results: &Bound<'py, PyAny>, actions: &Bound<'py, PyAny>) -> PyResult<Vec<u8>> {
    let name: String = profile.get_item("name")?.extract()?;
    let pack: String = profile.get_item("category")?.extract()?;
    let sub: String = profile.get_item("sub")?.extract().unwrap_or_default();
    let item = py.import("builtins")?.getattr("dict")?.call1((item,))?;
    item.set_item("types", profile.get_item("types")?)?;
    let hits = table.search(&name, needle);
    let mut ranks = Vec::new();
    for hit in hits.iter().take(8) {
        // The type by its name or alias ("HE 200 A") above a key or a part
        // of another series' name (HEAA 200).
        ranks.push(match hit.how {
            built_types::How::Exact | built_types::How::Alias => 1,
            built_types::How::Prefix => 2,
            _ => 3,
        });
        let r = &table.rows[hit.row];
        let pick = py.import("json")?.call_method1("loads", (serde_json::json!({"item": serde_json::Value::Null, "id": r.id}).to_string(),))?;
        pick.set_item("item", &item)?;
        results.call_method1("append", ((table.type_name(&name, r), pack.clone(), sub.clone(), true),))?;
        actions.call_method1("append", (fields!(py; "type_pick" => pick),))?;
    }
    Ok(ranks)
}

/// Upright is the Sweep's placement mode for any profile and preset
/// (posts, piles, hangers: the base, then the height); one row in both
/// pickers turns it on or off.
fn upright_row<'py>(py: Python<'py>, tool: &Bound<'py, PyAny>, needle: &str, armed: &str,
                    results: &Bound<'py, PyAny>, actions: &Bound<'py, PyAny>) -> PyResult<()> {
    let vertical = tool.call_method1("_state", ("vertical",))?.is_truthy()?;
    let extruding = tool.call_method1("_state", ("extruding",))?.is_truthy()?;
    let mode = if vertical { crate::settings_rows::tr(py, "Two points")? } else { crate::settings_rows::tr(py, "Upright")? };
    if extruding || !(needle.is_empty() || mode.to_lowercase().contains(needle)) {
        return Ok(());
    }
    let how = if vertical { crate::settings_rows::tr(py, "start and end")? } else { crate::settings_rows::tr(py, "the base, then the height")? };
    let detail = [how, if armed.trim().is_empty() { String::new() } else { format!("{} {}", crate::settings_rows::tr(py, "as")?, armed.trim()) }]
        .into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
    results.call_method1("append", ((mode, crate::settings_rows::tr(py, "Draw")?, detail, true),))?;
    actions.call_method1("append", (fields!(py; "upright" => !vertical),))?;
    Ok(())
}

fn sweep_types<'py>(py: Python<'py>, view: &Bound<'py, PyAny>, win: &Bound<'py, PyAny>, query: &str) -> Reply<'py> {
    let (actions, results) = (empty(py), empty(py));
    let tool = win.getattr("_tools")?.get_item("sweep")?;
    let state: serde_json::Value = serde_json::from_str(&py.import("json")?.call_method1("dumps", (tool.call_method1("_state", ("type",))?,))?.extract::<String>()?).unwrap_or_default();
    let uid = state["item"].as_str().unwrap_or("").to_owned();
    let ctx = py.import("types")?.getattr("SimpleNamespace")?.call((), Some(&fields!(py; "scene" => win.getattr("viewport")?.getattr("scene")?)))?;
    // Presets that act on the profile in hand (a Steel model's Column):
    // first, so the armed size can be drawn upright without leaving it.
    let needle = query.trim().to_lowercase();
    let armed: String = state["item_name"].as_str().map(|n| format!("{n} {}", state["label"].as_str().unwrap_or(""))).unwrap_or_default();
    for entry in py.import("built_render.wgpu_library")?.getattr("PresetsProvider")?.call0()?.call_method1("items", (&ctx,))?.try_iter()? {
        let entry = entry?;
        let Ok(preset) = entry.get_item("preset") else { continue };
        let values = preset.get_item("values")?;
        if !preset.get_item("primitive")?.eq("sweep")? || values.contains("profile")? {
            continue;
        }
        let name: String = entry.get_item("name")?.str()?.to_string();
        if !needle.is_empty() && !name.to_lowercase().contains(&needle) {
            continue;
        }
        let how = if values.call_method1("get", ("direction",))?.eq("vertical")? { crate::settings_rows::tr(py, "upright")? } else { String::new() };
        let detail = [how, if armed.trim().is_empty() { String::new() } else { format!("{} {}", crate::settings_rows::tr(py, "as")?, armed.trim()) }]
            .into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
        results.append((name, crate::settings_rows::tr(py, "Draw as")?, detail, true))?;
        // The Library entry itself (its key goes to the recent list).
        actions.append(&entry)?;
    }
    upright_row(py, &tool, &needle, &armed, results.as_any(), actions.as_any())?;
    if let Some(f) = crate::library_host::types::found(&ctx)?.into_iter().find(|f| f.row["uid"] == uid.as_str()) {
        let name = f.row["name"].as_str().unwrap_or("").to_owned();
        let rows = crate::library_view::types::visible(&f.table, &name, &Default::default(), query);
        let rows: Vec<usize> = if query.trim().is_empty() { rows } else {
            // "2" keeps the keys that start with it, as well as the search's hits.
            let q = built_types::norm(query);
            let mut keep: Vec<usize> = f.table.sorted().into_iter().filter(|&i| built_types::norm(&f.table.key_label(&f.table.rows[i])).starts_with(&q)).collect();
            for i in rows { if !keep.contains(&i) { keep.push(i); } }
            keep
        };
        let cols: Vec<&built_types::Column> = f.table.columns.iter().filter(|c| c.pick == 0 && !c.more && (!c.drives.is_empty() || c.key == "mass")).take(4).collect();
        let item = py.import("json")?.call_method1("loads", (crate::library_host::types::merged_row(&f).to_string(),))?;
        for i in rows.into_iter().filter(|&i| !f.table.rows[i].hidden) {
            let r = &f.table.rows[i];
            let values = cols.iter().filter_map(|c| Some(format!("{} {}", c.shown(), built_types::show(r.values.get(&c.key)?)))).collect::<Vec<_>>().join(" · ");
            let current = r.id == state["id"].as_str().unwrap_or("");
            results.append((f.table.type_name(&name, r), if current { "Current".to_owned() } else { name.clone() }, values, true))?;
            let pick = py.import("json")?.call_method1("loads", (serde_json::json!({"id": r.id}).to_string(),))?;
            pick.set_item("item", &item)?;
            actions.append(fields!(py; "type_pick" => pick))?;
        }
    }
    // Nothing of this item matches: another item's size typed with its
    // series ("ipe2" while an HEA is armed) is listed from the Library.
    if results.len() == 0 && !query.trim().is_empty() {
        let provider = py.import("built_render.wgpu_library")?.getattr("ProfilesProvider")?.call0()?;
        for profile in provider.call_method1("items", (&ctx,))?.try_iter()? {
            let profile = profile?;
            let Ok(item) = profile.get_item("type_item") else { continue };
            let table: built_types::Table = serde_json::from_str(&py.import("json")?.call_method1("dumps", (profile.get_item("types")?,))?.extract::<String>()?).unwrap_or_default();
            typed_sizes(py, &profile, &item, &table, &query.to_lowercase(), results.as_any(), actions.as_any())?;
        }
    }
    results.append((crate::settings_rows::tr(py, "Other item…")?, crate::settings_rows::tr(py, "Presets and other items")?, "L L".to_owned(), true))?;
    // What was typed goes on to the presets ("chequer" is no IPE size).
    actions.append(fields!(py; "other_items" => query.trim()))?;
    view.setattr("_ui_cmd_hits", actions)?;
    view.getattr("renderer")?.call_method1("ui_set_command_results", (results,))?;
    Ok(none(py))
}

/// The colours of the materials the picker rows name ("profile · material ·
/// class"), as (name, "#rrggbb"): this model's material, else a bundled one
/// of the same name.
fn material_colours(py: Python<'_>, ctx: &Bound<'_, PyAny>, results: &Bound<'_, PyAny>) -> PyResult<Vec<(String, String)>> {
    let mut names: Vec<String> = Vec::new();
    for row in results.try_iter()? {
        let detail: String = row?.get_item(2)?.extract().unwrap_or_default();
        if let Some(m) = detail.split(" · ").nth(1).map(str::trim).filter(|m| !m.is_empty()) {
            if !names.iter().any(|n| n == m) {
                names.push(m.to_owned());
            }
        }
    }
    let mut out = Vec::new();
    if names.is_empty() {
        return Ok(out);
    }
    let scene = ctx.getattr_opt("scene")?.filter(|s| !s.is_none());
    let models = scene.as_ref().and_then(|s| s.getattr_opt("materials").ok().flatten());
    let bundled = py.import("built_render.wgpu_library").ok().and_then(|l| l.call_method0("_catalogue").ok());
    for name in names {
        let mut hex = None;
        if let Some(m) = models.as_ref().and_then(|m| m.call_method1("get", (&name,)).ok()).filter(|m| !m.is_none()) {
            if let Ok((r, g, b)) = m.getattr("color").and_then(|c| c.extract::<(f64, f64, f64)>()) {
                hex = Some(format!("#{:02x}{:02x}{:02x}", (r.clamp(0., 1.) * 255.) as u8, (g.clamp(0., 1.) * 255.) as u8, (b.clamp(0., 1.) * 255.) as u8));
            }
        }
        if hex.is_none() {
            if let Some(items) = bundled.as_ref().and_then(|b| b.call_method0("values").ok()).and_then(|v| v.try_iter().ok()) {
                for item in items.flatten() {
                    let named = item.get_item("name").ok().and_then(|n| n.extract::<String>().ok()).is_some_and(|n| n.eq_ignore_ascii_case(&name));
                    if named {
                        hex = item.get_item("hex").ok().and_then(|h| h.extract::<String>().ok()).filter(|h| h.starts_with('#'));
                        if hex.is_some() {
                            break;
                        }
                    }
                }
            }
        }
        if let Some(h) = hex {
            out.push((name, h));
        }
    }
    Ok(out)
}

