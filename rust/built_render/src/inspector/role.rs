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
}
