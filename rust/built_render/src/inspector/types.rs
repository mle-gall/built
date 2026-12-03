//! The inspector's Type section (docs/general-base.md, Types; boards B1–B3,
//! C1–C4): Profile = `item | type` as one split control, the type list at
//! the type part, the type's values with their spread over a selection,
//! Custom with Save as type… and Revert, Select same type or item.
//!
//! The data is `selection.types` (library_host/types.rs `selection`); the
//! actions go back as `types.<verb>` (`inspector_action`).
use super::{label, send};
use crate::library_view::types as lv;
use crate::ui::{kit, tokens};
use serde_json::{json, Value};
use std::collections::HashMap;

/// What the section keeps between frames (egui memory keeps the rest).
#[derive(Default, Clone)]
pub(super) struct Types {
    pub data: Value,
    /// The type list is open.
    open: bool,
    filters: HashMap<String, String>,
    field: String,
    /// The highlighted row while the list is open.
    cursor: Option<String>,
    /// Every column in the list (Show all columns), else the dock's few.
    all: bool,
    /// The type last sent as the model's preview (the hovered row).
    previewing: Option<String>,
    /// A swap of a Custom member waits for its answer (board C4).
    asking: Option<String>,
    /// The question opened this frame: the Enter that picked the type must
    /// not also answer it.
    asked_now: bool,
    /// Save as type…'s form is open: (key, aliases, destination, use for all).
    saving: Option<(String, String, usize, bool)>,
}

const DESTS: [(&str, &str); 3] = [("model", "This model"), ("project", "This project"), ("mine", "My library")];

impl Types {
    pub fn set(&mut self, data: &Value) {
        if data.is_null() {
            *self = Self::default();
            return;
        }
        let same = self.data["owners"] == data["owners"] && self.data["item_uid"] == data["item_uid"];
        if !same {
            *self = Self::default();
        }
        self.data = data.clone();
        if data["open_list"] == true {
            self.open = true;
            self.cursor = data["ids"][0].as_str().map(String::from);
        }
    }

    pub fn asking(&self) -> bool {
        self.asking.is_some()
    }
    #[cfg(test)]
    pub fn ask_for_test(&mut self, id: &str) {
        self.asking = Some(id.into());
    }

    pub fn draw(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>, layers: &mut Vec<egui::Id>) {
        if !self.data.is_object() {
            return;
        }
        let d = self.data.clone();
        let owners = d["owners"].clone();
        let n = owners.as_array().map_or(0, Vec::len);
        let custom = d["custom"].as_u64().unwrap_or(0);
        let one_item = d["one_item"] == true;
        kit::disclosure(ui, "type record", "Type", true, |ui| {
            kit::property_control(ui, "Profile", |ui| {
                let shown = label(&d["shown"]).to_owned();
                let (a, b) = kit::split_type(ui, label(&d["item_name"]), if one_item { &shown } else { "—" }, custom > 0 && n == 1, one_item);
                if b.clicked() {
                    self.open = !self.open;
                    self.cursor = d["ids"][0].as_str().map(String::from);
                }
                if !one_item {
                    b.on_hover_text("Pick one item first");
                }
                // The item part: the pack's other series of the same family.
                let siblings: Vec<(String, String)> = d["siblings"].as_array().into_iter().flatten()
                    .filter_map(|s| Some((s[0].as_str()?.to_owned(), s[1].as_str()?.to_owned()))).collect();
                let pop = ui.make_persistent_id("type item part");
                if a.clicked() {
                    ui.memory_mut(|m| m.toggle_popup(pop));
                }
                egui::popup::popup_below_widget(ui, pop, &a, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                    ui.set_min_width(140.);
                    layers.push(ui.layer_id().id);
                    for (key, name) in &siblings {
                        if ui.selectable_label(name == label(&d["item_name"]), name).clicked() {
                            // HEA → HEB keeps the size when HEB has it.
                            send(out, "types.retarget", json!({"owners": owners, "item": key, "label": d["counts"][0][1]}));
                        }
                    }
                });
            });
            // On its own line: beside the split control it ran past the
            // dock's edge and widened the whole inspector.
            if custom > 0 && n == 1 {
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 22.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    kit::status_chip(ui, "Custom", tokens::WARN);
                });
            }
            if self.open && one_item {
                self.list(ui, out, &d);
            }
            if let Some(id) = self.asking.clone() {
                self.ask(ui, out, &d, &id);
            }
            if self.saving.is_some() {
                self.save_form(ui, out, &d);
            }
            // Types used, with counts (a chip narrows the selection).
            if n > 1 {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new("Types used").font(tokens::meta()).color(tokens::DIM));
                    for c in d["counts"].as_array().into_iter().flatten() {
                        if kit::filter_chip(ui, &format!("{} × {}", label(&c[1]), c[2]), false) {
                            send(out, "types.select", json!({"item_uid": d["item_uid"], "ids": [c[0].clone()], "same": "type"}));
                        }
                    }
                });
            }
            // The values: driven ones editable (an edit makes the member Custom).
            let values = d["values"].as_array().cloned().unwrap_or_default();
            if !values.is_empty() {
                let sub = if n == 1 && custom > 0 { "edited here".to_owned() } else if n == 1 { format!("from {}", label(&d["shown"])) } else { format!("from {}", label(&d["item_name"])) };
                kit::disclosure(ui, "type values", &format!("Type values · {sub}"), true, |ui| {
                    for v in &values {
                        let unit = label(&v["unit"]).to_owned();
                        let title = label(&v["label"]).to_owned();
                        if v["driven"] == true && n == 1 && v["mixed"] != true {
                            kit::property_control(ui, &title, |ui| {
                                let old: f64 = label(&v["value"]).parse().unwrap_or(0.);
                                let id = ui.make_persistent_id(("type value", label(&v["key"])));
                                let mut value = ui.data(|m| m.get_temp(id)).unwrap_or(old);
                                let r = ui.add(kit::number(&mut value, &format!(" {unit}")));
                                if r.changed() {
                                    ui.data_mut(|m| m.insert_temp(id, value));
                                }
                                if r.lost_focus() || r.drag_stopped() {
                                    ui.data_mut(|m| m.remove::<f64>(id));
                                    if value != old && value > 0. {
                                        send(out, "types.edit", json!({"owners": owners, "param": v["param"], "value": value}));
                                    }
                                }
                                if v["edited"] == true {
                                    ui.painter().circle_filled(egui::pos2(ui.max_rect().right() - 6., ui.max_rect().center().y), 3., tokens::WARN);
                                    r.on_hover_text(format!("{} on the type", label(&v["listed"])));
                                }
                            });
                        } else {
                            let value = if unit.is_empty() { label(&v["value"]).to_owned() } else { format!("{} {unit}", label(&v["value"])) };
                            kit::prop_row(ui, &title, &value);
                        }
                    }
                });
            }
            ui.horizontal_wrapped(|ui| {
                if n == 1 && custom > 0 {
                    if kit::quiet(ui, "Save as type…").clicked() {
                        self.saving = Some((label(&d["suggested"]).to_owned(), String::new(), 0, false));
                    }
                    if kit::quiet(ui, &format!("Revert to {}", label(&d["counts"][0][1]))).clicked() {
                        send(out, "types.revert", json!({"owners": owners}));
                    }
                }
                if d["hostable"] == true && kit::quiet(ui, "Cut its opening in its host").clicked() {
                    send(out, "types.host", json!({"owners": owners}));
                }
                if kit::quiet(ui, "Select same type").clicked() {
                    send(out, "types.select", json!({"item_uid": d["item_uid"], "ids": d["ids"], "same": "type"}));
                }
                if kit::quiet(ui, "Select same item").clicked() {
                    send(out, "types.select", json!({"item_uid": d["item_uid"], "ids": d["ids"], "same": "item"}));
                }
            });
            if d["legacy"] == true {
                ui.label(egui::RichText::new("Placed before Types: picking a type links it to its item").font(tokens::meta()).color(tokens::FAINT));
            }
        });
    }

    /// The type list at the type part (board B2): filter, chips,
    /// neighbours, ↑↓ Enter Esc.
    fn list(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>, d: &Value) {
        let Ok(t) = serde_json::from_value::<built_types::Table>(d["table"].clone()) else { return };
        let name = label(&d["item_name"]).to_owned();
        let rows: Vec<usize> = lv::visible(&t, &name, &self.filters, &self.field).into_iter().filter(|&i| !t.rows[i].hidden).collect();
        let current = d["ids"].as_array().and_then(|a| (a.len() == 1).then(|| a[0].as_str()).flatten()).map(String::from);
        let mut spec = lv::list(&t, &name, label(&d["item_key"]), &rows, self.cursor.as_deref(), current.as_deref(), None, &self.filters, &self.field, self.all, if self.all { 0 } else { 4 });
        spec.title = name.clone();
        spec.sub = format!("{} types", t.rows.len());
        spec.keys = "↑↓ · Enter · Esc".into();
        spec.visible = 10;
        spec.reveal = true;
        spec.actions = vec![("custom".into(), "Custom values…".into(), "C".into()), ("library".into(), format!("Open {name} in the Library"), String::new())];
        let mut events = Vec::new();
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            // Inside the dock: the frame's margins come off the list's width.
            ui.set_max_width(ui.available_width() - 2.0 * tokens::SPACE_S);
            kit::type_list(ui, "inspector types", &spec, true, &mut events);
            // The consequence of the highlighted type, in words.
            if let (Some(c), Some(cur)) = (self.cursor.as_deref(), current.as_deref()) {
                if c != cur {
                    if let (Some((_, a)), Some((_, b))) = (t.find(cur), t.find(c)) {
                        let mass = |r: &built_types::TypeRow| r.values.get("mass").and_then(built_types::number_of);
                        let words = match (mass(a), mass(b)) {
                            (Some(x), Some(y)) => format!("{} · {}{} kg/m", t.type_name(&name, b), if y >= x { "+" } else { "−" }, built_types::show_number((y - x).abs())),
                            _ => t.type_name(&name, b),
                        };
                        ui.label(egui::RichText::new(words).font(tokens::meta()).color(tokens::ACCENT));
                    }
                }
            }
        });
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.open = false;
        }
        if !self.open && self.previewing.take().is_some() {
            send(out, "types.preview", json!({"owners": d["owners"], "item": d["item_key"], "id": null}));
        }
        let owners = d["owners"].clone();
        for e in events {
            match e {
                kit::TypeEvent::Select(id) => {
                    // The highlighted type (↑↓ or a click) ghosts on the model too.
                    if self.previewing.as_deref() != Some(id.as_str()) {
                        self.previewing = Some(id.clone());
                        send(out, "types.preview", json!({"owners": owners, "item": d["item_key"], "id": id}));
                    }
                    self.cursor = Some(id);
                }
                kit::TypeEvent::Activate(id) => {
                    self.open = false;
                    if d["custom"].as_u64().unwrap_or(0) > 0 {
                        self.asking = Some(id);
                        self.asked_now = true;
                    } else {
                        send(out, "types.swap", json!({"owners": owners, "item": d["item_key"], "id": id, "keep": false}));
                    }
                }
                kit::TypeEvent::Filter(k, v) => {
                    self.filters.insert(k, v);
                }
                kit::TypeEvent::Field(v) => self.field = v,
                kit::TypeEvent::More => self.all = !self.all,
                kit::TypeEvent::Hover(h) => {
                    // The hovered row (else the highlighted one) ghosts on the model.
                    let want = h.or_else(|| self.cursor.clone());
                    if want != self.previewing {
                        self.previewing = want.clone();
                        send(out, "types.preview", json!({"owners": owners, "item": d["item_key"], "id": want}));
                    }
                }
                kit::TypeEvent::Action(a) if a == "custom" => {
                    self.open = false;
                }
                kit::TypeEvent::Action(a) if a == "library" => {
                    self.open = false;
                    send(out, "types.library", json!({"item": d["item_key"]}));
                }
                _ => {}
            }
        }
    }

    /// Swapping a Custom member: keep the edit or not, asked once (C4).
    fn ask(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>, d: &Value, id: &str) {
        let Ok(t) = serde_json::from_value::<built_types::Table>(d["table"].clone()) else { return };
        let name = label(&d["item_name"]).to_owned();
        let to = t.find(id).map(|(_, r)| t.type_name(&name, r)).unwrap_or_default();
        let edits: Vec<String> = d["values"].as_array().into_iter().flatten().filter(|v| v["edited"] == true && v["computed"] != true).map(|v| format!("{} {}", label(&v["label"]), label(&v["value"]))).collect();
        let owners = d["owners"].clone();
        let keys = !std::mem::take(&mut self.asked_now);
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.set_max_width(ui.available_width() - 2.0 * tokens::SPACE_S);
            let n = d["custom"].as_u64().unwrap_or(0);
            let total = owners.as_array().map_or(0, Vec::len);
            ui.label(egui::RichText::new(if total > 1 { format!("{n} of {total} have edits") } else { format!("This member has {} edited value{} ({})", edits.len(), if edits.len() == 1 { "" } else { "s" }, edits.join(", ")) }).font(tokens::body()));
            ui.label(egui::RichText::new(format!("You picked {to}. Keep the edit on top of it?")).font(tokens::meta()).color(tokens::DIM));
            if kit::panel_button(ui, &format!("Use {to} as listed"), "↩", 1, None).clicked() || (keys && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                send(out, "types.swap", json!({"owners": owners, "item": d["item_key"], "id": id, "keep": false}));
                self.asking = None;
            }
            // The edits are named above; the button stays one short line.
            if kit::quiet(ui, &format!("Keep the edit{} on {to}", if edits.len() == 1 { "" } else { "s" })).clicked() {
                send(out, "types.swap", json!({"owners": owners, "item": d["item_key"], "id": id, "keep": true}));
                self.asking = None;
            }
            if kit::quiet(ui, "Cancel").clicked() || (keys && ui.input(|i| i.key_pressed(egui::Key::Escape))) {
                self.asking = None;
            }
        });
    }

    /// Save as type… (C2): the key suggested from the change, aliases, where
    /// to keep it, and whether the other members of the old type follow.
    fn save_form(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>, d: &Value) {
        let Some((key, aliases, dest, all)) = self.saving.as_mut() else { return };
        let mut done = None;
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.set_max_width(ui.available_width() - 2.0 * tokens::SPACE_S);
            ui.label(egui::RichText::new(format!("Save as type · {}", label(&d["item_name"]))).font(tokens::title()));
            kit::property_control(ui, "Key", |ui| {
                ui.add(egui::TextEdit::singleline(key).desired_width(140.));
            });
            ui.label(egui::RichText::new("The key must be new in the item; suggested from the change.").font(tokens::meta()).color(tokens::FAINT));
            kit::property_control(ui, "Aliases", |ui| {
                ui.add(egui::TextEdit::singleline(aliases).hint_text("optional").desired_width(140.));
            });
            kit::property_control(ui, "Keep in", |ui| {
                let names: Vec<&str> = DESTS.iter().map(|d| d.1).collect();
                if let Some(i) = kit::segmented(ui, &names, *dest, ui.available_width()) {
                    *dest = i;
                }
            });
            ui.label(egui::RichText::new("A pack's own rows stay read-only: the type is added beside them, marked as yours, and survives pack updates.").font(tokens::meta()).color(tokens::FAINT));
            ui.checkbox(all, "Use it for the other members of the same type too");
            ui.horizontal(|ui| {
                if kit::quiet(ui, "Cancel").clicked() {
                    done = Some(false);
                }
                if kit::panel_button(ui, "Save type", "↩", 1, None).clicked() {
                    done = Some(true);
                }
            });
        });
        if let Some(save) = done {
            if save {
                send(out, "types.save", json!({"owners": d["owners"], "item": d["item_key"], "key": key, "aliases": aliases, "dest": DESTS[*dest].0, "use": if *all { "all" } else { "this" }}));
            }
            self.saving = None;
        }
    }
}
