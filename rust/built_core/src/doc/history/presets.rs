// SPDX-License-Identifier: GPL-3.0-or-later
use crate::doc::{attr_name, value::Value, FVal, Field, Op};
use crate::live::LiveTable;
use pyo3::prelude::*;
use std::collections::BTreeSet;
use std::sync::Arc;

fn table<'a>(py: Python<'a>, value: &'a FVal) -> Option<&'a LiveTable> {
    let FVal::Val(Some(Value::Opaque(obj))) = value else {
        return None;
    };
    Some(obj.0.bind(py).cast::<LiveTable>().ok()?.get())
}

/// Preset tables share their map across ordinary live edits. Compare only
/// maps replaced by this transaction, including deleted presets on undo.
pub(in crate::doc) fn preset_changes(py: Python<'_>, ops: &[Op]) -> Vec<String> {
    let mut keys = BTreeSet::new();
    for op in ops {
        let Op::Set {
            f: Field::Attr(attr),
            old,
            new,
            ..
        } = op
        else {
            continue;
        };
        if attr_name(*attr) != "_live_table" {
            continue;
        }
        let a = table(py, old).map(|t| &t.presets);
        let b = table(py, new).map(|t| &t.presets);
        if matches!((a, b), (Some(a), Some(b)) if Arc::ptr_eq(a, b)) {
            continue;
        }
        for id in a.into_iter().chain(b).flat_map(|map| map.keys()) {
            if a.and_then(|m| m.get(id)) != b.and_then(|m| m.get(id)) {
                keys.insert(id.to_owned());
            }
        }
    }
    keys.into_iter().collect()
}
