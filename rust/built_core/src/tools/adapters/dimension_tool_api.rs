// SPDX-License-Identifier: GPL-3.0-or-later
//! DimensionTool callbacks on the live document.
use super::*;

fn magnet_on<'py>(a: &Args<'py>) -> Reply<'py> {
    let py = a.py();
    let tool = a.get_item(0)?;
    (tool.getattr("b")?.is_none()).into_bound_py_any(py)
}
fn owns_shift_lock<'py>(a: &Args<'py>) -> Reply<'py> {
    let py = a.py();
    let tool = a.get_item(0)?;
    (!tool.getattr("b")?.is_none()).into_bound_py_any(py)
}
fn shift_held<'py>(a: &Args<'py>) -> Reply<'py> {
    let py = a.py();
    let tool = a.get_item(0)?;
    let qt = imported(py, "built_core")?.getattr("Input")?;
    let input_state = imported(py, "built_core.window_input")?.into_any();
    (input_state
        .call_method1("modifiers", (tool.getattr("_vp")?,))?
        .bitand(qt.getattr("ShiftModifier")?)?
        .is_truthy()?)
    .into_bound_py_any(py)
}
fn host_dimension_edge<'py>(a: &Args<'py>) -> Reply<'py> {
    let py = a.py();
    let module = imported(py, "tools.annotation_host")?;
    let ends: Obj<'py>;
    let hit: Obj<'py>;
    let owner: Obj<'py>;
    let tool = a.get_item(0)?;
    let vp = a.get_item(1)?;
    let picked_edge = imported(py, "built_core.annotation_anchor")?.getattr("picked_edge")?;
    let attachment = imported(py, "built_core.annotation_anchor")?.getattr("Attachment")?;
    let snap = optional(&tool.getattr("_ctx")?, "snap")?;
    let edge = optional(&snap, "edge")?;
    if optional(&snap, "kind")?.eq("on_edge")?
        && !edge.is_none()
        && !edge.getattr("a")?.is_none()
        && !edge.getattr("b")?.is_none()
    {
        [hit, owner] = unpack::<2>(&picked_edge.call1((vp.getattr("scene")?, &edge))?)?;
        ends = {
            let items = PyList::empty(py);
            for item in (edge.getattr("a")?, edge.getattr("b")?)
                .into_bound_py_any(py)?
                .try_iter()?
            {
                let p = item?;
                items.append(if hit.is_truthy()? {
                    attachment.call_method1("capture", (vp.getattr("scene")?, &hit, &owner, &p))?
                } else {
                    none(py)
                })?;
            }
            items.into_any()
        };
        return Ok((
            module.call_method1("_tuple", (edge.getattr("a")?,))?,
            module.call_method1("_tuple", (edge.getattr("b")?,))?,
            ({
                let items = PyList::empty(py);
                for item in ends.try_iter()? {
                    let e = item?;
                    items.append(if e.is_truthy()? {
                        e.call_method0("archive")?
                    } else {
                        none(py)
                    })?;
                }
                items.into_any()
            }),
        )
            .into_bound_py_any(py)?);
    }
    Ok(none(py))
}
fn proposed<'py>(a: &Args<'py>) -> Reply<'py> {
    let py = a.py();
    let module = imported(py, "tools.annotation_host")?;
    let axis: Obj<'py>;
    let cursor = a.get_item(1)?;
    let offset: Obj<'py>;
    let tool = a.get_item(0)?;
    let dimension = imported(py, "built_core.dimension")?.getattr("Dimension")?;
    tool.getattr("_machine")?.call_method1(
        "set",
        (
            "propose",
            (
                module.call_method1("_tuple", (&cursor,))?,
                optional(&tool.getattr("_vp")?, "axis_lock")?,
                tool.call_method0("_shift_held")?,
            )
                .into_bound_py_any(py)?,
        ),
    )?;
    [offset, axis] = unpack::<2>(&tool.call_method1("_state", ("proposal",))?)?;
    Ok(dimension.call(
        (
            tool.getattr("a")?,
            tool.getattr("b")?,
            module.call_method1("Vec3", positional(&offset)?)?,
        ),
        Some(&fields!(py; "axis" => &axis)),
    )?)
}
fn rubber_band_lines<'py>(a: &Args<'py>) -> Reply<'py> {
    let py = a.py();
    let p: Obj<'py>;
    let q: Obj<'py>;
    let tool = a.get_item(0)?;
    if tool.getattr("a")?.is_none() || tool.getattr("hover_point")?.is_none() {
        return Ok(PyList::empty(py).into_any());
    }
    if tool.getattr("b")?.is_none() {
        return Ok(PyList::new(
            py,
            [(tool.getattr("a")?, tool.getattr("hover_point")?).into_bound_py_any(py)?],
        )?
        .into_any());
    }
    [p, q] = unpack::<2>(
        &tool
            .call_method1("_proposed", (tool.getattr("hover_point")?,))?
            .call_method0("line_points")?,
    )?;
    Ok(PyList::new(
        py,
        [
            (tool.getattr("a")?, &p).into_bound_py_any(py)?,
            (tool.getattr("b")?, &q).into_bound_py_any(py)?,
            (&p, &q).into_bound_py_any(py)?,
        ],
    )?
    .into_any())
}
fn value_label<'py>(a: &Args<'py>) -> Reply<'py> {
    let py = a.py();
    let tool = a.get_item(0)?;
    let fmt_len = imported(py, "built_core.units")?.getattr("fmt_len")?;
    if tool.getattr("a")?.is_none() || tool.getattr("hover_point")?.is_none() {
        return Ok(none(py));
    }
    if tool.getattr("b")?.is_none() {
        return (
            fmt_len.call1((tool
                .getattr("a")?
                .sub(tool.getattr("hover_point")?)?
                .call_method0("length")?,))?,
            tool.getattr("a")?
                .add(tool.getattr("hover_point")?)?
                .mul(0.5)?,
        )
            .into_bound_py_any(py);
    }
    let dim = tool.call_method1("_proposed", (tool.getattr("hover_point")?,))?;
    (
        fmt_len.call1((dim.call_method0("value")?,))?,
        dim.call_method0("midpoint")?,
    )
        .into_bound_py_any(py)
}

fn pointer<'py>(a: &Args<'py>) -> Reply<'py> {
    let py = a.py();
    let [tool, kind, ctx, t] = unpack::<4>(a.as_any())?;
    let cls = imported(py, "tools.annotation_host")?.getattr("DimensionTool")?;
    let parent = imported(py, "builtins")?.call_method1("super", (cls, &tool))?;
    let event = parent.call_method1("_pointer", (&kind, &ctx, t))?;
    let camera = optional(&ctx.getattr("viewport")?, "camera")?;
    let origin = tool.getattr("a")?;
    if !origin.is_none()
        && camera.is_truthy()?
        && (kind.eq("hover")? || tool.getattr("b")?.is_none())
    {
        let normal = camera.getattr("target")?.sub(camera.call_method0("eye")?)?;
        let world = imported(py, "built_core.snap")?.call_method1(
            "project_to_view_plane",
            (ctx.getattr("world")?, origin, normal),
        )?;
        event.set_item("world", world.call_method0("toTuple")?)?;
    }
    if tool.call_method0("_shift_held")?.is_truthy()? {
        let shift = imported(py, "built_core")?
            .getattr("Input")?
            .getattr("ShiftModifier")?
            .getattr("value")?;
        event.set_item("mods", event.get_item("mods")?.bitor(shift)?)?;
    }
    Ok(event)
}
// A template measures the planes of the picked faces in master millimetres.
fn on_click<'py>(a: &Args<'py>) -> Reply<'py> {
    let py = a.py();
    let tool = a.get_item(0)?;
    let ctx = a.get_item(1)?;
    let vp = ctx.getattr("viewport")?;
    let session = optional(&vp, "_template_session")?;
    if session.is_none() {
        let cls = imported(py, "tools.annotation_host")?.getattr("DimensionTool")?;
        return imported(py, "builtins")?
            .call_method1("super", (cls, &tool))?
            .call_method1("on_click", (ctx,));
    }
    let screen = ctx.getattr("screen")?;
    let x = screen.call_method0("x")?.extract::<f64>()?;
    let y = screen.call_method0("y")?.extract::<f64>()?;
    let hit = vp.call_method1("pick_face_placement", (x, y))?;
    let face = hit.get_item(0)?;
    if face.is_none() {
        return Ok(none(py));
    }
    let placement = vp.getattr("_template_placement")?;
    let matrix = |obj: &Obj<'_>| -> PyResult<glam::DMat4> {
        match obj.getattr_opt("xform")?.filter(|m| !m.is_none()) {
            Some(m) => crate::math::mat(&m),
            None => Ok(glam::DMat4::IDENTITY),
        }
    };
    let picked = hit.get_item(1)?;
    let owner = optional(&picked, "source_occurrence")?;
    let context = vp.getattr("_template_context")?;
    let scene = vp.getattr("scene")?;
    if !owner.is_none() && !owner.is(&placement) && !owner.is(&context) {
        let path = scene.call_method1("occurrence_path", (&owner,))?;
        let within = if path.is_none() {
            let roots = PyList::new(py, [&context])?;
            imported(py, "built_core")?
                .call_method1("purge_iter_groups", (roots,))?
                .try_iter()?
                .try_fold(false, |found, item| {
                    Ok::<_, PyErr>(found || item?.is(&owner))
                })?
        } else {
            path.contains(placement.getattr("uid")?)? || path.contains(context.getattr("uid")?)?
        };
        if !within {
            vp.call_method1("flash_status", ("Pick a face of the template",))?;
            return Ok(none(py));
        }
    }
    let base = matrix(&placement)?;
    let frame = base.inverse() * matrix(&picked)?;
    let normal = frame
        .inverse()
        .transpose()
        .transform_vector3(crate::math::xyz(&face.call_method0("normal")?)?);
    let point = frame.transform_point3(crate::math::xyz(&face.call_method0("centroid")?)?) * 1000.;
    let spec = fields!(py;"point"=>point.to_array(),"normal"=>normal.to_array(),"world"=>base.transform_point3(point / 1000.).to_array());
    if !optional(&tool, "_template_pick_session")?.is(&session)
        || optional(&tool, "_template_face_a")?.is_none()
    {
        tool.setattr("_template_pick_session", &session)?;
        tool.setattr("_template_face_a", spec)?;
        tool.setattr("_template_face_b", none(py))?;
    } else {
        let a = tool.getattr("_template_face_a")?;
        let n = crate::math::xyz(&a.get_item("normal")?)?.normalize();
        let distance = (point - crate::math::xyz(&a.get_item("point")?)?)
            .dot(n)
            .abs();
        if n.dot(normal.normalize()).abs() < 1. - 1e-8 || distance < 1e-6 {
            vp.call_method1(
                "flash_status",
                ("Pick a different face parallel to the first",),
            )?;
            return Ok(none(py));
        }
        tool.setattr("_template_face_b", spec)?;
        tool.setattr("_template_popup", (x, y, distance))?;
        show_split(&tool, &vp, 0.5)?;
    }
    vp.call_method0("update")?;
    Ok(none(py))
}

/// The split plane between the two picked faces, `fraction` of the way
/// from the first: shown in the viewport (with the faces' points, which
/// a drag of the plane follows) and said in the popup.
fn show_split(tool: &Obj<'_>, vp: &Obj<'_>, fraction: f64) -> PyResult<()> {
    let py = tool.py();
    let (a, b) = (tool.getattr("_template_face_a")?, tool.getattr("_template_face_b")?);
    if a.is_none() || b.is_none() {
        return Ok(());
    }
    let (x, y, distance): (f64, f64, f64) = tool.getattr("_template_popup")?.extract()?;
    let placement = vp.getattr("_template_placement")?;
    let base = match placement.getattr_opt("xform")?.filter(|m| !m.is_none()) {
        Some(m) => crate::math::mat(&m)?,
        None => glam::DMat4::IDENTITY,
    };
    let face = |f: &Obj<'_>| -> PyResult<(glam::DVec3, glam::DVec3)> {
        Ok((crate::math::xyz(&f.get_item("point")?)?, crate::math::xyz(&f.get_item("normal")?)?.normalize()))
    };
    // A dragged plane sits on a whole millimetre from the first face.
    let fraction = if distance > 1. { (fraction * distance).round() / distance } else { fraction };
    let context = vp.getattr("_template_context")?;
    let split = crate::live::template::split::describe(&context, face(&a)?, face(&b)?, base, fraction)?;
    tool.setattr("_template_split", fraction)?;
    let view = vp.getattr("view")?;
    let plane = PyDict::new(py);
    let mut points: Vec<(f64, f64, f64)> = split["plane"].as_array().into_iter().flatten().filter_map(|p| {
        let p = p.as_array()?;
        Some((p.first()?.as_f64()?, p.get(1)?.as_f64()?, p.get(2)?.as_f64()?))
    }).collect();
    if points.len() == 4 {
        // The faces' points after the corners: a drag runs between them.
        for f in [&a, &b] {
            let w: [f64; 3] = f.get_item("world")?.extract()?;
            points.push((w[0], w[1], w[2]));
        }
    }
    plane.set_item("points", PyList::new(py, points)?)?;
    plane.set_item("plane", true)?;
    view.setattr("_template_plane", PyList::new(py, [plane])?)?;
    view.setattr("_template_guide_key", none(py))?;
    let json = serde_json::json!([x, y, distance, split]).to_string();
    view.getattr("renderer")?
        .call_method1("ui_panel_set", ("templateDimension", json))?;
    Ok(())
}

/// A drag of the split plane: `fraction` of the way from the first face.
fn template_split<'py>(a: &Args<'py>) -> Reply<'py> {
    let py = a.py();
    let tool = a.get_item(0)?;
    let fraction: f64 = a.get_item(1)?.extract()?;
    let vp = tool.getattr("_vp")?;
    show_split(&tool, &vp, fraction.clamp(0.02, 0.98))?;
    vp.call_method0("update")?;
    Ok(none(py))
}
#[rustfmt::skip]
pub(super) const METHODS: &[Method] = &[
    ("on_click", Mode::Method, on_click, &["self","ctx"], "", ""),
    ("template_split", Mode::Method, template_split, &["self","fraction"], "", ""),
    ("magnet_on", Mode::Method, magnet_on, &["self"], "", ""),
    ("owns_shift_lock", Mode::Method, owns_shift_lock, &["self"], "", ""),
    ("_shift_held", Mode::Method, shift_held, &["self"], "", ""),
    ("_pointer", Mode::Method, pointer, &["self", "kind", "ctx", "t=0.0"], "", ""),
    ("host_dimension_edge", Mode::Method, host_dimension_edge, &["self", "vp", "_"], "", ""),
    ("_proposed", Mode::Method, proposed, &["self", "cursor"], "", ""),
    ("rubber_band_lines", Mode::Method, rubber_band_lines, &["self"], "", ""),
    ("value_label", Mode::Method, value_label, &["self"], "", ""),
];
