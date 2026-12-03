// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;

fn preview_staged(view: &Bound<'_, PyAny>, reply: &Bound<'_, PyAny>) -> PyResult<()> {
    if let Ok(reason) = reply.get_item("reason") {
        view.getattr("source_viewport")?
            .call_method1("flash_status", (reason,))?;
    }
    if let Ok(copy) = reply.get_item("preview") {
        view.getattr("tools")?.call_method1(
            "begin_groups_preview",
            (PyList::new(view.py(), [copy])?, true),
        )?;
    }
    Ok(())
}

pub(super) fn action(
    view: &Bound<'_, PyAny>,
    vp: &Bound<'_, PyAny>,
    verb: &str,
    value: &Bound<'_, PyAny>,
) -> PyResult<()> {
    let py = vp.py();
    let Some(session) = opt(vp, "_template_session") else {
        return Ok(());
    };
    let api = py.import("built_core.command_protocol")?;
    let scene = vp.getattr("scene")?;
    match verb {
        "done" => {
            let master = session.getattr("master")?;
            let frame = master.getattr("xform")?;
            master.setattr("xform", vp.getattr("_template_master_frame")?)?;
            let result = api.call_method1("template_edit_done", (&session,));
            let reply = match result {
                Ok(reply) if reply.get_item("ok")?.is_truthy()? => reply,
                other => {
                    master.setattr("xform", frame)?;
                    return other.and_then(|r| {
                        Err(pyo3::exceptions::PyValueError::new_err(
                            r.get_item("error")?.str()?.to_string(),
                        ))
                    });
                }
            };
            view.getattr("tools")?.call_method0("end_groups_preview")?;
            vp.setattr("_template_context", py.None())?;
            vp.setattr("_template_session", py.None())?;
            vp.setattr("_template_placement", py.None())?;
            vp.call_method0("end_group_edit")?;
            if let Ok(msg) = reply.get_item("toast") {
                vp.call_method1("flash_status", (msg,))?;
            }
        }
        "cancel" => {
            vp.call_method0("end_group_edit")?;
        }
        "try" => {
            send(
                view,
                "templateChecks",
                &api.call_method1("template_try", (&session,))?,
            )?;
        }
        "focus" => {
            scene.call_method0("clear_selection")?;
        }
        "op" => {
            let reply = match api.call_method1("template_edit_op", (&session, value)) {
                Ok(reply) => {
                    vp.setattr("_template_error", py.None())?;
                    reply
                }
                Err(e) if e.is_instance_of::<pyo3::exceptions::PyValueError>(py) => {
                    vp.setattr("_template_error", e.value(py).str()?)?;
                    view.setattr("_panel_selection_sig", py.None())?;
                    return Err(e);
                }
                Err(e) => return Err(e),
            };
            if let Ok(msg) = reply.get_item("toast") {
                vp.call_method1("flash_status", (msg,))?;
            }
            preview_staged(view, &reply)?;
            send(view, "templateChecks", &py.None().into_bound(py))?;
        }
        "dimension" => {
            let tool = view.getattr("tools")?.getattr("tool")?;
            let reply = api.call_method1(
                "template_param_from_dimension",
                (
                    &session,
                    tool.getattr("_template_face_a")?,
                    tool.getattr("_template_face_b")?,
                    value.get_item("name")?,
                    value.get_item("moves")?,
                ),
            )?;
            if value.get_item("scope")?.eq("type")? {
                let name = value.get_item("name")?;
                let params = reply.get_item("inspector")?.get_item("params")?;
                for p in params.try_iter()? {
                    let p = p?;
                    if p.get_item("key")?.eq(&name)?
                        || p.get_item("name")
                            .is_ok_and(|n| n.eq(&name).unwrap_or(false))
                    {
                        let op = PyDict::new(py);
                        op.set_item("op", "param_scope")?;
                        op.set_item("key", p.get_item("key")?)?;
                        op.set_item("value", "type")?;
                        api.call_method1("template_edit_op", (&session, op))?;
                        break;
                    }
                }
            }
            preview_staged(view, &reply)?;
            tool.setattr("_template_face_a", py.None())?;
            tool.setattr("_template_pick_session", py.None())?;
            send(view, "templateDimension", &py.None().into_bound(py))?;
        }
        "choose" => {
            session.call_method1("choose_type", (value,))?;
            view.getattr("tools")?.call_method1(
                "begin_groups_preview",
                (PyList::new(py, [session.getattr("copy")?])?, true),
            )?;
        }
        "preview" | "layout" | "layout_more" => {
            let tools = view.getattr("tools")?;
            if verb != "layout_more" {
                view.setattr("_template_layout_groups", py.None())?;
                send(view, "templateLayoutNext", &py.None().into_bound(py))?;
            }
            if value.is_none() || !value.is_truthy()? {
                tools.call_method1(
                    "begin_groups_preview",
                    (PyList::new(py, [session.getattr("copy")?])?, true),
                )?;
            } else {
                let groups = if verb == "layout_more" {
                    let Some(groups) = opt(view, "_template_layout_groups") else {
                        return Ok(());
                    };
                    groups.cast_into::<PyList>()?
                } else {
                    PyList::empty(py)
                };
                let base = vp.getattr("_template_placement")?.getattr("xform")?;
                if verb == "preview" {
                    let group = api.call_method1("template_preview", (&session, value))?;
                    group.setattr("xform", base)?;
                    groups.append(group)?;
                } else {
                    let offset = if verb == "layout_more" {
                        value.extract::<usize>()?
                    } else {
                        0
                    };
                    {
                        let batch = api.call_method1("template_layout", (&session, offset, 8))?;
                        for item in batch.try_iter()? {
                            let item = item?;
                            if let Ok(group) = item.get_item("preview") {
                                let matrix = py.import("built_core")?.getattr("Matrix4")?;
                                let frame = if base.is_none() {
                                    matrix.call0()?
                                } else {
                                    matrix.call1((&base,))?
                                };
                                let delta: [f64; 3] = item.get_item("offset")?.extract()?;
                                frame.call_method1("translate", (delta[0], delta[1], delta[2]))?;
                                group.setattr("xform", frame)?;
                                groups.append(group)?;
                            }
                        }
                        if batch.len()? == 8 && offset + 8 < 64 {
                            view.setattr("_template_layout_groups", &groups)?;
                            send(
                                view,
                                "templateLayoutNext",
                                &(offset + 8).into_pyobject(py)?.into_any(),
                            )?;
                        } else {
                            view.setattr("_template_layout_groups", py.None())?;
                            send(view, "templateLayoutNext", &py.None().into_bound(py))?;
                        }
                    }
                }
                tools.call_method1("begin_groups_preview", (groups, true))?;
            }
        }
        _ => return Ok(()),
    }
    if matches!(verb, "op" | "dimension" | "choose" | "done" | "cancel") {
        view.setattr("_panel_selection_sig", py.None())?;
        scene.call_method0("bump_view")?;
    }
    vp.call_method0("update")?;
    Ok(())
}
