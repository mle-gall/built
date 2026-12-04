// SPDX-License-Identifier: GPL-3.0-or-later
//! Editable cells (docs/documentation.md §4.3): a cell's edit goes where
//! its source says, through the command the inspector uses for the same
//! value, as one History step: a parameter through `component_set` (a
//! Repeat's copy through its `SetValues`), a type value through the
//! template's type row, a name through `rename_placement`, a property or a
//! record value through `patch_record_field`, a record attribute through
//! `record_inspector.edit`. Undo, the journal and the change feed behave as
//! for the inspector's edit.
//!
//! What cannot be edited here is refused with the reason, before anything
//! runs: a formula (named), a computed value, a linked element, a row whose
//! copies differ, a value outside a parameter's limits or not one of its
//! choices. A type value is refused until the edit says where it goes:
//! `to: "type"` (the type row: every copy of that type follows) or
//! `to: "copy"` (this copy only, away from its type).
use super::rows::{cell, Reader, Source};
use super::{err, value_of, Field, Schedule};
use crate::live::component::{set_type_value, type_counts, ParamFact};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use serde_json::{json, Value};

type Obj<'p> = Bound<'p, PyAny>;

fn refused<'p>(py: Python<'p>, reason: &str, extra: Value) -> PyResult<Bound<'p, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("ok", false)?;
    d.set_item("step", py.None())?;
    d.set_item("error", py.None())?;
    d.set_item("rejected", reason)?;
    for (k, v) in extra.as_object().into_iter().flatten() {
        d.set_item(k, super::to_py(py, v)?)?;
    }
    Ok(d)
}

/// The number typed into a cell: "900", "900 mm", "0,9" with a comma.
pub(crate) fn number(text: &str, unit: &str) -> Option<f64> {
    let t = text.trim();
    let t = if !unit.is_empty() { t.strip_suffix(unit).unwrap_or(t).trim_end() } else { t };
    t.replace(',', ".").parse::<f64>().ok().filter(|x| x.is_finite())
}

/// A parameter's new value, or why it is refused: its kind, its limits,
/// its choices, in the words of the parameter.
pub(crate) fn param_value(p: &ParamFact, raw: &Value) -> Result<Value, String> {
    let text = match raw {
        Value::String(s) => s.trim().to_owned(),
        Value::Number(n) => n.to_string(),
        Value::Null => return Err(format!("Type a value for {}", p.label)),
        other => other.to_string(),
    };
    let unit = if p.unit == "count" { "" } else { p.unit.as_str() };
    if crate::live::component::numeric_kind(&p.kind) {
        let n = number(&text, unit).ok_or_else(|| format!("{} is a number{}", p.label, if unit.is_empty() { String::new() } else { format!(" in {unit}") }))?;
        if p.kind == "count" && n.fract() != 0.0 {
            return Err(format!("{} is a whole number", p.label));
        }
        if let Some((lo, hi)) = p.range {
            if n < lo - 1e-9 || n > hi + 1e-9 {
                let u = if unit.is_empty() { String::new() } else { format!(" {unit}") };
                return Err(format!("{} must be between {}{u} and {}{u}", p.label, built_types::show_number(lo), built_types::show_number(hi)));
            }
        }
        return Ok(json!(n));
    }
    if !p.choices.is_empty() && !p.choices.iter().any(|c| c == &text) {
        return Err(format!("{} is one of {}", p.label, p.choices.join(", ")));
    }
    Ok(json!(text))
}

/// A property's new value in the kind it has (a number stays a number).
fn record_value(old: &Value, raw: &Value) -> (Value, Option<&'static str>) {
    let kind = old["kind"].as_str().unwrap_or("");
    let text = match raw {
        Value::String(s) => s.trim().to_owned(),
        other => return (other.clone(), None),
    };
    match kind {
        "real" | "length" | "area" | "volume" => (number(&text, "").map_or(json!(text), |n| json!(n)), None),
        "integer" => (text.parse::<i64>().map_or(json!(text), |n| json!(n)), None),
        "boolean" => (json!(matches!(text.to_lowercase().as_str(), "yes" | "true" | "1")), None),
        "" if old.is_null() => (json!(text), Some("text")),
        _ => (json!(text), None),
    }
}

/// Set one cell of a schedule: `element` is the row's element key (its
/// occurrence path joined by `/`), `column` the column key, `value` what
/// was typed; `to` says where a type value goes (`type` or `copy`).
/// Answers as a protocol command: `{"ok", "step", "error", "rejected"}`,
/// plus `element` (the key the row's selection follows) and, for a type
/// value asked without `to`, `needs: "type"`, `type` and `copies`.
#[pyfunction]
#[pyo3(signature = (history, schedule, element, column, value, to=None))]
fn schedule_cell_set<'p>(history: &Obj<'p>, schedule: &Obj<'p>, element: &str, column: &str, value: &Obj<'p>, to: Option<String>) -> PyResult<Bound<'p, PyDict>> {
    let py = history.py();
    let s = Schedule::parse(&value_of(schedule)?).map_err(err)?;
    let scene = history.getattr("scene")?;
    let path: Vec<String> = element.split('/').filter(|p| !p.is_empty()).map(str::to_owned).collect();
    let g = scene.call_method1("resolve_occurrence", (path.clone(),))?;
    if path.is_empty() || g.is_none() {
        return Err(pyo3::exceptions::PyKeyError::new_err(format!("No element {element}")));
    }
    let col = s.columns.iter().find(|c| c.key == column).ok_or_else(|| pyo3::exceptions::PyKeyError::new_err(format!("No column {column}")))?;
    let reader = Reader::new(&scene)?;
    let Some(el) = reader.element(&g, &path, None)? else {
        return refused(py, "This element has no record and no template: the schedule does not list it", json!({}));
    };
    if el.linked.is_some() && !s.linked {
        return refused(py, "This schedule leaves linked files out", json!({}));
    }
    let c = cell(&el, col);
    if !c.source.editable() {
        return refused(py, &c.reason, json!({"source": c.source.word()}));
    }
    let raw = value_of(value)?;
    let target = PyList::new(py, [PyList::new(py, &path)?])?;
    let cp = py.import("built_core.command_protocol")?;
    let reply: Result<Obj<'p>, PyErr> = match &col.field {
        Field::CopyName => {
            let name = raw.as_str().map(str::trim).unwrap_or("");
            if name.is_empty() {
                return refused(py, "Type a name", json!({}));
            }
            cp.getattr("rename_placement")?.call1((history, PyList::new(py, &path)?, name))
        }
        Field::Param(key) => {
            let copy = el.copy.as_ref().expect("a parameter cell is a template copy's");
            let p = copy.params.iter().find(|p| &p.key == key).expect("its parameter");
            let new = match param_value(p, &raw) {
                Ok(v) => v,
                Err(why) => return refused(py, &why, json!({})),
            };
            let values = super::to_py(py, &json!({key.clone(): new.clone()}))?;
            match (c.source, to.as_deref()) {
                (Source::Type, None) => {
                    let n = type_counts(&scene)?.get(&(copy.template.clone(), copy.type_id.clone())).copied().unwrap_or(1);
                    let label = if copy.type_label.is_empty() { copy.type_name.clone() } else { copy.type_label.clone() };
                    let reason = format!("{} is set by the type {label}: change the type ({n} {} follow) or this copy only", p.label, if n == 1 { "copy" } else { "copies" });
                    return refused(py, &reason, json!({"needs": "type", "type": label, "copies": n}));
                }
                (Source::Type, Some("type")) => {
                    let column = p.column.clone().unwrap_or_else(|| key.clone());
                    set_type_value(history, &copy.template, copy.type_id.as_deref().unwrap_or(""), &column, new).map(|d| d.into_any())
                }
                (Source::Type, Some("copy")) | (Source::Copy, _) => cp.getattr("component_set")?.call1((history, PyList::new(py, [&g])?, values)),
                (_, Some(other)) => return refused(py, &format!("A type value goes to the type or to the copy, not “{other}”"), json!({})),
                _ => unreachable!("only editable sources reach here"),
            }
        }
        Field::Pset(set, prop) => {
            let old = &el.record["psets"][set.as_str()][prop.as_str()];
            let (new, kind) = record_value(old, &raw);
            let kw = PyDict::new(py);
            kw.set_item("placements", &target)?;
            kw.set_item("path", vec!["psets", set.as_str(), prop.as_str()])?;
            kw.set_item("value", super::to_py(py, &new)?)?;
            kw.set_item("schema", "IFC4")?;
            if let Some(k) = kind {
                kw.set_item("property_kind", k)?;
            }
            py.import("built_core.protocol.records")?.getattr("patch_record_field")?.call((history,), Some(&kw))
        }
        Field::Record(rpath) => {
            let kw = PyDict::new(py);
            kw.set_item("placements", &target)?;
            kw.set_item("path", rpath.clone())?;
            kw.set_item("value", super::to_py(py, &raw)?)?;
            kw.set_item("schema", "IFC4")?;
            py.import("built_core.protocol.records")?.getattr("patch_record_field")?.call((history,), Some(&kw))
        }
        Field::Ifc(attr) => {
            let paths = PyList::new(py, [scene.call_method1("occurrence_path", (&g,))?])?;
            let patch = super::to_py(py, &json!({attr.clone(): raw}))?;
            py.import("core.record_inspector")?.getattr("edit")?.call1((history, paths, "fields", patch, "IFC4"))
        }
        _ => return refused(py, &c.reason, json!({})),
    };
    let reply = match reply {
        Ok(r) => r,
        Err(e) if e.is_instance_of::<pyo3::exceptions::PyValueError>(py) => {
            return refused(py, &e.value(py).str()?.to_string(), json!({}));
        }
        Err(e) => return Err(e),
    };
    let out = PyDict::new(py);
    if let Ok(d) = reply.cast::<PyDict>() {
        out.update(d.as_mapping())?;
    }
    if out.get_item("ok")?.is_none() {
        out.set_item("ok", true)?;
        out.set_item("error", py.None())?;
        out.set_item("rejected", py.None())?;
        if out.get_item("step")?.is_none() {
            out.set_item("step", py.None())?;
        }
    }
    out.set_item("element", element)?;
    Ok(out)
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(schedule_cell_set, m)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn width() -> ParamFact {
        ParamFact { key: "W".into(), label: "Width".into(), kind: "length".into(), unit: "mm".into(), range: Some((600.0, 1200.0)), ..Default::default() }
    }

    #[test]
    fn values_are_read_in_the_parameters_words() {
        assert_eq!(param_value(&width(), &json!("900 mm")).unwrap(), json!(900.0));
        assert_eq!(param_value(&width(), &json!(950)).unwrap(), json!(950.0));
        assert_eq!(param_value(&width(), &json!("1300")).unwrap_err(), "Width must be between 600 mm and 1200 mm");
        assert_eq!(param_value(&width(), &json!("wide")).unwrap_err(), "Width is a number in mm");
        let hand = ParamFact { key: "hand".into(), label: "Hand".into(), kind: "choice".into(), choices: vec!["Left".into(), "Right".into()], ..Default::default() };
        assert_eq!(param_value(&hand, &json!("Right")).unwrap(), json!("Right"));
        assert_eq!(param_value(&hand, &json!("Up")).unwrap_err(), "Hand is one of Left, Right");
        let n = ParamFact { key: "n".into(), label: "Leaves".into(), kind: "count".into(), unit: "count".into(), ..Default::default() };
        assert_eq!(param_value(&n, &json!("2.5")).unwrap_err(), "Leaves is a whole number");
        assert_eq!(number("0,9", ""), Some(0.9));
    }

    #[test]
    fn a_property_keeps_its_kind() {
        assert_eq!(record_value(&json!({"kind": "real", "value": 1.0}), &json!("2.5")), (json!(2.5), None));
        assert_eq!(record_value(&json!({"kind": "boolean", "value": false}), &json!("Yes")), (json!(true), None));
        assert_eq!(record_value(&Value::Null, &json!("EI30")), (json!("EI30"), Some("text")));
    }
}
