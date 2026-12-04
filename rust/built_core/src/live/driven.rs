// SPDX-License-Identifier: GPL-3.0-or-later
//! Ownership of individual recipe outputs. An absent entry follows its source.
//! Outlines live in their usual sketch or path. A Repeat stores positions here
//! because its children are generated and can disappear from a layout.
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Manual {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub values: serde_json::Map<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub review: bool,
    /// The copy's station (its `k`), so an edit whose copy is gone still
    /// names which copy it was (council E15).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub station: Option<u64>,
}

/// The station of a Repeat copy, read from its marker.
fn station_of(scene: &Obj<'_>, k: doc::Key) -> Option<u64> {
    let g = doc::lock().handle_ref(scene.py(), k)?;
    g.bind(scene.py()).getattr("ext").ok()?.get_item("built.repeat").ok()?.get_item("k").ok()?.extract().ok()
}

/// The station of a manual entry: stored, else found from the copy uid
/// (`built:repeat:v1:R:k`, entries saved before stations were kept).
pub(crate) fn station(repeat: &str, copy: &str, edit: &Manual) -> Option<u64> {
    edit.station.or_else(|| (0..=10_000u64).find(|k| eid::derived_uid(&format!("built:repeat:v1:{repeat}:{k}")) == copy))
}

/// A user command changes exactly one property. The ownership table in an
/// inspector snapshot may be older than the document and is never replayed.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Edit {
    Follow(String),
    SetPosition { copy: String, position: [f64; 3] },
    SetValues { copy: String, values: serde_json::Map<String, serde_json::Value> },
    UseSavedPosition(String),
}

/// Each generator declares which of its outputs can be authored independently.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Property {
    SketchOutline,
    PlanPath,
    CopyPosition,
}

pub(super) fn property(row: &Row) -> Option<Property> {
    if row.kind == "repeat" {
        return Some(Property::CopyPosition);
    }
    let path = &row.sweep.as_ref()?.path;
    path.along.as_ref()?;
    Some(if path.depth.is_some() {
        Property::SketchOutline
    } else {
        Property::PlanPath
    })
}

pub(super) fn edited(scene: &Obj<'_>, t: &mut LiveTable, row: &mut Row) {
    let Some(old) = t.rows.get(&row.uid) else {
        return;
    };
    row.manual.clone_from(&old.manual);
    match row.driven_edit.take() {
        Some(Edit::Follow(key)) => {
            row.manual.remove(&key);
        }
        Some(Edit::SetPosition { copy, position })
            if property(row) == Some(Property::CopyPosition) && t.groups.contains_key(&copy) =>
        {
            let station = station_of(scene, t.groups[&copy]);
            let edit = row.manual.entry(copy).or_default();
            edit.position = Some(position);
            edit.station = station;
            edit.review = false;
        }
        Some(Edit::SetValues { copy, values }) => {
            let edit = row.manual.entry(copy.clone()).or_default();
            for (key, value) in values {
                if value.is_null() && key != "type" {
                    edit.values.remove(&key);
                } else {
                    edit.values.insert(key, value);
                }
            }
            edit.station = station_of(scene, t.groups[&copy]);
            edit.review = false;
            if edit.position.is_none() && edit.values.is_empty() {
                row.manual.remove(&copy);
            }
        }
        Some(Edit::UseSavedPosition(key))
            if property(row) == Some(Property::CopyPosition) && t.groups.contains_key(&key) =>
        {
            if let Some(edit) = row.manual.get_mut(&key) {
                edit.review = false;
            }
        }
        _ => {}
    }
    if row.kind == "sketch" && old.curves != row.curves {
        let users: Vec<_> = t.users(&Key::Row(row.uid.clone())).cloned().collect();
        for uid in users {
            let Some(user) = t.rows.get_mut(&uid) else {
                continue;
            };
            if property(user) == Some(Property::SketchOutline)
                && user.sweep.as_ref().and_then(|s| s.profile.sketch.as_ref()) == Some(&row.uid)
            {
                Arc::make_mut(user)
                    .manual
                    .entry("outline".into())
                    .or_default();
            }
        }
    } else if let (Some(a), Some(b)) = (&old.sweep, &row.sweep) {
        if property(old) == Some(Property::PlanPath)
            && property(row) == Some(Property::PlanPath)
            && (a.path.points != b.path.points || a.path.closed != b.path.closed)
        {
            row.manual.entry("outline".into()).or_default();
        }
    }
}

/// A missing property stays in review even if its source later reappears.
pub(super) fn lost(t: &mut LiveTable, uid: &str, property: &str) {
    if t.rows[uid].manual.get(property).is_some_and(|m| !m.review) {
        Arc::make_mut(t.rows.get_mut(uid).unwrap())
            .manual
            .get_mut(property)
            .unwrap()
            .review = true;
    }
}

pub(super) fn translation_changed(old: &doc::FVal, new: &doc::FVal) -> bool {
    fn translation(value: &doc::FVal) -> [f64; 3] {
        match value {
            doc::FVal::Xf(Some(x)) => {
                let m = x.doubles();
                [m[12], m[13], m[14]]
            }
            _ => [0.; 3],
        }
    }
    translation(old) != translation(new)
}

pub(super) fn moved_copy(
    scene: &Obj<'_>,
    t: &mut LiveTable,
    k: doc::Key,
) -> PyResult<Option<String>> {
    let Some(g) = doc::lock().handle_ref(scene.py(), k) else {
        return Ok(None);
    };
    let g = g.bind(scene.py());
    let Some(marker) = g.getattr("ext")?.get_item("built.repeat").ok() else {
        return Ok(None);
    };
    let uid: String = marker.get_item("row")?.extract()?;
    let Some(row) = t.rows.get_mut(&uid) else {
        return Ok(None);
    };
    let copy: String = g.getattr("uid")?.extract()?;
    if t.groups.get(&copy) != Some(&k) {
        return Ok(None);
    }
    let position = {
        let d = doc::lock();
        let Some(Data::Placement(p)) = d.node(k).map(|n| &n.data) else {
            return Ok(None);
        };
        p.xform
            .as_ref()
            .map(|x| DMat4::from_cols_array(&x.doubles()))
            .unwrap_or_default()
            .w_axis
            .truncate()
            .to_array()
    };
    let station = marker.get_item("k").ok().and_then(|k| k.extract().ok());
    let edit = Arc::make_mut(row).manual.entry(copy).or_default();
    edit.position = Some(position);
    edit.review = false;
    edit.station = edit.station.or(station);
    Ok(Some(uid))
}

pub(super) fn check_stations(t: &mut LiveTable, uid: &str) {
    let row = &t.rows[uid];
    if row.manual.is_empty() || property(row) != Some(Property::CopyPosition) {
        return;
    }
    let mut missing: HashSet<_> = row.manual.keys().cloned().collect();
    if let Some(layout) = t.stock.get(uid).and_then(|s| s.layout.as_ref()) {
        for (i, _, _) in &layout.poses {
            missing.remove(&eid::derived_uid(&format!("built:repeat:v1:{uid}:{i}")));
        }
    }
    for property in missing {
        lost(t, uid, &property);
    }
}
