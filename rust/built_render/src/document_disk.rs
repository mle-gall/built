//! Disk transitions for editable tabs and their live mount subscribers.
use super::model_edit::translated;
use pyo3::{prelude::*, types::PyDict};
use std::path::PathBuf;

type Obj<'p> = Bound<'p, PyAny>;

pub(crate) fn windows<'p>(win: &Obj<'p>) -> PyResult<Vec<Obj<'p>>> {
    let mut result = vec![win.clone()];
    for host in win
        .py()
        .import("built_render.shell_windows")?
        .call_method0("hosts")?
        .try_iter()?
    {
        let other = host?.getattr("window")?;
        if !other.is(win) {
            result.push(other);
        }
    }
    Ok(result)
}

pub fn editor<'p>(win: &Obj<'p>, path: &Obj<'p>) -> PyResult<Option<(Obj<'p>, Obj<'p>)>> {
    for window in windows(win)? {
        for doc in window.call_method0("documents")?.try_iter()? {
            let doc = doc?;
            if doc.call_method1("same_file", (path,))?.is_truthy()? {
                return Ok(Some((window, doc)));
            }
        }
    }
    Ok(None)
}

fn mounted(win: &Obj<'_>, path: &Obj<'_>) -> PyResult<bool> {
    let path: PathBuf = path.call_method0("resolve")?.extract()?;
    for window in windows(win)? {
        if window
            .call_method0("_link_watcher")?
            .getattr("paths")?
            .extract::<Vec<PathBuf>>()?
            .contains(&path)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn signature<'p>(st: &Obj<'p>) -> PyResult<Obj<'p>> {
    if st.is_none() {
        return Ok(st.clone());
    }
    Ok((
        st.getattr("st_dev")?,
        st.getattr("st_ino")?,
        st.getattr("st_size")?,
        st.getattr("st_mtime_ns")?,
    )
        .into_pyobject(st.py())?
        .into_any())
}

fn current<'p>(path: &Obj<'p>) -> PyResult<Obj<'p>> {
    match path.call_method0("stat") {
        Ok(st) => signature(&st),
        Err(e) if e.is_instance_of::<pyo3::exceptions::PyOSError>(path.py()) => {
            Ok(path.py().None().into_bound(path.py()))
        }
        Err(e) => Err(e),
    }
}

pub fn opened(doc: &Obj<'_>, path: &Obj<'_>) -> PyResult<()> {
    doc.getattr("viewport")?
        .getattr("scene")?
        .setattr("_editor_open", true)?;
    if doc.hasattr("_failed_disk_stamp")? {
        doc.delattr("_failed_disk_stamp")?;
    }
    doc.setattr("_disk_stamp", current(path)?)
}

pub fn written(
    win: &Obj<'_>,
    doc: &Obj<'_>,
    scene: &Obj<'_>,
    path: &Obj<'_>,
    stat: &Obj<'_>,
) -> PyResult<()> {
    let sig = signature(stat)?;
    if doc.hasattr("_failed_disk_stamp")? {
        doc.delattr("_failed_disk_stamp")?;
    }
    doc.setattr("_disk_stamp", &sig)?;
    if sig.eq(current(path)?)? && !stat.is_none() {
        scene.setattr("_editor_open", true)?;
        crate::host_context::core_module(win.py())?
            .call_method1("document_written", (scene, path))?;
        let key = crate::host_context::core_module(win.py())?.call_method1("link_norm", (path,))?;
        win.call_method0("_link_watcher")?
            .call_method1("acknowledge", (path, stat))?;
        for window in windows(win)? {
            for other in window.call_method0("documents")?.try_iter()? {
                let viewport = other?.getattr("viewport")?;
                if viewport.is_none() {
                    continue;
                }
                let host = viewport.getattr("scene")?;
                if let Some(registry) = host.getattr_opt("link_registry")? {
                    if !registry.is_none() {
                        let row = registry.call_method1("get", (&key,))?;
                        if !row.is_none() {
                            row.set_item("loaded_mtime_ns", stat.getattr("st_mtime_ns")?)?;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn replace_editor(win: &Obj<'_>, doc: &Obj<'_>, closing: bool) -> PyResult<bool> {
    let py = win.py();
    let path = doc.getattr("path")?;
    let scene = py.import("built_core.scene")?.call_method0("Scene")?;
    let opts = PyDict::new(py);
    opts.set_item("stage_only", true)?;
    if let Err(e) =
        py.import("built_core.formats.igz")?
            .call_method("load_into", (&scene, &path), Some(&opts))
    {
        let text = translated(
            py,
            "The file could not be reloaded. Retry or use Save As to keep your changes.",
            None,
        )?;
        let options = PyDict::new(py);
        options.set_item("tone", "error")?;
        options.set_item("action_label", translated(py, "Save As…", None)?)?;
        let (w, d) = (win.clone().unbind(), doc.clone().unbind());
        options.set_item(
            "action",
            crate::settings_rows::func(py, move |py, _| {
                let win = w.bind(py);
                if win.call_method0("documents")?.contains(d.bind(py))? {
                    win.call_method1("activate_document", (d.bind(py),))?;
                    if win.getattr("_doc")?.is(d.bind(py)) {
                        win.call_method0("_on_save_as")?;
                    }
                }
                Ok(py.None())
            })?,
        )?;
        doc.setattr("_failed_disk_stamp", current(&path)?)?;
        py.import("built_render.chrome_dialogs")?.call_method(
            "notify",
            (
                win,
                translated(py, "Reload failed", None)?,
                format!("{}\n{}", text, e),
            ),
            Some(&options),
        )?;
        return Ok(false);
    }
    if closing {
        if let Some(pending) = win
            .getattr_opt("_pending_discards")?
            .filter(|v| !v.is_none())
        {
            pending.call_method1("append", (&scene,))?;
            return Ok(true);
        }
    }
    crate::host_context::core_module(py)?.call_method1("install_disk_revision", (&scene,))?;
    if closing {
        return Ok(true);
    }
    let vp = doc.getattr("viewport")?;
    let history = vp.getattr("history")?;
    history.call_method0("clear")?;
    history.setattr("scene", &scene)?;
    vp.call_method1("set_document", (&scene, &history))?;
    doc.getattr("stand_in")?
        .call_method1("set_scene", (&scene,))?;
    doc.setattr("saved_content", scene.getattr("content_version")?)?;
    vp.call_method0("notify_scene_changed")?;
    opened(doc, &path)?;
    win.call_method0("_update_title")?;
    Ok(true)
}

pub fn discard(win: &Obj<'_>, doc: &Obj<'_>) -> PyResult<bool> {
    let path = doc.getattr("path")?;
    if path.is_none() || !mounted(win, &path)? {
        return Ok(true);
    }
    replace_editor(win, doc, true)
}

/// Returns true only if a pending save may continue on the observed baseline.
pub fn resolve(win: &Obj<'_>, doc: &Obj<'_>, path: &Obj<'_>, during_save: bool) -> PyResult<bool> {
    let py = win.py();
    let Some(baseline) = doc.getattr_opt("_disk_stamp")? else {
        return Ok(true);
    };
    let observed = current(path)?;
    if !during_save
        && doc
            .getattr_opt("_failed_disk_stamp")?
            .is_some_and(|s| observed.eq(s).unwrap_or(false))
    {
        return Ok(false);
    }
    if observed.eq(baseline)? {
        return Ok(true);
    }
    let dialogs = py.import("built_render.chrome_dialogs")?;
    if dialogs.call_method1("modal", (win,))?.is_truthy()? {
        return Ok(false);
    }
    let vars = PyDict::new(py);
    vars.set_item("name", path.getattr("name")?)?;
    let title = translated(py, "“{name}” changed on disk", Some(&vars))?;
    let buttons = [
        ("keep", translated(py, "Keep Mine", None)?),
        ("reload", translated(py, "Reload", None)?),
    ];
    let kw = PyDict::new(py);
    kw.set_item("default", "reload")?;
    let text = translated(
        py,
        "Reload the disk version or keep your changes to save over it.",
        None,
    )?;
    if during_save {
        let choice = dialogs.call_method("ask", (win, title, text, buttons), Some(&kw))?;
        return apply_choice(win, doc, path, &observed, &choice);
    }
    let (w, d, p, observed) = (
        win.clone().unbind(),
        doc.clone().unbind(),
        path.clone().unbind(),
        observed.unbind(),
    );
    let done = crate::settings_rows::func(py, move |py, args| {
        let win = w.bind(py);
        if win.call_method0("documents")?.contains(d.bind(py))?
            && d.bind(py)
                .call_method1("same_file", (p.bind(py),))?
                .is_truthy()?
        {
            apply_choice(
                win,
                d.bind(py),
                p.bind(py),
                observed.bind(py),
                &args.get_item(0)?,
            )?;
        }
        Ok(py.None())
    })?;
    dialogs.call_method("ask_later", (win, title, text, buttons, done), Some(&kw))?;
    Ok(false)
}

fn apply_choice(
    win: &Obj<'_>,
    doc: &Obj<'_>,
    path: &Obj<'_>,
    observed: &Obj<'_>,
    choice: &Obj<'_>,
) -> PyResult<bool> {
    if !observed.eq(current(path)?)? {
        return Ok(false);
    }
    if choice.eq("keep")? {
        doc.setattr("_disk_stamp", observed)?;
        doc.setattr("saved_content", -1)?;
        win.call_method0("_update_title")?;
        return Ok(true);
    }
    if choice.eq("reload")? {
        replace_editor(win, doc, false)?;
    }
    Ok(false)
}
