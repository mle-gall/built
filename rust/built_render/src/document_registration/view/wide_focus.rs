// SPDX-License-Identifier: GPL-3.0-or-later
//! Precision bakes for a prototype containing several remote sites. At 1 Mm
//! f32 vertices are 6.25 cm apart. Moving an already narrowed vertex cannot
//! recover the detail, so bake from the source mesh in the new local frame.
use super::*;

pub(super) fn frames_edited(view: &Obj<'_>, tracker: &Obj<'_>) -> PyResult<bool> {
    let packed = view.getattr("packed")?;
    let Some(frames) = packed.getattr_opt("_wide_frames")? else {
        return Ok(false);
    };
    if frames.len()? == 0 {
        return Ok(false);
    }
    let ids = tracker.getattr("spatial_rows")?;
    let removed = tracker.getattr("removed")?;
    let changed = tracker.getattr("changed")?;
    let resident = tracker.getattr("resident")?;
    let touched = pyo3::types::PySet::empty(view.py())?;
    touched.call_method1("update", (ids,))?;
    touched.call_method1("update", (removed,))?;
    let meshes = pyo3::types::PySet::empty(view.py())?;
    for entry in changed.try_iter()? {
        meshes.add(entry?.get_item(0)?.as_ptr() as usize)?;
    }
    for frame in frames.try_iter()? {
        let frame = frame?;
        if meshes.contains(frame.get_item(1)?.as_ptr() as usize)?
            || !touched
                .call_method1(
                    "isdisjoint",
                    (resident.call_method1("members", (frame.get_item(0)?,))?,),
                )?
                .is_truthy()?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn snapshot_mesh<'p>(mesh: &Obj<'p>, deep: &Obj<'p>) -> PyResult<Obj<'p>> {
    let py = mesh.py();
    let state = mesh.getattr("__dict__")?.cast_into::<PyDict>()?;
    let Some(source) = state.get_item("_deferred_source")?.filter(|s| !s.is_none()) else {
        return deep.call1((mesh,));
    };
    // Imported geometry keeps read-only file arrays until its first edit.
    // Deepcopy on DeferredMesh would weld every vertex on the event loop.
    let class = mesh.get_type();
    let snapshot = py
        .import("builtins")?
        .getattr("object")?
        .call_method1("__new__", (class,))?;
    let fields = snapshot.getattr("__dict__")?;
    fields.call_method1("update", (state,))?;
    let source = source.call_method0("copy")?.cast_into::<PyDict>()?;
    source.set_item("meta", deep.call1((source.get_item("meta")?,))?)?;
    fields.set_item("_deferred_source", source)?;
    Ok(snapshot)
}

pub(super) fn schedule(view: &Obj<'_>, packed: &Obj<'_>, origin: &Obj<'_>) -> PyResult<()> {
    let py = view.py();
    let token = (
        packed.as_ptr() as usize,
        origin,
        view.getattr("scene")?.getattr("display_version")?,
        view.getattr("_source_pose")?.get_item(2)?,
    )
        .into_bound_py_any(py)?;
    if token.eq(attr(view, "_precision_request")?)? {
        return Ok(());
    }
    view.setattr("_precision_request", &token)?;
    let (held, request) = (view.clone().unbind(), token.unbind());
    let start = callback(py, move |py| {
        let (view, request) = (held.bind(py), request.bind(py));
        if !current(view, request)? {
            return Ok(());
        }
        let packed = view.getattr("packed")?;
        let focus = request.get_item(1)?;
        let np = py.import("numpy")?;
        let deep = py.import("copy")?.getattr("deepcopy")?;
        let prototypes = PyList::empty(py);
        let changes = PyList::empty(py);
        let paints = PyDict::new(py);
        for entry in packed.getattr("_wide_frames")?.try_iter()? {
            let entry = entry?;
            let (code, mesh, world) = (entry.get_item(0)?, entry.get_item(1)?, entry.get_item(2)?);
            let mut local = np.call_method1("asarray", (&focus,))?;
            if !world.is_none() {
                let xyz = pyo3::types::PySlice::new(py, 0, 3, 1);
                local = local.sub(world.get_item((3, &xyz))?)?.matmul(
                    np.getattr("linalg")?
                        .call_method1("pinv", (world.get_item((&xyz, &xyz))?,))?,
                )?;
            }
            let bounds = entry.get_item(5)?;
            local = np.call_method1("clip", (local, bounds.get_item(0)?, bounds.get_item(1)?))?;
            let anchor = packed.getattr("prototype_origins")?.get_item(&code)?;
            let choose = py
                .import("built_core.coordinate_frame")?
                .getattr("choose_origin")?;
            if choose.call1((local, &anchor))?.eq(&anchor)? {
                continue;
            }
            let group = py
                .import("built_core.group")?
                .getattr("Group")?
                .call1((snapshot_mesh(&mesh, &deep)?,))?;
            if !world.is_none() {
                group.setattr(
                    "xform",
                    py.import("formats.built")?
                        .call_method1("placement", (world.call_method0("ravel")?,))?,
                )?;
            }
            group.setattr("billboard", entry.get_item(4)?)?;
            paints.set_item(group.as_ptr() as usize, deep.call1((entry.get_item(3)?,))?)?;
            prototypes.append(&group)?;
            changes.append((mesh, py.None(), code))?;
        }
        if changes.is_empty() {
            packed.setattr("bake_focus", focus)?;
            view.setattr("_precision_request", py.None())?;
            return Ok(());
        }
        let kw = PyDict::new(py);
        kw.set_item("groups", &prototypes)?;
        let stage = py
            .import("built_core.scene")?
            .getattr("Scene")?
            .call((), Some(&kw))?;
        let kw = PyDict::new(py);
        kw.set_item("baked_paints", paints)?;
        kw.set_item("focus", focus)?;
        kw.set_item("texture_images", false)?;
        kw.set_item(
            "hidden_tags",
            view.getattr("_instance_updates")?
                .getattr("_hidden_tags")?
                .call_method0("copy")?,
        )?;
        if !view.hasattr("_inference_worker")? {
            view.setattr("_inference_worker", index_worker(py)?)?;
        }
        let future = view.getattr("_inference_worker")?.call_method(
            "submit",
            (py.import("built_core")?.getattr("pack_scene")?, stage),
            Some(&kw),
        )?;
        publish(view, request, &changes, &prototypes, &future)
    })?;
    later(view, 100, start.into_any())
}

fn current(view: &Obj<'_>, token: &Obj<'_>) -> PyResult<bool> {
    let packed = view.getattr("packed")?;
    Ok(!truthy(view, "_closed")?
        && token.eq(attr(view, "_precision_request")?)?
        && packed.as_ptr() as usize == token.get_item(0)?.extract::<usize>()?
        && packed.getattr("origin")?.eq(token.get_item(1)?)?
        && view
            .getattr("scene")?
            .getattr("display_version")?
            .eq(token.get_item(2)?)?)
}

fn publish<'p>(
    view: &Obj<'p>,
    request: &Obj<'p>,
    changes: &Bound<'p, PyList>,
    prototypes: &Bound<'p, PyList>,
    future: &Obj<'p>,
) -> PyResult<()> {
    let py = view.py();
    let (held, token, changed, groups, job) = (
        view.clone().unbind(),
        request.clone().unbind(),
        changes.clone().unbind(),
        prototypes.clone().unbind(),
        future.clone().unbind(),
    );
    let poll = callback(py, move |py| {
        let (view, token, job) = (held.bind(py), token.bind(py), job.bind(py));
        if !current(view, token)? {
            job.call_method0("cancel")?;
            return Ok(());
        }
        if !job.call_method0("done")?.is_truthy()? {
            return publish(view, token, changed.bind(py), groups.bind(py), job);
        }
        let baked = job.call_method0("result")?;
        let packed = view.getattr("packed")?;
        let tracker = view.getattr("_instance_updates")?;
        let kw = PyDict::new(py);
        kw.set_item("prepared", (changed.bind(py), groups.bind(py), baked))?;
        let empty = py.import("numpy")?.call_method1("empty", (0, "int64"))?;
        let renderer = if truthy(view, "_scene_dirty")? {
            none(py)
        } else {
            view.getattr("renderer")?
        };
        tracker.call_method("apply", (&empty, py.None(), renderer), Some(&kw))?;
        packed.setattr("bake_focus", token.get_item(1)?)?;
        view.setattr("_precision_request", py.None())?;
        let index = view.getattr("inference_index")?;
        if !index.is_none() {
            let kw = PyDict::new(py);
            kw.set_item("code_rows", tracker.getattr("changed_code_rows")?)?;
            index.call_method("update", (&empty, &packed), Some(&kw))?;
        } else {
            view.call_method0("_prepare_inference")?;
        }
        // GeometryFrame uses the same anchors for snapping and editing.
        let remote = PyDict::new(py);
        for entry in view.getattr("_remote_meshes")?.try_iter()? {
            let entry = entry?;
            remote.set_item(entry.get_item(0)?.as_ptr() as usize, &entry)?;
        }
        let loose = view.getattr("scene")?.getattr("loose_mesh")?;
        for entry in changed.bind(py).iter() {
            let mesh = entry.get_item(0)?;
            if !mesh.is(&loose) {
                let origin = packed
                    .getattr("prototype_origins")?
                    .get_item(entry.get_item(2)?)?;
                remote.set_item(mesh.as_ptr() as usize, (mesh, origin))?;
            }
        }
        view.setattr("_remote_meshes", remote.values().to_tuple())?;
        view.setattr("_billboards", billboards(py)?.call1((&packed,))?)?;
        view.setattr("_selection_signature", py.None())?;
        view.setattr("_pick_frame_dirty", true)?;
        view.call_method0("update")?;
        Ok(())
    })?;
    later(view, 16, poll.into_any())
}
