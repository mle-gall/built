// SPDX-License-Identifier: GPL-3.0-or-later
//! Schedules (docs/documentation.md §4): the model's elements that meet a
//! condition, one row per copy or per type, columns by field, grouped,
//! sorted and totalled; cells that edit the model through the commands
//! the inspector uses.
//!
//! A schedule is a Library item (`built.schedule`, kind `schedules`):
//!
//! ```jsonc
//! {"format": "built.schedule", "v": 1, "name": "Doors",
//!  "lists": "class == 'IfcDoor' and not tag has 'Demolition'",
//!  "scope": {"linked": true, "source": true},
//!  "rows": "copy",                          // copy | type
//!  "columns": [{"key": "mark", "title": "Mark", "field": "copy.name", "sort": "asc", "total": "count"}, …],
//!  "group": ["type"], "footer": {"count": true, "totals": true}}
//! ```
//!
//! Nothing here knows a trade: what a door schedule lists is the data of
//! the openings add-on, a member list the data of a steel pack.
mod edit;
pub(crate) mod fields;
pub(crate) mod rows;

pub(crate) use fields::Field;
use pyo3::prelude::*;
use serde_json::{json, Value};

pub(crate) const FORMAT: &str = "built.schedule";

/// Linked sources are listed by default, read-only, with a Source column
/// that can be hidden (docs/documentation.md §9 Q4, the recommended answer
/// while the owner's is pending). This is the one place the default lives;
/// each schedule keeps it as `scope.linked`.
pub(crate) const LINKED_DEFAULT: bool = true;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sort {
    Asc,
    Desc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Total {
    Count,
    Sum,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Column {
    pub key: String,
    pub title: String,
    pub field: Field,
    pub unit: String,
    pub sort: Option<Sort>,
    pub total: Option<Total>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Schedule {
    pub name: String,
    /// The condition (templates' grammar, `live/expr.rs`); empty lists
    /// every element with a record or a template.
    pub lists: String,
    /// One row per type (template and type), with a count.
    pub per_type: bool,
    pub linked: bool,
    /// The Source column (which linked file a row comes from) is shown.
    pub source: bool,
    pub columns: Vec<Column>,
    /// Column keys to group rows by, outermost first.
    pub group: Vec<String>,
    pub footer_count: bool,
    pub footer_totals: bool,
}

impl Schedule {
    /// Read and check a schedule's data. Every problem is named: an
    /// unknown field, a condition that does not read, a group by a column
    /// that is not there.
    pub(crate) fn parse(v: &Value) -> Result<Self, String> {
        if v["format"] != FORMAT {
            return Err(format!("Not a {FORMAT}"));
        }
        if v["v"].as_u64().unwrap_or(1) != 1 {
            return Err("This schedule needs a newer Built".into());
        }
        let lists = v["lists"].as_str().unwrap_or("").trim().to_owned();
        if !lists.is_empty() {
            crate::live::expr::Condition::parse(&lists).map_err(|e| format!("Lists: {} at {}", e.expected, e.at + 1))?;
        }
        let per_type = match v["rows"].as_str().unwrap_or("copy") {
            "copy" => false,
            "type" => true,
            other => return Err(format!("Rows are per copy or per type, not “{other}”")),
        };
        let mut columns: Vec<Column> = Vec::new();
        for (i, c) in v["columns"].as_array().ok_or("A schedule lists its columns")?.iter().enumerate() {
            let text = c["field"].as_str().ok_or_else(|| format!("Column {} names no field", i + 1))?;
            let field = Field::parse(text)?;
            let key = c["key"].as_str().filter(|k| !k.is_empty()).map(str::to_owned).unwrap_or_else(|| field.text());
            if columns.iter().any(|o| o.key == key) {
                return Err(format!("Two columns are called {key}"));
            }
            let sort = match c["sort"].as_str() {
                None | Some("") => None,
                Some("asc") => Some(Sort::Asc),
                Some("desc") => Some(Sort::Desc),
                Some(other) => return Err(format!("{key}: sort is asc or desc, not “{other}”")),
            };
            let total = match c["total"].as_str() {
                None | Some("") => None,
                Some("count") => Some(Total::Count),
                Some("sum") => Some(Total::Sum),
                Some(other) => return Err(format!("{key}: total is count or sum, not “{other}”")),
            };
            columns.push(Column {
                // Empty: titled by what it shows when the table is made.
                title: c["title"].as_str().unwrap_or("").to_owned(),
                unit: c["unit"].as_str().unwrap_or("").to_owned(),
                key,
                field,
                sort,
                total,
            });
        }
        let group: Vec<String> = v["group"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
        for g in &group {
            if !columns.iter().any(|c| &c.key == g) {
                return Err(format!("Group by {g}: no column has that key"));
            }
        }
        Ok(Schedule {
            name: v["name"].as_str().unwrap_or("Schedule").to_owned(),
            lists,
            per_type,
            linked: v["scope"]["linked"].as_bool().unwrap_or(LINKED_DEFAULT),
            source: v["scope"]["source"].as_bool().unwrap_or(true),
            columns,
            group,
            footer_count: v["footer"]["count"].as_bool().unwrap_or(true),
            footer_totals: v["footer"]["totals"].as_bool().unwrap_or(true),
        })
    }

    pub(crate) fn needs_quantities(&self) -> bool {
        self.columns.iter().any(|c| c.field.needs_quantities())
    }
}

fn err(e: impl ToString) -> PyErr {
    pyo3::exceptions::PyValueError::new_err(e.to_string())
}

fn value_of(v: &Bound<'_, PyAny>) -> PyResult<Value> {
    let text: String = v.py().import("json")?.call_method1("dumps", (v,))?.extract()?;
    serde_json::from_str(&text).map_err(err)
}

fn to_py<'p>(py: Python<'p>, v: &Value) -> PyResult<Bound<'p, PyAny>> {
    py.import("json")?.call_method1("loads", (v.to_string(),))
}

/// Check a schedule's data: `None` when it reads, else the problem.
#[pyfunction]
fn schedule_check(schedule: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    Ok(Schedule::parse(&value_of(schedule)?).err())
}

/// The schedule's table for this model (docs/documentation.md §4.2):
/// `{"name", "columns", "groups": [{"label", "rows": [{"key", "elements",
/// "count", "linked", "cells": [{"text", "value", "unit", "source",
/// "reason"}]}], "totals"}], "totals", "count", "uids", "hash", "ms"}`.
#[pyfunction]
fn schedule_rows<'p>(scene: &Bound<'p, PyAny>, schedule: &Bound<'p, PyAny>) -> PyResult<Bound<'p, PyAny>> {
    let t0 = std::time::Instant::now();
    let s = Schedule::parse(&value_of(schedule)?).map_err(err)?;
    let elements = rows::collect(scene, &s)?;
    let mut table = rows::table(&s, &elements).to_json();
    // The settings as read (the defaults filled in), for whoever shows them.
    table["scope"] = json!({"linked": s.linked, "source": s.source});
    table["ms"] = json!(t0.elapsed().as_secs_f64() * 1000.0);
    to_py(scene.py(), &table)
}

/// Whether a change feed step can change a schedule's table (§4.2): it
/// names an element or host the table lists, creates or removes a
/// placement, renames a tag a column or the condition reads, or does not
/// say everything it changed.
#[pyfunction]
fn schedule_stale(table: &Bound<'_, PyAny>, step: &Bound<'_, PyAny>) -> PyResult<bool> {
    Ok(rows::stale(&value_of(table)?, &value_of(step)?))
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(schedule_check, m)?)?;
    m.add_function(wrap_pyfunction!(schedule_rows, m)?)?;
    m.add_function(wrap_pyfunction!(schedule_stale, m)?)?;
    edit::register(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_schedule_reads_and_names_its_problems() {
        let v = json!({"format": FORMAT, "v": 1, "name": "Doors", "lists": "class == 'IfcDoor' and not tag has 'Demolition'",
            "rows": "type", "columns": [{"key": "mark", "field": "copy.name", "sort": "asc", "total": "count"}, {"field": "param.W", "unit": "mm"}],
            "group": ["mark"]});
        let s = Schedule::parse(&v).unwrap();
        assert!(s.per_type && s.linked == LINKED_DEFAULT && s.source);
        assert_eq!(s.columns[0].title, "");
        assert_eq!(s.columns[1].key, "param.W");
        assert_eq!((s.columns[0].sort, s.columns[0].total), (Some(Sort::Asc), Some(Total::Count)));
        let bad = |patch: Value| {
            let mut w = v.clone();
            for (k, x) in patch.as_object().unwrap() {
                w[k] = x.clone();
            }
            Schedule::parse(&w).unwrap_err()
        };
        assert!(bad(json!({"lists": "class == "})).starts_with("Lists:"));
        assert!(bad(json!({"rows": "door"})).contains("per copy or per type"));
        assert!(bad(json!({"group": ["width"]})).contains("no column"));
        assert!(bad(json!({"columns": [{"field": "door.width"}]})).contains("not a schedule field"));
        assert!(bad(json!({"columns": [{"field": "copy.name"}, {"field": "copy.name"}]})).contains("Two columns"));
        assert!(!Schedule::parse(&json!({"format": FORMAT, "scope": {"linked": false}, "columns": []})).unwrap().linked);
    }
}
