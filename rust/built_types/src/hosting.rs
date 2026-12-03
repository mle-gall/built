// SPDX-License-Identifier: GPL-3.0-or-later
//! Vocabulary and host-class terms shared by the Library, viewport and live details.
use serde_json::Value;
use std::{collections::HashMap, sync::LazyLock};

static ANCESTORS: LazyLock<HashMap<&str, Vec<&str>>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("ifc_ancestors.json")).expect("generated IFC host ancestry")
});

/// Concrete and abstract IFC element, spatial and group classes from the supported schemas.
pub fn vocabulary() -> impl Iterator<Item = &'static str> {
    ANCESTORS.keys().copied()
}

pub fn is_class(actual: &str, selected: &str) -> bool {
    actual == selected || ANCESTORS.get(actual).is_some_and(|bases| bases.contains(&selected))
}

/// Missing terms inherit the class rule in older details. An explicit empty list matches nothing.
pub fn host_classes<'a>(role: &'a Value, term: &str) -> Option<&'a [Value]> {
    role[term].as_array().or_else(|| role["class"].as_array().filter(|v| !v.is_empty())).map(Vec::as_slice)
}

/// A class-specific default outranks a wildcard default.
pub fn host_rank(role: &Value, term: &str, actual: &str) -> Option<u8> {
    let Some(list) = host_classes(role, term) else { return Some(1) };
    list.iter().filter_map(Value::as_str).filter_map(|class| {
        if class == "*" { Some(1) } else if is_class(actual, class) { Some(0) } else { None }
    }).min()
}

pub fn default_rank(rule: &Value, fill: &str, host: &str, generic_only: bool) -> Option<u8> {
    let roles = &rule["roles"];
    host_rank(&roles["host"], "may_be_chosen_on", host)?;
    let rank = host_rank(&roles["host"], "default_on", host)?;
    let fills = roles["hosted"]["class"].as_array().filter(|v| !v.is_empty());
    match fills {
        Some(classes) if !generic_only && classes.iter().any(|c| c == fill) => Some(rank),
        Some(_) => None,
        None => Some(2 + rank),
    }
}
