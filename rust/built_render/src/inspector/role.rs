// SPDX-License-Identifier: GPL-3.0-or-later
//! The member's Role (docs/general-base.md, Member roles): Column, Beam or
//! Brace from its direction, or one chosen here, which then sticks. The data
//! is `selection.role` (built_core `member_roles`); a choice goes back as
//! `role.set` with the role key, or null for "From rule".
use super::{label, send};
use pyo3::prelude::*;
use crate::ui::{kit, tokens};
use serde_json::{json, Value};

fn role_label<'a>(d: &'a Value, key: &str) -> &'a str {
    d["roles"].as_array().into_iter().flatten().find(|r| r["key"] == key).map_or("", |r| label(&r["label"]))
}

/// Whether the role replaces the identity card's Kind row: a member whose
/// role may be chosen (Kind and Role said the same thing twice).
pub(super) fn in_card(d: &Value) -> bool {
    d.is_object() && d["fixed_by"].is_null() && d["roles"].is_array()
}

/// The role with its source, as the card shows it: "Column · from
/// direction", "Brace · set here", "Mixed".
fn card_value(d: &Value) -> String {
    let current = label(&d["current"]);
    let mixed = current == "mixed" || d["manual"] == "mixed";
    if mixed {
        return "Mixed".to_owned();
    }
    let name = role_label(d, current);
    let source = if d["manual"] == true {
        "set here"
    } else if d["assembly"].is_string() {
        "from its assembly"
    } else {
        "from rule"
    };
    if name.is_empty() { "No role".to_owned() } else { format!("{name} · {source}") }
}

/// The identity card's Role row: the role with its source, an accent link
/// opening the choices (From rule, or one of the rule's roles).
pub(super) fn card_row(ui: &mut egui::Ui, d: &Value, out: &mut Vec<String>, layers: &mut Vec<egui::Id>) {
    let derived = label(&d["derived"]);
    let automatic = if d["assembly"].is_string() { "From its assembly" } else { "From rule" };
    let first = match derived {
        "" | "mixed" => automatic.to_owned(),
        k => format!("{automatic} · {}", role_label(d, k)),
    };
    let roles: Vec<(String, String)> = d["roles"].as_array().into_iter().flatten()
        .map(|r| (label(&r["key"]).to_owned(), label(&r["label"]).to_owned())).collect();
    let text = egui::RichText::new(format!("{}  ▾", card_value(d))).font(tokens::body()).color(tokens::ACCENT);
    let link = ui.add(egui::Label::new(text).truncate().sense(egui::Sense::click()))
        .on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Choose the role");
    let pop = ui.make_persistent_id(("member role card", d["owners"].to_string()));
    if link.clicked() {
        ui.memory_mut(|m| m.toggle_popup(pop));
    }
    let manual = d["manual"] == true;
    let current = label(&d["current"]).to_owned();
    egui::popup::popup_below_widget(ui, pop, &link, egui::PopupCloseBehavior::CloseOnClick, |ui| {
        ui.set_min_width(180.);
        layers.push(ui.layer_id().id);
        if ui.selectable_label(!manual && d["manual"] != "mixed", &first).clicked() {
            send(out, "role.set", json!({"owners": d["owners"], "role": Value::Null}));
        }
        for (key, name) in &roles {
            if ui.selectable_label(manual && *key == current, name).clicked() {
                send(out, "role.set", json!({"owners": d["owners"], "role": key}));
            }
        }
    });
}

/// Why it is this role, under the card (never cut at the dock's edge).
pub(super) fn hint(ui: &mut egui::Ui, d: &Value) {
    let text = hint_text(d);
    if !text.is_empty() {
        ui.add(egui::Label::new(egui::RichText::new(text).font(tokens::meta()).color(tokens::DIM)).wrap());
    }
}

fn hint_text(d: &Value) -> String {
    let current = label(&d["current"]);
    let derived = label(&d["derived"]);
    let manual = d["manual"] == true;
    let mixed = current == "mixed" || d["manual"] == "mixed";
    if mixed {
        String::new()
    } else if manual {
        match derived {
            "" | "mixed" => "Set here".to_owned(),
            k if k == current => "Set here".to_owned(),
            k if d["assembly"].is_string() => format!("Set here · its assembly gives {}", role_label(d, k)),
            k => format!("Set here · its rule gives {}", role_label(d, k)),
        }
    } else if let Some(assembly) = d["assembly"].as_str() {
        format!("From its assembly ({assembly})")
    } else {
        "First matching role in the rule".to_owned()
    }
}

pub(super) fn draw(ui: &mut egui::Ui, d: &Value, out: &mut Vec<String>, layers: &mut Vec<egui::Id>) {
    if !d.is_object() {
        return;
    }
    if let Some(name) = d["fixed_by"].as_str() {
        kit::prop_row(ui, "Role", &format!("Set by {name}"));
        return;
    }
    let current = label(&d["current"]);
    let derived = label(&d["derived"]);
    let manual = d["manual"] == true;
    let mixed = current == "mixed" || d["manual"] == "mixed";
    let shown = if mixed { "Mixed".to_owned() } else { role_label(d, current).to_owned() };
    let from_direction = match derived {
        "" | "mixed" => "From rule".to_owned(),
        k => format!("From rule · {}", role_label(d, k)),
    };
    let roles: Vec<(String, String)> = d["roles"].as_array().into_iter().flatten()
        .map(|r| (label(&r["key"]).to_owned(), label(&r["label"]).to_owned())).collect();
    // From rule reads as such (the first entry), a manual choice by its
    // role's name.
    let shown = if !mixed && !manual { from_direction.clone() } else { shown };
    let mut names = vec![from_direction.as_str()];
    names.extend(roles.iter().map(|(_, l)| l.as_str()));
    kit::property_control(ui, "Role", |ui| {
        let (chosen, popup) = kit::select(ui, ("member role", &d["owners"].to_string()), &shown, &names);
        layers.extend(popup);
        if let Some(i) = chosen {
            let role = if i == 0 { Value::Null } else { json!(roles[i - 1].0) };
            send(out, "role.set", json!({"owners": d["owners"], "role": role}));
        }
    });
    // Why it is this role, on its own line.
    hint(ui, d);
}

/// The class a new assembly rule files the group as, unless it already is
/// one of these.
const ASSEMBLY_CLASSES: [&str; 6] = ["IfcElementAssembly", "IfcStair", "IfcRamp", "IfcRailing", "IfcRoof", "IfcCurtainWall"];

/// An assembly rule being written in the inspector (kept per group): the
/// fields a person sees. Saving patches these into the stored rule and
/// keeps every field not shown or not edited (council E1).
#[derive(Clone, Debug, Default)]
struct Draft {
    key: String,
    name: String,
    by: usize,
    class: String,
    /// The filing node the roles go under, by key (None: by class).
    node: Option<String>,
    roles: Vec<RoleRow>,
}

#[derive(Clone, Debug)]
struct RoleRow {
    original: Value,
    label: String,
    class: String,
    takes: String,
    error: Option<String>,
    cursor: Option<usize>,
}

/// The filing nodes a rule for `class` may name: (key, name).
fn filing_nodes(d: &Value, class: &str) -> Vec<(String, String)> {
    d["filing"]["nodes"].as_array().into_iter().flatten()
        .filter(|n| n[2] == class)
        .map(|n| (label(&n[0]).to_owned(), label(&n[1]).to_owned()))
        .collect()
}

/// Why an assembly's roles are not filed (council G4), if they are not.
fn filing_problem(d: &Value) -> Option<String> {
    let f = &d["filing"];
    if let Some(found) = f["ambiguous"].as_array() {
        let names: Vec<&str> = found.iter().map(|n| label(&n[1])).collect();
        return Some(format!("Not filed: {} all give {} · name one in the rule", names.join(", "),
                            d["assembly"]["class"].as_str().unwrap_or("its class")));
    }
    f["missing"].as_str().map(|key| format!("Not filed: its filing place {key} is gone · choose one in the rule"))
}

/// What a rule matches the group by: as saved (an existing rule, which may
/// match several tags and classes), its tag, its class (when it is one of
/// its own, not every assembly's).
fn matches(d: &Value) -> Vec<(String, &'static str, String)> {
    let mut out = Vec::new();
    let a = &d["assembly"];
    if a.is_object() {
        let mut found: Vec<String> = a["tags"].as_array().into_iter().flatten().filter_map(Value::as_str)
            .map(|t| format!("Tag {}", if Some(t) == d["tag"].as_str() { d["tag_label"].as_str().unwrap_or(t) } else { t }))
            .collect();
        found.extend(a["classes"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|c| format!("Class {c}")));
        // Short enough for the dock: the first match and how many more.
        let shown = match found.len() {
            0 => "As saved".to_owned(),
            1 => format!("As saved · {}", found[0]),
            n => format!("As saved · {} +{}", found[0], n - 1),
        };
        out.push((shown, "keep", String::new()));
    }
    if let Some(tag) = d["tag"].as_str() {
        let shown = d["tag_label"].as_str().unwrap_or(tag);
        out.push((format!("Tag {shown}"), "tag", tag.to_owned()));
    }
    if let Some(class) = d["class"].as_str().filter(|c| !matches!(*c, "IfcElementAssembly" | "IfcBuildingElementProxy")) {
        out.push((format!("Class {class}"), "class", class.to_owned()));
    }
    // Untagged (a Blank model has no tags yet): a new tag named after the
    // rule, made and given to the group when the rule is saved.
    if d["tag"].is_null() && !a.is_object() {
        out.push(("A new tag".to_owned(), "new", String::new()));
    }
    out
}

fn condition(row: &Value) -> String {
    row["takes"].as_str().map(str::to_owned).or_else(||
        row["when"].as_str().filter(|s| !s.is_empty()).map(|b| format!("band == '{b}'"))
    ).unwrap_or_default()
}

fn draft_from(d: &Value) -> Draft {
    let a = &d["assembly"];
    let name = a["label"].as_str().or(d["tag_label"].as_str()).or(d["name"].as_str()).unwrap_or("Assembly").to_owned();
    let class = a["class"].as_str().map(str::to_owned).unwrap_or_else(|| {
        d["class"].as_str().filter(|c| ASSEMBLY_CLASSES.contains(c)).unwrap_or(ASSEMBLY_CLASSES[0]).to_owned()
    });
    let rule = if a.is_object() { &a["rule"] } else { &d["rule"] };
    let roles = rule["roles"].as_array().into_iter().flatten().map(|r| RoleRow {
        original: if a.is_object() { r.clone() } else { Value::Null },
        label: label(&r["label"]).into(),
        class: label(&r["class"]).into(),
        takes: condition(r), error: None, cursor: None,
    }).collect();
    Draft {
        key: a["key"].as_str().unwrap_or("").to_owned(),
        name,
        by: 0,
        class,
        node: a["node"].as_str().map(str::to_owned),
        roles,
    }
}

fn slug(text: &str) -> String {
    let s: String = text.trim().to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
    s.trim_matches('_').to_owned()
}

/// The rule the draft says, as `structure.assemblies` holds it: the stored
/// rule with the edited fields patched in (its other roles, tolerance,
/// predefined and object types, every tag and class it matches kept); Err:
/// why it cannot be saved yet.
fn rule_of(d: &Value, draft: &Draft) -> Result<Value, &'static str> {
    let by = matches(d);
    let Some((_, kind, value)) = by.get(draft.by) else { return Err("Choose what finds the group") };
    if draft.name.trim().is_empty() {
        return Err("Name the rule");
    }
    let stored = &d["assembly"];
    let mut out = if stored.is_object() {
        stored.clone()
    } else {
        json!({"key": slug(&draft.name), "tags": [], "classes": [],
               "rule": {"tolerance": d["rule"]["tolerance"].as_f64().unwrap_or(5.), "roles": []}})
    };
    if draft.key.is_empty() && !stored.is_object() {
        out["key"] = json!(slug(&draft.name));
    }
    out["label"] = json!(draft.name.trim());
    out["class"] = json!(draft.class);
    match &draft.node {
        Some(node) => out["node"] = json!(node),
        None => {
            if let Some(o) = out.as_object_mut() {
                o.remove("node");
            }
        }
    }
    match *kind {
        "keep" => {}
        "tag" => { out["tags"] = json!([value]); out["classes"] = json!([]); }
        "class" => { out["tags"] = json!([]); out["classes"] = json!([value]); }
        _ => { out["new_tag"] = json!(draft.name.trim()); out["group"] = d["group"].clone(); }
    }
    let mut roles = Vec::new();
    for row in &draft.roles {
        let label = row.label.trim();
        let class = &row.class;
        if label.is_empty() { return Err("Name each role"); }
        let mut role = row.original.clone();
        if role.is_object() {
                let old_label = role["label"].as_str().unwrap_or("").to_owned();
                let userdefined = role["predefined_type"] == "USERDEFINED";
                if old_label != label {
                    // An object type that spelled the old name follows it.
                    if role["object_type"].as_str() == Some(slug(&old_label).to_uppercase().as_str()) {
                        role["object_type"] = json!(slug(label).to_uppercase());
                    }
                    role["label"] = json!(label);
                }
                if role["class"].as_str() != Some(class.as_str()) {
                    role["class"] = json!(class);
                    // The old class's predefined type need not exist in
                    // the new one: user defined, named after the role.
                    if !userdefined && !role["predefined_type"].is_null() {
                        role["predefined_type"] = json!("USERDEFINED");
                        role["object_type"] = json!(slug(label).to_uppercase());
                    }
                }
        } else {
            role = json!({"key": slug(label), "label": label, "class": class,
                         "predefined_type": "USERDEFINED", "object_type": slug(label).to_uppercase()});
        }
        role.as_object_mut().unwrap().remove("when");
        if !row.takes.trim().is_empty() {
            role["takes"] = json!(row.takes.trim());
        } else {
            role.as_object_mut().unwrap().remove("takes");
        }
        roles.push(role);
    }
    let keys: std::collections::BTreeSet<&str> = roles.iter().filter_map(|r| r["key"].as_str()).collect();
    if keys.len() != roles.len() || keys.contains("") {
        return Err("Give each new role a distinct name");
    }
    out["rule"]["roles"] = json!(roles);
    Ok(out)
}

/// The roles a group's members take from it (docs/general-base.md, Member
/// roles), and the rule a person gives it: by its tag or class, a role for
/// each direction. Saved in the model as data (`structure.assemblies`);
/// no file to edit. `d` is `selection.assembly` (built_core
/// `assembly_roles`); `vocabulary` and `schema` feed the class pickers.
pub(super) fn assembly(ui: &mut egui::Ui, d: &Value, vocabulary: &Value, schema: &str, out: &mut Vec<String>, layers: &mut Vec<egui::Id>) {
    if !d.is_object() || d["members"].as_u64().unwrap_or(0) == 0 {
        return;
    }
    let id = egui::Id::new(("assembly rule", d["group"].to_string()));
    let mut draft: Option<Draft> = ui.data(|m| m.get_temp(id));
    if let Some(request) = d["add_role"].as_str() {
        let marker = id.with(("add role", request));
        if !ui.data(|m| m.get_temp::<bool>(marker).unwrap_or(false)) {
            let mut edit = draft.take().unwrap_or_else(|| draft_from(d));
            edit.roles.push(RoleRow { original: Value::Null, label: String::new(), class: "IfcMember".into(), takes: String::new(), error: None, cursor: None });
            draft = Some(edit);
            ui.data_mut(|m| m.insert_temp(marker, true));
        }
    }
    let a = &d["assembly"];
    let roles_line = |rule: &Value| rule["roles"].as_array().into_iter().flatten()
        .map(|r| label(&r["label"])).collect::<Vec<_>>().join(" · ");
    if a.is_object() {
        kit::prop_row(ui, "Roles inside", label(&a["label"]));
        let source = if d["builtin"] == true { "built-in rule" } else { "this model's rule" };
        hint_line(ui, &format!("{} ({source})", roles_line(&a["rule"])));
        for winner in d["roles"].as_array().into_iter().flatten() {
            let others = &d["also_taken_by"][label(&winner["key"])];
            if others.is_object() {
                for other in d["roles"].as_array().into_iter().flatten() {
                    if let Some(members) = others[label(&other["key"])].as_array() {
                        hint_line(ui, &format!("{} · {} also taken by {}", label(&winner["label"]),
                            members.len(), label(&other["label"])));
                    }
                }
            }
        }
        if let Some(uids) = d["unassigned"].as_array().filter(|v| !v.is_empty()) {
            kit::disclosure(ui, (id, "unassigned"), &format!("No role · {}", uids.len()), false, |ui| {
                for uid in uids {
                    let uid = label(uid);
                    let name = d["member_names"][uid].as_str().filter(|s| !s.is_empty()).unwrap_or("Member");
                    hint_line(ui, &format!("{name} · {}", uid.chars().take(6).collect::<String>()));
                }
            });
        }
        if let Some(why) = filing_problem(d) {
            ui.add(egui::Label::new(egui::RichText::new(why).font(tokens::meta()).color(tokens::WARN)).wrap());
        }
    } else {
        kit::prop_row(ui, "Roles inside", "From rule");
    }
    let Some(mut edit) = draft.take() else {
        let ask = if a.is_object() { "Edit the rule…" } else { "Give its members roles…" };
        if !matches(d).is_empty() && kit::quiet(ui, ask).clicked() {
            ui.data_mut(|m| m.insert_temp(id, draft_from(d)));
        }
        return;
    };
    let by = matches(d);
    kit::property_control(ui, "Name", |ui| {
        ui.add(kit::field(&mut edit.name).desired_width(ui.available_width()));
    });
    let names: Vec<&str> = by.iter().map(|(l, _, _)| l.as_str()).collect();
    kit::property_control(ui, "Finds it by", |ui| {
        kit::choice(ui, (id, "by"), &mut edit.by, &names);
    });
    kit::property_control(ui, "Filed as", |ui| {
        if let Some(c) = super::record_editor::class_picker(ui, id.with("class"), &edit.class, true, vocabulary, schema, None, layers) {
            edit.class = c;
        }
    });
    // Where its roles file: a node named by key, or the one node giving
    // the class (council G4).
    let places = filing_nodes(d, &edit.class);
    if !places.is_empty() || edit.node.is_some() {
        let mut names = vec![if places.len() > 1 { "Choose one…".to_owned() } else { "By its class".to_owned() }];
        names.extend(places.iter().map(|(_, n)| n.clone()));
        let mut at = edit.node.as_ref().and_then(|k| places.iter().position(|(key, _)| key == k)).map_or(0, |i| i + 1);
        let shown: Vec<&str> = names.iter().map(String::as_str).collect();
        kit::property_control(ui, "Filed under", |ui| {
            kit::choice(ui, (id, "node"), &mut at, &shown);
        });
        edit.node = (at > 0).then(|| places[at - 1].0.clone());
    }
    hint_line(ui, "Roles are tested in order. Leave Takes empty for a manual role.");
    let mut remove = None;
    let mut earlier = None;
    for (i, row) in edit.roles.iter_mut().enumerate() {
        ui.separator();
        kit::property_control(ui, "Role", |ui| {
            ui.add(kit::field(&mut row.label).desired_width(ui.available_width()));
        });
        let mut changed = false;
        let completion_id = id.with(("takes completions", i));
        let over_completions = ui.data(|m| m.get_temp::<egui::Rect>(completion_id))
            .zip(ui.input(|input| input.pointer.hover_pos()))
            .is_some_and(|(rect, pointer)| rect.contains(pointer));
        kit::property_control(ui, "Takes", |ui| {
            let field = kit::field(&mut row.takes).desired_width(ui.available_width()).show(ui);
            changed = field.response.changed();
            if field.response.has_focus() {
                row.cursor = field.cursor_range.map(|c| c.primary.ccursor.index);
            } else if !over_completions {
                row.cursor = None;
            }
        });
        if let Some(cursor) = row.cursor {
            let byte = row.takes.char_indices().nth(cursor).map_or(row.takes.len(), |(i,_)| i);
            let mut vocab = built_types::completion::Vocabulary {
                facts: ["at","band","class","predefined_type","object_type","type","item","profile",
                    "tags","role","template","length","width","height"].map(String::from).to_vec(),
                values: ["bottom","top","start","end","middle","vertical","horizontal","other"].map(String::from).to_vec(),
                ..Default::default()
            };
            if let Some(classes) = vocabulary["classes"].as_object() { vocab.values.extend(classes.keys().cloned()); }
            for key in ["tag", "tag_label"] { if let Some(s) = d[key].as_str() { vocab.values.push(s.into()); } }
            let suggestions = ui.horizontal_wrapped(|ui| {
                for c in built_types::completion::complete(&row.takes, byte, &vocab).into_iter().take(6) {
                    if kit::quiet(ui, &c.label).clicked() { row.takes.replace_range(c.replace, &c.insert); changed = true; row.cursor = None; }
                }
            });
            ui.data_mut(|m| m.insert_temp(completion_id, suggestions.response.rect));
        }
        if changed {
            row.error = Python::attach(|py| -> PyResult<Option<String>> {
                py.import("built_core.command_protocol")?.call_method1("role_condition_error", (&row.takes,))?.extract()
            }).unwrap_or_else(|e| Some(e.to_string()));
        }
        if let Some(error) = &row.error { hint_line(ui, error); }
        kit::property_control(ui, "Filed as", |ui| {
            if let Some(c) = super::record_editor::class_picker(ui, id.with(("role class", i)), &row.class, true, vocabulary, schema, None, layers) {
                row.class = c;
            }
        });
        ui.horizontal(|ui| {
            if i > 0 && kit::quiet(ui, "Move earlier").clicked() { earlier = Some(i); }
            if kit::quiet(ui, "Remove role").clicked() { remove = Some(i); }
        });
    }
    if let Some(i) = earlier { edit.roles.swap(i-1, i); }
    if let Some(i) = remove { edit.roles.remove(i); }
    if kit::quiet(ui, "Add role").clicked() {
        edit.roles.push(RoleRow { original: Value::Null, label: String::new(), class: "IfcMember".into(), takes: String::new(), error: None, cursor: None });
    }
    if by.get(edit.by).is_some_and(|b| b.1 == "new") {
        hint_line(ui, &format!("Saving tags the group {}", edit.name.trim()));
    }
    let rule = rule_of(d, &edit);
    if let Err(why) = &rule {
        hint_line(ui, why);
    }
    let mut keep = true;
    ui.horizontal(|ui| {
        if ui.add_enabled(rule.is_ok() && edit.roles.iter().all(|r| r.error.is_none()), egui::Button::new("Save rule")).clicked() {
            if let Ok(rule) = &rule {
                send(out, "role.assembly", rule.clone());
            }
            keep = false;
        }
        if kit::quiet(ui, "Cancel").clicked() {
            keep = false;
        }
    });
    layers.push(ui.layer_id().id);
    ui.data_mut(|m| if keep { m.insert_temp(id, edit) } else { m.remove::<Draft>(id) });
}

fn hint_line(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).font(tokens::meta()).color(tokens::DIM)).wrap());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(current: &str, derived: &str, manual: Value) -> Value {
        json!({"owners": ["a"], "tolerance": 5.0, "current": current, "derived": derived, "manual": manual,
               "roles": [{"key": "column", "label": "Column"}, {"key": "beam", "label": "Beam"}, {"key": "brace", "label": "Brace"}]})
    }

    #[test]
    fn the_card_says_the_role_once_with_its_source() {
        // Kind: Column and Role: From rule · Column said it twice
        // (fix/presets-1129): one row, the role and where it comes from.
        let d = data("column", "column", json!(false));
        assert!(in_card(&d));
        assert_eq!(card_value(&d), "Column · from rule");
        assert_eq!(hint_text(&d), "First matching role in the rule");
        let d = data("brace", "column", json!(true));
        assert_eq!(card_value(&d), "Brace · set here");
        assert_eq!(hint_text(&d), "Set here · its rule gives Column");
        assert_eq!(card_value(&data("mixed", "mixed", json!("mixed"))), "Mixed");
        let mut d = data("stringer", "stringer", json!(false));
        d["assembly"] = json!("Stair");
        d["roles"] = json!([{"key": "stringer", "label": "Stringer"}]);
        assert_eq!(card_value(&d), "Stringer · from its assembly");
        assert!(hint_text(&d).starts_with("From its assembly (Stair)"));
        // A preset that fixes the class keeps its own row.
        assert!(!in_card(&json!({"fixed_by": "Steel column", "owners": ["a"]})));
    }

    #[test]
    fn an_assembly_rule_is_written_from_the_groups_tag_and_a_role_per_direction() {
        let d = json!({"group": "g", "name": "Truss 1", "tag": "t1", "tag_label": "Truss", "class": "IfcElementAssembly",
                       "members": 3, "assembly": null,
                       "rule": {"tolerance": 5.0, "roles": [
                           {"key": "column", "label": "Column", "takes": "band == 'vertical'", "class": "IfcColumn"},
                           {"key": "beam", "label": "Beam", "takes": "band == 'horizontal'", "class": "IfcBeam"},
                           {"key": "brace", "label": "Brace", "takes": "band == 'other'", "class": "IfcMember"}]}});
        // Only the tag finds it (every assembly is an IfcElementAssembly).
        assert_eq!(matches(&d).len(), 1);
        let mut draft = draft_from(&d);
        assert_eq!(draft.name, "Truss");
        assert_eq!(draft.roles[0].label, "Column");
        for (row, (name, class)) in draft.roles.iter_mut().zip([("Post","IfcMember"),("Chord","IfcMember"),("Rafter","IfcBeam")]) {
            row.label = name.into(); row.class = class.into();
        }
        let rule = rule_of(&d, &draft).unwrap();
        assert_eq!(rule["key"], "truss");
        assert_eq!(rule["tags"], json!(["t1"]));
        assert_eq!(rule["rule"]["roles"][2], json!({"key": "rafter", "label": "Rafter", "takes": "band == 'other'", "class": "IfcBeam",
                                                    "predefined_type": "USERDEFINED", "object_type": "RAFTER"}));
        draft.roles[1].label = "Post".into();
        assert!(rule_of(&d, &draft).is_err());
        // Untagged: a new tag named after the rule, made when it is saved.
        let mut untagged = d.clone();
        untagged["tag"] = Value::Null;
        untagged["tag_label"] = Value::Null;
        let rule = rule_of(&untagged, &draft_from(&untagged)).unwrap();
        assert_eq!((rule["new_tag"].as_str(), rule["group"].as_str()), (Some("Truss 1"), Some("g")));
    }

    #[test]
    fn editing_a_stored_rule_keeps_every_field_not_edited() {
        // Council E1: a rule filing its roles as IfcPipeSegment, matching
        // two tags and a class, with a role outside the bands.
        let stored = json!({"key": "rack", "label": "Rack", "tags": ["t1", "t2"], "classes": ["IfcDistributionSystem"],
            "class": "IfcPipeSegment", "rule": {"tolerance": 3.0, "roles": [
                {"key": "riser", "label": "Riser", "takes": "band == 'vertical'", "class": "IfcPipeSegment", "predefined_type": "RIGIDSEGMENT"},
                {"key": "run", "label": "Run", "takes": "band == 'horizontal'", "class": "IfcPipeSegment"},
                {"key": "fall", "label": "Fall", "takes": "band == 'other'", "class": "IfcPipeSegment", "predefined_type": "USERDEFINED", "object_type": "FALL"},
                {"key": "spool", "label": "Spool", "class": "IfcPipeSegment", "predefined_type": "SPOOL"}]}});
        let d = json!({"group": "g", "name": "Rack 1", "tag": "t1", "tag_label": "Rack", "class": "IfcPipeSegment",
                       "members": 3, "assembly": stored, "rule": stored["rule"]});
        let mut draft = draft_from(&d);
        assert_eq!(draft.class, "IfcPipeSegment");
        assert_eq!(draft.roles[0].class, "IfcPipeSegment");
        // Saved untouched: the stored rule as it was.
        assert_eq!(rule_of(&d, &draft).unwrap(), stored);
        // One role renamed: only its label (and the object type that spelled it).
        draft.roles[2].label = "Drop".into();
        let rule = rule_of(&d, &draft).unwrap();
        assert_eq!(rule["tags"], json!(["t1", "t2"]));
        assert_eq!(rule["classes"], json!(["IfcDistributionSystem"]));
        assert_eq!(rule["rule"]["tolerance"], 3.0);
        assert_eq!(rule["rule"]["roles"][2], json!({"key": "fall", "label": "Drop", "takes": "band == 'other'", "class": "IfcPipeSegment",
                                                    "predefined_type": "USERDEFINED", "object_type": "DROP"}));
        assert_eq!(rule["rule"]["roles"][0], stored["rule"]["roles"][0]);
        assert_eq!(rule["rule"]["roles"][3], stored["rule"]["roles"][3]);
        // Finding it by its tag alone is a choice, not a side effect.
        draft.by = 1;
        assert_eq!(rule_of(&d, &draft).unwrap()["tags"], json!(["t1"]));
    }

    #[test]
    fn a_rule_names_its_filing_place_and_an_ambiguous_one_is_said() {
        // Council G4: two nodes give IfcStair; the rule names one by key.
        let stored = json!({"key": "stair", "label": "Stair", "tags": ["Stair"], "classes": [], "class": "IfcStair",
                            "rule": {"tolerance": 5.0, "roles": []}});
        let mut d = json!({"group": "g", "name": "Stair 1", "tag": "Stair", "class": "IfcStair", "members": 3,
                           "assembly": stored, "rule": stored["rule"],
                           "filing": {"ambiguous": [["a.existing", "Existing only"], ["steel.stairs", "Stairs"]],
                                      "nodes": [["a.existing", "Existing only", "IfcStair"], ["steel.stairs", "Stairs", "IfcStair"],
                                                ["steel.beams", "Beams", "IfcBeam"]]}});
        assert_eq!(filing_problem(&d).unwrap(), "Not filed: Existing only, Stairs all give IfcStair · name one in the rule");
        assert_eq!(filing_nodes(&d, "IfcStair").len(), 2);
        let mut draft = draft_from(&d);

        draft.node = Some("steel.stairs".into());
        assert_eq!(rule_of(&d, &draft).unwrap()["node"], "steel.stairs");
        draft.node = None;
        assert!(rule_of(&d, &draft).unwrap().get("node").is_none());
        d["filing"] = json!({"node": "steel.stairs", "nodes": []});
        assert!(filing_problem(&d).is_none());
    }

    #[test]
    fn the_class_picker_lists_the_current_value_outside_the_schema_list() {
        let catalog = json!({"classes": {"IfcMember": {"domain": "building", "schemas": ["IFC4"]}}});
        let rows = super::super::record_editor::class_rows(&catalog, "IFC4", None, "", "IfcPipeSegment");
        assert_eq!(rows[0].0, "IfcPipeSegment");
        assert_eq!(rows.len(), 2);
    }
}
