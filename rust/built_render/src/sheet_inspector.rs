// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Marco Sumari Tellez and IngeTrazo contributors.
//! The Sheets dock's inspector, built from the page snapshot (the sheet's
//! records as the document holds them): the
//! fields of the selected item, or of the sheet when nothing is selected,
//! as the dock's rows (ui/sheets.rs `sheet_rows`), and the edits typed
//! back into field changes. An edit leaves as ``set␟<key>␟<json changes>``
//! (``sheet`` for the sheet itself); sheet_workspace runs it as one
//! step of the document's history.

use crate::sheet_page::{Item, Snapshot};
use serde_json::{json, Map, Value as J};

const ED: char = '\u{1d}';
const SEP: char = '\u{1f}';

/// How a field is shown and typed.
#[derive(Clone, Copy, PartialEq)]
enum F {
    /// A number with its unit (shown after the value).
    Num(&'static str),
    /// A whole number.
    Int,
    Text,
    Multi,
    Check,
    /// One of these keys, labelled.
    Pick(&'static [(&'static str, &'static str)]),
    /// One of a list the document gives (`choices.<name>`).
    Choices(&'static str),
    /// A 1:N scale, typed as 1:50, 10:1 or 50.
    Scale,
    /// A colour as #rrggbb.
    Color,
    /// An action, not a field.
    Button,
}

type Row = (&'static str, &'static str, F);

const UNITS: &[(&str, &str)] = &[("m", "m"), ("cm", "cm"), ("mm", "mm"), ("in", "in"), ("ft", "ft"),
    ("ft-in", "ft-in"), ("in-frac", "in (fractions)"), ("ft-in-frac", "ft-in (fractions)")];
const ENDS: &[(&str, &str)] = &[("tick", "Tick"), ("arrow", "Arrow"), ("none", "None")];
const ALIGN: &[(&str, &str)] = &[("left", "Left"), ("center", "Centre"), ("right", "Right")];
/// What a plan draws for a template's plan symbol part: by scale (Fine at
/// 1:50 and larger, Coarse below: owner Q6), none, Coarse or Fine.
const PLAN_SYMBOLS: &[(&str, &str)] = &[("", "By scale"), ("off", "Off"), ("coarse", "Coarse"), ("fine", "Fine")];

/// The frame fields a view template drives (docs/documentation.md §1.5,
/// `sheets/template.rs` DRIVEN), and the plan's cut height, labelled.
const DRIVEN: &[(&str, &str)] = &[("scale_n", "Scale"), ("style", "Style"), ("perspective", "Perspective"),
    ("plan_symbols", "Plan symbols"), ("profiles", "Profiles"), ("hidden_lines", "Hidden lines"),
    ("pen_cut_mm", "Cut pen"), ("pen_profile_mm", "Profile pen"), ("pen_edge_mm", "Edge pen"),
    ("pen_hatch_mm", "Hatch pen"), ("cut_fill", "Cut fill"), ("cut_fill_color", "Cut fill colour"),
    ("cut_fill_by_layer", "Cut fill by tag"), ("cut_hatch_mm", "Hatch spacing"), ("layer_colours", "Tag colours"),
    ("cut_height", "Cut height")];

/// The template a frame follows, as the page's choices describe it.
fn followed<'a>(doc: &'a Snapshot, fields: &'a J) -> Option<(&'a str, &'a J)> {
    let id = fields["template"].as_str().filter(|t| !t.is_empty())?;
    let info = doc.choices["template_info"].get(id)?;
    Some((id, info))
}

/// What a template's kind shows: the targets of that kind.
fn targets_for<'a>(doc: &'a Snapshot, kind: &str) -> Vec<(String, String)> {
    let wanted: &[&str] = match kind {
        "plan" => &["storey"],
        "elevation" => &["facade"],
        "section" => &["plane", "facade"],
        _ => &[],
    };
    doc.choices["targets"].as_array().into_iter().flatten()
        .filter(|t| t[2].as_str().is_some_and(|k| wanted.contains(&k)))
        .filter_map(|t| Some((t[0].as_str()?.to_owned(), t[1].as_str().unwrap_or("").to_owned())))
        .collect()
}

fn target_key(t: &J) -> String {
    json!({"kind": t["kind"].as_str().unwrap_or(""), "key": t["key"].as_str().unwrap_or("")}).to_string()
}

/// A target choice's key (JSON text) in the form `target_key` writes.
fn same_target(choice: &str, current: &str) -> bool {
    serde_json::from_str::<J>(choice).is_ok_and(|v| target_key(&v) == current)
}

/// The frame's View template section (docs/documentation.md §6, option A):
/// which template it follows, what it shows, the plan's cut, what is set
/// here by hand, and Follow / Update template / Save as template.
fn template_section(doc: &Snapshot, owner: &str, fields: &J) -> (String, Vec<(String, String)>) {
    let tr = crate::ui::tr;
    let mut rows = Vec::new();
    let opts = choices(doc, "templates");
    let id = fields["template"].as_str().unwrap_or("");
    let at = if id.is_empty() { Some(0) } else { opts.iter().position(|(k, _)| k == &format!("model:{id}")) };
    let press = |key: &str| format!("{ED}button{ED}{owner}:{key}");
    match (followed(doc, fields), at) {
        (Some((_, info)), Some(at)) => {
            let labels: Vec<String> = opts.iter().map(|(_, l)| clean(l)).collect();
            rows.push((tr("Template"), format!("{ED}pick{ED}{owner}:template{ED}{}{ED}{at}", labels.join("|"))));
            let kind = info["kind"].as_str().unwrap_or("3d");
            let shown = targets_for(doc, kind);
            if !shown.is_empty() {
                let current = target_key(&fields["target"]);
                let mut labels: Vec<String> = shown.iter().map(|(_, l)| clean(l)).collect();
                let at = match shown.iter().position(|(k, _)| same_target(k, &current)) {
                    Some(i) => i,
                    None => {
                        labels.push(tr("Missing"));
                        labels.len() - 1
                    }
                };
                rows.push((tr("Shows"), format!("{ED}pick{ED}{owner}:target{ED}{}{ED}{at}", labels.join("|"))));
            }
            if kind == "plan" {
                let h = fields["hand"]["cut_height"].as_f64().or(info["cut_height"].as_f64()).unwrap_or(1.2);
                rows.push((tr("Cut height"), format!("{ED}edit{ED}{owner}:cut_height{ED}{} m", num_text(h))));
            }
            let hand: Vec<(&str, &str)> = DRIVEN.iter().filter(|(f, _)| fields["hand"].get(*f).is_some()).copied().collect();
            let set_here = if hand.is_empty() {
                tr("All from the template")
            } else {
                hand.iter().map(|(_, l)| tr(l)).collect::<Vec<_>>().join(", ")
            };
            rows.push((tr("Set here"), set_here));
            for (f, label) in &hand {
                rows.push((tr("Follow {field}").replace("{field}", &tr(label)), press(&format!("follow.{f}"))));
            }
            if hand.len() > 1 {
                rows.push((tr("Follow all"), press("follow.*")));
            }
            if !hand.is_empty() {
                rows.push((tr("Update template from this view"), press("template_update")));
            }
            rows.push((tr("Stop following"), press("template_stop")));
        }
        (None, _) if !id.is_empty() => {
            rows.push((tr("Template"), tr("Not in this model")));
            rows.push((tr("Stop following"), press("template_stop")));
        }
        _ => {
            if opts.len() > 1 {
                let labels: Vec<String> = opts.iter().map(|(_, l)| clean(l)).collect();
                rows.push((tr("Template"), format!("{ED}pick{ED}{owner}:template{ED}{}{ED}0", labels.join("|"))));
            }
            rows.push((tr("Save as template"), press("template_new")));
        }
    }
    (tr("View template"), rows)
}

/// A frame's template edits: the template it follows, what it shows, the
/// plan's cut and the Follow buttons, as workspace actions.
fn template_edit(doc: &Snapshot, owner: &str, fields: &J, field: &str, raw: &str) -> Option<Option<String>> {
    let act = |verb: &str, v: J| Some(Some(format!("{verb}{SEP}{owner}{SEP}{v}")));
    match field {
        "template" => {
            let key = choices(doc, "templates").get(raw.parse::<usize>().ok()?)?.0.clone();
            if key.is_empty() {
                return act("follow", json!({"template": ""}));
            }
            if let Some(id) = key.strip_prefix("model:") {
                if fields["template"].as_str() == Some(id) {
                    return Some(None);
                }
                return act("follow", json!({"template": id}));
            }
            act("follow", json!({"item": key}))
        }
        "target" => {
            let kind = followed(doc, fields)?.1["kind"].as_str().unwrap_or("3d").to_owned();
            let key = targets_for(doc, &kind).get(raw.parse::<usize>().ok()?)?.0.clone();
            if same_target(&key, &target_key(&fields["target"])) {
                return Some(None);
            }
            act("follow", json!({"target": serde_json::from_str::<J>(&key).ok()?}))
        }
        "cut_height" => act("hand", json!({"field": "cut_height", "value": parse_num(raw)?})),
        "template_stop" => act("follow", json!({"template": ""})),
        "template_update" => Some(Some(format!("template_update{SEP}{owner}"))),
        "template_new" => Some(Some(format!("template_new{SEP}{owner}"))),
        f => act("follow", json!({"field": f.strip_prefix("follow.")?})),
    }
}
const PAPERS: &[(&str, &str)] = &[("A4", "A4"), ("A3", "A3"), ("A2", "A2"), ("A1", "A1"), ("A0", "A0")];

fn catalogue(kind: &str) -> &'static [Row] {
    match kind {
        "frame" => &[("view_key", "View", F::Choices("views")), ("scale_n", "Scale", F::Scale),
            ("style", "Style", F::Choices("styles")), ("w_mm", "Width", F::Num("mm")),
            ("h_mm", "Height", F::Num("mm")), ("rot_deg", "Rotation", F::Num("°")),
            ("perspective", "Perspective", F::Check), ("show_title", "View title", F::Check),
            ("paper_bg", "Paper background", F::Check), ("hidden_lines", "Hidden lines", F::Check),
            ("profiles", "Profiles", F::Check), ("plan_symbols", "Plan symbols", F::Pick(PLAN_SYMBOLS)), ("border", "Border", F::Check),
            ("locked", "Locked", F::Check), ("refresh", "Redraw now", F::Button)],
        "text" => &[("text", "Text", F::Multi), ("size_pt", "Size", F::Num("pt")), ("bold", "Bold", F::Check),
            ("italic", "Italic", F::Check), ("underline", "Underline", F::Check),
            ("align", "Alignment", F::Pick(ALIGN)), ("color", "Colour", F::Color), ("w_mm", "Width", F::Num("mm")),
            ("locked", "Locked", F::Check), ("font", "Font…", F::Button)],
        "titleblock" => &[("w_mm", "Width", F::Num("mm")), ("h_mm", "Height", F::Num("mm")),
            ("columns", "Columns", F::Int), ("locked", "Locked", F::Check)],
        "image" => &[("path", "File", F::Text), ("opacity", "Opacity", F::Num("")),
            ("shape", "Shape", F::Pick(&[("rect", "Rectangle"), ("rounded", "Rounded"), ("ellipse", "Ellipse")])),
            ("fit", "Fit", F::Pick(&[("stretch", "Stretch"), ("cover", "Cover"), ("contain", "Contain")])),
            ("border", "Border", F::Check), ("w_mm", "Width", F::Num("mm")), ("h_mm", "Height", F::Num("mm")),
            ("locked", "Locked", F::Check)],
        "scalebar" => &[("scale_n", "Scale", F::Scale), ("segments", "Segments", F::Int), ("locked", "Locked", F::Check)],
        "north" => &[("size_mm", "Size", F::Num("mm")), ("angle_deg", "Angle", F::Num("°")), ("locked", "Locked", F::Check)],
        "legend" => &[("title", "Title", F::Text), ("w_mm", "Width", F::Num("mm")), ("locked", "Locked", F::Check)],
        "shape" => &[("stroke_mm", "Pen", F::Num("mm")), ("color", "Colour", F::Color), ("fill", "Fill", F::Check),
            ("fill_color", "Fill colour", F::Color), ("radius_mm", "Corner radius", F::Num("mm")),
            ("sides", "Sides", F::Int), ("w_mm", "Width", F::Num("mm")), ("h_mm", "Height", F::Num("mm")),
            ("locked", "Locked", F::Check)],
        "dimension" => &[("text", "Override text", F::Text), ("text_mm", "Text height", F::Num("mm")),
            ("decimals", "Decimals", F::Int), ("units", "Units", F::Pick(UNITS)), ("show_unit", "Show unit", F::Check),
            ("ends", "Ends", F::Pick(ENDS)),
            ("text_pos", "Text position", F::Pick(&[("above", "Above"), ("below", "Below"), ("centered", "On the line"),
                ("aside", "Beside"), ("aside_below", "Beside, below")])),
            ("text_align", "Text direction", F::Pick(&[("aligned", "Along the line"), ("horizontal", "Horizontal")])),
            ("sep_mm", "Line offset", F::Num("mm")), ("offset_mm", "Text gap", F::Num("mm")),
            ("scale_n", "Scale", F::Scale), ("color", "Colour", F::Color), ("locked", "Locked", F::Check)],
        "angular" => &[("text", "Override text", F::Text), ("text_mm", "Text height", F::Num("mm")),
            ("decimals", "Decimals", F::Int), ("ends", "Ends", F::Pick(ENDS)), ("radius_mm", "Arc radius", F::Num("mm")),
            ("offset_mm", "Text gap", F::Num("mm")), ("color", "Colour", F::Color), ("locked", "Locked", F::Check)],
        "radial" => &[("kind", "Measures", F::Pick(&[("radius", "Radius"), ("diameter", "Diameter")])),
            ("text", "Override text", F::Text), ("text_mm", "Text height", F::Num("mm")),
            ("decimals", "Decimals", F::Int), ("units", "Units", F::Pick(UNITS)), ("ends", "Ends", F::Pick(ENDS)),
            ("placement", "Text placement", F::Pick(&[("auto", "Automatic"), ("in", "Inside"), ("out", "Outside")])),
            ("centre_mark", "Centre mark", F::Check), ("radius_mm", "Radius", F::Num("mm")),
            ("angle_deg", "Angle", F::Num("°")), ("scale_n", "Scale", F::Scale), ("color", "Colour", F::Color),
            ("locked", "Locked", F::Check)],
        "label" => &[("text", "Text", F::Multi), ("size_pt", "Size", F::Num("pt")), ("w_mm", "Width", F::Num("mm")),
            ("bold", "Bold", F::Check), ("italic", "Italic", F::Check), ("arrow", "Arrow", F::Check),
            ("dot", "Dot", F::Check), ("color", "Colour", F::Color), ("bg_color", "Background", F::Color),
            ("locked", "Locked", F::Check)],
        "level" => &[("text", "Text ({z} = level)", F::Text), ("z_m", "Level", F::Num("m")),
            ("symbol", "Symbol", F::Pick(&[("triangle", "Section"), ("circle", "Plan")])),
            ("mirror", "Text to the left", F::Check), ("size_mm", "Text height", F::Num("mm")),
            ("line_mm", "Line", F::Num("mm")), ("decimals", "Decimals", F::Int), ("color", "Colour", F::Color),
            ("locked", "Locked", F::Check)],
        "callout" => &[("number", "Number", F::Text), ("sheet", "Sheet", F::Text),
            ("shape", "Shape", F::Pick(&[("rect", "Rectangle"), ("circle", "Circle")])),
            ("size_mm", "Bubble text", F::Num("mm")), ("w_mm", "Width", F::Num("mm")), ("h_mm", "Height", F::Num("mm")),
            ("color", "Colour", F::Color), ("locked", "Locked", F::Check)],
        "schedule" => &[("show_title", "Title", F::Check), ("size_mm", "Text height", F::Num("mm")),
            ("w_mm", "Width", F::Num("mm")), ("h_mm", "Height", F::Num("mm")), ("color", "Colour", F::Color),
            ("locked", "Locked", F::Check)],
        "profile" => &[("title", "Title", F::Text), ("scale_n", "Scale 1:N (0 fits)", F::Num("")),
            ("exag", "Exaggeration (0 fits)", F::Num("×")), ("grid", "Grid", F::Check), ("fill", "Fill", F::Check),
            ("text_mm", "Text height", F::Num("mm")), ("w_mm", "Width", F::Num("mm")), ("h_mm", "Height", F::Num("mm")),
            ("locked", "Locked", F::Check)],
        _ => &[],
    }
}

const SHEET: &[Row] = &[("number", "Number", F::Text), ("name", "Title", F::Text), ("paper", "Paper", F::Pick(PAPERS)),
    ("landscape", "Landscape", F::Check), ("margin_mm", "Margin", F::Num("mm")),
    ("border", "Sheet border", F::Check), ("border_mm", "Border pen", F::Num("mm"))];

/// The sheet record's actions (docs/documentation.md §1.1, §6): issue,
/// start the next revision, show an issued revision on the paper.
const RECORD: &[Row] = &[("issue", "Issue", F::Button), ("rev_start", "Start", F::Button),
    ("compare", "Show", F::Button), ("set_update", "Update set", F::Button)];

/// A revision's date as the record keeps it (ISO), shown as it is.
fn rev_line(r: &J) -> String {
    let date = r["date"].as_str().unwrap_or("");
    let purpose = clean(r["purpose"].as_str().unwrap_or(""));
    if r["issue"].as_str().unwrap_or("").is_empty() {
        return crate::ui::tr("In progress");
    }
    if purpose.is_empty() { date.to_string() } else { format!("{date} · {purpose}") }
}

/// The Record and Revisions sections of the sheet (nothing selected).
fn record_sections(doc: &Snapshot) -> Vec<(String, Vec<(String, String)>)> {
    let tr = crate::ui::tr;
    let rec = &doc.choices["record"];
    let f = &doc.fields;
    let mut status = rec["word"].as_str().map(tr).unwrap_or_default();
    if rec["missing"].as_bool() == Some(true) {
        status = tr("Issued drawing missing");
    }
    if let Some(shown) = rec["compare"].as_str().filter(|r| !r.is_empty()) {
        status = tr("Showing {rev} as issued").replace("{rev}", shown);
    }
    let lost = rec["lost"].as_u64().unwrap_or(0);
    if lost > 0 {
        status = format!("{status} · {}", tr("Lost {n}").replace("{n}", &lost.to_string()));
    }
    let in_set = f["set"].as_str().is_some_and(|s| !s.is_empty());
    let set = match rec["set_name"].as_str().filter(|s| !s.is_empty()) {
        Some(name) => clean(name),
        None if in_set => clean(f["set"].as_str().unwrap_or("")),
        None => tr("Not in a set"),
    };
    let made = match (&f["made_by"], rec["made"].as_str().filter(|m| !m.is_empty())) {
        (J::Object(_), Some(words)) => clean(words),
        (J::Object(m), None) => format!("{} · {}", clean(m.get("rule").and_then(J::as_str).unwrap_or("")),
                                        clean(m.get("object").and_then(J::as_str).unwrap_or(""))),
        _ => tr("By hand"),
    };
    let mut record = vec![(tr("Status"), status), (tr("Set"), set), (tr("Made by"), made)];
    if in_set {
        // Run its set's recipe again: new pages, views and their dimensions
        // restated, hand work kept (G1).
        record.push((tr("Update set"), format!("{ED}button{ED}sheet:set_update")));
    }
    let mut revs: Vec<(String, String)> = f["revisions"].as_array().into_iter().flatten()
        .map(|r| (clean(r["rev"].as_str().unwrap_or("")), rev_line(r))).collect();
    if revs.is_empty() {
        revs.push((String::new(), tr("Not issued yet")));
    }
    let state = rec["state"].as_str().unwrap_or("never");
    let next = rec["next"].as_str().unwrap_or("P01");
    let rev = rec["rev"].as_str().unwrap_or("");
    let label = |key: &str| -> String {
        match key {
            "issue" => tr(if state == "open" { "Issue {rev}…" } else { "Issue {rev}…" })
                .replace("{rev}", if state == "open" { rev } else { next }),
            "rev_start" => tr("Start {rev}").replace("{rev}", next),
            _ => {
                let shown = rec["compare"].as_str().unwrap_or("");
                if shown.is_empty() {
                    tr("Show {rev}").replace("{rev}", rec["last_issued"].as_str().unwrap_or(""))
                } else {
                    tr("Show now")
                }
            }
        }
    };
    for (key, _, _) in RECORD {
        let offered = match *key {
            // An issued sheet starts its next revision before it changes.
            "issue" => state != "issued",
            "rev_start" => state == "issued",
            // Update set is the Record's own row, not a revision action.
            "set_update" => false,
            _ => state == "open" && rec["last_issued"].as_str().is_some_and(|r| !r.is_empty()),
        };
        if offered {
            revs.push((label(key), format!("{ED}button{ED}sheet:{key}")));
        }
    }
    vec![(tr("Record"), record), (tr("Revisions"), revs)]
}

pub(crate) fn title_of(kind: &str) -> &'static str {
    match kind {
        "frame" => "Model view",
        "text" => "Text",
        "titleblock" => "Title block",
        "image" => "Image",
        "scalebar" => "Scale bar",
        "north" => "North arrow",
        "legend" => "Legend",
        "shape" => "Shape",
        "dimension" => "Dimension",
        "angular" => "Angular dimension",
        "radial" => "Radius dimension",
        "label" => "Label",
        "level" => "Level",
        "callout" => "Detail callout",
        "profile" => "Terrain profile",
        "schedule" => "Schedule",
        _ => "Item",
    }
}

/// A number the way the field shows it: up to four decimals, no trailing zeros.
fn num_text(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// built_core.composition.format_scale.
pub fn format_scale(n: f64) -> String {
    if !(n > 0.0) {
        return String::new();
    }
    if n < 1.0 { format!("{}:1", num_text(1.0 / n)) } else { format!("1:{}", num_text(n)) }
}

/// built_core.composition.parse_scale: ``1:50`` → 50, ``10:1`` → 0.1, ``50`` → 50.
pub fn parse_scale(text: &str) -> Option<f64> {
    let s = text.trim().replace(',', ".");
    if let Some((a, b)) = s.split_once(':') {
        let (a, b) = (a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?);
        return (a > 0.0 && b > 0.0).then_some(b / a);
    }
    s.parse::<f64>().ok().filter(|n| *n > 0.0)
}

/// The first number typed («123,5 mm» → 123.5).
fn parse_num(text: &str) -> Option<f64> {
    let t = text.replace(',', ".");
    let start = t.find(|c: char| c.is_ascii_digit() || c == '-' || c == '+' || c == '.')?;
    let rest = &t[start..];
    let end = rest.char_indices().skip(1).find(|(_, c)| !(c.is_ascii_digit() || *c == '.')).map_or(rest.len(), |(i, _)| i);
    rest[..end].parse().ok()
}

fn clean(s: &str) -> String {
    s.replace([ED, SEP, '|'], " ")
}

fn choices<'a>(doc: &'a Snapshot, name: &str) -> Vec<(String, String)> {
    doc.choices[name].as_array().map(|a| a.iter().filter_map(|p| {
        Some((p[0].as_str()?.to_string(), p[1].as_str().unwrap_or("").to_string()))
    }).collect()).unwrap_or_default()
}

fn row(doc: &Snapshot, owner: &str, fields: &J, (name, label, kind): &Row) -> Option<(String, String)> {
    let fid = format!("{owner}:{name}");
    let v = &fields[*name];
    let text = |v: &J| match v {
        J::String(s) => clean(s),
        J::Number(n) => num_text(n.as_f64().unwrap_or(0.0)),
        _ => String::new(),
    };
    Some((crate::ui::tr(label), match kind {
        F::Num(unit) => {
            let t = if *name == "sep_mm" {
                v.as_f64().map(|n| format!("{n:.1}")).unwrap_or_else(|| text(v))
            } else { text(v) };
            format!("{ED}edit{ED}{fid}{ED}{}", if unit.is_empty() { t } else { format!("{t} {unit}") })
        }
        F::Color => format!("{ED}color{ED}{fid}{ED}{}", text(v)),
        F::Int | F::Text => format!("{ED}edit{ED}{fid}{ED}{}", text(v)),
        F::Scale => format!("{ED}edit{ED}{fid}{ED}{}", format_scale(v.as_f64().unwrap_or(100.0))),
        F::Multi => format!("{ED}text{ED}{fid}{ED}{}", v.as_str().unwrap_or("").replace([ED, SEP], " ")),
        F::Check => format!("{ED}check{ED}{fid}{ED}{}", u8::from(v.as_bool().unwrap_or(false))),
        F::Pick(opts) => {
            let at = opts.iter().position(|(k, _)| Some(*k) == v.as_str()).unwrap_or(0);
            let labels: Vec<_> = opts.iter().map(|(_, label)| crate::ui::tr(label)).collect();
            format!("{ED}pick{ED}{fid}{ED}{}{ED}{at}", labels.join("|"))
        }
        F::Choices(list) => {
            let opts = choices(doc, list);
            if opts.is_empty() {
                return None;
            }
            let at = opts.iter().position(|(k, _)| Some(k.as_str()) == v.as_str()).unwrap_or(0);
            let labels: Vec<String> = opts.iter().map(|(_, l)| clean(l)).collect();
            format!("{ED}pick{ED}{fid}{ED}{}{ED}{at}", labels.join("|"))
        }
        F::Button => format!("{ED}button{ED}{fid}"),
    }))
}

/// The dock's title and rows for the current selection.
pub fn sections(doc: &Snapshot, selection: &[u64]) -> (String, Vec<(String, Vec<(String, String)>)>) {
    let items: Vec<&Item> = selection.iter().filter_map(|k| doc.items.iter().find(|i| i.key == *k)).collect();
    match items.as_slice() {
        [] => {
            let rows = SHEET.iter().filter_map(|r| row(doc, "sheet", &doc.fields, r)).collect();
            let mut sections = vec![(String::new(), rows)];
            if doc.choices["record"].is_object() {
                sections.extend(record_sections(doc));
            }
            (crate::ui::tr("Sheet"), sections)
        }
        [item] => {
            let fields = &item.data["fields"];
            let owner = item.key.to_string();
            // A view following a plan, section or elevation template shows
            // its target: its own View choice does not apply.
            let targeted = item.kind == "frame"
                && followed(doc, fields).is_some_and(|(_, info)| info["kind"].as_str().is_some_and(|k| k != "3d"));
            let mut rows: Vec<(String, String)> = catalogue(&item.kind).iter()
                .filter(|r| !(targeted && r.0 == "view_key"))
                .filter_map(|r| row(doc, &owner, fields, r)).collect();
            // Made by its sheet set (G1): Update makes it again; what is
            // moved by hand stays where it was put.
            if fields["gen"].as_object().is_some_and(|g| !g.is_empty()) {
                rows.insert(0, (crate::ui::tr("Made by"), crate::ui::tr("Its sheet set · Update makes it again, keeping what you move")));
            }
            if item.kind == "frame" {
                return (crate::ui::tr(title_of(&item.kind)), vec![(String::new(), rows), template_section(doc, &owner, fields)]);
            }
            if item.kind == "schedule" {
                let mut sections = vec![schedule_section(&owner, item)];
                sections.push((crate::ui::tr("On the sheet"), rows));
                return (crate::ui::tr(title_of(&item.kind)), sections);
            }
            if item.kind == "titleblock" {
                // The rows of the block: each value typed in place.
                let mut cells: Vec<(String, String)> = Vec::new();
                for (i, cell) in fields["campos"].as_array().into_iter().flatten().enumerate() {
                    let label = clean(cell[0].as_str().unwrap_or(""));
                    let value = clean(cell[1].as_str().unwrap_or(""));
                    cells.push((if label.is_empty() { format!("Row {}", i + 1) } else { label },
                                format!("{ED}edit{ED}{owner}:campos.{i}{ED}{value}")));
                }
                cells.append(&mut rows);
                rows = cells;
            }
            (crate::ui::tr(title_of(&item.kind)), vec![(String::new(), rows)])
        }
        many => {
            let all_locked = many.iter().all(|i| i.locked);
            let ids: Vec<String> = many.iter().map(|i| i.key.to_string()).collect();
            let rows = vec![("Locked".to_string(), format!("{ED}check{ED}{}:locked{ED}{}", ids.join(","), u8::from(all_locked)))];
            (format!("{} items", many.len()), vec![(String::new(), rows)])
        }
    }
}

/// A placed schedule: what it lists and its state, its options (linked
/// files, owner Q4: per schedule), what to do when it does not fit.
fn schedule_section(owner: &str, item: &Item) -> (String, Vec<(String, String)>) {
    let tr = crate::ui::tr;
    let s = &item.data["schedule"];
    let f = &item.data["fields"];
    let name = clean(f["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("Schedule"));
    let rows = s["rows"].as_u64().unwrap_or(0) as usize;
    let more = s["more"].as_u64().unwrap_or(0) as usize;
    let status = match s["status"].as_str().unwrap_or("") {
        "pending" => tr("Updating…"),
        "issued" => tr("As issued"),
        "changed" => tr("Changed since its issue"),
        "problem" => clean(s["problem"].as_str().unwrap_or("")),
        _ => tr("Up to date"),
    };
    let listed = if f["schedule"].as_str().unwrap_or("").is_empty() {
        tr("A fixed table")
    } else {
        format!("{} · {}", status, built_types::words::counted(rows, "row"))
    };
    let mut out = vec![(tr("Schedule"), name), (tr("Status"), listed)];
    let part = s["part"].as_i64().unwrap_or(1);
    if part > 1 || more > 0 {
        let text = if more > 0 {
            tr("Part {n} · {m} more lines do not fit").replace("{n}", &part.to_string()).replace("{m}", &more.to_string())
        } else {
            tr("Part {n}").replace("{n}", &part.to_string())
        };
        out.push((tr("Frame"), text));
    }
    if let Some(linked) = s["linked"].as_bool() {
        out.push((tr("Linked files"), format!("{ED}check{ED}{owner}:linked{ED}{}", u8::from(linked))));
        if linked {
            out.push((tr("Source column"), format!("{ED}check{ED}{owner}:source{ED}{}", u8::from(s["source"].as_bool().unwrap_or(true)))));
        }
    }
    if more > 0 {
        out.push((tr("Continue on another frame"), format!("{ED}button{ED}{owner}:sched_continue")));
    }
    if !f["schedule"].as_str().unwrap_or("").is_empty() {
        out.push((tr("Update now"), format!("{ED}button{ED}{owner}:sched_refresh")));
        out.push((tr("Show in Library"), format!("{ED}button{ED}{owner}:sched_library")));
        out.push((tr("Values"), tr("Double-click to edit")));
    }
    (String::new(), out)
}

fn kind_of<'a>(doc: &'a Snapshot, owner: &str) -> Option<(&'a str, &'a J)> {
    if owner == "sheet" {
        return Some(("sheet", &doc.fields));
    }
    let key: u64 = owner.parse().ok()?;
    doc.items.iter().find(|i| i.key == key).map(|i| (i.kind.as_str(), &i.data["fields"]))
}

/// An edit of the dock's row ``fid`` (``owner:field``) with the raw text
/// or index the row gives, as the action that changes the document.
pub fn edit(doc: &Snapshot, fid: &str, raw: &str) -> Option<String> {
    let (owner, field) = fid.split_once(':')?;
    // Several items at once (the Locked switch of a multiple selection).
    if owner.contains(',') {
        let on = raw == "1";
        let parts: Vec<String> = owner.split(',').map(|k| format!("{k}{SEP}{}", json!({field: on}))).collect();
        return Some(format!("set_many{SEP}{}", parts.join(&SEP.to_string())));
    }
    let (kind, fields) = kind_of(doc, owner)?;
    if let Some(i) = field.strip_prefix("campos.") {
        let i: usize = i.parse().ok()?;
        let mut rows = fields["campos"].as_array()?.clone();
        let cell = rows.get_mut(i)?.as_array_mut()?;
        if cell.len() < 2 {
            return None;
        }
        cell[1] = J::String(raw.to_string());
        return Some(format!("set{SEP}{owner}{SEP}{}", json!({"campos": rows})));
    }
    if kind == "schedule" {
        match field {
            // The schedule's own options: they change the Library item.
            "linked" | "source" => return Some(format!("schedopt{SEP}{owner}{SEP}{field}{SEP}{}", u8::from(raw == "1"))),
            "sched_continue" | "sched_refresh" | "sched_library" => return Some(format!("{field}{SEP}{owner}")),
            _ => {}
        }
    }
    if kind == "frame"
        && (matches!(field, "template" | "target" | "cut_height" | "template_stop" | "template_update" | "template_new")
            || field.starts_with("follow."))
    {
        return template_edit(doc, owner, fields, field, raw)?;
    }
    let table = if kind == "sheet" { SHEET } else { catalogue(kind) };
    let (_, _, f) = table.iter().chain(if kind == "sheet" { RECORD } else { &[] }).find(|(n, _, _)| *n == field)?;
    let value = match f {
        F::Num(_) => json!(parse_num(raw)?),
        F::Int => json!(parse_num(raw)?.round() as i64),
        F::Text | F::Multi => json!(raw),
        F::Color => {
            let t = raw.trim();
            let ok = t.is_empty() || (t.starts_with('#') && t.len() == 7 && t[1..].chars().all(|c| c.is_ascii_hexdigit()));
            if !ok {
                return None;
            }
            json!(t)
        }
        F::Scale => json!(parse_scale(raw)?),
        F::Check => json!(raw == "1"),
        F::Pick(opts) => json!(opts.get(raw.parse::<usize>().ok()?)?.0),
        F::Choices(list) => json!(choices(doc, list).get(raw.parse::<usize>().ok()?)?.0),
        F::Button => return Some(format!("{field}{SEP}{owner}")),
    };
    if fields[field] == value {
        return None;
    }
    let mut changes = Map::new();
    changes.insert(field.to_string(), value);
    // A value changed on a view that follows a template is held by hand
    // until it follows again (docs/documentation.md §1.2).
    if kind == "frame" && followed(doc, fields).is_some() && DRIVEN.iter().any(|(f, _)| *f == field) {
        let mut hand = fields["hand"].as_object().cloned().unwrap_or_default();
        hand.insert(field.to_string(), changes[field].clone());
        changes.insert("hand".into(), J::Object(hand));
    }
    if kind == "frame" && field == "view_key" {
        // A new source is a new camera: the in-place view edits belonged
        // to the old one (the composer's rule).
        for k in ["cam_target", "cam_yaw", "cam_pitch", "cam_distance"] {
            changes.insert(k.into(), J::Null);
        }
    }
    let changes = J::Object(changes);
    Some(if kind == "sheet" { format!("sheet{SEP}{changes}") } else { format!("set{SEP}{owner}{SEP}{changes}") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_placed_schedule_shows_its_state_and_its_options_change_the_schedule() {
        let d = Snapshot::parse(r#"{"key":7,"size":[420,297],"margin":10,"border":{"on":false},"guides":{"v":[],"h":[]},
            "fields":{},"choices":{},
            "items":[{"key":5,"kind":"schedule","rect":[200,20,100,40],"locked":false,"hidden":false,"editable":true,
                      "fields":{"name":"Door schedule","schedule":"door-schedule","show_title":true,"size_mm":2.0,"w_mm":100.0},
                      "schedule":{"status":"changed","more":3,"part":1,"rows":12,"linked":true,"source":true}}]}"#).unwrap();
        let (title, sections) = sections(&d, &[5]);
        assert_eq!(title, "Schedule");
        let rows = &sections[0].1;
        let get = |label: &str| rows.iter().find(|r| r.0 == label).map(|r| r.1.clone());
        assert_eq!(get("Schedule").unwrap(), "Door schedule");
        assert!(get("Status").unwrap().starts_with("Changed since its issue"));
        assert!(get("Frame").unwrap().contains("3 more lines"));
        assert!(get("Linked files").unwrap().ends_with("5:linked\u{1d}1"));
        assert!(get("Continue on another frame").is_some());
        assert_eq!(edit(&d, "5:linked", "0").unwrap(), format!("schedopt{SEP}5{SEP}linked{SEP}0"));
        assert_eq!(edit(&d, "5:sched_continue", "").unwrap(), format!("sched_continue{SEP}5"));
        // Its look is the item's own: one step on the sheet.
        assert!(edit(&d, "5:size_mm", "2.5 mm").unwrap().starts_with(&format!("set{SEP}5{SEP}")));
    }

    fn doc() -> Snapshot {
        Snapshot::parse(r#"{"key":7,"size":[420,297],"margin":10,"border":{"on":false},"guides":{"v":[],"h":[]},
            "fields":{"name":"Plans","paper":"A3","landscape":true,"margin_mm":10.0},
            "choices":{"views":[["__current__","Current view"],["std:top","Top (plan)"],["scene:Iso","Scene: Iso"]],
                       "styles":[["sombreado","Model style"],["vectorial","Vector"]]},
            "items":[{"key":1,"kind":"frame","rect":[20,20,190,150],"locked":false,"hidden":false,"editable":true,
                      "fields":{"view_key":"std:top","scale_n":100.0,"style":"vectorial","w_mm":190.0,"locked":false}},
                     {"key":2,"kind":"titleblock","rect":[0,0,180,33],"locked":false,"hidden":false,"editable":true,
                      "fields":{"campos":[["PROYECTO","A"],["LÁMINA","L-01"]],"w_mm":180.0}}]}"#).unwrap()
    }

    #[test]
    fn the_sheet_when_nothing_is_selected_and_its_edits() {
        let d = doc();
        let (title, secs) = sections(&d, &[]);
        assert_eq!(title, "Sheet");
        assert!(secs[0].1.iter().any(|(l, v)| l == "Paper" && v.ends_with("A4|A3|A2|A1|A0\u{1d}1")));
        assert_eq!(edit(&d, "sheet:paper", "0").unwrap(), "sheet\u{1f}{\"paper\":\"A4\"}");
        assert_eq!(edit(&d, "sheet:name", "Plans"), None);              // unchanged: nothing
        assert_eq!(edit(&d, "sheet:margin_mm", "12,5 mm").unwrap(), "sheet\u{1f}{\"margin_mm\":12.5}");
    }

    #[test]
    fn the_sheet_record_and_its_revision_actions() {
        let page = |state: &str, compare: &str| Snapshot::parse(&format!(r#"{{"key":7,"size":[420,297],"margin":10,
            "border":{{"on":false}},"guides":{{"v":[],"h":[]}},
            "fields":{{"name":"Plans","number":"A-101","made_by":null,
              "revisions":[{{"rev":"P01","issue":"001","date":"2026-12-05","purpose":"For comment"}},
                           {{"rev":"P02","issue":"","date":"","purpose":""}}]}},
            "choices":{{"record":{{"word":"Changed since P01","state":"{state}","rev":"P02","next":"P03",
              "last_issued":"P01","compare":"{compare}","lost":0,"missing":false}}}},"items":[]}}"#)).unwrap();
        let d = page("open", "");
        let (_, secs) = sections(&d, &[]);
        assert!(secs[0].1.iter().any(|(l, v)| l == "Number" && v.ends_with("A-101")));
        let record = &secs[1].1;
        assert!(record.contains(&("Made by".into(), "By hand".into())));
        assert!(record.contains(&("Set".into(), "Not in a set".into())));
        let revs = &secs[2].1;
        assert!(revs.contains(&("P01".into(), "2026-12-05 · For comment".into())));
        assert!(revs.contains(&("P02".into(), "In progress".into())));
        let buttons: Vec<&str> = revs.iter().filter(|(_, v)| v.contains("button")).map(|(l, _)| l.as_str()).collect();
        assert_eq!(buttons, ["Issue P02…", "Show P01"]);
        assert_eq!(edit(&d, "sheet:issue", "").unwrap(), "issue\u{1f}sheet");
        // Issued: the next revision starts first; comparing says so.
        let (_, secs) = sections(&page("issued", ""), &[]);
        let buttons: Vec<&str> = secs[2].1.iter().filter(|(_, v)| v.contains("button")).map(|(l, _)| l.as_str()).collect();
        assert_eq!(buttons, ["Start P03"]);
        let (_, secs) = sections(&page("open", "P01"), &[]);
        assert!(secs[1].1.contains(&("Status".into(), "Showing P01 as issued".into())));
        assert_eq!(edit(&d, "sheet:number", "A-102").unwrap(), "sheet\u{1f}{\"number\":\"A-102\"}");
        // A page a sheet set made: the set's name, what made it in words, Update set.
        let made = Snapshot::parse(r#"{"key":7,"size":[420,297],"margin":10,"border":{"on":false},"guides":{"v":[],"h":[]},
            "fields":{"name":"Ground plan","number":"A-101","set":"k1","made_by":{"rule":"plans","object":"storey:L0"},"revisions":[]},
            "choices":{"record":{"word":"Up to date","state":"never","next":"P01","set_name":"Permit set","made":"Plans · Ground","lost":0}},
            "items":[]}"#).unwrap();
        let (_, secs) = sections(&made, &[]);
        let record = &secs[1].1;
        assert!(record.contains(&("Set".into(), "Permit set".into())));
        assert!(record.contains(&("Made by".into(), "Plans · Ground".into())));
        assert!(record.iter().any(|(l, v)| l == "Update set" && v.ends_with("sheet:set_update")));
        assert_eq!(edit(&made, "sheet:set_update", "").unwrap(), "set_update\u{1f}sheet");
        let buttons: Vec<&str> = secs[2].1.iter().filter(|(_, v)| v.contains("button")).map(|(l, _)| l.as_str()).collect();
        assert_eq!(buttons, ["Issue P01…"]);
    }

    #[test]
    fn a_frame_s_fields_scale_and_source() {
        let d = doc();
        let (title, secs) = sections(&d, &[1]);
        assert_eq!(title, "Model view");
        let scale = &secs[0].1.iter().find(|(l, _)| l == "Scale").unwrap().1;
        assert!(scale.ends_with("1:100"));
        assert_eq!(edit(&d, "1:scale_n", "1:50").unwrap(), "set\u{1f}1\u{1f}{\"scale_n\":50.0}");
        assert_eq!(edit(&d, "1:scale_n", "10:1").unwrap(), "set\u{1f}1\u{1f}{\"scale_n\":0.1}");
        let src = edit(&d, "1:view_key", "2").unwrap();
        assert!(src.contains("\"view_key\":\"scene:Iso\"") && src.contains("\"cam_yaw\":null"), "{src}");
        assert_eq!(edit(&d, "1:refresh", "").unwrap(), "refresh\u{1f}1");
        assert_eq!(edit(&d, "1:w_mm", "abc"), None);
    }

    fn templated(fields: &str) -> Snapshot {
        Snapshot::parse(&format!(r#"{{"key":7,"size":[420,297],"margin":10,"border":{{"on":false}},"guides":{{"v":[],"h":[]}},
            "fields":{{"name":"Plans"}},
            "choices":{{"views":[["__current__","Current view"],["std:top","Top (plan)"]],
                       "styles":[["sombreado","Model style"],["vectorial","Vector"]],
                       "templates":[["","None"],["model:p1","Plan 1:100"],["saved:scenes:x:mine","Elevation · My library"]],
                       "template_info":{{"p1":{{"name":"Plan 1:100","kind":"plan","cut_height":1.2}}}},
                       "targets":[["{{\"kind\":\"storey\",\"key\":\"L0\"}}","Ground","storey"],
                                  ["{{\"kind\":\"storey\",\"key\":\"L1\"}}","Level 1","storey"],
                                  ["{{\"kind\":\"facade\",\"key\":\"N\"}}","North façade","facade"]]}},
            "items":[{{"key":1,"kind":"frame","rect":[20,20,190,150],"locked":false,"hidden":false,"editable":true,
                      "fields":{fields}}}]}}"#)).unwrap()
    }

    #[test]
    fn a_view_follows_a_template_from_its_inspector() {
        // Not following: pick a template or save this view as one.
        let d = templated(r#"{"view_key":"std:top","scale_n":100.0,"style":"vectorial","template":"","hand":{},"target":{}}"#);
        let (_, secs) = sections(&d, &[1]);
        assert_eq!(secs[1].0, "View template");
        assert!(secs[1].1.iter().any(|(l, v)| l == "Template" && v.ends_with("None|Plan 1:100|Elevation · My library\u{1d}0")));
        assert!(secs[1].1.iter().any(|(l, v)| l == "Save as template" && v.ends_with("1:template_new")));
        assert_eq!(edit(&d, "1:template", "1").unwrap(), "follow\u{1f}1\u{1f}{\"template\":\"p1\"}");
        assert_eq!(edit(&d, "1:template", "2").unwrap(), "follow\u{1f}1\u{1f}{\"item\":\"saved:scenes:x:mine\"}");
        assert_eq!(edit(&d, "1:template_new", "").unwrap(), "template_new\u{1f}1");
        // Following a plan template with its scale set here.
        let d = templated(r#"{"view_key":"std:top","scale_n":50.0,"style":"vectorial","template":"p1",
            "hand":{"scale_n":50.0},"target":{"kind":"storey","key":"L1"}}"#);
        let (_, secs) = sections(&d, &[1]);
        assert!(!secs[0].1.iter().any(|(l, _)| l == "View"), "the target drives the camera");
        let rows = &secs[1].1;
        assert!(rows.iter().any(|(l, v)| l == "Shows" && v.ends_with("Ground|Level 1\u{1d}1")));
        assert!(rows.iter().any(|(l, v)| l == "Cut height" && v.ends_with("1.2 m")));
        assert!(rows.contains(&("Set here".into(), "Scale".into())));
        let buttons: Vec<&str> = rows.iter().filter(|(_, v)| v.contains("button")).map(|(l, _)| l.as_str()).collect();
        assert_eq!(buttons, ["Follow Scale", "Update template from this view", "Stop following"]);
        assert_eq!(edit(&d, "1:follow.scale_n", "").unwrap(), "follow\u{1f}1\u{1f}{\"field\":\"scale_n\"}");
        assert_eq!(edit(&d, "1:target", "0").unwrap(),
                   "follow\u{1f}1\u{1f}{\"target\":{\"key\":\"L0\",\"kind\":\"storey\"}}");
        assert_eq!(edit(&d, "1:target", "1"), None, "already shown");
        assert_eq!(edit(&d, "1:cut_height", "0,9 m").unwrap(), "hand\u{1f}1\u{1f}{\"field\":\"cut_height\",\"value\":0.9}");
        assert_eq!(edit(&d, "1:template_update", "").unwrap(), "template_update\u{1f}1");
        assert_eq!(edit(&d, "1:template_stop", "").unwrap(), "follow\u{1f}1\u{1f}{\"template\":\"\"}");
        // A driven field typed here is held by hand; another field is not.
        let e = edit(&d, "1:plan_symbols", "3").unwrap();
        assert!(e.contains("\"plan_symbols\":\"fine\"") && e.contains("\"hand\":{\"plan_symbols\":\"fine\",\"scale_n\":50.0}"), "{e}");
        assert!(!edit(&d, "1:w_mm", "120").unwrap().contains("hand"));
        // A template the model no longer keeps.
        let d = templated(r#"{"view_key":"std:top","scale_n":50.0,"template":"gone","hand":{},"target":{}}"#);
        let (_, secs) = sections(&d, &[1]);
        assert!(secs[1].1.contains(&("Template".into(), "Not in this model".into())));
    }

    #[test]
    fn an_inherited_colour_is_a_well_and_can_be_set_or_cleared() {
        let doc = doc();
        let fields = json!({"color": ""});
        let (_, wire) = row(&doc, "1", &fields, &("color", "Colour", F::Color)).unwrap();
        assert_eq!(wire, format!("{ED}color{ED}1:color{ED}"));
        let mut doc = doc;
        doc.items[0].kind = "text".into();
        doc.items[0].data["fields"]["color"] = json!("#abcdef");
        assert!(edit(&doc, "1:color", "").unwrap().contains(r#""color":"""#));
    }

    #[test]
    fn title_block_rows_and_several_items() {
        let d = doc();
        let (_, secs) = sections(&d, &[2]);
        assert_eq!(secs[0].1[0].0, "PROYECTO");
        let e = edit(&d, "2:campos.1", "L-02").unwrap();
        assert!(e.contains("[\"LÁMINA\",\"L-02\"]"), "{e}");
        let (title, secs) = sections(&d, &[1, 2]);
        assert_eq!(title, "2 items");
        assert_eq!(edit(&d, &secs[0].1[0].1.split('\u{1d}').nth(2).unwrap().to_string(), "1").unwrap(),
                   "set_many\u{1f}1\u{1f}{\"locked\":true}\u{1f}2\u{1f}{\"locked\":true}");
        assert_eq!(format_scale(0.5), "2:1");
    }
}

/// The fields a kind's look is made of: what Copy style takes and Paste
/// style gives (views/composer.py `STYLE_FIELDS`).
pub fn style_fields(kind: &str) -> &'static [&'static str] {
    match kind {
        "dimension" => &["text_mm", "decimals", "units", "show_unit", "ends", "stroke_mm", "color", "offset_mm",
                         "text_color", "text_bg", "text_bg_opacity"],
        "text" => &["size_pt", "bold", "italic", "underline", "family", "color", "align", "bg_color", "bg_opacity"],
        "shape" => &["stroke_mm", "color", "fill", "fill_color", "radius_mm"],
        "image" => &["opacity", "shape", "radius_mm", "feather_mm", "fit", "border", "border_mm", "border_color"],
        "frame" => &["style", "scale_n", "rot_deg", "show_title", "annotations", "annot_text_mm", "km_marks",
                     "km_step_m", "grid_m", "shadows", "sun_hour", "section_marks", "border", "border_mm",
                     "border_color", "title_style", "title_scale", "title_align", "title_pos", "title_mm",
                     "pen_cut_mm", "pen_profile_mm", "pen_edge_mm", "pen_hatch_mm", "profiles", "hidden_lines",
                     "plan_symbols", "layer_colours", "cut_fill", "cut_fill_color", "cut_fill_by_layer", "cut_hatch_mm"],
        "radial" => &["text_mm", "decimals", "units", "show_unit", "ends", "stroke_mm", "color", "text_color",
                      "offset_mm", "text_bg", "text_bg_opacity", "centre_mark"],
        "angular" => &["text_mm", "decimals", "ends", "stroke_mm", "color", "offset_mm", "text_color", "text_bg",
                       "text_bg_opacity"],
        "label" => &["size_pt", "bold", "italic", "underline", "color", "bg_color", "bg_opacity", "arrow", "stroke_mm"],
        "level" => &["symbol", "text", "units", "decimals", "size_mm", "line_mm", "stroke_mm", "color", "datum_m"],
        "callout" => &["shape", "size_mm", "stroke_mm", "color"],
        "schedule" => &["show_title", "size_mm", "line_mm", "border_mm", "color", "text_color"],
        "titleblock" => &["corner", "radius_mm", "layout", "double_border", "fill_color", "label_color", "text_color",
                          "line_color", "label_mm", "border_mm", "line_mm"],
        _ => &[],
    }
}
