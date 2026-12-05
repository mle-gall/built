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
    /// The Hosted in class picker: open, and its search.
    host_picker: bool,
    host_search: String,
    /// The Hosted detail menu is open.
    detail_picker: bool,
    /// Drive from… open on a part's number: (part, field, draft).
    drive: Option<(String, String, String)>,
}

/// A value row shows as text only when it cannot be edited here or is a
/// formula; a value that differs across the selection stays editable.
pub(super) fn read_only(v: &Value, editable: bool) -> bool {
    let kind = v["kind"].as_str().unwrap_or("");
    !editable || (v["computed"] == true && !matches!(kind, "choice" | "material" | "text"))
}

/// The number typed into a mixed field ("1 150 mm", "1150,5").
pub(super) fn typed_number(text: &str, unit: &str) -> Option<f64> {
    let t = text.trim();
    let t = if unit.is_empty() { t } else { t.trim_end_matches(unit).trim() };
    t.replace(['\u{2009}', ' '], "").replace(',', ".").parse().ok()
}

/// "IfcBuildingElementProxy" → "Building element proxy".
pub(crate) fn class_words(name: &str) -> String {
    built_types::kinds::class_words(name)
}

/// What a hosted detail cuts, said plainly.
pub(super) fn cuts_words(cuts: &str) -> &'static str {
    match cuts {
        "recess" => "cuts a recess",
        "interaction" => "changes assembly members",
        "none" => "cuts nothing",
        _ => "cuts an opening",
    }
}

/// The classes the Hosted in picker lists: the model's, most used first
/// (with their counts), then the IFC vocabulary's by name; `search`
/// filters both by class or words.
pub(super) fn host_rows<'a>(model: &'a [(String, u64)], vocabulary: &'a [String], search: &str) -> Vec<(&'a str, String)> {
    let needle = search.trim().to_lowercase();
    let hit = |c: &str| needle.is_empty() || c.to_lowercase().contains(&needle) || class_words(c).to_lowercase().contains(&needle);
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (c, n) in model {
        if c.is_empty() || !hit(c) || !seen.insert(c.as_str()) {
            continue;
        }
        out.push((c.as_str(), n.to_string()));
    }
    for c in vocabulary {
        if !hit(c) || !seen.insert(c.as_str()) {
            continue;
        }
        out.push((c.as_str(), String::new()));
    }
    out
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

    /// The Hosted detail row of a hosted copy: the details its host's class
    /// and its own take, each with what it cuts; picking one is one step.
    fn hosted_detail(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>, h: &Value, owners: &Value, layers: &mut Vec<egui::Id>) {
        if h["gone"] == true {
            ui.label(egui::RichText::new("Its host is gone · it stays where it is, linked to nothing (Undo brings the host back)").font(tokens::meta()).color(tokens::WARN));
            return;
        }
        let details = h["details"].as_array().cloned().unwrap_or_default();
        if details.is_empty() && h["problem"].is_null() {
            return;
        }
        let now = details.iter().position(|d| d["uid"] == h["detail"]);
        let explicit_none = h["interaction_none"] == true;
        kit::property_control(ui, "Hosted detail", |ui| {
            let resp = kit::dropdown(ui, "", now.map(|i| label(&details[i]["name"])).or(h["detail_name"].as_str()).or(h["detail"].as_str()).unwrap_or(if explicit_none { "None" } else { "Choose detail" }), self.detail_picker, ui.available_width());
            if resp.clicked() {
                self.detail_picker = !self.detail_picker;
            }
            if !self.detail_picker {
                return;
            }
            let area = egui::Area::new(resp.id.with("details"))
                .order(egui::Order::Foreground)
                .pivot(egui::Align2::RIGHT_TOP)
                .fixed_pos(resp.rect.right_bottom())
                .show(ui.ctx(), |ui| {
                    kit::menu(ui, tokens::DOCK_W * 0.8, |ui| {
                        layers.push(ui.layer_id().id);
                        for (i, d) in details.iter().enumerate() {
                            let item: crate::ui::Item = (label(&d["uid"]).to_owned(), label(&d["name"]).to_owned(), cuts_words(d["cuts"].as_str().unwrap_or("")).to_owned(), "check".into(), i8::from(Some(i) == now), true);
                            if kit::menu_row(ui, &item) {
                                self.detail_picker = false;
                                if Some(i) != now {
                                    send(out, "component.hosted_detail", json!({"owners": owners, "detail": d["uid"]}));
                                }
                            }
                        }
                    })
                });
            kit::hang(ui.ctx(), ui.layer_id(), area.response.layer_id);
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) || (area.response.clicked_elsewhere() && !resp.clicked()) {
                self.detail_picker = false;
            }
        });
        for question in h["piece_questions"].as_array().into_iter().flatten() {
            kit::caption_plain(ui,&format!("{} · {} pieces", label(&question["name"]),question["count"]));
            for (choice,title) in [("keep",crate::ui::tr("Keep as one element")),("split",crate::ui::tr("Split into separate elements"))] {
                if kit::row_link(ui,&title).clicked() {
                    send(out,"component.interaction_pieces",json!({"owners":owners,"junction":question["junction"],"member":question["uid"],"choice":choice}));
                }
            }
        }
        if now.is_some_and(|i| details[i]["cuts"] == "interaction") {
            let enabled = h["default_interaction"] == h["detail"];
            let action = if enabled { crate::ui::tr("Clear model default") } else { crate::ui::tr("Use for new placements in this model") };
            if kit::row_link(ui, &action).clicked() {
                send(out, "component.interaction_default", json!({"owners":owners,"detail":if enabled {Value::Null} else {h["detail"].clone()},"fill":h["fill_class"],"host":h["host_class"]}));
            }
        }
        let host = label(&h["host"]);
        let words = h["problem"].as_str().unwrap_or_else(|| cuts_words(now.and_then(|i|details[i]["cuts"].as_str()).unwrap_or(if explicit_none { "none" } else { "" })));
        let line = if host.is_empty() { words.to_owned() } else { format!("In {host} · {words}") };
        ui.label(egui::RichText::new(line).font(tokens::meta()).color(tokens::DIM));
    }

    /// Hosted in: a class picker over every class in the model and the IFC
    /// vocabulary; ticking several hosts it in any of them, none is free.
    fn hosted_in(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>, d: &Value, owners: &Value, layers: &mut Vec<egui::Id>) {
        let hosts: Vec<String> = d["hosts"].as_array().into_iter().flatten().filter_map(|h| h.as_str().map(str::to_owned)).collect();
        let model: Vec<(String, u64)> = d["host_classes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| Some((r[0].as_str()?.to_owned(), r[1].as_u64().unwrap_or(0))))
            .collect();
        let shown = if hosts.is_empty() { "Free".to_owned() } else { hosts.iter().map(|h| class_words(h)).collect::<Vec<_>>().join(", ") };
        kit::property_control(ui, "Hosted in", |ui| {
            let resp = kit::dropdown(ui, "", &shown, self.host_picker, ui.available_width());
            if resp.clicked() {
                self.host_picker = !self.host_picker;
                self.host_search.clear();
            }
            if !self.host_picker {
                return;
            }
            let vocabulary = crate::library_host::components::ifc_classes();
            let send_hosts = |hosts: Vec<String>, out: &mut Vec<String>| {
                send(out, "component.host", json!({"owners": owners, "hosts": hosts}));
            };
            let area = egui::Area::new(resp.id.with("hosts"))
                .order(egui::Order::Foreground)
                .pivot(egui::Align2::RIGHT_TOP)
                .fixed_pos(resp.rect.left_top() - egui::vec2(tokens::SPACE_S, 0.))
                .show(ui.ctx(), |ui| {
                    kit::menu(ui, tokens::DOCK_W, |ui| {
                        layers.push(ui.layer_id().id);
                        let search = ui.add(kit::search(&mut self.host_search, "Search classes"));
                        if resp.clicked() {
                            search.request_focus();
                        }
                        let free: crate::ui::Item = ("free".into(), "Free · not hosted".into(), String::new(), "check".into(), i8::from(hosts.is_empty()), true);
                        if kit::menu_row(ui, &free) && !hosts.is_empty() {
                            send_hosts(vec![], out);
                        }
                        kit::menu_separator(ui);
                        let rows = host_rows(&model, vocabulary, &self.host_search);
                        let in_model = rows.iter().filter(|r| !r.1.is_empty()).count();
                        egui::ScrollArea::vertical().max_height(tokens::CONTROL_H * 12.).show(ui, |ui| {
                            for (i, (class, count)) in rows.iter().enumerate() {
                                if i == 0 && in_model > 0 {
                                    kit::caption_plain(ui, "In this model");
                                }
                                if i == in_model {
                                    kit::caption_plain(ui, "IFC classes");
                                }
                                let on = hosts.iter().any(|h| h == class);
                                let parent = hosts.iter().find(|h| h.as_str() != *class && built_types::hosting::is_class(class, h));
                                let note = parent.map(|h| class_words(h)).unwrap_or_else(|| count.clone());
                                let checked = on || parent.is_some();
                                let item: crate::ui::Item = ((*class).to_owned(), class_words(class), note, "check".into(), i8::from(checked), parent.is_none());
                                if kit::menu_row_resp(ui, &item).0.on_hover_text(*class).clicked() {
                                    let mut next = hosts.clone();
                                    if on {
                                        next.retain(|h| h != class);
                                    } else {
                                        next.retain(|h| !built_types::hosting::is_class(h, class));
                                        next.push((*class).to_owned());
                                    }
                                    send_hosts(next, out);
                                    // Typing goes on in the search (and Esc
                                    // closes the picker, not the selection).
                                    search.request_focus();
                                }
                            }
                        });
                    })
                });
            kit::hang(ui.ctx(), ui.layer_id(), area.response.layer_id);
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) || (area.response.clicked_elsewhere() && !resp.clicked()) {
                self.host_picker = false;
            }
        });
    }

    pub fn draw(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>, layers: &mut Vec<egui::Id>) {
        if !self.data.is_object() {
            return;
        }
        let d = self.data.clone();
        let owners = d["owners"].clone();
        let n = owners.as_array().map_or(0, Vec::len);
        if let Some(problems) = d["linked_problems"].as_array().filter(|p| !p.is_empty()) {
            kit::disclosure(ui, "linked template problems", "Problems", true, |ui| {
                for problem in problems {
                    ui.label(egui::RichText::new(label(problem)).font(tokens::meta()).color(tokens::WARN));
                }
            });
            if d["missing"] == true { return; }
        }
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
            if d["hosted"].is_object() {
                self.hosted_detail(ui,out,&d["hosted"],&owners,layers);
            }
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
        let local_template = !family && d["linked"] != true;
        let unresolved = d["linked_problems"].as_array().is_some_and(|p| !p.is_empty());
        let custom = d["custom"].as_u64().unwrap_or(0);
        let has_table = d["table"].is_object() && d["repeat"]["nested"] != true;
        kit::disclosure(ui, "component record", "Component", true, |ui| {
            if d["linked"] == true && !unresolved && kit::quiet(ui, "Duplicate locally").clicked() {
                send(out, "component.duplicate_locally", json!({"owners": owners}));
            }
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
            if unresolved { return; }
            if d["repeat"].is_object() {
                let hand = &d["repeat"]["values"];
                if let Some(source) = d["repeat"]["source_name"].as_str() {
                    kit::prop_row(ui, "From Repeat", source);
                }
                for field in ["type_values", "copy_values"] {
                    for value in d[field].as_array().into_iter().flatten() {
                        let key = label(&value["key"]);
                        let mut row = value.clone();
                        if hand.get(key).is_some() {
                            row["label"] = json!(format!("{} · {}", label(&value["label"]), crate::ui::tr("Set here")));
                        }
                        self.value_row(ui, out, &owners, &row, d["repeat"]["nested"] != true);
                    }
                }
                if hand.as_object().is_some_and(|v| !v.is_empty()) && kit::quiet(ui, "Follow source").clicked() {
                    send(out, "component.follow", json!({"owners": owners}));
                }
                return;
            }
            // Hosting is a role the component declares (docs/components.md
            // §2a): free, or placed onto any element of the classes picked
            // here (several at once), the model's most used first.
            if local_template && d["kind"] == "component" {
                self.hosted_in(ui, out, &d, &owners, layers);
            }
            // What a placed copy does to its host is its hosted detail's:
            // an opening, a recess or nothing; another detail is a choice.
            if d["hosted"].is_object() {
                self.hosted_detail(ui, out, &d["hosted"], &owners, layers);
            }
            let type_values = d["type_values"].as_array().cloned().unwrap_or_default();
            if !type_values.is_empty() {
                let mixed_types = d["ids"].as_array().is_some_and(|a| a.len() > 1);
                let sub = if family { "from the .rfa · data".to_owned() } else if n == 1 && custom > 0 { "edited here".into() } else if mixed_types { "mixed types".into() } else { format!("from {}", label(&d["shown"])) };
                kit::disclosure(ui, "component type values", &format!("Type values · {sub}"), true, |ui| {
                    // Every value it follows or that was edited is listed;
                    // the rest of an imported family's data folds away.
                    let (main, more): (Vec<&Value>, Vec<&Value>) = type_values.iter().partition(|v| v["more"] != true);
                    for v in main {
                        // A family's stretched values are editable (decision 4).
                        self.value_row(ui, out, &owners, v, (!family && n >= 1) || v["editable"] == true);
                    }
                    if !more.is_empty() {
                        kit::disclosure(ui, "component more values", &format!("{} more {}", more.len(), built_types::words::noun(more.len(), "value", "values")), false, |ui| {
                            for v in more {
                                self.value_row(ui, out, &owners, v, (!family && n >= 1) || v["editable"] == true);
                            }
                        });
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
            // Recipe parts (board B3): each number can follow the
            // parameters (Drive from…); the recipe runs per value set.
            if !family && n == 1 && d["parts"].as_array().is_some_and(|p| !p.is_empty()) {
                self.parts(ui, out, &d, &owners);
            }
            for f in d["failures"].as_array().into_iter().flatten() {
                ui.label(egui::RichText::new(label(f)).font(tokens::meta()).color(tokens::WARN));
            }
            ui.horizontal_wrapped(|ui| {
                if custom > 0 {
                    // One copy reverts to its type; several each to their own.
                    let one_type = d["ids"].as_array().is_some_and(|a| a.len() == 1);
                    let to = if family { label(&d["shown"]).to_owned() } else { label(&d["type_label"]).to_owned() };
                    let words = if n == 1 || (one_type && !to.is_empty()) { format!("Revert to {to}") } else { format!("Revert {custom} copies to their types") };
                    if kit::quiet(ui, &words).clicked() {
                        send(out, "component.revert", json!({"owners": owners}));
                    }
                    if n == 1 && local_template && kit::quiet(ui, "Save as type…").clicked() {
                        send(out, "component.save_type", json!({"owners": owners}));
                    }
                }
                if kit::quiet(ui, "Select same type").clicked() {
                    send(out, "component.select", json!({"owners": owners, "same": "type"}));
                }
                if local_template && d["can_swap"] == true && kit::quiet(ui, "Swap component…").clicked() {
                    send(out, "component.swap_item", json!({"owners": owners}));
                }
                if local_template && kit::quiet(ui, "Try values").clicked() {
                    send(out, "component.try", json!({"owners": owners}));
                }
                // Board B2: a plane bound to a parameter, drawn on the copy.
                if local_template && n == 1 && d["drawn"] == true && kit::quiet(ui, "Add stretch plane")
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
                    // The other choice, named for what it does (decision
                    // E16): nothing carries, the definition is replaced.
                    if d["swap_whole"] == true {
                        kit::menu_separator(ui);
                        let sub = "Every copy of this definition takes another component's whole definition, record and data included · nothing carries";
                        if kit::task_row(ui, "Replace the whole definition…", sub, "nothing carries", "warn", false).on_hover_text(sub).clicked() {
                            send(out, "component.replace_definition", json!({"owners": owners}));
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
    /// Parts: the recipe parts of a parametric copy with their numbers; a
    /// number shows its value or what drives it, and Drive from… opens one
    /// expression field (the junction grammar) with the parameters as
    /// chips and ready rules, so most people never type a formula.
    fn parts(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>, d: &Value, owners: &Value) {
        let params: Vec<(String, String, f64)> = d["type_values"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(d["copy_values"].as_array().into_iter().flatten())
            .filter(|v| v["unit"] == "mm" || v["kind"] == "length")
            .filter_map(|v| Some((v["key"].as_str()?.to_owned(), label(&v["label"]).to_owned(), v["value"].as_f64().or_else(|| v["value"].as_str()?.parse().ok())?)))
            .collect();
        kit::disclosure(ui, "component parts", "Recipe parts", true, |ui| {
            for part in d["parts"].as_array().into_iter().flatten() {
                let key = label(&part["key"]).to_owned();
                kit::caption_plain(ui, label(&part["name"]));
                // A part whose recipe would lose a cut is not driven: why, said.
                if let Some(why) = part["refused"].as_str() {
                    ui.label(egui::RichText::new(format!("{why} · Drive from… would lose it")).font(tokens::meta()).color(tokens::DIM));
                }
                for f in part["fields"].as_array().into_iter().flatten() {
                    let field = label(&f["field"]).to_owned();
                    let value = f["value"].as_f64().unwrap_or(0.);
                    // The field's own unit (a slope in %, a turn in °).
                    let unit = f["unit"].as_str().unwrap_or(if field == "rotation" { "°" } else { "mm" }).to_owned();
                    let unit = unit.as_str();
                    let with_unit = |n: f64| match unit {
                        "" => built_types::show_number(n),
                        "°" | "%" => format!("{}{unit}", built_types::show_number(n)),
                        u => format!("{} {u}", built_types::show_number(n)),
                    };
                    let shown = match f["expr"].as_str().map(str::to_owned).or_else(|| f["expr"].as_f64().map(|n| n.to_string())) {
                        Some(e) => format!("{} · from {e}", with_unit(value)),
                        None => with_unit(value),
                    };
                    let open = self.drive.as_ref().is_some_and(|(p, k, _)| *p == key && *k == field);
                    kit::property_control(ui, label(&f["label"]), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new(&shown).font(tokens::meta()).color(if f["expr"].is_null() { tokens::INK_2 } else { tokens::ACCENT }));
                            if part["refused"].is_null() && kit::row_link(ui, "Drive from…").clicked() {
                                self.drive = if open { None } else { Some((key.clone(), field.clone(), f["expr"].as_str().unwrap_or("").to_owned())) };
                            }
                        });
                    });
                    if !open {
                        continue;
                    }
                    let Some((_, _, draft)) = self.drive.as_mut() else { continue };
                    let r = ui.add(kit::search(draft, "= an expression of the parameters, e.g. W - 100"));
                    r.request_focus();
                    // What the number may be, in its unit (a zero fillet is valid).
                    let dom = &f["domain"];
                    let mut range = Vec::new();
                    if let Some(lo) = dom["min"].as_f64() {
                        range.push(format!("{} {}", if dom["min_ok"] == true { "from" } else { "above" }, with_unit(lo)));
                    }
                    if let Some(hi) = dom["below"].as_f64() {
                        range.push(format!("below {}", with_unit(hi)));
                    }
                    if !range.is_empty() {
                        ui.label(egui::RichText::new(format!("{} · {}", label(&f["label"]), range.join(", "))).font(tokens::meta()).color(tokens::FAINT));
                    }
                    // The parameters as chips; ready rules for a length.
                    ui.horizontal_wrapped(|ui| {
                        for (k, name, _) in &params {
                            if kit::quiet(ui, k).on_hover_text(name.as_str()).clicked() {
                                draft.push_str(k);
                            }
                        }
                    });
                    let mut apply: Option<Value> = None;
                    ui.horizontal_wrapped(|ui| {
                        for (k, name, now) in &params {
                            if unit != "mm" {
                                break;
                            }
                            if kit::quiet(ui, &format!("= {name}")).clicked() {
                                apply = Some(json!(k));
                            }
                            // Keep today's difference, when the number is of
                            // the parameter's order (a rail 100 short of Width).
                            let gap = now - value;
                            if gap.abs() > 0.5 && gap.abs() < now.abs() {
                                let (sign, n) = if gap > 0. { ("−", gap) } else { ("+", -gap) };
                                let shown = format!("{name} {sign} {}", built_types::show_number(n));
                                if kit::quiet(ui, &shown).on_hover_text("Keeps today's difference as the parameter changes").clicked() {
                                    apply = Some(json!(format!("{k} {} {}", if gap > 0. { "-" } else { "+" }, built_types::show_number(n))));
                                }
                            }
                        }
                    });
                    let typed = draft.trim().to_owned();
                    let mut cancel = false;
                    ui.horizontal(|ui| {
                        if kit::quiet(ui, "Drive ↩").clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            apply = Some(json!(typed));
                        }
                        if !f["expr"].is_null() && kit::quiet(ui, "Plain number").clicked() {
                            apply = Some(Value::Null);
                        }
                        cancel = kit::quiet(ui, "Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
                    });
                    if cancel {
                        self.drive = None;
                    }
                    if let Some(expr) = apply {
                        self.drive = None;
                        send(out, "component.drive", json!({"owners": owners, "part": key, "field": field, "expr": expr}));
                    }
                }
            }
        });
    }

    fn value_row(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>, owners: &Value, v: &Value, editable: bool) {
        let title = label(&v["label"]).to_owned();
        let key = label(&v["key"]).to_owned();
        let unit = label(&v["unit"]).to_owned();
        let kind = label(&v["kind"]).to_owned();
        // Only a number can be a formula; a choice's or a text's default is a value.
        let computed = v["computed"] == true && !matches!(kind.as_str(), "choice" | "material" | "text");
        // Different values across the selection stay editable: the field
        // shows them as its hint and one value is sent once typed.
        let mixed = v["mixed"] == true;
        if read_only(v, editable) {
            let value = label(&v["value"]);
            let shown = if unit.is_empty() || unit == "count" || value.is_empty() { value.to_owned() } else { format!("{value} {unit}") };
            kit::prop_row(ui, &title, &if computed { format!("{shown}  = formula") } else { shown });
            return;
        }
        let choices: Vec<String> = v["choices"].as_array().into_iter().flatten().filter_map(|c| c.as_str().map(String::from)).collect();
        if kind == "choice" && !choices.is_empty() && choices.len() <= 5 {
            kit::property_control(ui, &title, |ui| {
                // Mixed: no segment is on until one is picked.
                let at = if mixed { choices.len() } else { choices.iter().position(|c| c == label(&v["value"])).unwrap_or(0) };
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
                let start = if mixed { String::new() } else { label(&v["value"]).to_owned() };
                let mut text = ui.data(|m| m.get_temp::<String>(id)).unwrap_or_else(|| start.clone());
                let hint = format!("Mixed · {}", label(&v["value"]));
                let r = ui.add(if mixed { kit::search(&mut text, &hint) } else { kit::field(&mut text) });
                if r.changed() {
                    ui.data_mut(|m| m.insert_temp(id, text.clone()));
                }
                if r.lost_focus() {
                    ui.data_mut(|m| m.remove::<String>(id));
                    if text.trim() != start && !text.trim().is_empty() {
                        send(out, "component.set", json!({"owners": owners, "values": {key.clone(): text.trim()}}));
                    }
                }
            });
            return;
        }
        if mixed {
            kit::property_control(ui, &title, |ui| {
                let id = ui.make_persistent_id(("component mixed", &key));
                let mut text = ui.data(|m| m.get_temp::<String>(id)).unwrap_or_default();
                let hint = format!("Mixed · {}{}", label(&v["value"]), if unit.is_empty() || unit == "count" { String::new() } else { format!(" {unit}") });
                let r = ui.add(kit::search(&mut text, &hint));
                if r.changed() {
                    ui.data_mut(|m| m.insert_temp(id, text.clone()));
                }
                if r.lost_focus() {
                    ui.data_mut(|m| m.remove::<String>(id));
                    if let Some(n) = typed_number(&text, &unit) {
                        send(out, "component.set", json!({"owners": owners, "values": {key.clone(): n}}));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_that_differs_across_the_selection_stays_editable() {
        // Council E5: two workbenches of different widths take one Width.
        let mixed = json!({"key": "W", "label": "Width", "kind": "length", "unit": "mm", "value": "1200 · 1800", "mixed": true});
        assert!(!read_only(&mixed, true));
        assert!(read_only(&mixed, false), "a family's unfollowed value stays data");
        let formula = json!({"key": "slats", "kind": "", "computed": true, "mixed": true});
        assert!(read_only(&formula, true), "a formula is never typed");
        let choice = json!({"key": "drawer", "kind": "choice", "computed": true, "mixed": true});
        assert!(!read_only(&choice, true));
        assert_eq!(typed_number("1 150 mm", "mm"), Some(1150.));
        assert_eq!(typed_number("1150,5", "mm"), Some(1150.5));
        assert_eq!(typed_number("", "mm"), None);
        // Drawn headless: the mixed row is a field, nothing is sent until typed.
        let ctx = egui::Context::default();
        let inter = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../resources/fonts/inter/Inter-Regular.ttf")).expect("resources/fonts/inter");
        let mut fonts = egui::FontDefinitions::empty();
        fonts.font_data.insert("inter".into(), std::sync::Arc::new(egui::FontData::from_owned(inter)));
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace,
                       egui::FontFamily::Name("medium".into()), egui::FontFamily::Name("semibold".into())] {
            fonts.families.insert(family, vec!["inter".into()]);
        }
        ctx.set_fonts(fonts);
        let mut c = Component::default();
        c.set(&json!({"owners": ["a", "b"], "template": "t", "name": "Workbench", "shown": "Mixed · 1200, 1800", "custom": 0,
                      "ids": ["1200", "1800"], "kind": "component", "type_values": [mixed], "copy_values": []}));
        let mut out = Vec::new();
        for _ in 0..2 {
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| c.draw(ui, &mut out, &mut Vec::new()));
            });
        }
        assert!(out.is_empty());
    }
}
