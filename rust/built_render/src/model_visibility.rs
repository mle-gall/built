//! Hide and unhide use the same history entries as the document.
use super::model_edit::{matching, translated};
use pyo3::{
    prelude::*,
    types::{PyDict, PyList},
};

/// How many of each kind `items` holds: objects, faces, edges, guides and
/// annotations (dimensions, texts, the rest). A selection set answers from
/// its per-kind tables, so a select-all of a huge model is never walked.
fn kind_counts(py: Python<'_>, items: &Bound<'_, PyAny>) -> PyResult<[usize; 5]> {
    let guide = py.import("built_core.guide")?;
    let guides = |others: &Bound<'_, PyAny>| -> PyResult<usize> {
        let mut n = 0;
        for item in others.try_iter()? {
            let item = item?;
            n += usize::from(item.is_instance(&guide.getattr("Guide")?)? || item.is_instance(&guide.getattr("GuideCircle")?)?);
        }
        Ok(n)
    };
    if items.hasattr("values_of")? && items.hasattr("element_keys")? {
        let others = items.call_method1("values_of", ("other",))?;
        let g = guides(&others)?;
        return Ok([
            items.call_method1("values_of", ("placement",))?.len()?,
            items.call_method1("element_keys", ("face",))?.len()?,
            items.call_method1("element_keys", ("edge",))?.len()?,
            g,
            others.len()? - g,
        ]);
    }
    let objects = matching(items, "built_core.group", "Group")?.len();
    let faces = matching(items, "built_core.mesh", "Face")?.len();
    let edges = matching(items, "built_core.mesh", "Edge")?.len();
    let g = guides(items)?;
    Ok([objects, faces, edges, g, items.len()?.saturating_sub(objects + faces + edges + g)])
}

/// `items` in words, each kind counted with its plural in the user's
/// language: "3 objects", "1 object, 12 faces".
pub(crate) fn counted_parts(py: Python<'_>, items: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let counts = kind_counts(py, items)?;
    let words = [
        ("1 object", "{n} objects"),
        ("1 face", "{n} faces"),
        ("1 edge", "{n} edges"),
        ("1 guide", "{n} guides"),
        ("1 annotation", "{n} annotations"),
    ];
    let vars = PyDict::new(py);
    let mut parts = Vec::new();
    for (n, (singular, plural)) in counts.into_iter().zip(words) {
        if n > 0 {
            vars.set_item("n", n)?;
            parts.push(translated(py, if n == 1 { singular } else { plural }, Some(&vars))?.extract::<String>()?);
        }
    }
    Ok(parts)
}

fn add_hidden<'py>(
    out: &Bound<'py, PyList>,
    items: &Bound<'py, PyAny>,
    predicate: &Bound<'py, PyAny>,
) -> PyResult<()> {
    for item in items.try_iter()? {
        let item = item?;
        if predicate.call1((&item,))?.is_truthy()? {
            out.append(item)?;
        }
    }
    Ok(())
}
#[pyfunction]
fn hidden_everywhere<'py>(scene: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let py = scene.py();
    let out = PyList::empty(py);
    let hidden = py.import("built_core")?.getattr("is_hidden")?;
    let groups = py
        .import("built_core")?
        .call_method1("purge_iter_groups", (scene.getattr("groups")?,))?;
    add_hidden(&out, &groups, &hidden)?;
    let mesh = scene.getattr("mesh")?;
    for key in ["faces", "edges"] {
        add_hidden(&out, &mesh.getattr(key)?, &hidden)?;
    }
    Ok(out)
}
fn last<'py>(
    history: &Bound<'py, PyAny>,
    hide: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let py = history.py();
    let hidden = py.import("built_core")?.getattr("is_hidden")?;
    let stack = py
        .import("builtins")?
        .call_method1("reversed", (history.getattr("undo_stack")?,))?;
    let out = PyList::empty(py);
    for cmd in stack.try_iter()? {
        let cmd = cmd?;
        if cmd.is_instance(hide)? && cmd.getattr("hides")?.is_truthy()? {
            for e in cmd.getattr("entities")?.try_iter()? {
                let e = e?;
                if hidden.call1((&e,))?.is_truthy()? {
                    out.append(e)?;
                }
            }
            if !out.is_empty() {
                break;
            }
        }
    }
    Ok(out)
}
#[pyfunction]
fn change_visibility(win: &Bound<'_, PyAny>, verb: &str) -> PyResult<()> {
    let py = win.py();
    let vp = win.getattr("viewport")?;
    let scene = vp.getattr("scene")?;
    let history = vp.getattr("history")?;
    let lib = py.import("built_core.history")?;
    let cmd = lib.getattr("HideCommand")?;
    let hide = verb == "hide";
    let (targets, empty, ms) = match verb {
        "hide" => (
            win.call_method1("_hideable", (scene.getattr("selection")?,))?,
            "Select an object, faces or edges first.",
            3000,
        ),
        "selected" => {
            let selection = scene.getattr("selection")?;
            let hidden = py.import("built_core")?.getattr("is_hidden")?;
            let out = PyList::empty(py);
            for (module, name) in [
                ("built_core.mesh", "Edge"),
                ("built_core.mesh", "Face"),
                ("built_core.group", "Group"),
            ] {
                add_hidden(&out, matching(&selection, module, name)?.as_any(), &hidden)?;
            }
            (out.into_any(),"Nothing hidden in the selection — turn on View ▸ Hidden Geometry to select hidden things.",4000)
        }
        "last" => (last(&history, &cmd)?.into_any(), "Nothing to unhide.", 3000),
        "all" => (
            win.call_method0("_hidden_everywhere")?,
            "Nothing is hidden.",
            3000,
        ),
        _ => {
            return Err(pyo3::exceptions::PyValueError::new_err(
                "unknown visibility command",
            ))
        }
    };
    let bar = win.call_method0("statusBar")?;
    if targets.len()? == 0 {
        bar.call_method1("showMessage", (translated(py, empty, None)?, ms))?;
        return Ok(());
    }
    let kw = PyDict::new(py);
    kw.set_item("hidden", hide)?;
    history.call_method1("execute", (cmd.call((&targets,), Some(&kw))?,))?;
    vp.call_method0("update")?;
    let vars = PyDict::new(py);
    if hide {
        let groups = matching(&targets, "built_core.group", "Group")?;
        let mut parts = counted_parts(py, &targets)?;
        if groups.len() == 1 {
            if let Some(name) = groups
                .get_item(0)?
                .getattr_opt("name")?
                .and_then(|s| s.extract::<String>().ok())
                .filter(|s| !s.is_empty())
            {
                parts[0].push_str(&format!(" «{name}»"));
            }
        }
        vars.set_item("items", parts.join(", "))?;
        let text = translated(py, "Hid {items}", Some(&vars))?;
        let (history, cmd, targets, vp) = (
            history.unbind(),
            cmd.unbind(),
            targets.unbind(),
            vp.unbind(),
        );
        let show = crate::settings_rows::func(py, move |py, _| {
            let hidden = PyList::empty(py);
            add_hidden(
                &hidden,
                targets.bind(py),
                &py.import("built_core")?.getattr("is_hidden")?,
            )?;
            if !hidden.is_empty() {
                history
                    .bind(py)
                    .call_method1("execute", (cmd.bind(py).call1((hidden, false))?,))?;
                vp.bind(py).call_method0("update")?;
            }
            Ok(py.None())
        })?;
        win.call_method1(
            "notify",
            ("info", text, [(translated(py, "Show", None)?, show)]),
        )?;
    } else {
        vars.set_item("items", counted_parts(py, &targets)?.join(", "))?;
        bar.call_method1(
            "showMessage",
            (translated(py, "Unhid {items}", Some(&vars))?, 3000),
        )?;
    }
    Ok(())
}
#[pyfunction]
fn toggle_edit_visibility(win: &Bound<'_, PyAny>, similar: bool) -> PyResult<()> {
    let vp = win.getattr("viewport")?;
    if similar {
        let on = vp
            .getattr("scene")?
            .getattr("hide_similar_components")
            .is_ok_and(|v| v.is_truthy().unwrap_or(false));
        vp.call_method1("set_hide_similar_components", (!on,))?;
    } else {
        let mode = vp.getattr("edit_rest_mode")?;
        if mode.eq("hide")? {
            vp.call_method1("set_edit_rest_mode", (win.getattr("_rest_shown_mode")?,))?;
        } else {
            win.setattr("_rest_shown_mode", mode)?;
            vp.call_method1("set_edit_rest_mode", ("hide",))?;
        }
    }
    Ok(())
}
pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(hidden_everywhere, m)?)?;
    m.add_function(wrap_pyfunction!(change_visibility, m)?)?;
    m.add_function(wrap_pyfunction!(toggle_edit_visibility, m)?)?;
    Ok(())
}
