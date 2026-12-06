// SPDX-License-Identifier: GPL-3.0-or-later
//! Sheet sets (docs/documentation.md §1.3, §1.6; P6 slice G1): set recipes,
//! their targets, Generate and Update, generated annotations and anchors.
pub mod anchor;
pub mod generate;
pub mod recipe;
pub mod targets;

use pyo3::prelude::*;

/// Read-only functions, on `built_core`.
pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(generate::sheet_sets, m)?)?;
    m.add_function(wrap_pyfunction!(generate::sheet_made_by_words, m)?)?;
    m.add_function(wrap_pyfunction!(generate::sheet_made_by_parts, m)?)?;
    m.add_function(wrap_pyfunction!(generate::sheet_set_pending, m)?)?;
    m.add_function(wrap_pyfunction!(anchor::sheet_lost_annotations, m)?)?;
    m.add_function(wrap_pyfunction!(anchor::sheet_lost_marks, m)?)?;
    m.add_function(wrap_pyfunction!(anchor::sheet_lost_generation, m)?)?;
    m.add_function(wrap_pyfunction!(set_recipe_check, m)?)?;
    m.add_function(wrap_pyfunction!(set_recipe_plain, m)?)?;
    Ok(())
}

/// The commands, on `built_core.command_protocol`.
pub(crate) fn register_commands(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(generate::sheet_set_generate, m)?)?;
    m.add_function(wrap_pyfunction!(generate::sheet_set_update, m)?)
}

/// `None` when a set recipe reads, else its problem.
#[pyfunction]
pub fn set_recipe_check(data: &str) -> Option<String> {
    match serde_json::from_str::<serde_json::Value>(data) {
        Ok(v) => recipe::Recipe::parse(&v).err(),
        Err(e) => Some(e.to_string()),
    }
}

/// The plain recipe (JSON): a plan of each storey, the façades, the sections.
#[pyfunction]
pub fn set_recipe_plain() -> String {
    recipe::plain().to_string()
}
