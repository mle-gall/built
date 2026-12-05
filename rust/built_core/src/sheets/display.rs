// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Marco Sumari Tellez and IngeTrazo contributors.
//! One item's display list: its fields from the document, the few strings
//! that still come from Python (`items::Extra`), its painter.

use super::items::{self, Extra};
use super::items_b;
use super::model::{Fields, ItemKind};
use super::paint::{ops_json, Op, Painter};
use crate::doc::value::Value;
use pyo3::prelude::*;
use pyo3::types::PyDict;

/// `built_core.i18n.tr(text, **kw)`.
fn tr(py: Python<'_>, text: &str, kw: &[(&str, String)]) -> PyResult<String> {
    let d = PyDict::new(py);
    for (k, v) in kw {
        d.set_item(k, v)?;
    }
    py.import("built_core.i18n")?.getattr("tr")?.call((text,), Some(&d))?.extract()
}

fn swatch_pattern(py: Python<'_>, f: &Fields, name: &str) -> PyResult<Vec<f64>> {
    let Some(Value::Dict(d)) = f.0.get("swatches") else { return Ok(Vec::new()) };
    let Some((_, Value::Dict(sw))) = d.iter().find(|(k, _)| matches!(k, Value::Str(s) if s == name)) else {
        return Ok(Vec::new());
    };
    let get = |key: &str| sw.iter().find(|(k, _)| matches!(k, Value::Str(s) if s == key)).map(|(_, v)| v.clone());
    let nums = |v: &Value| -> Vec<f64> {
        match v {
            Value::List(l) | Value::Tuple(l) => l.iter().filter_map(|x| match x {
                Value::Float(f) => Some(*f),
                Value::Int(i) => Some(*i as f64),
                _ => None,
            }).collect(),
            _ => Vec::new(),
        }
    };
    if let Some(p) = get("pattern").map(|v| nums(&v)).filter(|p| !p.is_empty()) {
        return Ok(p);
    }
    let Some(Value::Str(lt)) = get("linetype") else { return Ok(Vec::new()) };
    let _ = py;
    Ok(crate::model::linetypes::builtin(&lt).map(<[f64]>::to_vec).unwrap_or_default())
}

/// Record the chip with the same layer-look painter as a cut ring in a frame.
fn swatch_ops(py: Python<'_>, f: &Fields, row: usize, name: &str) -> PyResult<Vec<Op>> {
    let Some(Value::Dict(swatches)) = f.0.get("swatches") else { return Ok(Vec::new()) };
    let Some((_, Value::Dict(swatch))) = swatches.iter().find(|(k, _)| matches!(k, Value::Str(s) if s == name)) else {
        return Ok(Vec::new());
    };
    let get = |k: &str| swatch.iter().find(|(key, _)| matches!(key, Value::Str(s) if s == k)).map(|(_, v)| v);
    let Some(Value::Str(hatch)) = get("hatch") else { return Ok(Vec::new()) };
    if hatch.is_empty() { return Ok(Vec::new()); }
    let rgb = |k| get(k).and_then(|v| v.to_py(py).ok()?.extract::<[f64; 3]>().ok());
    let form = match get("hatch_form") {
        Some(Value::Dict(v)) => Value::Dict(v.clone()).to_py(py)?.cast_into::<PyDict>()?,
        _ => {
            let form = PyDict::new(py);
            for (key, field) in [("angle", "hatch_angle"), ("families", "hatch_families"), ("scale", "hatch_scale")] {
                if let Some(v) = get(field) { form.set_item(key, v.to_py(py)?)?; }
            }
            form
        }
    };
    let look = super::hatching::Look { colour: rgb("color"), ground: rgb("hatch_ground"), ink: rgb("hatch_color"),
                                       hatch: Some(hatch.clone()), form: Some(form.unbind()) };
    let [x, y, w, h] = items::legend_chip(row);
    let ring = vec![[x, y], [x+w, y], [x+w, y+h], [x, y+h]];
    let mut painter = Painter::default();
    super::hatching::paint_fills(py, &mut painter, f, &[ring], &[look])?;
    Ok(painter.ops)
}

/// A terrain profile's samples, as ``ComposerWindow.profile_for`` gives
/// them: ``(profile, path_name, message)``.
fn profile_extra(py: Python<'_>, f: &Fields, given: Option<&Bound<'_, PyAny>>, x: &mut Extra) -> PyResult<()> {
    let (profile, name, message) = match given {
        Some(t) if !t.is_none() => {
            let (a, b, c): (Bound<'_, PyAny>, Option<String>, Option<String>) = t.extract()?;
            (Some(a).filter(|a| !a.is_none()), b.unwrap_or_default(), c.unwrap_or_default())
        }
        _ => (None, String::new(), String::new()),
    };
    let title = match f.text("title", "") {
        t if !t.is_empty() => t,
        _ => {
            let n = if name.is_empty() { tr(py, "path", &[])? } else { name.clone() };
            tr(py, "Longitudinal profile — {name}", &[("name", n)])?
        }
    };
    x.values.insert("title".into(), Value::Str(title));
    let waiting = if message.is_empty() { tr(py, "Loading terrain…", &[])? } else { message.clone() };
    x.values.insert("waiting".into(), Value::Str(waiting));
    x.values.insert("message".into(), Value::Str(message));
    x.values.insert("caption".into(), Value::Str(tr(py, "Scale H 1:{h} · V 1:{v} · vert. exag. ×{k}", &[])?));
    x.values.insert("fitted".into(), Value::Str(tr(py, "(fitted to the width)", &[])?));
    if let Some(pr) = profile {
        // sheets::profile's sampling: {"samples": [(station, x, y, elevation)], "length"}.
        let rows: Vec<(f64, f64, f64, Option<f64>)> = pr.get_item("samples")?.extract()?;
        let samples = rows.into_iter()
            .map(|(st, _, _, el)| Value::Tuple(vec![Value::Float(st), el.map_or(Value::None, Value::Float)]))
            .collect();
        x.values.insert("samples".into(), Value::List(samples));
        x.values.insert("length".into(), Value::Float(pr.get_item("length")?.extract()?));
    }
    Ok(())
}

/// What the item's painter takes from Python.
pub fn extra(py: Python<'_>, handle: &Bound<'_, PyAny>, kind: ItemKind, f: &Fields,
             profile: Option<&Bound<'_, PyAny>>) -> PyResult<Extra> {
    let mut x = Extra::default();
    if kind == ItemKind::Schedule {
        x.schedule = Some(super::items_e::shown(py, crate::doc::py::handle_key(handle)?, f)?);
        return Ok(x);
    }
    let mut put = |k: String, v: Value| {
        x.values.insert(k, v);
    };
    match kind {
        ItemKind::ScaleBar => {
            let n = super::svg::fmt_g(f.num("scale_n", 100.0));
            put("caption".into(), Value::Str(tr(py, "metres — scale 1:{n}", &[("n", n)])?));
        }
        ItemKind::Legend => {
            put("empty".into(), Value::Str(tr(py, "(no layers)", &[])?));
            let rows: Vec<String> = f.list("rows").iter().filter_map(|v| match v {
                Value::Str(s) => Some(s.clone()),
                _ => None,
            }).collect();
            for (i, name) in rows.iter().enumerate() {
                let ops = swatch_ops(py, f, i, name)?;
                if !ops.is_empty() { x.swatch_ops.insert(i, ops); }
                let p = swatch_pattern(py, f, name)?;
                put(format!("pattern.{i}"), Value::List(p.into_iter().map(Value::Float).collect()));
            }
        }
        ItemKind::Level | ItemKind::Dimension | ItemKind::AngularDimension | ItemKind::RadialDimension => {
            put("label".into(), Value::Str(handle.call_method0("label")?.extract()?));
        }
        ItemKind::Label => {
            let expand = py.import("built_core.composition")?.getattr("expand_fields")?;
            put("text".into(), Value::Str(expand.call1((f.text("text", ""),))?.extract()?));
        }
        ItemKind::Profile => {
            profile_extra(py, f, profile, &mut x)?;
        }
        ItemKind::Frame => {
            // view_title_texts: the title's strings, fields expanded;
            // {escala} always reads this frame's scale.
            let comp = py.import("built_core.composition")?;
            let expand = comp.getattr("expand_fields")?;
            let uid = f.text("uid", "");
            let persp = f.flag("perspective", false);
            let shown: String = comp.getattr("format_scale")?.call1((f.num("scale_n", 100.0),))?.extract()?;
            let scale_field = if persp { tr(py, "no scale", &[])? } else { shown.clone() };
            let ex = |text: String| -> PyResult<String> {
                let text = text.replace("{escala}", &scale_field);
                if text.is_empty() { Ok(text) } else { expand.call1((text, uid.clone()))?.extract() }
            };
            let key = f.text("view_key", "");
            let view_name = if let Some(name) = key.strip_prefix("scene:") {
                name.to_string()
            } else if let Some(k) = key.strip_prefix("std:") {
                let mut label = k.to_string();
                for pair in comp.getattr("STD_VIEWS")?.try_iter()? {
                    let (l, kk): (String, String) = pair?.extract()?;
                    if kk == k {
                        label = tr(py, &l, &[])?;
                    }
                }
                label
            } else {
                tr(py, "View", &[])?
            };
            // A view following a template is named by what it shows.
            let view_name = match super::template::view_title(handle)? {
                Some(t) => t,
                None => view_name,
            };
            let title = ex(f.text("title_text", ""))?;
            put("title".into(), Value::Str(if title.is_empty() { view_name } else { title }));
            put("subtitle".into(), Value::Str(ex(f.text("title_subtitle", ""))?));
            let scale = if !f.flag("title_scale", true) {
                String::new()
            } else if persp {
                tr(py, "NO SCALE", &[])?
            } else {
                format!("ESC. {shown}")
            };
            put("scale".into(), Value::Str(scale));
            put("number".into(), Value::Str(ex(f.text("title_number", ""))?));
            put("sheet".into(), Value::Str(ex(f.text("title_sheet", ""))?));
            put("scale_label".into(), Value::Str(handle.call_method0("scale_label")?.extract()?));
            put("placeholder".into(), Value::Str(tr(py, "Update the view to render", &[])?));
        }
        ItemKind::Text => {
            let expand = py.import("built_core.composition")?.getattr("expand_fields")?;
            let s: String = expand.call1((f.text("text", ""), f.text("frame_uid", "")))?.extract()?;
            put("text".into(), Value::Str(s));
        }
        ItemKind::TitleBlock => {
            // The rows (its own, else the class's labelled fields), expanded;
            // an empty scale row reads the sheet's main frame.
            let expand = py.import("built_core.composition")?.getattr("expand_fields")?;
            // `str(value or "")`, as Python reads them.
            let as_str = |v: Bound<'_, PyAny>| -> PyResult<String> {
                Ok(if v.is_truthy()? { v.str()?.to_string() } else { String::new() })
            };
            let mut rows: Vec<(String, String)> = Vec::new();
            let campos = handle.getattr("campos")?;
            if campos.is_truthy()? {
                for row in campos.try_iter()? {
                    let row = row?;
                    rows.push((row.get_item(0)?.str()?.to_string(), as_str(row.get_item(1)?)?));
                }
            } else {
                for pair in handle.getattr("FIELDS")?.try_iter()? {
                    let (label, attr): (String, String) = pair?.extract()?;
                    rows.push((tr(py, &label, &[])?, as_str(handle.getattr(attr.as_str())?)?));
                }
            }
            let mut out = Vec::new();
            for (label, value) in rows {
                let mut v: String = expand.call1((value,))?.extract()?;
                if v.is_empty() && crate::sheets::composition::field_key(py, &label)? == Some("escala") {
                    v = expand.call1(("{escala}",))?.extract()?;
                }
                out.push(Value::List(vec![Value::Str(label), Value::Str(v)]));
            }
            put("rows".into(), Value::List(out));
        }
        ItemKind::Callout => {
            let expand = py.import("built_core.composition")?.getattr("expand_fields")?;
            let uid = f.text("frame_uid", "");
            for k in ["number", "sheet"] {
                let s: String = expand.call1((f.text(k, ""), uid.clone()))?.extract()?;
                put(k.into(), Value::Str(s));
            }
        }
        _ => {}
    }
    Ok(x)
}

/// The item's primitives (item-local paper mm); for a frame, what goes
/// over its content (the page and the PDF add the content).
pub fn paint(kind: ItemKind, f: &Fields, x: &Extra) -> Option<Vec<Op>> {
    let mut p = Painter::default();
    match kind {
        ItemKind::ScaleBar => items::paint_scalebar(&mut p, f, x),
        ItemKind::North => items::paint_north(&mut p, f),
        ItemKind::Legend => items::paint_legend(&mut p, f, x),
        ItemKind::Shape => items::paint_shape(&mut p, f),
        ItemKind::Callout => items::paint_callout(&mut p, f, x),
        ItemKind::Level => items::paint_level(&mut p, f, x),
        ItemKind::Dimension => items_b::paint_dimension(&mut p, f, x),
        ItemKind::AngularDimension => items_b::paint_angular(&mut p, f, x),
        ItemKind::RadialDimension => items_b::paint_radial(&mut p, f, x),
        ItemKind::Label => items_b::paint_label(&mut p, f, x),
        ItemKind::Profile => items_b::paint_profile(&mut p, f, x),
        ItemKind::Text => super::items_c::paint_text(&mut p, f, x),
        ItemKind::Schedule => {
            if let Some(s) = &x.schedule {
                super::items_e::schedule_ops(&mut p, &super::items_e::Look::of(f), &s.slice);
            }
        }
        // On the page: what goes over the content the page draws itself.
        ItemKind::Frame => super::items_d::paint_frame_overlay(&mut p, f, x),
        ItemKind::TitleBlock => super::items_c::paint_titleblock(&mut p, f, x),
        ItemKind::Image => {
            let path = f.text("path", "");
            items::paint_image(&mut p, f, !path.is_empty() && std::path::Path::new(&path).is_file());
        }
    }
    Some(p.ops)
}

/// The item's box in paper mm, as its record class states it (the
/// ``w_mm``/``h_mm`` fields, or the properties built_core.composition derives).
pub fn size(kind: ItemKind, f: &Fields) -> (f64, f64) {
    let field = |w: f64, h: f64| (f.num("w_mm", w), f.num("h_mm", h));
    match kind {
        ItemKind::ScaleBar => items::scalebar_size(f),
        ItemKind::North => (f.num("size_mm", 18.0), f.num("size_mm", 18.0)),
        ItemKind::Legend => (f.num("w_mm", 55.0), items::legend_height(f)),
        ItemKind::Dimension => items_b::dimension_size(f),
        ItemKind::AngularDimension => items_b::angular_size(f),
        ItemKind::RadialDimension => items_b::radial_size(f),
        ItemKind::Label => items_b::label_size(f),
        ItemKind::Text => {
            // TextItem.size_mm: the lines at 1.4 × the size, 6 mm at least.
            let lines = f.text("text", "").matches('\n').count() as f64 + 1.0;
            (f.num("w_mm", 80.0), (f.num("size_pt", 14.0) * 25.4 / 72.0 * 1.4 * lines).max(6.0))
        }
        ItemKind::Level => (1.0, 1.0),
        ItemKind::Frame => field(170.0, 170.0),
        ItemKind::TitleBlock => field(180.0, 33.0),
        ItemKind::Image => field(60.0, 40.0),
        ItemKind::Shape => field(40.0, 25.0),
        ItemKind::Callout => field(30.0, 20.0),
        ItemKind::Profile => field(180.0, 70.0),
        ItemKind::Schedule => field(180.0, 120.0),
    }
}

/// The primitives of sheet item ``item`` (a record of built_core.composition), as
/// tests/sheet_paint_recorder.py records the Python painter's: a JSON list.
/// ``profile``: a terrain profile item's ``(profile, path_name, message)``.
#[pyfunction]
#[pyo3(signature = (item, profile=None))]
pub fn sheet_item_display(py: Python<'_>, item: &Bound<'_, PyAny>, profile: Option<Bound<'_, PyAny>>) -> PyResult<String> {
    py.import("built_core.doc_model")?.call_method0("flush")?;
    let class = item.get_type().name()?.to_string();
    if class == "Composicion" {
        // The sheet itself: its border on the margin rectangle.
        let (pw, ph): (f64, f64) = item.call_method0("page_size_mm")?.extract()?;
        let f = super::model::read_fields(crate::doc::py::handle_key(item)?)?;
        let mut p = super::paint::Painter::default();
        super::items_c::paint_sheet_border(&mut p, &f, pw, ph);
        return Ok(ops_json(&p.ops).to_string());
    }
    let kind = ItemKind::of_class(&class)
        .ok_or_else(|| pyo3::exceptions::PyValueError::new_err(format!("not a sheet item: {class}")))?;
    let key = crate::doc::py::handle_key(item)?;
    let f = super::model::read_fields(key)?;
    let x = extra(py, item, kind, &f, profile.as_ref())?;
    let ops = paint(kind, &f, &x).unwrap_or_default();
    Ok(ops_json(&ops).to_string())
}

/// A frame's display list (frame-local paper mm) with its content:
/// ``content`` a dict of ``missing`` (the notice for a scene that is gone),
/// ``segs`` (N,4) and ``kinds`` (N,) of the vector drawing, ``fills`` (the
/// cut rings, (M,2) each) and ``image`` (the picture's pixel size; the
/// writer finds it as ``frame:<key>``).
/// ``content_only``: the vector drawing alone (what the page draws under
/// the frame's overlay).
#[pyfunction]
#[pyo3(signature = (frame, content=None, content_only=false))]
pub fn sheet_frame_display(py: Python<'_>, frame: &Bound<'_, PyAny>, content: Option<Bound<'_, pyo3::types::PyDict>>,
                           content_only: bool) -> PyResult<String> {
    py.import("built_core.doc_model")?.call_method0("flush")?;
    let key = crate::doc::py::handle_key(frame)?;
    let f = super::model::read_fields(key)?;
    let x = extra(py, frame, ItemKind::Frame, &f, None)?;
    let c = frame_content(content.as_ref(), key)?;
    let mut p = super::paint::Painter::default();
    if content_only {
        super::items_d::paint_vector_content(&mut p, &f, &c);
    } else {
        super::items_d::paint_frame(&mut p, &f, &x, &c);
    }
    Ok(ops_json(&p.ops).to_string())
}

pub fn frame_content(d: Option<&Bound<'_, pyo3::types::PyDict>>, key: crate::doc::Key)
    -> PyResult<super::items_d::FrameContent> {
    let fields = super::model::read_fields(key).ok();
    let fields = fields.as_ref();
    let mut c = super::items_d::FrameContent::default();
    let Some(d) = d else { return Ok(c) };
    if let Some(m) = d.get_item("missing")?.filter(|v| !v.is_none()) {
        let name: String = m.extract()?;
        c.missing = Some(tr(d.py(), "The scene «{name}» is missing: pick another view for this frame (Item properties ▸ View)",
                            &[("name", name)])?);
    }
    if let Some(s) = d.get_item("segs")?.filter(|v| !v.is_none()) {
        let rows: Vec<Vec<f64>> = s.call_method0("tolist")?.extract()?;
        c.segs = Some(rows.into_iter().filter(|r| r.len() >= 4).map(|r| [r[0], r[1], r[2], r[3]]).collect());
    }
    if let Some(k) = d.get_item("kinds")?.filter(|v| !v.is_none()) {
        let kinds: Vec<i64> = k.call_method0("tolist")?.extract()?;
        c.kinds = Some(kinds.into_iter().map(|k| k as i8).collect());
    }
    if let Some(fl) = d.get_item("fills")?.filter(|v| !v.is_none()) {
        for ring in fl.try_iter()? {
            let ring = ring?;
            let pts: Vec<Vec<f64>> = match ring.call_method0("tolist") {
                Ok(l) => l.extract()?,
                Err(_) => ring.extract()?,
            };
            c.fills.push(pts.into_iter().filter(|q| q.len() >= 2).map(|q| [q[0], q[1]]).collect());
        }
    }
    if let Some(a) = d.get_item("annots")?.filter(|v| !v.is_none()) {
        c.annots = super::annots::parse(&a)?;
    }
    if let Some(t) = d.get_item("tags")?.filter(|v| !v.is_none()) {
        let tags: Vec<Bound<'_, PyAny>> = match t.call_method0("tolist") {
            Ok(l) => l.try_iter()?.collect::<PyResult<_>>()?,
            Err(_) => t.try_iter()?.collect::<PyResult<_>>()?,
        };
        c.tags = Some(tags.iter().map(|v| v.str().map(|s| s.to_string())).collect::<PyResult<_>>()?);
    }
    if let Some(st) = d.get_item("styles")?.filter(|v| !v.is_none()) {
        // {tag: (rgb or None, weight or None, cut weight or None, pattern)}
        for (tag, v) in st.cast::<pyo3::types::PyDict>()?.iter() {
            let get = |i: usize| -> PyResult<Option<Bound<'_, PyAny>>> {
                Ok(if i < v.len()? { Some(v.get_item(i)?).filter(|x| !x.is_none()) } else { None })
            };
            let rgb = get(0)?.map(|x| x.extract::<Vec<f64>>()).transpose()?.filter(|c| c.len() >= 3).map(|c| [c[0], c[1], c[2]]);
            let style = super::items_d::LayerStyle {
                rgb,
                weight: get(1)?.map(|x| x.extract()).transpose()?,
                cut_weight: get(2)?.map(|x| x.extract()).transpose()?,
                pattern: get(3)?.map(|x| x.extract()).transpose()?.unwrap_or_default(),
                words: get(4)?.map(|x| x.extract()).transpose()?,
            };
            c.styles.push((tag.str()?.to_string(), style));
        }
    }
    if let Some(looks) = d.get_item("fill_looks")?.filter(|v| !v.is_none()) {
        // One look per cut ring: (colour, hatch, ground, ink, form).
        let rgb = |v: Bound<'_, PyAny>| -> PyResult<Option<[f64; 3]>> {
            if v.is_none() { return Ok(None) }
            let c: Vec<f64> = v.extract()?;
            Ok((c.len() >= 3).then(|| [c[0], c[1], c[2]]))
        };
        let mut out = Vec::new();
        for l in looks.try_iter()? {
            let l = l?;
            let form = l.get_item(4)?;
            out.push(super::hatching::Look {
                colour: rgb(l.get_item(0)?)?,
                hatch: l.get_item(1)?.extract()?,
                ground: rgb(l.get_item(2)?)?,
                ink: rgb(l.get_item(3)?)?,
                form: if form.is_none() { None } else { Some(form.cast_into::<pyo3::types::PyDict>()?.unbind()) },
            });
        }
        if out.len() == c.fills.len() && fields.is_some() {
            let mut p = super::paint::Painter::default();
            super::hatching::paint_fills(d.py(), &mut p, fields.unwrap(), &c.fills, &out)?;
            c.fill_ops = Some(p.ops);
        }
    }
    // The words of the line types that write some, along their edges and profiles.
    if let (Some(segs), Some(kinds), Some(tags), Some(fields)) = (&c.segs, &c.kinds, &c.tags, fields) {
        if c.styles.iter().any(|(_, st)| st.words.is_some()) && segs.len() == kinds.len() && segs.len() == tags.len() {
            let mut p = super::paint::Painter::default();
            for (i, s) in segs.iter().enumerate() {
                let kind = kinds[i];
                if kind != super::items_d::KIND_EDGE && kind != super::items_d::KIND_PROFILE {
                    continue;
                }
                let Some((_, st)) = c.styles.iter().find(|(n, _)| *n == tags[i]) else { continue };
                let Some(words) = &st.words else { continue };
                let marks = crate::model::linetypes::text_marks((s[0], s[1]), (s[2], s[3]), &words.0, words.1, words.2, words.3);
                if marks.is_empty() {
                    continue;
                }
                let pen = super::items_d::layer_pen(&super::items_d::vector_pen(fields, kind), Some(st), kind);
                super::items_d::line_words(&mut p, &words.0, words.1, &marks, pen.color);
            }
            c.word_ops = Some(p.ops);
        }
    }
    if let Some(im) = d.get_item("image")?.filter(|v| !v.is_none()) {
        let (w, h): (u32, u32) = im.extract()?;
        c.image = Some((w, h, format!("frame:{key}")));
    }
    Ok(c)
}

/// The box of sheet item ``item`` in paper mm: ``(w, h)``.
#[pyfunction]
pub fn sheet_item_size(py: Python<'_>, item: &Bound<'_, PyAny>) -> PyResult<(f64, f64)> {
    py.import("built_core.doc_model")?.call_method0("flush")?;
    let class = item.get_type().name()?.to_string();
    let kind = ItemKind::of_class(&class)
        .ok_or_else(|| pyo3::exceptions::PyValueError::new_err(format!("not a sheet item: {class}")))?;
    let f = super::model::read_fields(crate::doc::py::handle_key(item)?)?;
    Ok(size(kind, &f))
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(sheet_item_display, m)?)?;
    m.add_function(wrap_pyfunction!(sheet_item_size, m)?)?;
    m.add_function(wrap_pyfunction!(sheet_frame_display, m)?)?;
    m.add_function(wrap_pyfunction!(sheet_duplicates, m)?)?;
    m.add_function(wrap_pyfunction!(sheet_next_z, m)?)?;
    Ok(())
}

/// Copies of sheet items for Duplicate (views/composer.py
/// `duplicate_selected`): 5 mm down and right, unlocked, on top of the
/// sheet in their order, grouped again under fresh group ids, a frame with
/// a fresh uid, anchors let go. The title block is not copied. Returns the
/// new records; adding them to the sheet is the caller's history step.
#[pyfunction]
pub fn sheet_duplicates<'py>(py: Python<'py>, sheet: &Bound<'py, PyAny>, items: Vec<Bound<'py, PyAny>>)
    -> PyResult<Vec<Bound<'py, PyAny>>> {
    let s = super::model::Sheet::read(sheet, None)?;
    let next_z = s.items.iter().map(|i| i.z).fold(0.0f64, f64::max) + 1.0;
    let uuid = py.import("uuid")?;
    let fresh = || -> PyResult<String> { uuid.call_method0("uuid4")?.getattr("hex")?.extract() };
    let mut groups: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut out = Vec::new();
    for item in items {
        let class = item.get_type();
        if class.name()?.to_string() == "Cajetin" {
            continue;
        }
        let copy = class.call0()?;
        let names: Vec<String> = item.getattr("_record_fields")?.extract()?;
        let deep = py.import("copy")?.getattr("deepcopy")?;
        for n in &names {
            if let Ok(v) = item.getattr(n.as_str()) {
                copy.setattr(n.as_str(), deep.call1((v,))?)?;
            }
        }
        for k in ["x_mm", "y_mm"] {
            let v: f64 = copy.getattr(k)?.extract()?;
            copy.setattr(k, v + 5.0)?;
        }
        copy.setattr("locked", false)?;
        let gid: String = copy.getattr("group_id").and_then(|g| g.extract()).unwrap_or_default();
        if !gid.is_empty() {
            let new = match groups.get(&gid) {
                Some(g) => g.clone(),
                None => {
                    let g = fresh()?;
                    groups.insert(gid, g.clone());
                    g
                }
            };
            copy.setattr("group_id", new)?;
        }
        if names.iter().any(|n| n == "uid") {
            let kind = class.name()?.to_string();
            copy.setattr("uid", if kind == "MarcoVista" || kind == super::items_e::CLASS { fresh()? } else { String::new() })?;
            if kind == super::items_e::CLASS {
                // A copy of a schedule's part is a schedule of its own.
                copy.setattr("chain", copy.getattr("uid")?)?;
                copy.setattr("part", 1)?;
            }
        }
        if names.iter().any(|n| n == "anchor_uid") {
            copy.setattr("anchor_uid", "")?;
            copy.setattr("a_world", py.None())?;
            if names.iter().any(|n| n == "b_world") {
                copy.setattr("b_world", py.None())?;
            }
        }
        copy.setattr("z", next_z + out.len() as f64)?;
        out.push(copy);
    }
    Ok(out)
}

/// The z an item put on top of sheet ``sheet`` takes (the composer's
/// ``_next_z``): above every item on it.
#[pyfunction]
pub fn sheet_next_z(sheet: &Bound<'_, PyAny>) -> PyResult<f64> {
    let s = super::model::Sheet::read(sheet, None)?;
    Ok(s.items.iter().map(|i| i.z).fold(0.0f64, f64::max) + 1.0)
}
