// SPDX-License-Identifier: GPL-3.0-or-later
//! Set recipes in the Library (docs/documentation.md §1.3, §1.8).
//!
//! A **set recipe** (`built.set_recipe`) is the rules that make a sheet
//! set: for each storey, façade, section plane or schedule, which view
//! template, which number and title, how many per sheet. It is a Library
//! item of kind `recipes`; add-on packs ship them as items. Generate set
//! (slice G1) reads them; until then they are listed, described and kept.
use super::views::{line_drawing, rows_with};
use super::*;
use serde_json::Value;

/// What a recipe holds, in words: its paper, its rules, its numbering.
pub(crate) fn recipe_rows(data: &Value) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let paper = data["paper"].as_str().unwrap_or("");
    if !paper.is_empty() {
        let side = if data["landscape"] == false { "portrait" } else { "landscape" };
        out.push(("Paper".to_owned(), format!("{paper} {side}"), String::new()));
    }
    let rules: Vec<&Value> = data["rules"].as_array().into_iter().flatten().collect();
    let names: Vec<String> = rules
        .iter()
        .map(|r| {
            let name = r["name"].as_str().filter(|n| !n.is_empty()).or(r["key"].as_str()).unwrap_or("Rule");
            match r["for_each"]["kind"].as_str() {
                Some(kind) => format!("{name} (each {})", kind),
                None => name.to_owned(),
            }
        })
        .collect();
    out.push((
        "Rules".to_owned(),
        if names.is_empty() { "None yet".to_owned() } else { names.join(", ") },
        String::new(),
    ));
    let scheme = &data["revision_scheme"];
    if scheme.is_object() {
        let prefix = scheme["prefix"].as_str().unwrap_or("P");
        let digits = scheme["digits"].as_u64().unwrap_or(2) as usize;
        let start = scheme["start"].as_u64().unwrap_or(1);
        out.push(("Revisions".to_owned(), format!("{prefix}{start:0digits$}, {prefix}{:0digits$}…", start + 1), String::new()));
    }
    out
}

/// A recipe's tile: a row of pages, one per rule (at most four).
pub(crate) fn recipe_picture(data: &Value) -> Value {
    let n = data["rules"].as_array().map_or(1, Vec::len).clamp(1, 4);
    let (w, h, gap) = (42.0, 30.0, 6.0);
    let mut lines = Vec::new();
    for i in 0..n {
        let x = i as f64 * (w + gap);
        lines.extend([[x, 0.0, x + w, 0.0], [x + w, 0.0, x + w, h], [x + w, h, x, h], [x, h, x, 0.0]]);
        // The title block strip along the bottom of each page.
        lines.push([x + w * 0.55, 0.0, x + w * 0.55, h * 0.22]);
        lines.push([x + w * 0.55, h * 0.22, x + w, h * 0.22]);
    }
    line_drawing(&lines)
}

/// Set recipes: kept, listed and described here; used by Generate set.
#[pyclass(module = "built_render.wgpu_library", extends = LibraryProvider, dict)]
pub struct RecipesProvider;

#[pymethods]
impl RecipesProvider {
    #[new]
    pub(crate) fn new() -> PyClassInitializer<Self> {
        PyClassInitializer::from(LibraryProvider).add_subclass(RecipesProvider)
    }

    #[classattr]
    fn id() -> &'static str {
        "recipes"
    }

    #[classattr]
    fn label() -> &'static str {
        "Set recipes"
    }

    fn items<'py>(&self, py: Python<'py>, ctx: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        rows_with(py, ctx, "recipes", recipe_rows, recipe_picture)
    }

    /// The header's Import pack…: add-on packs bring set recipes as items.
    fn type_action(&self, ctx: &Bound<'_, PyAny>, action: &str) -> PyResult<()> {
        if action == "import" {
            super::packs::ask_import(ctx)?;
        }
        Ok(())
    }
}

pub(super) fn register(sub: &Bound<'_, PyModule>) -> PyResult<()> {
    sub.add_class::<RecipesProvider>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_recipe_reads_in_words() {
        let data = json!({"format": "built.set_recipe", "v": 1, "name": "Permit set", "paper": "A3", "landscape": true,
            "revision_scheme": {"prefix": "P", "digits": 2, "start": 1},
            "rules": [{"key": "plans", "name": "Plans", "for_each": {"kind": "storey"}}, {"key": "sched", "name": "Schedules", "for_each": {"kind": "schedule"}}]});
        let rows = recipe_rows(&data);
        assert_eq!(rows[0].1, "A3 landscape");
        assert_eq!(rows[1].1, "Plans (each storey), Schedules (each schedule)");
        assert_eq!(rows[2].1, "P01, P02…");
        assert_eq!(recipe_rows(&json!({"rules": []}))[0].1, "None yet");
        assert_eq!(recipe_picture(&data)["curves"].as_array().unwrap().len(), 12);
    }
}
