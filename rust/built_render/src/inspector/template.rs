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
            let expression = text(&p["expr"]);
            let name = p["name"].as_str().unwrap_or(label(k));
            let shown = if formula {
                format!("={expression}")
            } else {
                expression
            };
            if let Some(value) = field(ui, name, &shown, &vocab) {
                set_expression(out, p, &value);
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

fn set_expression(out: &mut Vec<String>, param: &Value, value: &str) {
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
        op(out, "param_set", &param["key"], json!({"expr":literal}));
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
                                    "limits" => text(&p["limits"]["range"]),
                                    _ => text(&p[key]),
                                };
                                if let Some(value) = edit_cell(ui, None, &shown, &vocab) {
                                    if key == "expr" {
                                        set_expression(out, p, &value);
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

impl Editor {
    pub fn inspector(&mut self, ui: &mut Ui, selection: &Value, out: &mut Vec<String>) {
        let d = &selection["templateEditor"];
        let t = &d["template"];
        kit::caption_plain(ui, label(&t["name"]));
        if let Some(error) = selection["templateError"].as_str() {
            ui.colored_label(tokens::ERROR, error);
        }
        let done = if selection["templateError"].is_string() {
            "Done without it"
        } else {
            "Done"
        };
        ui.horizontal(|ui| {
            if kit::quiet(ui, "Cancel").clicked() {
                send(out, "template.cancel", Value::Null);
            }
            if kit::sheet_button(ui, done, "", 1) {
                send(out, "template.done", Value::Null);
            }
        });
        let parts = rows(&t["values"]["contents"]);
        if let Some(part) = parts
            .iter()
            .find(|p| p["name"].is_string() && p["name"] == selection["partName"])
        {
            self.part = text(&part["key"]);
        }
        if let Some(part) = parts.iter().find(|p| p["key"] == self.part) {
            if kit::quiet(ui, "Back to template").clicked() {
                self.part.clear();
                send(out, "template.focus", Value::Null);
            }
            kit::caption_plain(ui, label(&part["name"]));
            kit::caption_plain(ui, "Show when");
            if let Some(v) = kit::condition_field(ui, label(&part["when"])) {
                op(out, "part_when", &part["key"], json!(v));
            }
            for (name, value) in part["fields"].as_object().into_iter().flatten() {
                let shown = value
                    .as_str()
                    .map_or_else(|| text(value), |v| format!("={v}"));
                if let Some(v) = field(ui, name, &shown, &vocabulary(d)) {
                    send(
                        out,
                        "template.op",
                        json!({"op":"part_field","key":part["key"],"field":name,"value":v}),
                    );
                }
            }
            for (section, paths) in [
                ("box", vec!["at", "size"]),
                ("repeat", vec!["count", "step"]),
            ] {
                for path in paths {
                    let val = &part[section][path];
                    let fields = if val.is_array() {
                        rows(val)
                            .iter()
                            .enumerate()
                            .map(|(i, v)| (format!("{section}.{path}.{i}"), v))
                            .collect()
                    } else if !val.is_null() {
                        vec![(format!("{section}.{path}"), val)]
                    } else {
                        vec![]
                    };
                    for (name, v) in fields {
                        let shown =
                            if let Some(s) = v.as_str().filter(|s| s.parse::<f64>().is_err()) {
                                format!("={s}")
                            } else {
                                text(v)
                            };
                        if let Some(value) = field(ui, &name, &shown, &vocabulary(d)) {
                            send(
                                out,
                                "template.op",
                                json!({"op":"part_field","key":part["key"],"field":name,"value":value}),
                            );
                        }
                    }
                }
            }
            return;
        }
        kit::disclosure(ui, "template params", "Parameters", true, |ui| {
            parameters(ui, d, out);
            if let Some(key) = field(ui, "Add parameter", "", &Vocabulary::default()) {
                op(
                    out,
                    "param_add",
                    &json!(key),
                    json!({"key":key,"name":key,"kind":"number","expr":0}),
                );
            }
        });
        kit::disclosure(ui, "template roles", "Roles", true, |ui| {
            if let Some(key) = field(ui, "Add role", "", &Vocabulary::default()) {
                let assembly = d["use"] == "assembly";
                op(
                    out,
                    "role_set",
                    &json!(key),
                    json!({"name":key,"relation":if assembly {"part_of"} else {"meets"},
                    "count":if assembly {"many"} else {"one"},"files_as":{"class":"IfcMember"},
                    "order":rows(&d["roles"]).len(),"takes":""}),
                );
            }
            for role in rows(&d["roles"]) {
                ui.push_id(label(&role["key"]), |ui| {
                    kit::caption_plain(ui, label(&role["name"]));
                    if let Some(v) = kit::condition_field(ui, label(&role["takes"])) {
                        let mut r = role.clone();
                        r["takes"] = json!(v);
                        op(out, "role_set", &role["key"], r);
                    }
                });
            }
        });
        ui.horizontal(|ui| {
            if kit::quiet(ui, "Types").clicked() {
                self.drawer = true;
                self.tab = 0;
            }
            if kit::quiet(ui, "Try all").clicked() {
                self.drawer = true;
                send(out, "template.try", Value::Null);
            }
        });
        kit::disclosure(ui, "template record", "Record", true, |ui| {
            if let Some(class) = field(
                ui,
                "Class",
                label(&t["record"]["class"]),
                &Vocabulary::default(),
            ) {
                let mut record = t["record"].clone();
                record["class"] = json!(class);
                op(out, "record_set", &Value::Null, record);
            }
        });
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
        ui.horizontal(|ui| {
            if let Some(i) = kit::segmented(ui, &["Types", "Parameters"], self.tab, 180.) {
                self.tab = i;
            }
            if kit::quiet(ui, "Try all").clicked() {
                send(out, "template.try", Value::Null);
            }
            if ui
                .checkbox(&mut self.layout, crate::ui::tr("Lay out all types"))
                .changed()
            {
                send(out, "template.layout", json!(self.layout));
            }
            if kit::quiet(ui, "Close").clicked() {
                self.drawer = false;
                self.layout = false;
                send(out, "template.layout", json!(false));
            }
        });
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
        if self.tab == 0 && kit::quiet(ui, "Add type").clicked() {
            let id = next_id();
            let mut values = json!({});
            for p in rows(&d["params"]).iter().filter(|p| p["scope"] == "type") {
                values[label(&p["key"])] = p["expr"].clone();
            }
            op(
                out,
                "type_row_set",
                &json!(id),
                json!({"id":id,"values":values}),
            );
        }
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
                    .any(|v| v["type"] == r.id && v["reason"].is_string());
                let draft = type_rows
                    .iter()
                    .any(|v| v["id"] == r.id && v["draft"].is_object());
                r.cells.insert(
                    0,
                    if failed || draft {
                        format!("⚑ {}", r.id)
                    } else {
                        r.id.clone()
                    },
                );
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
                        result.map_or_else(String::new, |v| text(&v["values"][label(&p["key"])])),
                    );
                }
            }
            let mut events = Vec::new();
            hovered = kit::type_grid(ui, "template types", &grid, &mut events);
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
        if data["templateChecks"].is_array() {
            let checks = rows(&data["templateChecks"]);
            let mut failures = 0;
            for row in checks.iter().filter(|r| !r["reason"].is_null()) {
                failures += 1;
                ui.colored_label(
                    tokens::WARN,
                    format!(
                        "{} · {} · {}",
                        text(&row["type"]),
                        text(&row["case"]),
                        text(&row["reason"])
                    ),
                );
            }
            if failures != 0 && kit::quiet(ui, "Edit parameter limits").clicked() {
                self.tab = 1;
            }
            if failures == 0 {
                kit::caption_plain(ui, "All cases passed");
            }
        }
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
            "types":{"v":1,"columns":[{"key":"W","kind":"length"}],"rows":[{"id":"1200","values":{"W":1200}}]},
            "values":{"contents":[{"key":"box","name":"Drawer","when":"side == 'Left'","box":{"size":[1,2,3]}}]}});
        let mut d = json!({"template":template,"params":[],"roles":[]});
        for (board, expected) in [
            (1, vec!["Parameters", "Roles", "Types", "Record"]),
            (2, vec!["Make a parameter", "Set by", "Moves"]),
            (3, vec!["Slats", "1200", "8"]),
            (4, vec!["Show when", "side", "==", "'Left'"]),
            (5, vec!["Try all", "Lay out all types", "1200"]),
            (6, vec!["600 · default · Rail: width outside [900, 2400]"]),
            (7, vec!["Plate", "band", "'horizontal'"]),
        ] {
            d["params"] = json!([{"key":"N","name":"Slats","scope":"formula","expr":"W/150"}]);
            d["results"] = json!([{"type":"1200","values":{"N":8}}]);
            d["roles"] = json!([{"key":"plate","name":"Plate","takes":"band == 'horizontal'"}]);
            let selection = json!({"templateEditor":d});
            let labels = frame(|ui| {
                let mut editor = Editor::default();
                let mut out = vec![];
                match board {
                    2 => crate::ui::value_field::template_dimension(ui.ctx(),egui::pos2(32.,32.),&mut out),
                    5 | 6 => editor.table(ui,&json!({"selection":selection,"templateChecks":[
                        {"type":"600","case":"default","reason":"Rail: width outside [900, 2400]"}]}),&mut out),
                    _ => {
                        if board == 4 { editor.part = "box".into(); }
                        editor.inspector(ui,&selection,&mut out);
                    }
                }
            });
            for label in expected {
                assert!(
                    labels.iter().any(|s| s.trim_end_matches(" ›") == label),
                    "A{board}: missing {label:?} in {labels:?}"
                );
            }
        }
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
