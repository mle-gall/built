//! The model lane's Rust:
//! what `core/units`, `layers`, `element_set`, `camera`, `hlr` (the section
//! cut, the rest of the
//! hidden-line maths), `section`, `dimension`, `saved_views`, `texture`,
//! `group`, `links` and the tag-folder tree moved here. `lib.rs` calls
//! `register_model` once; new model modules register below, never there.

use pyo3::prelude::*;

pub mod anchor_broad;
pub mod camera_live;
mod orbit_camera;
pub mod auto_perspective;
pub mod dimension_frame;
pub mod edit_context;
pub mod group_frame;
pub mod group_mesh;
pub mod hlr_view;
pub(crate) mod hlr_api;
pub(crate) mod vista;
pub mod linetypes;
pub mod link_io;
pub(crate) mod mount_archive;
mod mount_layout;
mod mount_views;
#[cfg(any(unix, windows))]
pub(crate) use mount_views::draw_sources;
pub mod links;
pub mod link_meshes;
pub mod placement_walks;
pub mod pyfloat;
pub mod saved_view;
pub mod saved_record;
pub mod saved_view_state;
pub mod scene_bounds;
pub mod scene_clear;
pub mod scene_mesh_states;
pub mod scene_revision;
pub mod solid_checks;
pub mod section_cut;
pub mod section_fill;
pub mod selection;
pub mod tag_edits;
pub mod tag_folders;
pub mod tag_styles;
pub mod texture_maths;
pub mod units_format;
pub(crate) mod units_api;
pub(crate) mod texture_api;
pub(crate) mod doc_model_api;
pub(crate) mod dimension_api;
pub(crate) mod layers_api;
pub(crate) mod links_api;
pub(crate) mod group_api;
pub(crate) mod scene_api;
pub mod py_class;

/// A module already imported, from `sys.modules`: `py.import` runs the
/// import hooks every time (over a microsecond under PySide's), and these
/// rules run per entity (`tests/test_no_import_in_hot_calls.py`). Imported
/// the ordinary way when it is not loaded yet.
pub(crate) fn module<'py>(py: Python<'py>, name: &str) -> PyResult<Bound<'py, PyAny>> {
    static MODULES: pyo3::sync::PyOnceLock<Py<PyAny>> = pyo3::sync::PyOnceLock::new();
    let modules = MODULES.get_or_try_init(py, || py.import("sys")?.getattr("modules").map(Bound::unbind))?.bind(py);
    match modules.call_method1("get", (name,))? {
        m if !m.is_none() && !initializing(&m)? => Ok(m),
        // Not loaded, or still being imported by another thread: sys.modules
        // holds a module before its body has run, and taking it from there
        // read "partially initialized module 'core.bim_registry' has no
        // attribute 'get'" when the document thread loaded a linked file
        // while the window imported that module. The import waits for it.
        _ => Ok(py.import(name)?.into_any()),
    }
}

/// A module whose body is still running (`__spec__._initializing`).
pub(crate) fn initializing(m: &Bound<'_, PyAny>) -> PyResult<bool> {
    match m.getattr_opt("__spec__")? {
        Some(spec) if !spec.is_none() => Ok(spec.getattr_opt("_initializing")?.is_some_and(|v| v.is_truthy().unwrap_or(false))),
        _ => Ok(false),
    }
}

/// Every Python function and class of the model lane.
pub fn register_model(m: &Bound<'_, PyModule>) -> PyResult<()> {
    units_format::register(m)?;
    py_class::register(m)?;
    linetypes::register(m)?;
    selection::register(m)?;
    camera_live::register(m)?;
    orbit_camera::register(m)?;
    section_cut::register(m)?;
    section_fill::register(m)?;
    group_frame::register(m)?;
    tag_folders::register(m)?;
    dimension_frame::register(m)?;
    saved_view::register(m)?;
    hlr_view::register(m)?;
    texture_maths::register(m)?;
    tag_edits::register(m)?;
    tag_styles::register(m)?;
    anchor_broad::register(m)?;
    saved_view_state::register(m)?;
    scene_bounds::register(m)?;
    scene_mesh_states::register(m)?;
    solid_checks::register(m)?;
    placement_walks::register(m)?;
    links::register(m)?;
    link_io::register(m)?;
    m.add_function(wrap_pyfunction!(mount_views::poll_mounted_sources, m)?)?;
    m.add_function(wrap_pyfunction!(mount_views::mounted_element, m)?)?;
    group_mesh::register(m)?;
    scene_revision::register(m)?;
    scene_clear::register(m)?;
    edit_context::register(m)?;
    Ok(())
}
