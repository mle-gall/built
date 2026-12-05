// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Marco Sumari Tellez and IngeTrazo contributors.
//! The page display list: one sheet as the
//! renderer paints it, in paper millimetres. The renderer
//! (`built_render::ui::page`) parses this JSON; the two crates are
//! separate Python extensions, so the snapshot crosses as a string.

use super::model::{format_scale, Item, ItemKind, Sheet};
use crate::doc::value::Value;
use pyo3::prelude::*;
use serde_json::{json, Value as Json};

fn rect(i: &Item) -> Json {
    json!(i.rect)
}

/// The view's name as a frame title says it (`frame_view_name`).
pub fn view_name(view_key: &str) -> String {
    if let Some(name) = view_key.strip_prefix("scene:") {
        return name.to_string();
    }
    match view_key.strip_prefix("std:") {
        Some("top") => "Top (plan)".into(),
        Some("bottom") => "Bottom".into(),
        Some("front") => "Front".into(),
        Some("back") => "Back".into(),
        Some("left") => "Left".into(),
        Some("right") => "Right".into(),
        Some("iso") => "Isometric".into(),
        Some(other) => other.to_string(),
        None => "Current view".into(),
    }
}

fn frame(i: &Item) -> Json {
    let f = &i.fields;
    let persp = f.flag("perspective", false);
    let scale = f.num("scale_n", 100.0);
    let title = {
        let typed = f.text("title_text", "");
        if typed.is_empty() { view_name(&f.text("view_key", "__current__")) } else { typed }
    };
    let style = f.text("style", "sombreado");
    json!({
        "view": f.text("view_key", "__current__"),
        "style": style,
        // What fills it: the exact vector pass, or a render.
        "vector": style == "vectorial" && !persp,
        "scale": if persp { "No scale".to_string() } else { format_scale(scale) },
        "scale_n": scale,
        "title": title,
        "show_title": f.flag("show_title", false),
        "title_scale": f.flag("title_scale", true),
        "title_mm": f.num("title_mm", 4.0),
        "title_pos": f.text("title_pos", "below"),
        "title_align": f.text("title_align", "left"),
        "border": f.flag("border", false),
        "border_mm": f.num("border_mm", 0.3),
        "border_color": f.text("border_color", "#282e36"),
        "pens": [f.num("pen_edge_mm", 0.18), f.num("pen_profile_mm", 0.35),
                 f.num("pen_cut_mm", 0.5), f.num("pen_edge_mm", 0.18)],
        "profiles": f.flag("profiles", true),
        "cut_fill": f.text("cut_fill", "solid"),
        "cut_fill_color": f.text("cut_fill_color", "#595e69"),
        "perspective": persp,
    })
}

fn text(i: &Item) -> Json {
    let f = &i.fields;
    json!({
        "text": f.text("text", ""),
        "size_pt": f.num("size_pt", 14.0),
        "bold": f.flag("bold", false),
        "italic": f.flag("italic", false),
        "underline": f.flag("underline", false),
        "family": f.text("family", "Sans Serif"),
        "color": f.text("color", "#1e242c"),
        "align": f.text("align", "left"),
        "bg_color": f.text("bg_color", ""),
        "bg_opacity": f.num("bg_opacity", 1.0),
    })
}

fn rows_of(v: &[Value]) -> Vec<[String; 2]> {
    let s = |v: Option<&Value>| match v {
        Some(Value::Str(s)) => s.clone(),
        Some(Value::Int(i)) => i.to_string(),
        Some(Value::Float(f)) => f.to_string(),
        _ => String::new(),
    };
    v.iter()
        .filter_map(|r| match r {
            Value::List(c) | Value::Tuple(c) => Some([s(c.first()), s(c.get(1))]),
            _ => None,
        })
        .collect()
}

fn title_block(i: &Item) -> Json {
    let f = &i.fields;
    json!({
        "rows": rows_of(f.list("campos")),
        "columns": f.num("columns", 1.0).max(1.0) as i64,
        "border_mm": f.num("border_mm", 0.5),
        "line_mm": f.num("line_mm", 0.2),
        "layout": f.text("layout", "grid"),
        "fill_color": f.text("fill_color", ""),
        "label_color": f.text("label_color", "#5a626c"),
        "text_color": f.text("text_color", "#1e242c"),
        "line_color": f.text("line_color", "#1e242c"),
        "label_mm": f.num("label_mm", 0.0),
        "double_border": f.flag("double_border", false),
    })
}

fn shape(i: &Item) -> Json {
    let f = &i.fields;
    json!({
        "shape": f.text("kind", "rect"),
        "stroke_mm": f.num("stroke_mm", 0.35),
        "fill": f.flag("fill", false),
        "invert": f.flag("invert", false),
        "color": f.text("color", "#1e242c"),
        "fill_color": f.text("fill_color", "#e2e8ee"),
        "radius_mm": f.num("radius_mm", 0.0),
        "sides": f.num("sides", 6.0) as i64,
    })
}

/// A document value as JSON (plain data only; handles are left out).
pub fn value_json(v: &Value) -> Json {
    match v {
        Value::None | Value::Opaque(_) => Json::Null,
        Value::Bool(b) => json!(b),
        Value::Int(i) => json!(i),
        Value::ElementKey(k) => json!(k.to_string()),
        Value::Vector(v) => json!(v),
        Value::Float(f) => json!(f),
        Value::Str(s) => json!(s),
        Value::List(l) | Value::Tuple(l) => Json::Array(l.iter().map(value_json).collect()),
        Value::Dict(d) => Json::Object(d.iter().filter_map(|(k, v)| match k {
            Value::Str(k) => Some((k.clone(), value_json(v))),
            _ => None,
        }).collect()),
    }
}

fn fields_json_without(f: &super::model::Fields, skip: &str) -> Json {
    Json::Object(f.0.iter().filter(|(k, v)| k.as_str() != skip && !matches!(v, Value::Opaque(_)))
        .map(|(k, v)| (k.clone(), value_json(v))).collect())
}

fn fields_json(f: &super::model::Fields) -> Json {
    Json::Object(f.0.iter().filter(|(_, v)| !matches!(v, Value::Opaque(_)))
        .map(|(k, v)| (k.clone(), value_json(v))).collect())
}

/// The sheet as the renderer's page snapshot.
pub fn page_json(s: &Sheet) -> Json {
    let f = &s.fields;
    let items: Vec<Json> = s
        .items
        .iter()
        .map(|i| {
            let mut o = json!({
                "key": i.key,
                // A fixed table's rows are drawn, not inspected: the page
                // (made every frame) does not carry them.
                "fields": if i.kind == ItemKind::Schedule { fields_json_without(&i.fields, "rows") } else { fields_json(&i.fields) },
                "kind": i.kind.name(),
                "rect": rect(i),
                "z": i.z,
                "locked": i.locked,
                "hidden": i.hidden,
                "editable": i.kind.native_edit(),
            });
            let extra = match i.kind {
                ItemKind::Frame => Some(("frame", frame(i))),
                ItemKind::Text => Some(("text", text(i))),
                ItemKind::TitleBlock => Some(("titleblock", title_block(i))),
                ItemKind::Shape => Some(("shape", shape(i))),
                _ => None,
            };
            if let Some((k, v)) = extra {
                o[k] = v;
            }
            if let Some(info) = &i.info {
                o["schedule"] = info.clone();
            }
            if let Some(ops) = &i.display {
                o["display"] = super::paint::ops_json(ops);
                // Frames, texts, title blocks and schedules are picked by their box.
                let boxed = matches!(i.kind, ItemKind::Frame | ItemKind::Text | ItemKind::TitleBlock | ItemKind::Schedule);
                if let Some(b) = super::paint::bounds(ops).filter(|_| !boxed) {
                    // The ink box on the page: what a click picks.
                    o["bounds"] = json!([i.rect[0] + b[0], i.rect[1] + b[1], b[2] - b[0], b[3] - b[1]]);
                }
            }
            o
        })
        .collect();
    let num_list = |name: &str| -> Vec<f64> {
        f.list(name).iter().filter_map(|v| match v {
            Value::Float(x) => Some(*x),
            Value::Int(x) => Some(*x as f64),
            _ => None,
        }).collect()
    };
    let border_display = {
        let mut p = super::paint::Painter::default();
        super::items_c::paint_sheet_border(&mut p, f, s.page.0, s.page.1);
        super::paint::ops_json(&p.ops)
    };
    json!({
        "key": s.key,
        "name": f.text("name", ""),
        "paper": f.text("paper", "A4"),
        "landscape": f.flag("landscape", true),
        "size": [s.page.0, s.page.1],
        "margin": s.margin,
        "border": {
            "on": f.flag("border", false),
            "mm": f.num("border_mm", 0.5),
            "color": f.text("border_color", "#1e242c"),
            "radius_mm": f.num("border_radius_mm", 0.0),
            "style": f.text("border_style", "single"),
        },
        "border_display": border_display,
        "guides": {"v": num_list("guides_v"), "h": num_list("guides_h")},
        "fields": fields_json(f),
        "items": items,
    })
}

/// The page snapshot of sheet record ``comp`` (a ``Composicion``) as JSON:
/// paper, margin, border, guides and every item (key, kind, rect in mm,
/// z, locked, hidden, and the fields its painter needs).
/// ``profiles``: ``{item key: (profile, path_name, message)}`` for its
/// terrain profiles (``ComposerWindow.profile_for``).
/// ``choices``: the lists the inspector offers, as plain data (``views``
/// and ``styles`` as ``[key, label]`` pairs, ``scales`` as numbers),
/// passed through to the renderer.
/// ``scene``: the model, so fields read the sheet record and its place
/// among the sheets (``{sheet.number}``, ``{hoja}``, ``{set.count}``) as
/// the PDF does.
#[pyfunction]
#[pyo3(signature = (comp, profiles=None, choices=None, scene=None))]
fn sheet_page_json(comp: &Bound<'_, PyAny>, profiles: Option<Bound<'_, PyAny>>,
                   choices: Option<Bound<'_, PyAny>>, scene: Option<Bound<'_, PyAny>>) -> PyResult<String> {
    let py = comp.py();
    let read = match scene.filter(|s| !s.is_none()) {
        Some(scene) => {
            // The page's own context, and the caller's back after.
            let composition = py.import("built_core.composition")?;
            let ctx = composition.getattr("_FIELD_CTX")?;
            let before = ctx.call_method0("copy")?;
            let sheets = scene.getattr("compositions")?;
            let kw = pyo3::types::PyDict::new(py);
            kw.set_item("comp", comp)?;
            kw.set_item("scene", &scene)?;
            kw.set_item("index", sheets.call_method1("index", (comp,)).ok())?;
            kw.set_item("total", sheets.len()?)?;
            composition.getattr("set_field_context")?.call((), Some(&kw))?;
            let read = Sheet::read(comp, profiles.as_ref());
            ctx.call_method0("clear")?;
            ctx.call_method1("update", (before,))?;
            read?
        }
        None => Sheet::read(comp, profiles.as_ref())?,
    };
    let mut page = page_json(&read);
    if let Some(c) = choices.filter(|c| !c.is_none()) {
        page["choices"] = value_json(&Value::from_py(&c)?);
    }
    Ok(page.to_string())
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(sheet_page_json, m)?)?;
    Ok(())
}
