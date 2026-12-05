// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use built_types::completion::{complete, Vocabulary};

#[derive(Default)]
pub struct Editor {
    pub drawer: bool,
    tab: usize,
    hover: Option<String>,
    layout: bool,
    part: String,
    /// A parameter or role being named in the inspector.
    adding: Option<String>,
    adding_role: Option<String>,
    /// CSV rows being pasted into the Types table.
    csv: Option<String>,
    /// The role whose condition is open.
    role: String,
}

fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn text(v: &Value) -> String {
    if v.is_null() {
        String::new()
    } else {
        v.as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| v.to_string())
    }
}
fn op(out: &mut Vec<String>, action: &str, key: &Value, value: Value) {
    send(
        out,
        "template.op",
        json!({"op":action,"key":key,"value":value}),
    );
}

fn field(ui: &mut Ui, title: &str, source: &str, vocab: &Vocabulary) -> Option<String> {
    ui.push_id(title, |ui| edit_cell(ui, Some(title), source, vocab))
        .inner
}

fn edit_cell(ui: &mut Ui, title: Option<&str>, source: &str, vocab: &Vocabulary) -> Option<String> {
    let id = ui.make_persistent_id(("template field", source));
    let mut draft = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| source.into());
    let menu = id.with("suggestions");
    let mut cursor = ui
        .data(|d| d.get_temp::<(egui::Rect, usize)>(menu))
        .filter(|(rect, _)| ui.input(|i| i.pointer.hover_pos().is_some_and(|p| rect.contains(p))))
        .map(|(_, offset)| offset);
    let mut commit = false;
    let mut draw = |ui: &mut Ui| {
        let r = kit::field(&mut draft)
            .id(id)
            .desired_width(ui.available_width())
            .show(ui);
        if r.response.has_focus() && draft.starts_with('=') {
            cursor = r.cursor_range.map(|c| {
                draft
                    .char_indices()
                    .nth(c.primary.ccursor.index)
                    .map_or(draft.len(), |(i, _)| i)
            });
        }
        commit = r.response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    };
    if let Some(title) = title {
        kit::property_control(ui, title, draw);
    } else {
        draw(ui);
    }
    if let Some(cursor) = cursor {
        let menu_rect = ui
            .horizontal_wrapped(|ui| {
                for suggestion in complete(&draft, cursor, vocab).into_iter().take(6) {
                    if kit::chip_button(ui, &suggestion.label) {
                        draft.replace_range(suggestion.replace, &suggestion.insert);
                        ui.memory_mut(|m| m.request_focus(id));
                    }
                }
            })
            .response
            .rect;
        ui.data_mut(|d| d.insert_temp(menu, (menu_rect, cursor)));
    }
    if draft != source {
        ui.data_mut(|d| d.insert_temp(id, draft.clone()));
        if commit || kit::quiet(ui, "Apply").clicked() {
            return Some(draft);
        }
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    None
}

fn parameters(ui: &mut Ui, data: &Value, out: &mut Vec<String>) {
    let params = rows(&data["params"]);
    let vocab = vocabulary(data);
    if params.is_empty() {
        kit::caption_plain(
            ui,
            "Measure between two faces with Dimension to add a parameter.",
        );
    }
    for p in params {
        let k = &p["key"];
        ui.push_id(label(k), |ui| {
            let formula = p["scope"] == "formula";
            let expression = displayed_value(data, p);
            let name = p["name"].as_str().unwrap_or(label(k));
            let shown = if formula {
                format!("={expression}")
            } else {
                expression
            };
            if let Some(value) = field(ui, name, &shown, &vocab) {
                set_expression(out, data, p, &value);
            }
            if formula {
                for r in rows(&data["results"]) {
                    kit::prop_row(ui, label(&r["type"]), &text(&r["values"][label(k)]));
                }
            } else {
                kit::property_control(ui, "Set by", |ui| {
                    let at = usize::from(p["scope"] != "type");
                    if let Some(i) =
                        kit::segmented(ui, &["Type", "Each copy"], at, ui.available_width())
                    {
                        op(out, "param_scope", k, json!(["type", "copy"][i]));
                    }
                });
            }
        });
    }
}

fn active_cell<'a>(data: &'a Value, p: &Value) -> Option<(&'a Value, &'a str)> {
    if p["scope"] != "type" {
        return None;
    }
    let table = &data["template"]["types"];
    let row = rows(&table["rows"])
        .iter()
        .find(|row| row["id"] == data["activeType"])?;
    let col = rows(&table["columns"]).iter().find(|c| {
        c["drives"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(label(&c["key"]))
            == label(&p["key"])
    })?;
    Some((row, label(&col["key"])))
}

fn displayed_value(data: &Value, p: &Value) -> String {
    active_cell(data, p)
        .and_then(|(r, k)| r["values"].get(k))
        .map_or_else(|| built_types::show(&p["expr"]), built_types::show)
}

fn set_expression(out: &mut Vec<String>, data: &Value, param: &Value, value: &str) {
    if value.starts_with('=') {
        send(
            out,
            "template.op",
            json!({"op":"param_scope","key":param["key"],"value":"formula","expr":value}),
        );
    } else {
        let literal = value
            .parse::<f64>()
            .map_or_else(|_| json!(value), |n| json!(n));
        if let Some((row, col)) = active_cell(data, param) {
            let mut next = row.clone();
            next["values"][col] = literal;
            op(out, "type_row_set", &row["id"], next);
        } else {
            op(out, "param_set", &param["key"], json!({"expr":literal}));
        }
    }
}

fn parameter_table(ui: &mut Ui, data: &Value, out: &mut Vec<String>) {
    let vocab = vocabulary(data);
    egui::ScrollArea::both()
        .max_height(ui.available_height().min(250.))
        .show(ui, |ui| {
            egui::Grid::new("template parameter table")
                .striped(true)
                .show(ui, |ui| {
                    for title in ["Key", "Name", "Kind", "Set by", "Value", "Range", "Group"] {
                        kit::caption_plain(ui, title);
                    }
                    ui.end_row();
                    for p in rows(&data["params"]) {
                        ui.push_id(label(&p["key"]), |ui| {
                            kit::caption_plain(ui, label(&p["key"]))
                        });
                        for key in ["name", "kind", "scope", "expr", "limits", "group"] {
                            ui.push_id((&p["key"].to_string(), key), |ui| {
                                ui.set_width(if key == "expr" { 150. } else { 72. });
                                if key == "kind" {
                                    kit::caption_plain(ui, label(&p[key]));
                                    return;
                                }
                                if key == "scope" {
                                    let old = label(&p["scope"]);
                                    let mut idx = usize::from(old == "copy");
                                    if old == "formula" {
                                        kit::caption_plain(ui, "Formula");
                                    } else {
                                        let before = idx;
                                        kit::choice(ui, "scope", &mut idx, &["Type", "Each copy"]);
                                        if idx != before {
                                            op(
                                                out,
                                                "param_scope",
                                                &p["key"],
                                                json!(["type", "copy"][idx]),
                                            );
                                        }
                                    }
                                    return;
                                }
                                let shown = match key {
                                    "expr" if p["scope"] == "formula" => {
                                        format!("={}", text(&p[key]))
                                    }
                                    "expr" => displayed_value(data, p),
                                    "limits" => text(&p["limits"]["range"]),
                                    _ => text(&p[key]),
                                };
                                if let Some(value) = edit_cell(ui, None, &shown, &vocab) {
                                    if key == "expr" {
                                        set_expression(out, data, p, &value);
                                    } else if key == "limits" {
                                        if let Ok(range) = serde_json::from_str::<[f64; 2]>(&value)
                                        {
                                            let mut limits = p["limits"].clone();
                                            limits["range"] = json!(range);
                                            op(
                                                out,
                                                "param_set",
                                                &p["key"],
                                                json!({"limits":limits}),
                                            );
                                        }
                                    } else {
                                        op(out, "param_set", &p["key"], json!({key:value}));
                                    }
                                }
                            });
                        }
                        ui.end_row();
                    }
                });
        });
}

fn vocabulary(data: &Value) -> Vocabulary {
    Vocabulary {
        parameters: rows(&data["params"])
            .iter()
            .map(|p| text(&p["key"]))
            .collect(),
        dimensions: rows(&data["roles"])
            .iter()
            .flat_map(|r| {
                ["width", "height", "length", "thickness"]
                    .map(|d| format!("{}.{d}", label(&r["key"])))
            })
            .collect(),
        ..Default::default()
    }
}

/// A type as its copy is labelled while its row is hovered: the type's
/// name and what its formulas give ("Workbench 1200 · 7 shelf slats").
pub(crate) fn hover_words(d: &Value, id: &str) -> String {
    let t = &d["template"];
    let name = built_types::Table::from_value(&t["types"])
        .ok()
        .and_then(|table| table.find(id).map(|(_, r)| table.type_name(label(&t["name"]), r)))
        .unwrap_or_else(|| id.to_owned());
    let result = rows(&d["results"]).iter().find(|r| r["type"] == id);
    let mut words = vec![name];
    for p in rows(&d["params"]).iter().filter(|p| p["scope"] == "formula") {
        if let Some(v) = result.and_then(|r| r["values"].get(label(&p["key"]))) {
            words.push(format!("{} {}", built_types::show(v), p["name"].as_str().unwrap_or(label(&p["key"])).to_lowercase()));
        }
    }
    if let Some(why) = result.and_then(|r| r["reason"].as_str()) {
        words.push(why.to_owned());
    }
    words.join(" · ")
}

/// Guides belong to the editing session. Their projected positions follow the camera.
pub fn guides(ctx: &egui::Context, bounds: egui::Rect, data: &Value, out: &mut Vec<String>) {
    let d = &data["selection"]["templateEditor"];
    let painter = ctx
        .layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            "template guides".into(),
        ))
        .with_clip_rect(bounds);
    let mut placed: Vec<egui::Rect> = Vec::new();
    for (i, g) in rows(&data["templateGuides"]).iter().enumerate() {
        let points: Option<Vec<_>> = rows(&g["points"])
            .iter()
            .map(|p| {
                Some(egui::pos2(
                    p.get(0)?.as_f64()? as f32,
                    p.get(1)?.as_f64()? as f32,
                ))
            })
            .collect();
        let Some(points) = points else { continue };
        // A role's label on its first member, or a member no role takes.
        if let (Some(role), [at]) = (g["role"].as_i64(), points.as_slice()) {
            if !bounds.contains(*at) {
                continue;
            }
            let text = label(&g["text"]);
            let tone = usize::try_from(role).map_or(tokens::ERROR, |i| ROLE_TONES[i % ROLE_TONES.len()]);
            let size = painter.layout_no_wrap(text.to_owned(), tokens::meta(), tokens::BRIGHT).size() + egui::vec2(12., 6.);
            // Labels never cover one another: a crowded one steps up.
            let mut rect = egui::Rect::from_min_size(*at + egui::vec2(-size.x / 2., -26.), size);
            while let Some(hit) = placed.iter().find(|r| r.expand(1.).intersects(rect)) {
                rect = rect.translate(egui::vec2(0., hit.min.y - rect.max.y - 3.));
            }
            placed.push(kit::geometry_tag(&painter, rect.min, text, tone));
            continue;
        }
        if let (Some(id), [at]) = (g["hover"].as_str(), points.as_slice()) {
            let text = hover_words(d, id);
            let w = painter.layout_no_wrap(text.clone(), tokens::meta(), tokens::BRIGHT).size().x + 12.;
            kit::geometry_tag(&painter, *at + egui::vec2(-w / 2., -30.), &text, tokens::ACCENT);
            continue;
        }
        if g["plane"] == true && points.len() >= 4 {
            let (quad, ends) = points.split_at(4);
            kit::plane_quad(&painter, quad, tokens::ACCENT);
            // A drag of the plane moves it between the two faces (board A2).
            if let [from, to] = ends {
                if let Some(fraction) = drag_split(ctx, quad, (*from, *to)) {
                    send(out, "template.split", json!(fraction));
                }
            }
            let faces = &data["templateDimension"][3]["faces"];
            let moves = ctx
                .data(|d| d.get_temp::<crate::ui::value_field::DimensionDraft>(crate::ui::value_field::dimension_draft_id()))
                .map_or(0, |d| d.1);
            let text = match moves {
                0 | 1 => format!(
                    "split · {} moves",
                    faces[1 - moves].as_str().unwrap_or("far side").to_lowercase().replace(" face", " side")
                ),
                _ => "split · both sides move".into(),
            };
            let top = quad.iter().copied().min_by(|a, b| a.y.total_cmp(&b.y)).unwrap_or(quad[0]);
            kit::geometry_tag(&painter, top + egui::vec2(6., -22.), &text, tokens::ACCENT);
            continue;
        }
        // The selected part of the copy (board A4): its box in the accent,
        // named, with what shows it.
        if points.len() == 8 && g["selected"] == true {
            for j in 0..8 {
                for bit in [1, 2, 4] {
                    if j & bit == 0 {
                        painter.line_segment([points[j], points[j | bit]], egui::Stroke::new(1.5_f32, tokens::ACCENT));
                    }
                }
            }
            let name = label(&g["name"]);
            let when = rows(&d["template"]["values"]["contents"]).iter()
                .find(|p| p["name"] == g["name"]).map(|p| label(&p["when"])).unwrap_or("");
            let text = if when.is_empty() { name.to_owned() } else { format!("{name} · shown when {when}") };
            let top = points.iter().copied().min_by(|a, b| a.y.total_cmp(&b.y)).unwrap_or(points[0]);
            let w = painter.layout_no_wrap(text.clone(), tokens::meta(), tokens::BRIGHT).size().x + 12.;
            kit::geometry_tag(&painter, top + egui::vec2(-w / 2., -26.), &text, tokens::ACCENT);
            continue;
        }
        if points.len() == 8 {
            for j in 0..8 {
                for bit in [1, 2, 4] {
                    if j & bit == 0 {
                        painter.line_segment(
                            [points[j], points[j | bit]],
                            egui::Stroke::new(1.5_f32, tokens::ERROR),
                        );
                    }
                }
            }
            painter.text(
                points[7],
                egui::Align2::LEFT_BOTTOM,
                format!("{} · {}", label(&g["name"]), label(&g["reason"])),
                tokens::meta(),
                tokens::ERROR,
            );
        } else if let [a, b] = points.as_slice() {
            painter.line_segment([*a, *b], egui::Stroke::new(1.25_f32, tokens::DIM));
            let mid = a.lerp(*b, 0.5);
            if !bounds.contains(mid) {
                continue;
            }
            if let Some(p) = rows(&d["params"]).iter().find(|p| p["key"] == g["key"]) {
                let area = egui::Area::new(egui::Id::new((
                    "template measure",
                    &d["template"]["uid"].as_str(),
                    i,
                )))
                .fixed_pos(mid)
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    let id = ui.make_persistent_id("edit measurement");
                    let mut editing = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
                    if editing {
                        super::kit::drawer_frame().show(ui, |ui| {
                            ui.set_width(150.);
                            if let Some(v) = edit_cell(ui, None, &text(&p["expr"]), &vocabulary(d))
                            {
                                set_expression(out, d, p, &v);
                                editing = false;
                            }
                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                editing = false;
                            }
                        });
                    } else if kit::chip_button(
                        ui,
                        &format!("{} · {} mm", text(&g["name"]), text(&p["expr"])),
                    ) {
                        editing = true;
                    }
                    ui.data_mut(|d| d.insert_temp(id, editing));
                });
                kit::overlay_hit(ctx, area.response.rect);
            }
        }
    }
}

/// The split plane taken by the pointer: where between the faces (`ends`,
/// on screen) it is dragged to, as the fraction of the way from the first.
/// None while it is not being dragged.
fn drag_split(ctx: &egui::Context, quad: &[egui::Pos2], ends: (egui::Pos2, egui::Pos2)) -> Option<f64> {
    let rect = egui::Rect::from_points(quad).expand(4.);
    let axis = ends.1 - ends.0;
    if !rect.is_positive() || axis.length_sq() < 1. {
        return None;
    }
    let mut fraction = None;
    let area = egui::Area::new(egui::Id::new("template split plane"))
        .order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            let (_, resp) = ui.allocate_exact_size(rect.size(), egui::Sense::drag());
            let resp = resp.on_hover_cursor(egui::CursorIcon::Grab);
            if resp.dragged() {
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                if let Some(p) = resp.interact_pointer_pos() {
                    fraction = Some(split_fraction(p, ends));
                }
            }
        });
    kit::overlay_hit(ctx, area.response.rect);
    fraction
}

/// The point `p` projected on the segment between the faces, as a fraction
/// of the way from the first (kept off the faces themselves).
fn split_fraction(p: egui::Pos2, (from, to): (egui::Pos2, egui::Pos2)) -> f64 {
    let axis = to - from;
    let t = (p - from).dot(axis) / axis.length_sq().max(1e-6);
    (f64::from(t).clamp(0.02, 0.98) * 1000.).round() / 1000.
}

/// The tones of an assembly's roles, in the order the inspector lists
/// them (the dot by each role row, its label on the geometry).
pub(crate) const ROLE_TONES: [egui::Color32; 4] = [tokens::ACCENT, tokens::OK, tokens::WARN, tokens::INK_2];

/// Whether the banner asked the inspector to name a new role.
fn add_role_asked() -> egui::Id {
    egui::Id::new("template add role asked")
}

/// Members an assembly's roles leave out, said over the model (board A7):
/// "1 member takes no role: Brace is sloped and no role takes sloped
/// members", with Select it and Add a role….
pub fn no_role_banner(ctx: &egui::Context, bounds: egui::Rect, data: &Value, out: &mut Vec<String>) {
    let d = &data["selection"]["templateEditor"];
    let a = &d["assembly"];
    let uids = rows(&a["unassigned_uids"]);
    if uids.is_empty() {
        return;
    }
    let names: Vec<&str> = rows(&a["unassigned"]).iter().map(label).collect();
    let words: Vec<&str> = rows(&a["unassigned_words"]).iter().map(label).collect();
    let head = format!("{} takes no role", built_types::words::count(uids.len(), "member", "members"));
    let why = match (names.as_slice(), words.as_slice()) {
        ([name], [word]) if !word.is_empty() => format!("{name} is {word} and no role takes {word} members"),
        _ => names.join(", "),
    };
    let id = egui::Id::new("template no role banner");
    let area = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .pivot(egui::Align2::CENTER_BOTTOM)
        // Above the row toasts take at the bottom of the model.
        .fixed_pos(egui::pos2(bounds.center().x, bounds.bottom() - 52.))
        .show(ctx, |ui| {
            kit::drawer_frame().show(ui, |ui| {
                ui.set_max_width((bounds.width() - 40.).clamp(240., 640.));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = tokens::SPACE_S;
                    kit::dot(ui.painter(), ui.cursor().min + egui::vec2(4., tokens::CONTROL_H / 2.), tokens::WARN);
                    ui.add_space(10.);
                    let text = if why.is_empty() { head.clone() } else { format!("{head}: {why}") };
                    ui.add(egui::Label::new(egui::RichText::new(text).font(tokens::body()).color(tokens::INK)).truncate());
                    if kit::chip_button(ui, if uids.len() == 1 { "Select it" } else { "Select them" }) {
                        send(out, "template.select", Value::Array(uids.to_vec()));
                    }
                    if kit::chip_button(ui, "Add a role…") {
                        ctx.data_mut(|m| m.insert_temp(add_role_asked(), true));
                    }
                });
            });
        });
    kit::overlay_hit(ctx, area.response.rect);
}

/// What reads a parameter: the parts whose numbers or Show when name it,
/// the split planes it moves and the IFC properties it fills.
fn readers(t: &Value, key: &str) -> Vec<String> {
    let token = |text: &str| {
        text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|w| w == key)
    };
    let mut out = Vec::new();
    for part in rows(&t["values"]["contents"]) {
        let mut body = part.clone();
        if let Some(o) = body.as_object_mut() {
            o.remove("key");
            o.remove("name");
        }
        if token(&body.to_string()) {
            out.push(part["name"].as_str().unwrap_or(label(&part["key"])).to_owned());
        }
    }
    let planes = rows(&t["values"]["stretch"]).iter().filter(|p| p["param"] == key).count();
    if planes > 0 {
        out.push(if planes == 1 { "the split plane".into() } else { format!("{planes} split planes") });
    }
    for m in rows(&t["values"]["ifc"]["map"]).iter().filter(|m| m["from"] == key) {
        out.push(format!("IFC {}", label(&m["to"])));
    }
    for p in rows(&t["values"]["params"]) {
        if p["key"] != key && p["expr"].as_str().is_some_and(token) {
            out.push(p["name"].as_str().unwrap_or(label(&p["key"])).to_owned());
        }
    }
    out
}

/// A number or `=` formula in a row: completion floats under the field
/// (it never pushes the rows below), Enter or leaving the field commits.
fn value_cell(ui: &mut Ui, salt: &str, source: &str, vocab: &Vocabulary, width: f32) -> Option<String> {
    value_cell_in(ui, salt, source, vocab, width, None)
}

/// A suggestion as the board lists it: a parameter with its name and value
/// for the edited copy; anything else as completion gives it.
fn suggestion_words(data: Option<&Value>, label_: &str, insert: &str) -> String {
    let Some(d) = data else { return label_.to_owned() };
    match rows(&d["params"]).iter().find(|p| p["key"] == insert) {
        Some(p) => format!("{insert} · {} {}", p["name"].as_str().unwrap_or(insert), displayed_value(d, p)),
        None => label_.to_owned(),
    }
}

fn value_cell_in(ui: &mut Ui, salt: &str, source: &str, vocab: &Vocabulary, width: f32, context: Option<(&Value, &str)>) -> Option<String> {
    let id = ui.make_persistent_id(("template value", salt));
    let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| source.to_owned());
    let resp = ui.add_sized(
        [width, tokens::CONTROL_H],
        kit::field(&mut text).id(id),
    );
    let popup = id.with("completion");
    let under_menu = ui
        .data(|d| d.get_temp::<egui::Rect>(popup))
        .is_some_and(|r| ui.input(|i| i.pointer.hover_pos().is_some_and(|p| r.contains(p))));
    let mut picking = false;
    if text.starts_with('=') && (resp.has_focus() || under_menu) {
        let index = egui::TextEdit::load_state(ui.ctx(), id)
            .and_then(|s| s.cursor.char_range())
            .map_or(text.chars().count(), |r| r.primary.index);
        let offset = text.char_indices().nth(index).map_or(text.len(), |(i, _)| i);
        let matches = complete(&text, offset, vocab);
        if !matches.is_empty() {
            let area = egui::Area::new(popup)
                .order(egui::Order::Foreground)
                .fixed_pos(resp.rect.left_bottom() + egui::vec2(0., 2.))
                .show(ui.ctx(), |ui| {
                    kit::drawer_frame().show(ui, |ui| {
                        ui.set_max_width(240.);
                        kit::caption_plain(ui, "Parameters and functions");
                        for candidate in matches.iter().take(8) {
                            if kit::chip_button(ui, &suggestion_words(context.map(|c| c.0), &candidate.label, &candidate.insert)) {
                                text.replace_range(candidate.replace.clone(), &candidate.insert);
                                ui.memory_mut(|m| m.request_focus(id));
                                picking = true;
                            }
                        }
                        // What the formula gives at each type, as it was last applied.
                        if let Some((d, key)) = context {
                            let per: Vec<String> = rows(&d["results"]).iter()
                                .filter_map(|r| r["values"].get(key).map(|v| format!("{} → {}", label(&r["type"]), built_types::show(v))))
                                .collect();
                            if !per.is_empty() {
                                kit::caption_plain(ui, "Result at the types");
                                ui.add(egui::Label::new(egui::RichText::new(per.join(" · ")).font(tokens::meta()).color(tokens::INK_2)).wrap());
                            }
                        }
                    });
                });
            kit::overlay_hit(ui.ctx(), area.response.rect);
            kit::hang(ui.ctx(), ui.layer_id(), area.response.layer_id);
            ui.data_mut(|d| d.insert_temp(popup, area.response.rect));
        }
        picking |= under_menu;
    }
    if resp.changed() || picking || resp.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text.clone()));
    }
    if resp.lost_focus() && !picking {
        ui.data_mut(|d| {
            d.remove::<String>(id);
            d.remove::<egui::Rect>(popup);
        });
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            return None;
        }
        if text != source {
            return Some(text);
        }
    }
    None
}

fn scope_word(p: &Value) -> &'static str {
    match label(&p["scope"]) {
        "formula" => "Formula",
        "type" => "Type",
        _ => "Each copy",
    }
}

/// One parameter on one row (board A3): name and key, its value with the
/// unit, how it is set and what reads it.
fn parameter_row(ui: &mut Ui, data: &Value, p: &Value, out: &mut Vec<String>) {
    let k = label(&p["key"]);
    let name = p["name"].as_str().unwrap_or(k);
    let formula = p["scope"] == "formula";
    let vocab = vocabulary(data);
    let shown = if formula { format!("={}", text(&p["expr"])) } else { displayed_value(data, p) };
    let unit = p["unit"].as_str().filter(|u| *u != "count").unwrap_or("");
    let result = formula
        .then(|| {
            let active = data["activeType"].as_str();
            rows(&data["results"])
                .iter()
                .find(|r| active.is_none_or(|a| r["type"] == a))
                .map(|r| built_types::show(&r["values"][k]))
        })
        .flatten()
        .filter(|s| !s.is_empty());
    let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), tokens::CONTROL_H + 2.), egui::Sense::hover());
    let name_w = (row.width() * 0.34).clamp(70., 120.);
    let tail_w = 62. + tokens::CONTROL_H + 6.;
    let painter = ui.painter();
    let n = painter.layout_no_wrap(name.to_owned(), tokens::body(), tokens::INK);
    let nw = n.size().x.min(name_w - 30.);
    let clip = painter.with_clip_rect(egui::Rect::from_min_max(row.min, egui::pos2(row.min.x + name_w - 4., row.max.y)));
    clip.galley(egui::pos2(row.min.x + 8., row.center().y - n.size().y / 2.), n, tokens::INK);
    let kg = painter.layout_no_wrap(k.to_owned(), tokens::meta(), tokens::FAINT);
    clip.galley(egui::pos2(row.min.x + 12. + nw, row.center().y - kg.size().y / 2.), kg, tokens::FAINT);
    let value_rect = egui::Rect::from_min_max(
        egui::pos2(row.min.x + name_w, row.min.y + 1.),
        egui::pos2(row.max.x - tail_w, row.max.y - 1.),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(value_rect).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        let suffix = result.as_ref().map(|r| format!("= {r}")).unwrap_or_else(|| unit.to_owned());
        let sw = if suffix.is_empty() { 0. } else { ui.painter().layout_no_wrap(suffix.clone(), tokens::meta(), tokens::FAINT).size().x + 4. };
        if let Some(v) = value_cell_in(ui, k, &shown, &vocab, (value_rect.width() - sw).max(40.), Some((data, k))) {
            set_expression(out, data, p, &v);
        }
        if !suffix.is_empty() {
            ui.label(egui::RichText::new(suffix).font(tokens::meta()).color(if result.is_some() { tokens::ACCENT } else { tokens::FAINT }));
        }
    });
    let tail = egui::Rect::from_min_max(egui::pos2(row.max.x - tail_w, row.min.y), row.max);
    ui.scope_builder(egui::UiBuilder::new().max_rect(tail).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 2.;
        if kit::set_by_word(ui, scope_word(p), !formula) {
            op(out, "param_scope", &p["key"], json!(if p["scope"] == "type" { "copy" } else { "type" }));
        }
        let read = readers(&data["template"], k);
        let tip = if read.is_empty() { "Nothing reads it yet".to_owned() } else { format!("Read by {}", read.join(", ")) };
        let glyph = if read.is_empty() { "○" } else { "↪" };
        kit::icon_button(ui, glyph, &tip);
    });
    // A type this parameter's value breaks is said under it (board A6).
    let broken = rows(&data["results"]).iter().find_map(|r| {
        let why = r["reason"].as_str()?;
        least_value(why).map(|(key, _)| key).or_else(|| outside_range(why).map(|(key, ..)| key))
            .filter(|key| key == k).map(|_| format!("Type {} fails · {why}", label(&r["type"])))
    });
    if let Some(line) = broken {
        ui.horizontal(|ui| {
            ui.add_space(name_w);
            ui.add(egui::Label::new(egui::RichText::new(line).font(tokens::meta()).color(tokens::ERROR)).wrap());
        });
    }
    if formula {
        let per_type: Vec<String> = rows(&data["results"])
            .iter()
            .filter_map(|r| r["values"].get(k).map(|v| format!("{} → {}", label(&r["type"]), built_types::show(v))))
            .collect();
        if !per_type.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(name_w);
                ui.add(egui::Label::new(egui::RichText::new(per_type.join(" · ")).font(tokens::meta()).color(tokens::FAINT)).wrap());
            });
        }
    }
}

fn hint_row(ui: &mut Ui, glyph: &str, text: &str) {
    ui.horizontal(|ui| {
        ui.add_space(8.);
        ui.spacing_mut().item_spacing.x = 6.;
        ui.label(egui::RichText::new(glyph).font(tokens::meta()).color(tokens::ACCENT));
        ui.add(egui::Label::new(egui::RichText::new(text).font(tokens::meta()).color(tokens::INK_2)).wrap());
    });
}

/// "Width", "Depth", "Height" for a box's three numbers; x, y, z elsewhere.
fn field_words(section: &str, path: &str, i: usize) -> String {
    match (section, path) {
        ("box", "size") => ["Width", "Depth", "Height"][i.min(2)].into(),
        ("box", "at") => format!("Position {}", ["x", "y", "z"][i.min(2)]),
        ("repeat", "count") => "Count".into(),
        ("repeat", "step") => format!("Step {}", ["x", "y", "z"][i.min(2)]),
        _ => format!("{section}.{path}.{i}"),
    }
}

impl Editor {
    fn part(&mut self, ui: &mut Ui, d: &Value, part: &Value, out: &mut Vec<String>) {
        let what = if !part["repeat"].is_null() {
            "Part · Repeat"
        } else if !part["sweep"].is_null() {
            "Part · Sweep"
        } else if !part["box"].is_null() {
            "Part · Box"
        } else {
            "Part"
        };
        kit::inspector_title(ui, label(&part["name"]), what);
        if kit::row_link(ui, "Back to template").clicked() {
            self.part.clear();
            send(out, "template.focus", Value::Null);
        }
        kit::section_head(ui, "Show when", "");
        let when = label(&part["when"]);
        // A compound condition shows its raw text under its chips (kit).
        if let Some(v) = kit::condition_field(ui, when) {
            op(out, "part_when", &part["key"], json!(v));
        }
        hint_row(ui, "◌", "Hidden parts are not drawn, scheduled or exported. While editing they stay visible, dashed, so they can be picked.");
        kit::section_head(ui, "Numbers", "");
        let vocab = vocabulary(d);
        for (name, value) in part["fields"].as_object().into_iter().flatten() {
            let shown = value.as_str().map_or_else(|| text(value), |v| format!("={v}"));
            if let Some(v) = field(ui, name, &shown, &vocab) {
                send(out, "template.op", json!({"op":"part_field","key":part["key"],"field":name,"value":v}));
            }
        }
        for (section, paths) in [("box", ["at", "size"]), ("repeat", ["count", "step"])] {
            for path in paths {
                let val = &part[section][path];
                let fields: Vec<(String, String, &Value)> = if val.is_array() {
                    rows(val)
                        .iter()
                        .enumerate()
                        .map(|(i, v)| (format!("{section}.{path}.{i}"), field_words(section, path, i), v))
                        .collect()
                } else if !val.is_null() {
                    vec![(format!("{section}.{path}"), field_words(section, path, 0), val)]
                } else {
                    vec![]
                };
                for (path, words, v) in fields {
                    let shown = match v.as_str().filter(|s| s.parse::<f64>().is_err()) {
                        Some(s) => format!("={s}"),
                        None => text(v),
                    };
                    let mut edited = None;
                    ui.push_id(&path, |ui| {
                        kit::property_control(ui, &words, |ui| {
                            edited = value_cell(ui, &path, &shown, &vocab, ui.available_width());
                        })
                    });
                    if let Some(value) = edited {
                        send(out, "template.op", json!({"op":"part_field","key":part["key"],"field":path,"value":value}));
                    }
                }
            }
        }
        let read: Vec<&Value> = rows(&d["params"])
            .iter()
            .filter(|p| {
                let k = label(&p["key"]);
                let mut body = part.clone();
                if let Some(o) = body.as_object_mut() {
                    o.remove("key");
                    o.remove("name");
                }
                body.to_string()
                    .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .any(|w| w == k)
            })
            .collect();
        if !read.is_empty() {
            kit::section_head(ui, "Parameters it reads", "");
            for p in read {
                let choices: Vec<&str> = rows(&p["choices"]).iter().filter_map(Value::as_str).collect();
                let kind = match label(&p["kind"]) {
                    "" => "number",
                    k => k,
                };
                let what = format!("{kind} · {}", scope_word(p));
                ui.horizontal(|ui| {
                    ui.add_space(8.);
                    let mut words = format!("{} · {what}", p["name"].as_str().unwrap_or(label(&p["key"])));
                    if !choices.is_empty() {
                        words = format!("{words} · {}", choices.join(" · "));
                    }
                    ui.add(egui::Label::new(egui::RichText::new(words).font(tokens::meta()).color(tokens::INK_2)).wrap());
                });
            }
        }
    }

    pub fn inspector(&mut self, ui: &mut Ui, selection: &Value, out: &mut Vec<String>) {
        let d = &selection["templateEditor"];
        let t = &d["template"];
        let parts = rows(&t["values"]["contents"]);
        let picked = parts
            .iter()
            .find(|p| p["name"].is_string() && p["name"] == selection["partName"]);
        if let Some(part) = picked.or_else(|| parts.iter().find(|p| p["key"] == self.part)) {
            self.part(ui, d, part, out);
            return;
        }
        let params = rows(&d["params"]);
        let types = rows(&t["types"]["rows"]);
        let copies = d["copies"]["count"].as_u64().unwrap_or(1) as usize;
        let assembly = d["use"] == "assembly";
        let plain = params.is_empty() && types.is_empty() && !assembly;
        let subtitle = if assembly {
            let a = &d["assembly"];
            format!("Assembly · {} · {}", built_types::words::count(a["members"].as_u64().unwrap_or(0) as usize, "member", "members"),
                label(&t["record"]["class"]))
        } else if plain {
            "Editing · plain geometry".to_owned()
        } else {
            format!("Template · {} {}", built_types::words::count(copies, "copy", "copies"), if copies == 1 { "follows" } else { "follow" })
        };
        kit::inspector_title(ui, label(&t["name"]), &subtitle);
        if plain {
            let n = d["parts"].as_u64().unwrap_or(0) as usize;
            let names = rows(&d["copies"]["names"]);
            let who = match names {
                [] => String::new(),
                [one] => format!(" ({})", label(one)),
                [first, .., last] => format!(" ({} … {})", label(first), label(last)),
            };
            ui.horizontal(|ui| {
                ui.add_space(8.);
                ui.add(egui::Label::new(egui::RichText::new(format!(
                    "{}, no parameters. Copies: {copies}{who}.",
                    built_types::words::counted(n, "part")
                )).font(tokens::meta()).color(tokens::DIM)).wrap());
            });
        }
        if let Some(error) = selection["templateError"].as_str() {
            ui.colored_label(tokens::ERROR, error);
        }
        // Parameters, each on its row.
        if kit::section_head(ui, "Parameters", "Parameter") {
            self.adding = Some(String::new());
        }
        if params.is_empty() && self.adding.is_none() {
            hint_row(ui, "↔", "Measure it to make one: Dimension (D) between two faces, then name the value.");
            hint_row(ui, "ƒ", "Or type = in any number of a part.");
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.;
                ui.add_space(8.);
                ui.label(egui::RichText::new("↗").font(tokens::meta()).color(tokens::ACCENT));
                if kit::row_link(ui, "Propose from its size").on_hover_text("Width, Depth and Height, set by the type").clicked() {
                    send(out, "template.propose", Value::Null);
                }
            });
        }
        for p in params {
            ui.push_id(label(&p["key"]), |ui| parameter_row(ui, d, p, out));
        }
        if let Some(mut name) = self.adding.take() {
            let taken: Vec<String> = params.iter().map(|p| text(&p["key"])).collect();
            let mut keep = true;
            kit::property_control(ui, "New parameter", |ui| {
                let id = ui.make_persistent_id("new parameter");
                let r = ui.add(kit::field(&mut name).id(id).hint_text("Name, then Enter").desired_width(ui.available_width()));
                if !r.has_focus() && name.is_empty() && !r.lost_focus() {
                    r.request_focus();
                }
                if r.lost_focus() {
                    keep = false;
                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) && !name.trim().is_empty() {
                        let key = crate::ui::value_field::key_for(name.trim(), &taken);
                        op(out, "param_add", &json!(key), json!({"key":key,"name":name.trim(),"kind":"length","unit":"mm","expr":0}));
                    }
                }
            });
            if keep {
                self.adding = Some(name);
            }
        }
        // Roles: a summary line, the rows once there are roles.
        let roles = rows(&d["roles"]);
        if kit::section_head(ui, "Roles", "Role") || ui.ctx().data_mut(|m| m.remove_temp::<bool>(add_role_asked())).unwrap_or(false) {
            self.adding_role = Some(String::new());
        }
        if roles.is_empty() && self.adding_role.is_none() {
            ui.horizontal(|ui| {
                ui.add_space(8.);
                kit::caption_plain(ui, "None · placed on its own.");
            });
            ui.horizontal(|ui| {
                ui.add_space(4.);
                if kit::row_link(ui, "Add a host or members it takes").clicked() {
                    self.adding_role = Some(String::new());
                }
            });
        }
        // One row per role (board A7): its name, what it takes, how many it has;
        // the open role's condition as tokens under it.
        let counts = &d["assembly"]["counts"];
        let palette = ROLE_TONES;
        if !roles.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(8.);
                kit::caption_plain(ui, "Role · takes a member when");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(8.);
                    kit::caption_plain(ui, "Has");
                });
            });
        }
        for (i, role) in roles.iter().enumerate() {
            let key = text(&role["key"]);
            ui.push_id(&key, |ui| {
                let open = self.role == key;
                let (rect, resp) = kit::list_row(ui, tokens::CONTROL_H, open);
                let p = ui.painter();
                kit::dot(p, egui::pos2(rect.min.x + 12., rect.center().y), palette[i % palette.len()]);
                let name = p.layout_no_wrap(label(&role["name"]).to_owned(), tokens::body(), tokens::INK);
                let nw = name.size().x;
                p.galley(egui::pos2(rect.min.x + 22., rect.center().y - name.size().y / 2.), name, tokens::INK);
                let has = counts[key.as_str()].as_u64().map_or_else(|| match label(&role["count"]) { "one" => "1".to_owned(), _ => "·".to_owned() }, |n| n.to_string());
                let hg = p.layout_no_wrap(has, tokens::meta(), tokens::INK_2);
                let hx = rect.max.x - 8. - hg.size().x;
                p.galley(egui::pos2(hx, rect.center().y - hg.size().y / 2.), hg, tokens::INK_2);
                let cx = rect.min.x + 30. + nw.max(70.);
                let mut job = egui::text::LayoutJob::single_section(label(&role["takes"]).to_owned(),
                    egui::TextFormat { font_id: tokens::meta(), color: tokens::DIM, ..Default::default() });
                job.wrap.max_width = (hx - cx - 8.).max(30.);
                job.wrap.max_rows = 1;
                job.wrap.break_anywhere = true;
                let cond = ui.painter().layout_job(job);
                ui.painter().galley(egui::pos2(cx, rect.center().y - cond.size().y / 2.), cond, tokens::DIM);
                if resp.clicked() {
                    self.role = if open { String::new() } else { key.clone() };
                }
                if open {
                    if let Some(v) = kit::condition_field(ui, label(&role["takes"])) {
                        let mut r = role.clone();
                        r["takes"] = json!(v);
                        op(out, "role_set", &role["key"], r);
                    }
                    let mut edited = role.clone();
                    if let Some(name) = field(ui, "Role name", label(&role["name"]), &Vocabulary::default()) {
                        edited["name"] = json!(name);
                    }
                    for (title, key, values, labels) in [
                        ("Count", "count", ["one", "many"], ["One", "Many"]),
                        ("Relation", "relation", ["meets", "part_of"], ["Meets", "Part of"]),
                    ] {
                        let current = usize::from(role[key] == values[1]);
                        let mut chosen = current;
                        kit::property_control(ui, title, |ui| kit::choice(ui, key, &mut chosen, &labels));
                        if chosen != current { edited[key] = json!(values[chosen]); }
                    }
                    if edited["relation"] == "part_of" {
                        if let Some(class) = field(ui, "Files as", label(&role["files_as"]["class"]), &Vocabulary::default()) {
                            edited["files_as"]["class"] = json!(class);
                        }
                    } else if edited["count"] == "many" {
                        if let Some(source) = field(ui, "From role", label(&role["from"]), &Vocabulary::default()) {
                            if source.trim().is_empty() { edited.as_object_mut().unwrap().remove("from"); }
                            else { edited["from"] = json!(source.trim()); }
                        }
                    }
                    if let Some(order) = field(ui, "Order", &role["order"].as_i64().unwrap_or(i as i64).to_string(), &Vocabulary::default()) {
                        if let Ok(n) = order.parse::<i64>() { edited["order"] = json!(n); }
                    }
                    if edited != *role {
                        op(out, "role_set", &role["key"], edited);
                    }
                }
            });
        }
        let lost = rows(&d["assembly"]["unassigned"]);
        if !lost.is_empty() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.;
                ui.add_space(8.);
                ui.label(egui::RichText::new("●").font(tokens::meta()).color(tokens::ERROR));
                ui.label(egui::RichText::new("No role").font(tokens::body()).color(tokens::ERROR));
                let names: Vec<&str> = lost.iter().map(|v| v.as_str().unwrap_or("")).collect();
                ui.label(egui::RichText::new(format!("{} · {}", built_types::words::count(names.len(), "member", "members"), names.join(", ")))
                    .font(tokens::meta()).color(tokens::ERROR));
            });
        }
        if !roles.is_empty() {
            hint_row(ui, "↓", "Roles are tried top to bottom: the first that takes a member wins. A manual role on a member still wins.");
        }
        if let Some(mut name) = self.adding_role.take() {
            let mut keep = true;
            kit::property_control(ui, "New role", |ui| {
                let id = ui.make_persistent_id("new role");
                let r = ui.add(kit::field(&mut name).id(id).hint_text("Host, Stud, Plate…").desired_width(ui.available_width()));
                if !r.has_focus() && name.is_empty() && !r.lost_focus() {
                    r.request_focus();
                }
                if r.lost_focus() {
                    keep = false;
                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) && !name.trim().is_empty() {
                        let key = name.trim().to_lowercase().replace(' ', "_");
                        let assembly = d["use"] == "assembly";
                        op(out, "role_set", &json!(key), json!({"name":name.trim(),"relation":if assembly {"part_of"} else {"meets"},
                            "count":if assembly {"many"} else {"one"},"files_as":{"class":"IfcMember"},
                            "order":roles.len(),"takes":""}));
                    }
                }
            });
            if keep {
                self.adding_role = Some(name);
            }
        }
        // Types: how many, and the table in the drawer.
        let note = if types.is_empty() { "none yet".to_owned() } else { built_types::words::counted(types.len(), "type") };
        if kit::section_link(ui, "Types", &note, "Open table") {
            self.drawer = true;
            self.tab = 0;
        }
        // Record: class, type name and the IFC properties parameters fill.
        kit::section_head(ui, "Record", "");
        if let Some(class) = field(ui, "Class", label(&t["record"]["class"]), &Vocabulary::default()) {
            let mut record = t["record"].clone();
            record["class"] = json!(class);
            op(out, "record_set", &Value::Null, record);
        }
        let pattern = t["types"]["name"].as_str().filter(|s| !s.is_empty()).map(str::to_owned).unwrap_or_else(|| {
            let pick = rows(&t["types"]["columns"]).first().map(|c| text(&c["key"]));
            match pick {
                Some(k) => format!("{} {{{k}}}", label(&t["name"])),
                None => label(&t["name"]).to_owned(),
            }
        });
        if let Some(name) = field(ui, "Type name", &pattern, &Vocabulary::default()) {
            op(out, "types_set", &Value::Null, json!({"name": name}));
        }
        for m in rows(&t["values"]["ifc"]["map"]) {
            let from = label(&m["from"]);
            let shown = rows(&d["params"]).iter().find(|p| p["key"] == from).and_then(|p| p["name"].as_str()).unwrap_or(from);
            let on = if m["on"] == "occurrence" { "on each copy" } else { "on the type" };
            kit::prop_row(ui, &format!("{shown} →"), &format!("{} · {on}", label(&m["to"])));
        }
        kit::disclosure(ui, "template parts", "Parts", false, |ui| {
            for p in parts {
                if kit::row_link(ui, p["name"].as_str().unwrap_or(label(&p["key"]))).clicked() {
                    self.part = text(&p["key"]);
                }
            }
        });
    }

    pub fn table(&mut self, ui: &mut Ui, data: &Value, out: &mut Vec<String>) {
        let d = &data["selection"]["templateEditor"];
        let t = &d["template"];
        let count = rows(&t["types"]["rows"]).len();
        let compact = ui.available_width() < 700.;
        let name_pattern = |ui: &mut Ui, out: &mut Vec<String>| {
            let pattern = t["types"]["name"].as_str().filter(|s| !s.is_empty()).map(str::to_owned).unwrap_or_else(|| {
                match rows(&t["types"]["columns"]).first() {
                    Some(c) => format!("{} {{{}}}", label(&t["name"]), label(&c["key"])),
                    None => label(&t["name"]).to_owned(),
                }
            });
            if let Some(v) = value_cell(ui, "type name pattern", &pattern, &Vocabulary::default(), 150.) {
                op(out, "types_set", &Value::Null, json!({"name": v}));
            }
            kit::caption_plain(ui, "Name");
        };
        // Head: what the table is, its tabs and layout, the name pattern, close.
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(crate::ui::tr("Types")).font(tokens::strong(tokens::TYPE_BODY)).color(tokens::INK));
            kit::caption_plain(ui, &format!("{} · {}", label(&t["name"]), built_types::words::counted(count, "type")));
            ui.add_space(tokens::SPACE_S);
            if let Some(i) = kit::segmented(ui, &["Types", "Parameters"], self.tab, 180.) {
                self.tab = i;
            }
            if ui
                .checkbox(&mut self.layout, crate::ui::tr("Lay out all types"))
                .changed()
            {
                send(out, "template.layout", json!(self.layout));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if kit::icon_button(ui, "×", "Close the table").clicked() {
                    self.drawer = false;
                    self.layout = false;
                    send(out, "template.layout", json!(false));
                }
                if !compact { name_pattern(ui, out); }
            });
        });
        if compact {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| name_pattern(ui, out));
            });
        }
        if self.layout && data["templateLayoutNext"].is_number() {
            send(
                out,
                "template.layout_more",
                data["templateLayoutNext"].clone(),
            );
        }
        let type_rows = rows(&t["types"]["rows"]);
        let next_id = || {
            (1..)
                .map(|i| format!("Type {i}"))
                .find(|id| !type_rows.iter().any(|r| r["id"] == *id))
                .unwrap()
        };
        let mut hovered = None;
        if self.tab == 1 {
            parameter_table(ui, d, out);
        } else if let Ok(table) = built_types::Table::from_value(&t["types"]) {
            let mut grid = crate::library_view::types::editor_grid(&table, label(&t["uid"]), "");
            grid.problems.extend(table.rows.iter().filter_map(|r| {
                r.draft
                    .as_ref()
                    .map(|draft| format!("{} · {}", r.id, draft.reason))
            }));
            // The type id remains visible even when the table has no pick columns.
            let col = |key: &str, name: &str| crate::ui::kit::type_list::GridCol {
                key: key.into(),
                label: name.into(),
                computed: true,
                ..Default::default()
            };
            grid.columns.insert(0, col("$type", "Type"));
            for r in &mut grid.rows {
                let failed = rows(&d["results"])
                    .iter()
                    .find(|v| v["type"] == r.id)
                    .and_then(|v| v["reason"].as_str());
                if let Some(reason) = failed {
                    r.warning = Some(reason.into());
                }
                r.active = d["activeType"] == r.id.as_str();
                let name = table.find(&r.id).map_or_else(|| r.id.clone(), |(_, row)| table.type_name(label(&t["name"]), row));
                r.cells.insert(0, name);
            }
            for p in rows(&d["params"])
                .iter()
                .filter(|p| p["scope"] == "formula")
            {
                grid.columns.push(col(
                    label(&p["key"]),
                    p["name"].as_str().unwrap_or(label(&p["key"])),
                ));
                for r in &mut grid.rows {
                    let result = rows(&d["results"]).iter().find(|v| v["type"] == r.id);
                    r.cells.push(
                        result.map_or_else(String::new, |v| built_types::show(&v["values"][label(&p["key"])])),
                    );
                }
            }
            for c in grid.columns.iter_mut().filter(|c| c.computed && c.key != "$type") {
                c.kind = "formula".into();
                c.sub = "= formula".into();
            }
            // How many copies are each type, and whether each type builds.
            let copies = &d["copies"]["types"];
            let checks = data["templateChecks"].as_array();
            grid.columns.push(col("$copies", "Copies"));
            let mut try_col = col("$try", "Try");
            try_col.kind = "try".into();
            grid.columns.push(try_col);
            for r in &mut grid.rows {
                r.cells.push(copies[r.id.as_str()].as_u64().unwrap_or(0).to_string());
                let failure = rows(&d["results"])
                    .iter()
                    .find(|v| v["type"] == r.id)
                    .and_then(|v| v["reason"].as_str())
                    .map(str::to_owned)
                    .or_else(|| {
                        checks?.iter().find(|c| c["type"] == r.id.as_str() && c["reason"].is_string())
                            .map(|c| format!("{} · {}", text(&c["case"]), text(&c["reason"])))
                    });
                r.cells.push(failure.map_or_else(|| "✓ fits".to_owned(), |why| format!("× {why}")));
            }
            let mut events = Vec::new();
            hovered = kit::type_list::type_grid_with_formulas(
                ui,
                "template types",
                &grid,
                &mut events,
                Some(&vocabulary(d)),
            );
            for event in events {
                if let kit::GridEvent::Row(action, id) = &event {
                    if action == "del" {
                        op(out, "type_row_set", &json!(id), Value::Null);
                    }
                    if action == "dup" {
                        if let Some(row) = type_rows.iter().find(|r| r["id"] == *id) {
                            let mut next = row.clone();
                            let id = next_id();
                            next["id"] = json!(id);
                            op(out, "type_row_set", &json!(id), next);
                        }
                    }
                }
                if let kit::GridEvent::Cell(id, col, v) = event {
                    if v.starts_with('=') {
                        let key = table
                            .columns
                            .iter()
                            .find(|c| c.key == col && !c.drives.is_empty())
                            .map_or(col.as_str(), |c| c.drives.as_str());
                        if let Some(p) = rows(&d["params"]).iter().find(|p| p["key"] == key) {
                            set_expression(out, d, p, &v);
                            continue;
                        }
                    }
                    if let Some(row) = rows(&t["types"]["rows"]).iter().find(|r| r["id"] == id) {
                        let mut next = row.clone();
                        next["values"][col] =
                            v.parse::<f64>().ok().map_or_else(|| json!(v), |n| json!(n));
                        op(out, "type_row_set", &row["id"], next);
                    }
                }
            }
        }
        if let Some(id) = hovered.as_ref().filter(|_| {
            ui.input(|i| i.key_pressed(egui::Key::Enter)) && !ui.ctx().wants_keyboard_input()
        }) {
            send(out, "template.choose", json!(id));
        }
        if !self.layout && self.hover != hovered {
            send(out, "template.preview", json!(hovered));
        }
        self.hover = hovered;
        self.footer(ui, d, data, out);
    }

    /// The drawer's foot (boards A5, A6): add a type, CSV, what failed with
    /// its data fix, and Try all.
    fn footer(&mut self, ui: &mut Ui, d: &Value, data: &Value, out: &mut Vec<String>) {
        let t = &d["template"];
        let type_rows = rows(&t["types"]["rows"]);
        // The first failure of each type: its evaluation, else a tried case.
        let mut failing: Vec<(String, String)> = Vec::new();
        for r in rows(&d["results"]) {
            if let Some(why) = r["reason"].as_str() {
                failing.push((text(&r["type"]), why.to_owned()));
            }
        }
        for c in rows(&data["templateChecks"]) {
            let id = text(&c["type"]);
            if let Some(why) = c["reason"].as_str().filter(|_| !failing.iter().any(|(t, _)| *t == id)) {
                failing.push((id, why.to_owned()));
            }
        }
        ui.horizontal(|ui| {
            if self.tab == 0 && kit::chip_button(ui, "+ Type") {
                let id = (1..)
                    .map(|i| format!("Type {i}"))
                    .find(|id| !type_rows.iter().any(|r| r["id"] == *id))
                    .unwrap_or_default();
                let mut values = json!({});
                for p in rows(&d["params"]).iter().filter(|p| p["scope"] == "type") {
                    values[label(&p["key"])] = p["expr"].clone();
                }
                op(out, "type_row_set", &json!(id), json!({"id":id,"values":values}));
            }
            if self.tab == 0 && kit::chip_button(ui, "CSV…") {
                self.csv = if self.csv.is_some() { None } else { Some(String::new()) };
            }
            let note = if failing.is_empty() {
                ("Columns are the parameters set by Type. Formulas show their result per row.".to_owned(), tokens::FAINT)
            } else {
                let n = failing.len();
                (format!("{} {}. {} kept, hidden from pickers until {} {}.",
                    built_types::words::counted(n, "type"), if n == 1 { "fails" } else { "fail" },
                    if n == 1 { "It is" } else { "They are" }, if n == 1 { "it" } else { "they" }, if n == 1 { "fits" } else { "fit" }), tokens::ERROR)
            };
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if kit::panel_button(ui, &crate::ui::tr("Try all"), "", 1, None).clicked() {
                    send(out, "template.try", Value::Null);
                }
                ui.add(egui::Label::new(egui::RichText::new(note.0).font(tokens::meta()).color(note.1)).truncate());
            });
        });
        if let Some(mut csv) = self.csv.take() {
            let mut keep = true;
            let columns: Vec<String> = rows(&t["types"]["columns"]).iter().map(|c| text(&c["key"])).collect();
            ui.horizontal(|ui| {
                if kit::quiet(ui, "Copy as CSV").clicked() {
                    let mut lines = vec![std::iter::once("Type".to_owned()).chain(columns.iter().cloned()).collect::<Vec<_>>().join(",")];
                    for r in type_rows {
                        lines.push(std::iter::once(text(&r["id"])).chain(columns.iter().map(|k| text(&r["values"][k]))).collect::<Vec<_>>().join(","));
                    }
                    ui.ctx().copy_text(lines.join("\n"));
                }
                kit::caption_plain(ui, &format!("Paste rows: Type, {}", columns.join(", ")));
            });
            ui.add(kit::field(&mut csv).desired_width(ui.available_width()).hint_text("1500, 1500, 700, 900"));
            ui.horizontal(|ui| {
                if kit::quiet(ui, "Add rows").clicked() {
                    for line in csv.lines().map(str::trim).filter(|l| !l.is_empty()) {
                        let cells: Vec<&str> = line.split([',', ';', '\t']).map(str::trim).collect();
                        if cells.first().is_none_or(|c| c.eq_ignore_ascii_case("type")) {
                            continue;
                        }
                        let mut values = json!({});
                        for (k, v) in columns.iter().zip(cells.iter().skip(1)) {
                            values[k] = v.parse::<f64>().map_or_else(|_| json!(v), |n| json!(n));
                        }
                        op(out, "type_row_set", &json!(cells[0]), json!({"id":cells[0],"values":values}));
                    }
                    keep = false;
                }
                if kit::quiet(ui, "Close").clicked() {
                    keep = false;
                }
            });
            if keep {
                self.csv = Some(csv);
            }
        }
        // Each failing type once, with the data fix the failure names.
        let mut seen = std::collections::BTreeSet::new();
        for (id, why) in &failing {
            if !seen.insert(id.clone()) || seen.len() > 4 {
                continue;
            }
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("●").font(tokens::meta()).color(tokens::ERROR));
                let name = built_types::Table::from_value(&t["types"]).ok()
                    .and_then(|tb| tb.find(id).map(|(_, r)| tb.type_name(label(&t["name"]), r)))
                    .unwrap_or_else(|| id.clone());
                ui.label(egui::RichText::new(format!("{name} fails · {why}")).font(tokens::meta()).color(tokens::INK_2));
                // A value outside the parameter's range: widen the range to take it.
                if let Some((key, lo, hi)) = outside_range(why) {
                    let v = type_rows.iter().find(|r| r["id"] == id.as_str()).and_then(|r| r["values"][key.as_str()].as_f64());
                    if let (Some(v), Some(p)) = (v, rows(&d["params"]).iter().find(|p| p["key"] == key.as_str())) {
                        let shown = p["name"].as_str().unwrap_or(&key);
                        let way = if v < lo { "down" } else { "up" };
                        if kit::chip_button(ui, &format!("Let {shown} go {way} to {}", crate::ui::value_field::grouped(v))) {
                            let mut limits = if p["limits"].is_object() { p["limits"].clone() } else { json!({}) };
                            limits["range"] = json!([lo.min(v), hi.max(v)]);
                            op(out, "param_set", &p["key"], json!({"limits": limits}));
                        }
                    }
                }
                if let Some((key, least)) = least_value(why) {
                    if let Some(p) = rows(&d["params"]).iter().find(|p| p["key"] == key.as_str()) {
                        let shown = p["name"].as_str().unwrap_or(&key);
                        if kit::chip_button(ui, &format!("Set {shown}'s minimum to {}", crate::ui::value_field::grouped(least))) {
                            let high = rows(&p["limits"]["range"]).get(1).and_then(Value::as_f64).unwrap_or(least.max(
                                type_rows.iter().filter_map(|r| r["values"][key.as_str()].as_f64()).fold(least, f64::max)));
                            let mut limits = if p["limits"].is_object() { p["limits"].clone() } else { json!({}) };
                            limits["range"] = json!([least, high.max(least)]);
                            op(out, "param_set", &p["key"], json!({"limits": limits}));
                        }
                    }
                }
            });
        }
        if !failing.is_empty() {
            for check in rows(&t["values"]["checks"]) {
                let name = check["name"].as_str().unwrap_or(label(&check["key"]));
                if let Some(v) = field(ui, name, label(&check["test"]), &vocabulary(d)) {
                    let mut next = check.clone();
                    next["test"] = json!(v);
                    op(out, "check_set", &check["key"], next);
                }
            }
            if kit::quiet(ui, "Edit parameter limits").clicked() {
                self.tab = 1;
            }
        } else if data["templateChecks"].is_array() {
            ui.label(egui::RichText::new("✓ Every type fits").font(tokens::meta()).color(tokens::OK));
        }
    }
}

/// The parameter and range a value fell outside ("W outside [1200,2400]").
pub(crate) fn outside_range(why: &str) -> Option<(String, f64, f64)> {
    let at = why.find(" outside [")?;
    let key = why[..at].rsplit(|c: char| !(c.is_alphanumeric() || c == '_')).next()?;
    let inner = why[at + " outside [".len()..].split(']').next()?;
    let (lo, hi) = inner.split_once(',')?;
    let (lo, hi) = (lo.trim().parse().ok()?, hi.trim().parse().ok()?);
    (!key.is_empty()).then(|| (key.to_owned(), lo, hi))
}

/// The parameter and least value a failure asks for ("… (W is 600,
/// expected a value at least 900)" → W, 900).
pub(crate) fn least_value(why: &str) -> Option<(String, f64)> {
    let at = why.find(", expected a value at least ")?;
    let n: f64 = why[at + ", expected a value at least ".len()..]
        .trim_end_matches(')')
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    let head = &why[..at];
    let is = head.rfind(" is ")?;
    let key = head[..is].rsplit(|c: char| !(c.is_alphanumeric() || c == '_')).next()?;
    (!key.is_empty()).then(|| (key.to_owned(), n))
}

#[cfg(test)]
mod split_tests {
    use super::*;

    #[test]
    fn a_drag_of_the_split_plane_reads_where_between_the_faces() {
        let ends = (egui::pos2(100., 300.), egui::pos2(500., 100.));
        assert_eq!(split_fraction(egui::pos2(300., 200.), ends), 0.5);
        assert_eq!(split_fraction(egui::pos2(200., 250.), ends), 0.25);
        // Off the segment it stays between the faces.
        assert_eq!(split_fraction(egui::pos2(-100., 400.), ends), 0.02);
        assert_eq!(split_fraction(egui::pos2(900., 0.), ends), 0.98);
    }

    #[test]
    fn role_tags_and_the_selected_part_are_drawn_on_the_model() {
        let ctx = crate::ui::test_context();
        let data = json!({
            "selection": {"templateEditor": {
                "template": {"values": {"contents": [{"key": "drawer_l", "name": "Drawer left", "when": "drawer == 'Left'"}]}},
                "assembly": {"unassigned": ["Brace"], "unassigned_uids": ["b1"], "unassigned_words": ["sloped"]}}},
            "templateGuides": [
                {"role": 0, "text": "Stud · upright", "points": [[200., 200.]]},
                {"role": -1, "text": "No role · sloped", "points": [[300., 260.]]},
                {"selected": true, "name": "Drawer left", "points": [[100., 100.], [140., 100.], [100., 140.], [140., 140.],
                                                                     [110., 90.], [150., 90.], [110., 130.], [150., 130.]]}]});
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 600.));
        let mut seen = Vec::new();
        let mut out = Vec::new();
        for _ in 0..2 {
            let o = ctx.run(Default::default(), |ctx| {
                guides(ctx, bounds, &data, &mut out);
                no_role_banner(ctx, bounds, &data, &mut out);
            });
            seen = o.shapes.into_iter().filter_map(|s| match s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            }).collect::<Vec<_>>();
        }
        for want in ["Stud · upright", "No role · sloped", "Drawer left · shown when drawer == 'Left'", "Select it", "Add a role…"] {
            assert!(seen.iter().any(|s| s == want), "{want:?} in {seen:?}");
        }
        assert!(seen.iter().any(|s| s.starts_with("1 member takes no role: Brace is sloped")), "{seen:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{vec2, Pos2, RawInput, Rect};

    fn frame(draw: impl Fn(&mut Ui)) -> Vec<String> {
        let ctx = crate::ui::test_context();
        let run = || {
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(640., 700.))),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| draw(ui));
                },
            )
        };
        run();
        run()
            .shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn editor_board_states() {
        let template = json!({"uid":"bench","name":"Workbench","record":{"class":"IfcFurniture"},
            "types":{"v":1,"columns":[{"key":"W","kind":"length"}],"rows":[{"id":"1200","values":{"W":1200}},{"id":"1800","values":{"W":1800}}]},
            "values":{"contents":[{"key":"box","name":"Drawer","when":"side == 'Left'","box":{"size":[500,400,"H - 200"]}}],
                "ifc":{"map":[{"from":"W","to":"Pset_FurnitureTypeCommon.NominalLength"}]}}});
        let plain = json!({"uid":"plain","name":"Workbench","record":{"class":"IfcFurniture"},"values":{"contents":[]}});
        let split = json!({"faces":["Left face","Right face"],"first":"Leg ×2","second":"Leg ×2 and Rail","split":"Top","at":900.0});
        for (board, expected) in [
            (0, vec!["Workbench", "Editing · plain geometry", "9 parts, no parameters. Copies: 3 (WB-1 … WB-3).", "+ Parameter",
                     "Or type = in any number of a part.", "None · placed on its own.", "Add a host or members it takes ›", "Types", "none yet · ", "Open table ›"]),
            (1, vec!["Template · 3 copies follow", "Width", "W", "mm", "Type", "Slats", "= 8", "Record", "Class", "Type name", "Width →"]),
            (2, vec!["Make a parameter", "Enter · Esc", "Set by", "Type", "Each copy", "Moves", "Right face", "Left face", "Both", "Split at", "halfway · 900"]),
            (3, vec!["Slats", "1200 → 8 · 1800 → 12"]),
            (4, vec!["Drawer", "Part · Box", "Show when", "side", "==", "'Left'", "Width", "Height", "Back to template ›"]),
            (5, vec!["Lay out all types", "Workbench · 2 types", "Workbench 1200", "Copies", "Try", "✓ fits", "+ Type", "CSV…", "Try all", "Name"]),
            (6, vec!["600 fails · Rail: W is 600, expected a value at least 900", "Set Width's minimum to 900"]),
            (7, vec!["Plate", "Role · takes a member when", "Has", "6", "band", "'horizontal'", "Count", "Many", "Relation", "Meets", "From role", "Order", "No role", "1 member · Brace"]),
        ] {
            let mut d = json!({"template":if board == 0 { plain.clone() } else { template.clone() },"params":[],"roles":[],
                "copies":{"count":3,"names":["WB-1","WB-3"],"types":{"1200":2}},"parts":9});
            if board != 0 {
                d["params"] = json!([{"key":"W","name":"Width","kind":"length","unit":"mm","scope":"type","expr":1800},
                    {"key":"N","name":"Slats","scope":"formula","expr":"W/150"}]);
                d["results"] = json!([{"type":"1200","values":{"N":8}},{"type":"1800","values":{"N":12}}]);
            }
            if board == 7 {
                d["roles"] = json!([{"key":"plate","name":"Plate","count":"many","takes":"band == 'horizontal'"}]);
                d["assembly"] = json!({"members":7,"counts":{"plate":6},"unassigned":["Brace"]});
            }
            let selection = json!({"templateEditor":d});
            let labels = frame(|ui| {
                let mut editor = Editor::default();
                let mut out = vec![];
                match board {
                    2 => crate::ui::value_field::template_dimension(ui.ctx(),egui::pos2(32.,32.),Some(1800.),&split,&[],0,&mut out),
                    5 | 6 => editor.table(ui,&json!({"selection":selection,"templateChecks":[
                        {"type":"600","case":"default","reason":"Rail: W is 600, expected a value at least 900"}]}),&mut out),
                    _ => {
                        if board == 4 { editor.part = "box".into(); }
                        if board == 7 { editor.role = "plate".into(); }
                        editor.inspector(ui,&selection,&mut out);
                    }
                }
            });
            for label in expected {
                assert!(
                    labels.iter().any(|s| s == label),
                    "A{board}: missing {label:?} in {labels:?}"
                );
            }
        }
    }

    #[test]
    fn a_failure_names_the_least_value_and_a_type_is_labelled_on_its_copy() {
        assert_eq!(least_value("Right leg: W >= 900 (W is 600, expected a value at least 900)"), Some(("W".into(), 900.)));
        assert_eq!(least_value("Unknown name missing"), None);
        assert_eq!(outside_range("W outside [1200,2400]"), Some(("W".into(), 1200., 2400.)));
        let d = json!({"template":{"name":"Workbench","types":{"v":1,"columns":[{"key":"W","kind":"length"}],"rows":[{"id":"1200","values":{"W":1200}}]}},
            "params":[{"key":"N","name":"Shelf slats","scope":"formula"}],"results":[{"type":"1200","values":{"N":7}}]});
        assert_eq!(hover_words(&d, "1200"), "Workbench 1200 · 7 shelf slats");
        let t = json!({"values":{"contents":[{"key":"top","name":"Top","box":{"size":["W","D",40]}},{"key":"leg","name":"Leg","box":{"size":[40,40,"H - 40"]}}],
            "stretch":[{"param":"W"}],"ifc":{"map":[{"from":"W","to":"Pset_FurnitureTypeCommon.NominalLength"}]},
            "params":[{"key":"N","name":"Slats","expr":"floor((W - 100) / 150)"}]}});
        assert_eq!(readers(&t, "W"), ["Top", "the split plane", "IFC Pset_FurnitureTypeCommon.NominalLength", "Slats"]);
    }

    #[test]
    fn the_popup_says_what_moves_and_where_the_value_goes() {
        use crate::ui::value_field::{consequence, grouped, key_for};
        let split = json!({"first":"Leg ×2","second":"Leg ×2, Rail ×2 and Shelf slats","split":"Top"});
        assert_eq!(consequence(&split, 0, true, 0, Some(1800.)),
            "Leg ×2, Rail ×2 and Shelf slats move. Top stretches. 1 800 becomes type 1 800.");
        assert_eq!(consequence(&split, 2, false, 0, Some(1800.)),
            "Leg ×2 and Leg ×2, Rail ×2 and Shelf slats move apart. Top stretches. Each copy keeps 1 800 until it is changed.");
        assert_eq!(grouped(900.), "900");
        assert_eq!(key_for("Width", &[]), "W");
        assert_eq!(key_for("Width", &["W".into()]), "Wi");
        assert_eq!(key_for("Depth", &["D".into(), "De".into()]), "Dep");
    }

    #[test]
    fn formula_completion_uses_keys_and_replaces_at_cursor() {
        let data = json!({"params":[{"key":"Width"}],"roles":[{"key":"host"}]});
        let text = "=ceil(Wid / host.th";
        let vocab = vocabulary(&data);
        let first = complete(text, 9, &vocab);
        assert!(first
            .iter()
            .any(|c| c.insert == "Width" && &text[c.replace.clone()] == "Wid"));
        assert!(complete(text, text.len(), &vocab)
            .iter()
            .any(|c| c.insert == "host.thickness"));
    }
}
