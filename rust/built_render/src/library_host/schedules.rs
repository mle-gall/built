// SPDX-License-Identifier: GPL-3.0-or-later
//! Schedules in the Library (docs/documentation.md §4).
//!
//! A **schedule** (`built.schedule`) lists the model's elements that meet
//! a condition, one row per copy or per type, with columns named by field
//! (`copy.name`, `type.name`, `param.W`, `pset.Pset_DoorCommon.FireRating`,
//! …), grouped, sorted and totalled. It is a Library item of kind
//! `schedules`; add-on packs ship them as items, so no trade schedule is
//! written in the app.
use super::views::{line_drawing, rows_with};
use super::*;
use serde_json::Value;

/// What a schedule lists and shows, in words.
pub(crate) fn schedule_rows(data: &Value) -> Vec<(String, String, String)> {
    let lists = data["lists"].as_str().map(str::trim).filter(|l| !l.is_empty()).unwrap_or("Every element with a record");
    let per = if data["rows"] == "type" { "One row per type" } else { "One row per copy" };
    let titles: Vec<&str> = data["columns"].as_array().into_iter().flatten().filter_map(|c| c["title"].as_str().or(c["field"].as_str())).collect();
    let shown: Vec<&str> = titles.iter().take(6).copied().collect();
    let more = if titles.len() > shown.len() { "…" } else { "" };
    vec![
        ("Lists".to_owned(), lists.to_owned(), String::new()),
        ("Rows".to_owned(), per.to_owned(), String::new()),
        ("Columns".to_owned(), if shown.is_empty() { "None yet".to_owned() } else { format!("{}{more}", shown.join(", ")) }, String::new()),
    ]
}

/// A schedule's tile: a table, its header ruled heavier, a column per
/// field (at most five).
pub(crate) fn schedule_picture(data: &Value) -> Value {
    let cols = data["columns"].as_array().map_or(1, Vec::len).clamp(1, 5);
    let (w, h) = (90.0, 54.0);
    let mut lines = vec![[0.0, 0.0, w, 0.0], [w, 0.0, w, h], [w, h, 0.0, h], [0.0, h, 0.0, 0.0], [0.0, h - 11.0, w, h - 11.0], [0.0, h - 12.0, w, h - 12.0]];
    for r in 1..5 {
        let y = (h - 12.0) * r as f64 / 5.0;
        lines.push([0.0, y, w, y]);
    }
    for c in 1..cols {
        let x = w * c as f64 / cols as f64;
        lines.push([x, 0.0, x, h]);
    }
    line_drawing(&lines)
}

/// Schedules: kept, listed and described here.
#[pyclass(module = "built_render.wgpu_library", extends = LibraryProvider, dict)]
pub struct SchedulesProvider;

#[pymethods]
impl SchedulesProvider {
    #[new]
    pub(crate) fn new() -> PyClassInitializer<Self> {
        PyClassInitializer::from(LibraryProvider).add_subclass(SchedulesProvider)
    }

    #[classattr]
    fn id() -> &'static str {
        "schedules"
    }

    #[classattr]
    fn label() -> &'static str {
        "Schedules"
    }

    fn items<'py>(&self, py: Python<'py>, ctx: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        rows_with(py, ctx, "schedules", schedule_rows, schedule_picture)
    }
}

pub(super) fn register(sub: &Bound<'_, PyModule>) -> PyResult<()> {
    sub.add_class::<SchedulesProvider>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_schedule_reads_in_words() {
        let data = json!({"format": "built.schedule", "v": 1, "name": "Members", "lists": "class == 'IfcBeam'", "rows": "type",
            "columns": [{"key": "mark", "title": "Mark", "field": "copy.name"}, {"key": "len", "field": "param.L"}]});
        let rows = schedule_rows(&data);
        assert_eq!(rows[0].1, "class == 'IfcBeam'");
        assert_eq!(rows[1].1, "One row per type");
        assert_eq!(rows[2].1, "Mark, param.L");
        assert_eq!(schedule_rows(&json!({"columns": []}))[0].1, "Every element with a record");
        assert_eq!(schedule_picture(&data)["curves"].as_array().unwrap().len(), 11);
    }
}
