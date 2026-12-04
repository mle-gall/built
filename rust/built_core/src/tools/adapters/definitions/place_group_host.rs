// SPDX-License-Identifier: GPL-3.0-or-later
//! Public classes and initial state for place_group_host.
use super::*;
fn place_group_host_init<'py>(a: &Args<'py>) -> Reply<'py> {
    let py = a.py();
    let module = imported(py, "tools.place_group_host")?;
    let align_to_face = a.get_item(2)?;
    let anchor = a.get_item(3)?;
    let group = a.get_item(1)?;
    let tool = a.get_item(0)?;
    py.import("builtins")?
        .getattr("super")?
        .call1((module.getattr("PlaceGroupHost")?, &tool))?
        .call_method0("__init__")?;
    tool.setattr("_group", &group)?;
    {
        let anchor_at = if anchor.is_none() { None } else { Some(&anchor) };
        let (at, lines, boxed) = crate::tools::transform_queries::placement_wire(&group, align_to_face.is_truthy()?, anchor_at)?;
        tool.setattr("_anchor", at)?;
        tool.setattr("_segments", lines)?;
        // Past the preview budget its box is drawn: the window says so.
        tool.setattr("_preview_boxed", boxed)?;
    }
    tool.setattr("_align", &align_to_face)?;
    tool.setattr("_attachment", none(py))?;
    tool.getattr("_machine")?.call_method1(
        "set",
        (
            "load",
            (
                group.getattr("uid")?,
                tool.getattr("_anchor")?.call_method0("toTuple")?,
                tool.getattr("_align")?,
                tool.getattr("_segments")?,
            )
                .into_bound_py_any(py)?,
        ),
    )?;
    // The copy's plan symbol, previewed with it (a door's leaf and arc).
    {
        let at = crate::math::xyz(&tool.getattr("_anchor")?)?;
        let lines: Vec<[[f64; 3]; 2]> = crate::live::plan_symbols::of_placed(&group, crate::live::plan_symbols::Detail::Fine)?
            .into_iter()
            .map(|s| s.map(|p| (p - at).to_array()))
            .collect();
        if !lines.is_empty() {
            tool.getattr("_machine")?.call_method1("set", ("plan_symbol", lines.into_bound_py_any(py)?))?;
        }
    }
    tool.setattr("_wall_family", false)?;
    // A copy with a hosted role is placed into a face of its host.
    let role = if group.getattr_opt("ext")?.is_some_and(|e| !e.is_none()) {
        crate::hosted_openings::HostRole::of(&group)?
    } else {
        None
    };
    if let Some(mut role) = role {
        // What its hosted detail cuts depends on the copy's class and the
        // detail it names: the tool asks per host face (`family_wall`).
        let record = group.getattr("ifc")?;
        if !record.is_none() {
            role.class = record.call_method1("get", ("class", ""))?.extract().unwrap_or_default();
        }
        role.detail = crate::hosted_openings::picked_detail(&group.getattr("ext")?)?;
        tool.setattr("_wall_family", true)?;
        let dimensions=crate::tools::host_geometry::ToolBounds::opening_size(&group)?;
        tool.getattr("_machine")?.call_method1("set",("dimensions",dimensions))?;
        let role = py.import("json")?.call_method1("loads", (role.to_json().to_string(),))?;
        tool.getattr("_machine")?.call_method1("set", ("host_role", role))?;
    }
    Ok(none(py))
}
fn claims_key<'py>(a: &Args<'py>) -> Reply<'py> {
    let py = a.py();
    let hosted = a.get_item(0)?.getattr("_wall_family")?.is_truthy()?;
    let tab = py.import("built_core")?.getattr("Input")?.getattr("Key_Tab")?;
    (hosted && a.get_item(1)?.eq(tab)?).into_bound_py_any(py)
}

fn on_key<'py>(a: &Args<'py>) -> Reply<'py> {
    let py = a.py();
    if !a.get_item(2)?.eq(py.import("built_core")?.getattr("Input")?.getattr("Key_Tab")?)? {
        return false.into_bound_py_any(py);
    }
    let event = PyDict::new(py);
    event.set_item("type","key")?;
    event.set_item("key","Tab")?;
    a.get_item(0)?.call_method1("_send",(a.get_item(1)?, event))?.get_item("consumed")
}

pub(super) fn install(module: &Bound<PyModule>) -> PyResult<()> {
    let py = module.py();
    {
        let attrs = PyDict::new(py);
        attrs.set_item("__module__", module.name()?)?;
        attrs.set_item("name", "Place component")?;
        attrs.set_item("uses_snap", true)?;
        attrs.set_item("wireframe_color", (0.13, 0.17, 0.23, 1.0))?;
        attrs.set_item("wireframe_depth_tested", false)?;
        let cls = define(
            module,
            "PlaceGroupHost",
            &[py.import("builtins")?.getattr("object")?],
            &attrs,
        )?;
        register_tool_adapter(&cls)?;
        install_methods(
            module,
            &cls,
            &[("claims_key", Mode::Method, claims_key, &["self","key","modifiers"], "bool", ""),
              ("on_key", Mode::Method, on_key, &["self","viewport","key","modifiers"], "bool", ""),
              (
                "__init__",
                Mode::Method,
                place_group_host_init,
                &[
                    "self",
                    "group",
                    "align_to_face:bool=False",
                    "anchor:QVector3D | None=None",
                ],
                "None",
                "",
            )],
        )?;
    }
    Ok(())
}
