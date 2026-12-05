// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;

/// Reproject editor-only dimensions and failed type bounds when the camera moves.
pub(super) fn project_guides(view: &Bound<'_, PyAny>, session: &Bound<'_, PyAny>) -> PyResult<()> {
    let py = view.py();
    let mut groups = Vec::new();
    for key in ["_template_dimensions", "_template_boxes", "_template_plane", "_template_hover_tag", "_template_role_tags", "_template_part_box"] {
        if let Some(list) = opt(view, key) {
            groups.push(list);
        }
    }
    if groups.is_empty() {
        // The last guide went (a cancelled plane): clear what was drawn once.
        if opt(view, "_template_guides_shown").is_some_and(|v| v.is_truthy().unwrap_or(false)) {
            send(view, "templateGuides", PyList::empty(py).as_any())?;
            view.setattr("_template_guides_shown", false)?;
        }
        return Ok(());
    }
    let key = (
        id_of(session),
        opt(view, "_last_camera"),
        view.call_method0("width")?,
        view.call_method0("height")?,
    )
        .into_pyobject(py)?;
    if opt(view, "_template_guide_key").is_some_and(|k| k.eq(&key).unwrap_or(false)) {
        return Ok(());
    }
    let projected = PyList::empty(py);
    let vec = py.import("built_core")?.getattr("Vec3")?;
    for list in groups {
        for guide in list.try_iter()? {
            let item = guide?;
            let points = PyList::empty(py);
            for point in item.get_item("points")?.try_iter()? {
                points.append(view.call_method1("_world_to_pixel", (vec.call1((point?,))?,))?)?;
            }
            let copy = item.call_method0("copy")?;
            copy.set_item("points", points)?;
            projected.append(copy)?;
        }
    }
    send(view, "templateGuides", projected.as_any())?;
    view.setattr("_template_guides_shown", true)?;
    view.setattr("_template_guide_key", key)
}

/// A part of the copy being edited, as the guide that outlines it: its box's
/// eight corners in world coordinates (bit 0 x, bit 1 y, bit 2 z) and its
/// name. None for anything that is not one of the copy's parts.
pub(super) fn part_box<'py>(vp: &Bound<'py, PyAny>, session: &Bound<'py, PyAny>, entity: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyList>>> {
    let py = vp.py();
    let Some(context) = opt(vp, "_template_context") else { return Ok(None) };
    let kids = context.getattr("children")?;
    if kids.is_none() || !kids.try_iter()?.any(|c| c.is_ok_and(|c| c.is(entity))) {
        return Ok(None);
    }
    let Some((lo, hi)) = session.call_method1("extent", (entity,))?.extract::<Option<([f64; 3], [f64; 3])>>()? else {
        return Ok(None);
    };
    let frame = context.getattr("xform")?;
    let vec = py.import("built_core")?.getattr("Vec3")?;
    let corners = PyList::empty(py);
    for i in 0..8 {
        let pick = |axis: usize, bit: usize| if i & bit == 0 { lo[axis] } else { hi[axis] };
        let local = vec.call1((pick(0, 1), pick(1, 2), pick(2, 4)))?;
        let world = if frame.is_none() { local } else { frame.call_method1("map", (local,))? };
        corners.append(world.call_method0("toTuple")?)?;
    }
    let guide = PyDict::new(py);
    guide.set_item("points", corners)?;
    guide.set_item("name", entity.getattr("name")?)?;
    guide.set_item("selected", true)?;
    Ok(Some(PyList::new(py, [guide])?))
}

/// The parts drawn in a template: what its tree lists at the top (a group
/// of legs is one part, as the tree shows it).
pub(super) fn count_parts(g: &Bound<'_, PyAny>) -> PyResult<usize> {
    let kids = g.getattr("children")?;
    if kids.is_none() {
        return Ok(0);
    }
    let mut n = 0;
    for c in kids.try_iter()? {
        n += usize::from(!c?.getattr("hidden")?.is_truthy()?);
    }
    Ok(n)
}

/// An assembly's members by role: `{members, counts: {role: n}, unassigned: [names]}`.
pub(super) fn assembly_facts(scene: &Bound<'_, PyAny>, placement: &Bound<'_, PyAny>, inspector: &Bound<'_, PyAny>) -> PyResult<()> {
    let py = scene.py();
    let roles = py
        .import("built_core.command_protocol")?
        .call_method1("template_roles", (scene, placement.getattr("uid")?))?;
    let facts = PyDict::new(py);
    facts.set_item("members", roles.get_item("members")?)?;
    let counts = PyDict::new(py);
    for r in roles.get_item("roles")?.try_iter()? {
        let r = r?;
        counts.set_item(r.get_item("key")?, r.get_item("count")?)?;
    }
    facts.set_item("counts", counts)?;
    let names = roles.get_item("member_names").ok();
    let lost = PyList::empty(py);
    for uid in roles.get_item("unassigned")?.try_iter()? {
        let uid = uid?;
        let name = names.as_ref().and_then(|n| n.get_item(&uid).ok()).unwrap_or(uid);
        lost.append(name)?;
    }
    facts.set_item("unassigned", lost)?;
    // Who has no role, by uid and in words ("sloped"), for the banner; the
    // labels on the geometry (roles.rs `assembly_roles`).
    let uids = roles.get_item("unassigned")?;
    let words = PyList::empty(py);
    for uid in uids.try_iter()? {
        words.append(roles.get_item("unassigned_words")?.call_method1("get", (uid?, ""))?)?;
    }
    facts.set_item("unassigned_uids", uids)?;
    facts.set_item("unassigned_words", words)?;
    facts.set_item("tags", roles.get_item("tags")?)?;
    inspector.set_item("assembly", facts)
}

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
            let copies: usize = session.getattr("copies")?.get_item("count")?.extract().unwrap_or(1);
            let master = session.getattr("master")?;
            let frame = master.getattr("xform")?;
            master.setattr("xform", vp.getattr("_template_master_frame")?)?;
            let inspector = session.getattr("inspector")?;
            let assembly_name = if inspector.get_item("use")?.eq("assembly")? {
                Some(inspector.get_item("template")?.get_item("name")?.extract::<String>()?)
            } else { None };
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
            } else if let Some(name) = assembly_name {
                vp.call_method1("flash_status", (format!("Saved {name}"),))?;
            } else {
                let name = master.getattr("name")?;
                vp.call_method1("flash_status", (format!(
                    "Saved {} · {} {}",
                    name.extract::<Option<String>>()?.unwrap_or_else(|| "the template".into()),
                    built_types::words::count(copies, "copy", "copies"),
                    if copies == 1 { "follows" } else { "follow" }
                ),))?;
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
        // The banner's "Select it": the members no role takes.
        "select" => {
            let groups = scene.call_method0("groups_by_uid")?;
            let picks = PyList::empty(py);
            for uid in value.try_iter()? {
                if let Ok(g) = groups.get_item(uid?) {
                    picks.append(g)?;
                }
            }
            py.import("views.wgpu_ui")?.call_method1("_select", (view.call_method0("window")?, picks))?;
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
        // A drag of the split plane (board A2): where between the faces.
        "split" => {
            let tool = view.getattr("tools")?.getattr("tool")?;
            if tool.hasattr("template_split")? {
                tool.call_method1("template_split", (value,))?;
            }
            return Ok(());
        }
        "dimension" => {
            let tool = view.getattr("tools")?.getattr("tool")?;
            // The parameter is filed under its short key; its name is a label.
            let name = value.get_item("name")?;
            let key = value.get_item("key").ok().filter(|k| k.is_truthy().unwrap_or(false)).unwrap_or_else(|| name.clone());
            let mut reply = api.call_method1(
                "template_param_from_dimension",
                (
                    &session,
                    tool.getattr("_template_face_a")?,
                    tool.getattr("_template_face_b")?,
                    &key,
                    value.get_item("moves")?,
                    opt(&tool, "_template_split").unwrap_or_else(|| 0.5f64.into_pyobject(py).expect("float").into_any()),
                ),
            )?;
            if !key.eq(&name)? {
                let op = PyDict::new(py);
                op.set_item("op", "param_rename")?;
                op.set_item("key", &key)?;
                op.set_item("value", &name)?;
                reply = api.call_method1("template_edit_op", (&session, &op))?;
            }
            if value.get_item("scope")?.eq("type")? {
                let op = PyDict::new(py);
                op.set_item("op", "param_scope")?;
                op.set_item("key", &key)?;
                op.set_item("value", "type")?;
                reply = api.call_method1("template_edit_op", (&session, &op))?;
                // The first type is the measured size: the copy is that type.
                let template = reply.get_item("inspector")?.get_item("template")?;
                let empty = template
                    .get_item("types")
                    .ok()
                    .filter(|t| !t.is_none())
                    .and_then(|t| t.get_item("rows").ok())
                    .is_none_or(|r| r.len().unwrap_or(0) == 0);
                if empty {
                    let mut measured = None;
                    for p in reply.get_item("inspector")?.get_item("params")?.try_iter()? {
                        let p = p?;
                        if p.get_item("key")?.eq(&key)? {
                            measured = Some(p.get_item("expr")?);
                        }
                    }
                    if let Some(v) = measured {
                        let mm: f64 = v.extract()?;
                        let id = built_types::show_number(mm.round());
                        let values = PyDict::new(py);
                        values.set_item(&key, mm.round())?;
                        let row = PyDict::new(py);
                        row.set_item("id", &id)?;
                        row.set_item("values", values)?;
                        let op = PyDict::new(py);
                        op.set_item("op", "type_row_set")?;
                        op.set_item("key", &id)?;
                        op.set_item("value", row)?;
                        reply = api.call_method1("template_edit_op", (&session, &op))?;
                        session.call_method1("choose_type", (&id,))?;
                        vp.setattr("_template_type", &id)?;
                    }
                }
            }
            let dimensions = opt(view, "_template_dimensions")
                .map(|v| v.cast_into::<PyList>())
                .transpose()?
                .unwrap_or_else(|| PyList::empty(py));
            let guide = PyDict::new(py);
            guide.set_item("key", &key)?;
            guide.set_item("name", &name)?;
            guide.set_item(
                "points",
                (
                    tool.getattr("_template_face_a")?.get_item("world")?,
                    tool.getattr("_template_face_b")?.get_item("world")?,
                ),
            )?;
            dimensions.append(guide)?;
            view.setattr("_template_dimensions", dimensions)?;
            view.setattr("_template_guide_key", py.None())?;
            preview_staged(view, &reply)?;
            tool.setattr("_template_face_a", py.None())?;
            tool.setattr("_template_face_b", py.None())?;
            tool.setattr("_template_pick_session", py.None())?;
            tool.setattr("_template_split", py.None())?;
            view.setattr("_template_plane", py.None())?;
            send(view, "templateDimension", &py.None().into_bound(py))?;
        }
        // Propose from its size: Width, Depth and Height between the faces of
        // its extent, each moving its far side, each set by the type.
        "propose" => {
            let Some(context) = opt(vp, "_template_context") else { return Ok(()) };
            let Some((lo, hi)) = session.call_method1("extent", (&context, true))?.extract::<Option<([f64; 3], [f64; 3])>>()? else {
                return Ok(());
            };
            let taken: Vec<String> = session.getattr("inspector")?.get_item("params")?.try_iter()?
                .filter_map(|p| p.ok()?.get_item("key").ok()?.extract().ok()).collect();
            for (axis, (name, key)) in [("Width", "W"), ("Depth", "D"), ("Height", "H")].into_iter().enumerate() {
                if taken.iter().any(|k| k == key) || hi[axis] - lo[axis] < 1e-6 {
                    continue;
                }
                let face = |at: f64, sign: f64| -> PyResult<Bound<'_, PyDict>> {
                    let mut point = [(lo[0] + hi[0]) * 500., (lo[1] + hi[1]) * 500., (lo[2] + hi[2]) * 500.];
                    point[axis] = at * 1000.;
                    let mut normal = [0., 0., 0.];
                    normal[axis] = sign;
                    let d = PyDict::new(py);
                    d.set_item("point", point)?;
                    d.set_item("normal", normal)?;
                    Ok(d)
                };
                api.call_method1("template_param_from_dimension", (&session, face(lo[axis], -1.)?, face(hi[axis], 1.)?, key, "second"))?;
                for (op_name, v) in [("param_rename", name), ("param_scope", "type")] {
                    let op = PyDict::new(py);
                    op.set_item("op", op_name)?;
                    op.set_item("key", key)?;
                    op.set_item("value", v)?;
                    api.call_method1("template_edit_op", (&session, &op))?;
                }
            }
            // The copy is its measured size: one type of it.
            let inspector = session.getattr("inspector")?;
            let template = inspector.get_item("template")?;
            let empty = template.get_item("types").ok().filter(|t| !t.is_none())
                .and_then(|t| t.get_item("rows").ok()).is_none_or(|r| r.len().unwrap_or(0) == 0);
            if empty {
                let values = PyDict::new(py);
                let mut id = Vec::new();
                for p in inspector.get_item("params")?.try_iter()? {
                    let p = p?;
                    if p.get_item("scope")?.eq("type")? {
                        let v: f64 = p.get_item("expr")?.extract()?;
                        values.set_item(p.get_item("key")?, v.round())?;
                        id.push(built_types::show_number(v.round()));
                    }
                }
                let id = id.join(" × ");
                let row = PyDict::new(py);
                row.set_item("id", &id)?;
                row.set_item("values", values)?;
                let op = PyDict::new(py);
                op.set_item("op", "type_row_set")?;
                op.set_item("key", &id)?;
                op.set_item("value", row)?;
                let reply = api.call_method1("template_edit_op", (&session, &op))?;
                session.call_method1("choose_type", (&id,))?;
                vp.setattr("_template_type", &id)?;
                preview_staged(view, &reply)?;
            }
        }
        // Esc in the popup: nothing is made; the next click starts again.
        "dimension_cancel" => {
            let tool = view.getattr("tools")?.getattr("tool")?;
            for key in ["_template_face_a", "_template_face_b", "_template_pick_session", "_template_split"] {
                if tool.hasattr(key)? {
                    tool.setattr(key, py.None())?;
                }
            }
            view.setattr("_template_plane", py.None())?;
            view.setattr("_template_guide_key", py.None())?;
            send(view, "templateDimension", &py.None().into_bound(py))?;
        }
        "choose" => {
            session.call_method1("choose_type", (value,))?;
            vp.setattr("_template_type", value)?;
            view.getattr("tools")?.call_method1(
                "begin_groups_preview",
                (PyList::new(py, [session.getattr("copy")?])?, true),
            )?;
        }
        "preview" | "layout" | "layout_more" => {
            let tools = view.getattr("tools")?;
            if verb != "layout_more" {
                view.setattr("_template_hover", false)?;
                view.setattr("_template_boxes", PyList::empty(py))?;
                view.setattr("_template_guide_key", py.None())?;
                view.setattr("_template_layout_groups", py.None())?;
                view.setattr("_template_hover_tag", py.None())?;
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
                    let group = match api.call_method1("template_preview", (&session, value)) {
                        Ok(g) => g,
                        Err(err) if err.is_instance_of::<pyo3::exceptions::PyValueError>(py) => {
                            vp.call_method1("flash_status", (err.value(py).str()?,))?;
                            tools.call_method1(
                                "begin_groups_preview",
                                (PyList::new(py, [session.getattr("copy")?])?, true),
                            )?;
                            vp.call_method0("update")?;
                            return Ok(());
                        }
                        Err(err) => return Err(err),
                    };
                    view.setattr("_template_hover", value)?;
                    group.setattr("xform", base)?;
                    // The hovered type is named on the copy, above its top.
                    if let Some((lo, hi)) = session.call_method1("extent", (&group,))?.extract::<Option<([f64; 3], [f64; 3])>>()? {
                        let tag = PyDict::new(py);
                        tag.set_item("points", [((lo[0] + hi[0]) / 2., (lo[1] + hi[1]) / 2., hi[2])])?;
                        tag.set_item("hover", value)?;
                        view.setattr("_template_hover_tag", PyList::new(py, [tag])?)?;
                        view.setattr("_template_guide_key", py.None())?;
                    }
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
                            } else if let Ok(reason) = item.get_item("reason") {
                                let [x, y, z]: [f64; 3] = item.get_item("offset")?.extract()?;
                                let corners = PyList::empty(py);
                                let vec = py.import("built_core")?.getattr("Vec3")?;
                                for i in 0..8 {
                                    let local = vec.call1((
                                        x + 0.1 * f64::from(i & 1),
                                        y + 0.1 * f64::from((i >> 1) & 1),
                                        z + 0.1 * f64::from((i >> 2) & 1),
                                    ))?;
                                    let world = if base.is_none() {
                                        local
                                    } else {
                                        base.call_method1("map", (local,))?
                                    };
                                    corners.append(world.call_method0("toTuple")?)?;
                                }
                                let guide = PyDict::new(py);
                                guide.set_item("points", corners)?;
                                guide.set_item("name", item.get_item("type")?)?;
                                guide.set_item("reason", reason)?;
                                view.getattr("_template_boxes")?
                                    .call_method1("append", (guide,))?;
                                view.setattr("_template_guide_key", py.None())?;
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
    if matches!(verb, "op" | "dimension" | "propose" | "choose" | "done" | "cancel") {
        view.setattr("_panel_selection_sig", py.None())?;
        scene.call_method0("bump_view")?;
    }
    vp.call_method0("update")?;
    Ok(())
}
