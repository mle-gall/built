//! The inspector's Component section (UX pass 8, boards C1–C4, D1, E3):
//! Component = `item | type` as one split control with the type list at
//! the type part; Type values (the table's columns: set by the type, Custom
//! when edited here) and This copy (every other parameter); an imported
//! family's values are read-only, with what a type changes said plainly.
//!
//! The data is `selection.component` (`component_info` in the core for a
//! parametric copy, `library_host::family_info` for an imported family);
//! the actions go back as `component.<verb>` (`inspector_host`).
use super::{label, send};
use crate::library_view::types as lv;
use crate::ui::{kit, tokens};
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Default, Clone)]
pub(super) struct Component {
    pub data: Value,
    open: bool,
    filters: HashMap<String, String>,
    field: String,
    cursor: Option<String>,
    /// A swap of a Custom copy waits for its answer (keep the edits or not).
    asking: Option<String>,
}

impl Component {
    pub fn set(&mut self, data: &Value) {
        if data.is_null() {
            *self = Self::default();
            return;
        }
        if self.data["owners"] != data["owners"] || self.data["template"] != data["template"] {
            *self = Self::default();
        }
        self.data = data.clone();
    }

    pub fn asking(&self) -> bool {
        self.asking.is_some()
    }

    pub fn draw(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>, layers: &mut Vec<egui::Id>) {
        if !self.data.is_object() {
            return;
        }
        let d = self.data.clone();
        let owners = d["owners"].clone();
        let n = owners.as_array().map_or(0, Vec::len);
        if d["missing"] == true {
            kit::disclosure(ui, "component record", "Component", true, |ui| {
                ui.label(egui::RichText::new("Its template is missing from this model.").font(tokens::meta()).color(tokens::WARN));
            });
            return;
        }
        if d["mixed"] == true {
            return;
        }
        if d["kind"] == "plain" {
            kit::disclosure(ui, "component record", "Parameters", true, |ui| {
                let copies = d["copies"].as_u64().unwrap_or(1);
                let words = if copies > 1 { format!("None yet · {copies} copies would follow") } else { "None yet".to_owned() };
                ui.label(egui::RichText::new(words).font(tokens::meta()).color(tokens::DIM));
                if kit::quiet(ui, "Make parametric…").on_hover_text("Width, Depth and Height from its size, each with a stretch plane; its current size becomes the first type, so placed copies do not change").clicked() {
                    send(out, "component.make", json!({"owners": owners}));
                }
            });
            return;
        }
        let family = d["kind"] == "family";
        let custom = d["custom"].as_u64().unwrap_or(0);
        let has_table = d["table"].is_object();
        kit::disclosure(ui, "component record", "Component", true, |ui| {
            kit::property_control(ui, "Component", |ui| {
                let (_, b) = kit::split_type(ui, label(&d["name"]), label(&d["shown"]), custom > 0 && n == 1, has_table);
                if b.clicked() && has_table {
                    self.open = !self.open;
                    self.cursor = d["ids"][0].as_str().map(String::from);
                }
            });
            if custom > 0 && n == 1 {
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 22.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    kit::status_chip(ui, "Custom", tokens::WARN);
                });
            }
            // Honesty first (board D1): what another type changes here.
            if let Some(g) = d["geometry_label"].as_str() {
                kit::property_control(ui, "Geometry", |ui| {
                    kit::status_chip(ui, g, if d["geometry"] == "follows" || d["geometry"] == "stretched" { tokens::ACCENT } else { tokens::DIM });
                });
            }
            if let Some(w) = d["notice"].as_str() {
                ui.label(egui::RichText::new(w).font(tokens::meta()).color(tokens::WARN));
                if d["find_folder"] == true && kit::quiet(ui, "Find the folder…").clicked() {
                    send(out, "component.find_folder", json!({"owners": owners}));
                }
            }
            if self.open && has_table {
                self.list(ui, out, &d, layers);
            }
            if let Some(id) = self.asking.clone() {
                ui.label(egui::RichText::new("Keep this copy's edited values on the new type?").font(tokens::meta()).color(tokens::DIM));
                ui.horizontal_wrapped(|ui| {
                    if kit::quiet(ui, "Keep the edits").clicked() {
                        self.asking = None;
                        send(out, "component.swap", json!({"owners": owners, "id": id, "keep": true}));
                    }
                    if kit::quiet(ui, "Use the type's values").clicked() {
                        self.asking = None;
                        send(out, "component.swap", json!({"owners": owners, "id": id, "keep": false}));
                    }
                });
            }
            // Hosting is a role the component declares (docs/components.md
            // §2a): free, or placed into a face of a wall, a slab or a roof.
            if !family && d["kind"] == "component" {
                let hosts: Vec<&str> = d["hosts"].as_array().into_iter().flatten().filter_map(|h| h.as_str()).collect();
                let options = [("Free", ""), ("Wall", "IfcWall"), ("Slab", "IfcSlab"), ("Roof", "IfcRoof")];
                let at = options.iter().position(|(_, c)| !c.is_empty() && hosts.contains(c)).unwrap_or(0);
                kit::property_control(ui, "Hosted in", |ui| {
                    let names: Vec<&str> = options.iter().map(|o| o.0).collect();
                    let w = ui.available_width().min(220.);
                    if let Some(i) = kit::segmented(ui, &names, at, w) {
                        if i != at {
                            send(out, "component.host", json!({"owners": owners, "host": options[i].1}));
                        }
                    }
                });
            }
            let type_values = d["type_values"].as_array().cloned().unwrap_or_default();
            if !type_values.is_empty() {
                let sub = if family { "from the .rfa · data".to_owned() } else if n == 1 && custom > 0 { "edited here".into() } else { format!("from {}", label(&d["shown"])) };
                kit::disclosure(ui, "component type values", &format!("Type values · {sub}"), true, |ui| {
                    for v in &type_values {
                        // A family's stretched values are editable (decision 4).
                        self.value_row(ui, out, &owners, v, (!family && n >= 1) || v["editable"] == true);
                    }
                    if family {
                        ui.label(egui::RichText::new(label(&d["readonly"])).font(tokens::meta()).color(tokens::FAINT));
                    }
                });
            }
            let copy_values = d["copy_values"].as_array().cloned().unwrap_or_default();
            if !copy_values.is_empty() {
                kit::disclosure(ui, "component copy values", "This copy", true, |ui| {
                    for v in &copy_values {
                        self.value_row(ui, out, &owners, v, true);
                    }
                });
            }
            for f in d["failures"].as_array().into_iter().flatten() {
                ui.label(egui::RichText::new(label(f)).font(tokens::meta()).color(tokens::WARN));
            }
            ui.horizontal_wrapped(|ui| {
                if n == 1 && custom > 0 {
                    let to = if family { label(&d["shown"]).to_owned() } else { label(&d["type_label"]).to_owned() };
                    if kit::quiet(ui, &format!("Revert to {to}")).clicked() {
                        send(out, "component.revert", json!({"owners": owners}));
                    }
                    if !family && kit::quiet(ui, "Save as type…").clicked() {
                        send(out, "component.save_type", json!({"owners": owners}));
                    }
                }
                if kit::quiet(ui, "Select same type").clicked() {
                    send(out, "component.select", json!({"owners": owners, "same": "type"}));
                }
                if !family && d["can_swap"] == true && kit::quiet(ui, "Swap component…").clicked() {
                    send(out, "component.swap_item", json!({"owners": owners}));
                }
                if !family && kit::quiet(ui, "Try values").clicked() {
                    send(out, "component.try", json!({"owners": owners}));
                }
                // Board B2: a plane bound to a parameter, drawn on the copy.
                if !family && n == 1 && d["drawn"] == true && kit::quiet(ui, "Add stretch plane")
                    .on_hover_text("Click a face of the copy, then click or type how far in the plane goes · Tab: which side moves · S: symmetric").clicked() {
                    send(out, "component.stretch_tool", json!({"owners": owners}));
                }
            });
            // Swap component… (board C3): each other item with what carries
            // and what is lost, before anything changes.
            if let Some(choices) = d["swap"].as_array() {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.label(egui::RichText::new("Swap to another component").font(tokens::meta()).color(tokens::DIM));
                    if choices.is_empty() {
                        ui.label(egui::RichText::new("No other component in the Library or this model").font(tokens::meta()).color(tokens::FAINT));
                    }
                    for c in choices {
                        let carry: Vec<&str> = c["carry"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).collect();
                        let lose: Vec<&str> = c["lose"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).collect();
                        let mut sub = if carry.is_empty() { "Nothing carries".to_owned() } else { format!("Keeps {}", carry.join(", ")) };
                        if !lose.is_empty() {
                            sub.push_str(&format!(" · loses {}", lose.join(", ")));
                        }
                        let title = if label(&c["type_label"]).is_empty() { label(&c["name"]).to_owned() } else { format!("{} · {}", label(&c["name"]), label(&c["type_label"])) };
                        let (state, tone) = if lose.is_empty() { ("all carry".to_owned(), "ok") } else { (format!("loses {}", lose.len()), "warn") };
                        let r = kit::task_row(ui, &title, &sub, &state, tone, false).on_hover_text(&sub);
                        if r.clicked() {
                            send(out, "component.swap_to", json!({"owners": owners, "key": c["key"]}));
                        }
                    }
                });
            }
            if let Some(cases) = d["tried"].as_array().filter(|c| !c.is_empty()) {
                let failed: Vec<&Value> = cases.iter().filter(|c| !label(&c[1]).is_empty()).collect();
                let words = if failed.is_empty() { format!("{} cases ok", cases.len()) } else { format!("{} ok · {} to check", cases.len() - failed.len(), failed.len()) };
                ui.label(egui::RichText::new(words).font(tokens::meta()).color(if failed.is_empty() { tokens::ACCENT } else { tokens::WARN }));
                for c in failed {
                    kit::prop_row(ui, label(&c[0]), label(&c[1]));
                }
            }
        });
    }

    /// One parameter: a number field, a choice as segments, a material or
    /// text field; read-only when `editable` is false or it is computed.
    fn value_row(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>, owners: &Value, v: &Value, editable: bool) {
        let title = label(&v["label"]).to_owned();
        let key = label(&v["key"]).to_owned();
        let unit = label(&v["unit"]).to_owned();
        let kind = label(&v["kind"]).to_owned();
        // Only a number can be a formula; a choice's or a text's default is a value.
        let computed = v["computed"] == true && !matches!(kind.as_str(), "choice" | "material" | "text");
        if !editable || computed || v["mixed"] == true {
            let value = label(&v["value"]);
            let shown = if unit.is_empty() || unit == "count" || value.is_empty() { value.to_owned() } else { format!("{value} {unit}") };
            kit::prop_row(ui, &title, &if computed { format!("{shown}  = formula") } else { shown });
            return;
        }
        let choices: Vec<String> = v["choices"].as_array().into_iter().flatten().filter_map(|c| c.as_str().map(String::from)).collect();
        if kind == "choice" && !choices.is_empty() && choices.len() <= 5 {
            kit::property_control(ui, &title, |ui| {
                let at = choices.iter().position(|c| c == label(&v["value"])).unwrap_or(0);
                let names: Vec<&str> = choices.iter().map(String::as_str).collect();
                let w = ui.available_width().min(220.);
                if let Some(i) = kit::segmented(ui, &names, at, w) {
                    send(out, "component.set", json!({"owners": owners, "values": {key.clone(): choices[i]}}));
                }
            });
            return;
        }
        if matches!(kind.as_str(), "choice" | "material" | "text") {
            kit::property_control(ui, &title, |ui| {
                let id = ui.make_persistent_id(("component text", &key));
                let mut text = ui.data(|m| m.get_temp::<String>(id)).unwrap_or_else(|| label(&v["value"]).to_owned());
                let r = ui.add(kit::field(&mut text));
                if r.changed() {
                    ui.data_mut(|m| m.insert_temp(id, text.clone()));
                }
                if r.lost_focus() {
                    ui.data_mut(|m| m.remove::<String>(id));
                    if text.trim() != label(&v["value"]) && !text.trim().is_empty() {
                        send(out, "component.set", json!({"owners": owners, "values": {key.clone(): text.trim()}}));
                    }
                }
            });
            return;
        }
        kit::property_control(ui, &title, |ui| {
            let old: f64 = label(&v["value"]).replace('\u{2009}', "").parse().unwrap_or(0.);
            let id = ui.make_persistent_id(("component value", &key));
            let mut value = ui.data(|m| m.get_temp(id)).unwrap_or(old);
            let suffix = if unit.is_empty() || unit == "count" { String::new() } else { format!(" {unit}") };
            let r = ui.add(kit::number(&mut value, &suffix));
            if r.changed() {
                ui.data_mut(|m| m.insert_temp(id, value));
            }
            if r.lost_focus() || r.drag_stopped() {
                ui.data_mut(|m| m.remove::<f64>(id));
                if (value - old).abs() > 1e-9 {
                    send(out, "component.set", json!({"owners": owners, "values": {key.clone(): value}}));
                }
            }
            if v["custom"] == true {
                ui.painter().circle_filled(egui::pos2(ui.max_rect().right() - 6., ui.max_rect().center().y), 3., tokens::WARN);
            }
        });
        if let Some([lo, hi]) = v["range"].as_array().and_then(|a| <[Value; 2]>::try_from(a.clone()).ok()) {
            let _ = (lo, hi);
        }
    }

    /// The type list at the type part: filter, chips, ↑↓ Enter Esc.
    fn list(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>, d: &Value, _layers: &mut Vec<egui::Id>) {
        let Ok(t) = serde_json::from_value::<built_types::Table>(d["table"].clone()) else { return };
        let name = label(&d["name"]).to_owned();
        let rows: Vec<usize> = lv::visible(&t, &name, &self.filters, &self.field).into_iter().filter(|&i| !t.rows[i].hidden).collect();
        let current = d["ids"].as_array().and_then(|a| (a.len() == 1).then(|| a[0].as_str()).flatten()).map(String::from);
        let mut spec = lv::list(&t, &name, label(&d["template"]), &rows, self.cursor.as_deref(), current.as_deref(), None, &self.filters, &self.field, false, 4);
        spec.title = name.clone();
        spec.sub = d["list_sub"].as_str().map(String::from).unwrap_or_else(|| format!("{} types", t.rows.len()));
        spec.keys = "↑↓ · Enter · Esc".into();
        spec.visible = 10;
        spec.reveal = true;
        let mut events = Vec::new();
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.set_max_width(ui.available_width() - 2.0 * tokens::SPACE_S);
            kit::type_list(ui, "inspector component types", &spec, true, &mut events);
            if let Some(more) = d["elsewhere"].as_str() {
                ui.label(egui::RichText::new(more).font(tokens::meta()).color(tokens::FAINT));
            }
        });
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.open = false;
        }
        let owners = d["owners"].clone();
        for e in events {
            match e {
                kit::TypeEvent::Select(id) => self.cursor = Some(id),
                kit::TypeEvent::Activate(id) => {
                    self.open = false;
                    if d["custom"].as_u64().unwrap_or(0) > 0 && d["kind"] != "family" {
                        self.asking = Some(id);
                    } else {
                        send(out, "component.swap", json!({"owners": owners, "id": id, "keep": false}));
                    }
                }
                kit::TypeEvent::Filter(k, v) => {
                    self.filters.insert(k, v);
                }
                kit::TypeEvent::Field(v) => self.field = v,
                _ => {}
            }
        }
    }
}
