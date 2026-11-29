// SPDX-License-Identifier: GPL-3.0-or-later
//! What kind of element a sweep row is, read from its class: the
//! placement's record, else its preset's. The section only gives the shape;
//! a wall drawn with any profile (a Rectangular section, a drawn cavity or
//! retaining wall) is a wall when its class says so. Files from before
//! classes decided it fall back to the Wall profile's key.
use super::{presets, LiveTable, Row};
use crate::doc;
use std::collections::HashMap;

/// The record classes of walls.
pub(crate) const WALL_CLASSES: &[&str] = &["IfcWall", "IfcWallStandardCase", "IfcCurtainWall"];
/// The profile every wall had before a class decided (older files).
const WALL_PROFILE: &str = "basic/wall";

fn text(v: &doc::value::Value) -> Option<String> {
    match v {
        doc::value::Value::Str(s) => Some(s.clone()),
        _ => None,
    }
}
fn field<'a>(v: &'a doc::value::Value, name: &str) -> Option<&'a doc::value::Value> {
    let doc::value::Value::Dict(items) = v else { return None };
    items.iter().find(|(k, _)| matches!(k, doc::value::Value::Str(s) if s == name)).map(|(_, v)| v)
}

/// The placement record classes of `owners`, read under one lock. Never
/// call it while the document is locked.
pub(crate) fn placement_classes<'a>(t: &LiveTable, owners: impl IntoIterator<Item = &'a str>) -> HashMap<String, String> {
    let Ok(ifc) = doc::attr_id("ifc") else { return HashMap::new() };
    let d = doc::lock();
    owners
        .into_iter()
        .filter_map(|o| {
            let n = d.node(*t.groups.get(o)?)?;
            let class = n.attr(ifc).and_then(|r| field(r, "class")).and_then(text)?;
            Some((o.to_owned(), class))
        })
        .collect()
}

/// The class `row` is filed with: its placement's (`placed`, when known),
/// else its preset's record.
pub(crate) fn class_of(t: &LiveTable, row: &Row, placed: Option<&str>) -> Option<String> {
    if let Some(c) = placed.filter(|c| !c.is_empty()) {
        return Some(c.to_owned());
    }
    let uid = row.sweep.as_deref()?.preset_uid.as_deref()?;
    presets::lookup(t, uid)?.record.get("class")?.as_str().map(str::to_owned)
}

/// A linear sweep: a member along a path, not an extrusion, not placed
/// along others, not a junction's part.
pub(crate) fn linear(row: &Row) -> bool {
    row.kind == "sweep"
        && row.junction.is_none()
        && row.sweep.as_deref().is_some_and(|s| s.path.depth.is_none() && s.path.along.is_none())
}

/// `class` is a wall's; with no class, the older files' Wall profile.
pub(crate) fn wall_class(class: Option<&str>, profile: &str) -> bool {
    match class {
        Some(c) => WALL_CLASSES.contains(&c),
        None => profile == WALL_PROFILE,
    }
}

/// `row` is a wall: a linear sweep whose class is a wall's (`placed`: its
/// placement's class when the caller has read it).
pub(crate) fn is_wall_as(t: &LiveTable, row: &Row, placed: Option<&str>) -> bool {
    linear(row) && wall_class(class_of(t, row, placed).as_deref(), &row.sweep.as_deref().map_or("", |s| s.profile.library.as_str()))
}

/// `row` is a wall, its placement's class read from the document (locks
/// it: never call it while the document is locked).
pub(crate) fn is_wall(t: &LiveTable, row: &Row) -> bool {
    if !linear(row) {
        return false;
    }
    let placed = placement_classes(t, [row.owner.as_str()]);
    is_wall_as(t, row, placed.get(&row.owner).map(String::as_str))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_class_decides_and_the_wall_profile_only_without_one() {
        assert!(wall_class(Some("IfcWall"), "basic/rectangle"));
        assert!(wall_class(Some("IfcCurtainWall"), ""));
        assert!(!wall_class(Some("IfcBeam"), "basic/wall"), "a wall reclassed as a beam is a beam");
        assert!(wall_class(None, "basic/wall"));
        assert!(!wall_class(None, "basic/rectangle"));
    }
}
