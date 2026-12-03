// SPDX-License-Identifier: GPL-3.0-or-later
//! The member's Role (docs/general-base.md, Member roles): Column, Beam or
//! Brace from its direction, or one chosen here, which then sticks. The data
//! is `selection.role` (built_core `member_roles`); a choice goes back as
//! `role.set` with the role key, or null for "From direction".
use super::{label, send};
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
        "from direction"
    };
    if name.is_empty() { source.to_owned() } else { format!("{name} · {source}") }
}

/// The identity card's Role row: the role with its source, an accent link
/// opening the choices (From direction, or one of the rule's roles).
pub(super) fn card_row(ui: &mut egui::Ui, d: &Value, out: &mut Vec<String>, layers: &mut Vec<egui::Id>) {
    let derived = label(&d["derived"]);
    let automatic = if d["assembly"].is_string() { "From its assembly" } else { "From direction" };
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
            k => format!("Set here · its direction gives {}", role_label(d, k)),
        }
    } else if let Some(assembly) = d["assembly"].as_str() {
        format!("From its assembly ({assembly}) · sloped, level or upright")
    } else {
        format!("From its direction · vertical or level within {}°", d["tolerance"].as_f64().unwrap_or(5.))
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
        "" | "mixed" => "From direction".to_owned(),
        k => format!("From direction · {}", role_label(d, k)),
    };
    let roles: Vec<(String, String)> = d["roles"].as_array().into_iter().flatten()
        .map(|r| (label(&r["key"]).to_owned(), label(&r["label"]).to_owned())).collect();
    // From direction reads as such (the first entry), a manual choice by its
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

/// The three direction bands as the editor names them.
const BANDS: [(&str, &str); 3] = [("vertical", "Upright"), ("horizontal", "Level"), ("other", "Sloped")];
/// Classes a member inside an assembly may be filed as.
const MEMBER_CLASSES: [&str; 7] = ["IfcMember", "IfcBeam", "IfcColumn", "IfcPlate", "IfcSlab", "IfcRailing", "IfcPile"];
/// Classes an assembly's group may be given.
const ASSEMBLY_CLASSES: [&str; 6] = ["IfcElementAssembly", "IfcStair", "IfcRamp", "IfcRailing", "IfcRoof", "IfcCurtainWall"];

/// An assembly rule being written in the inspector (kept per group).
#[derive(Clone, Debug, Default)]
struct Draft {
    key: String,
    name: String,
    by: usize,
    class: usize,
    roles: [(String, usize); 3],
}

/// What a rule matches the group by: its tag, its class (when it is one of
/// its own, not every assembly's).
fn matches(d: &Value) -> Vec<(String, &'static str, String)> {
    let mut out = Vec::new();
    if let Some(tag) = d["tag"].as_str() {
        let shown = d["tag_label"].as_str().unwrap_or(tag);
        out.push((format!("Tag {shown}"), "tag", tag.to_owned()));
    }
    if let Some(class) = d["class"].as_str().filter(|c| !matches!(*c, "IfcElementAssembly" | "IfcBuildingElementProxy")) {
        out.push((format!("Class {class}"), "class", class.to_owned()));
    }
    // Untagged (a Blank model has no tags yet): a new tag named after the
    // rule, made and given to the group when the rule is saved.
    if d["tag"].is_null() {
        out.push(("A new tag".to_owned(), "new", String::new()));
    }
    out
}

fn draft_from(d: &Value) -> Draft {
    let a = &d["assembly"];
    let name = a["label"].as_str().or(d["tag_label"].as_str()).or(d["name"].as_str()).unwrap_or("Assembly").to_owned();
    let class = a["class"].as_str().or(d["class"].as_str()).and_then(|c| ASSEMBLY_CLASSES.iter().position(|x| *x == c)).unwrap_or(0);
    let rule = &d["rule"];
    let role = |band: &str| {
        let r = rule["roles"].as_array().into_iter().flatten().find(|r| r["when"] == band);
        let label = r.and_then(|r| r["label"].as_str()).unwrap_or("Member").to_owned();
        let class = r.and_then(|r| r["class"].as_str()).and_then(|c| MEMBER_CLASSES.iter().position(|x| *x == c)).unwrap_or(0);
        (label, class)
    };
    Draft {
        key: a["key"].as_str().unwrap_or("").to_owned(),
        name,
        by: 0,
        class,
        roles: [role("vertical"), role("horizontal"), role("other")],
    }
}

fn slug(text: &str) -> String {
    let s: String = text.trim().to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
    s.trim_matches('_').to_owned()
}

/// The rule the draft says, as `structure.assemblies` holds it; Err: why
/// it cannot be saved yet.
fn rule_of(d: &Value, draft: &Draft) -> Result<Value, &'static str> {
    let by = matches(d);
    let Some((_, kind, value)) = by.get(draft.by) else { return Err("Choose what finds the group") };
    if draft.name.trim().is_empty() {
        return Err("Name the rule");
    }
    let mut roles = Vec::new();
    for (i, (band, _)) in BANDS.iter().enumerate() {
        let (label, class) = &draft.roles[i];
        if label.trim().is_empty() {
            return Err("Name each role");
        }
        roles.push(json!({"key": slug(label), "label": label.trim(), "when": band, "class": MEMBER_CLASSES[*class],
                          "predefined_type": "USERDEFINED", "object_type": slug(label).to_uppercase()}));
    }
    let keys: std::collections::BTreeSet<&str> = roles.iter().filter_map(|r| r["key"].as_str()).collect();
    if keys.len() != roles.len() {
        return Err("Give each direction its own role");
    }
    let key = if draft.key.is_empty() { slug(&draft.name) } else { draft.key.clone() };
    if *kind == "new" {
        return Ok(json!({
            "key": key, "label": draft.name.trim(), "tags": [], "classes": [],
            "class": ASSEMBLY_CLASSES[draft.class],
            "rule": {"tolerance": d["rule"]["tolerance"].as_f64().unwrap_or(5.), "roles": roles},
            "new_tag": draft.name.trim(), "group": d["group"],
        }));
    }
    Ok(json!({
        "key": key, "label": draft.name.trim(),
        "tags": if *kind == "tag" { json!([value]) } else { json!([]) },
        "classes": if *kind == "class" { json!([value]) } else { json!([]) },
        "class": ASSEMBLY_CLASSES[draft.class],
        "rule": {"tolerance": d["rule"]["tolerance"].as_f64().unwrap_or(5.), "roles": roles},
    }))
}

/// The roles a group's members take from it (docs/general-base.md, Member
/// roles), and the rule a person gives it: by its tag or class, a role for
/// each direction. Saved in the model as data (`structure.assemblies`);
/// no file to edit. `d` is `selection.assembly` (built_core
/// `assembly_roles`).
pub(super) fn assembly(ui: &mut egui::Ui, d: &Value, out: &mut Vec<String>, layers: &mut Vec<egui::Id>) {
    if !d.is_object() || d["members"].as_u64().unwrap_or(0) == 0 {
        return;
    }
    let id = egui::Id::new(("assembly rule", d["group"].to_string()));
    let mut draft: Option<Draft> = ui.data(|m| m.get_temp(id));
    let a = &d["assembly"];
    let roles_line = |rule: &Value| {
        BANDS.iter().map(|(band, word)| {
            let r = rule["roles"].as_array().into_iter().flatten().find(|r| r["when"] == *band);
            format!("{word} {}", r.and_then(|r| r["label"].as_str()).unwrap_or("—"))
        }).collect::<Vec<_>>().join(" · ")
    };
    if a.is_object() {
        kit::prop_row(ui, "Roles inside", label(&a["label"]));
        let source = if d["builtin"] == true { "built-in rule" } else { "this model's rule" };
        hint_line(ui, &format!("{} ({source})", roles_line(&a["rule"])));
    } else {
        kit::prop_row(ui, "Roles inside", "From direction");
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
        kit::choice(ui, (id, "class"), &mut edit.class, &ASSEMBLY_CLASSES);
    });
    // A role per direction: its name, then the class it files as (two
    // rows, so the dock keeps its width).
    for (i, (_, word)) in BANDS.iter().enumerate() {
        let (role, class) = &mut edit.roles[i];
        kit::property_control(ui, word, |ui| {
            ui.add(kit::field(role).desired_width(ui.available_width()));
        });
        kit::property_control(ui, "  filed as", |ui| {
            kit::choice(ui, (id, "role class", i), class, &MEMBER_CLASSES);
        });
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
        if ui.add_enabled(rule.is_ok(), egui::Button::new("Save rule")).clicked() {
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
        // Kind: Column and Role: From direction · Column said it twice
        // (fix/presets-1129): one row, the role and where it comes from.
        let d = data("column", "column", json!(false));
        assert!(in_card(&d));
        assert_eq!(card_value(&d), "Column · from direction");
        assert_eq!(hint_text(&d), "From its direction · vertical or level within 5°");
        let d = data("brace", "column", json!(true));
        assert_eq!(card_value(&d), "Brace · set here");
        assert_eq!(hint_text(&d), "Set here · its direction gives Column");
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
                           {"key": "column", "label": "Column", "when": "vertical", "class": "IfcColumn"},
                           {"key": "beam", "label": "Beam", "when": "horizontal", "class": "IfcBeam"},
                           {"key": "brace", "label": "Brace", "when": "other", "class": "IfcMember"}]}});
        // Only the tag finds it (every assembly is an IfcElementAssembly).
        assert_eq!(matches(&d).len(), 1);
        let mut draft = draft_from(&d);
        assert_eq!(draft.name, "Truss");
        assert_eq!(draft.roles[0], ("Column".to_owned(), 2));
        draft.roles = [("Post".into(), 0), ("Chord".into(), 0), ("Rafter".into(), 1)];
        let rule = rule_of(&d, &draft).unwrap();
        assert_eq!(rule["key"], "truss");
        assert_eq!(rule["tags"], json!(["t1"]));
        assert_eq!(rule["rule"]["roles"][2], json!({"key": "rafter", "label": "Rafter", "when": "other", "class": "IfcBeam",
                                                    "predefined_type": "USERDEFINED", "object_type": "RAFTER"}));
        draft.roles[1].0 = "Post".into();
        assert!(rule_of(&d, &draft).is_err());
        // Untagged: a new tag named after the rule, made when it is saved.
        let mut untagged = d.clone();
        untagged["tag"] = Value::Null;
        untagged["tag_label"] = Value::Null;
        let rule = rule_of(&untagged, &draft_from(&untagged)).unwrap();
        assert_eq!((rule["new_tag"].as_str(), rule["group"].as_str()), (Some("Truss 1"), Some("g")));
    }
}
