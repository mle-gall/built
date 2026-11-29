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
    // Why it is this role, on its own line (never cut at the dock's edge).
    let hint = if mixed {
        String::new()
    } else if manual {
        match derived {
            "" | "mixed" => "Set here".to_owned(),
            k if k == current => "Set here".to_owned(),
            k => format!("Set here · its direction gives {}", role_label(d, k)),
        }
    } else {
        format!("From its direction · vertical or level within {}°", d["tolerance"].as_f64().unwrap_or(5.))
    };
    if !hint.is_empty() {
        ui.add(egui::Label::new(egui::RichText::new(hint).font(tokens::meta()).color(tokens::DIM)).wrap());
    }
}
