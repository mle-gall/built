//! Window-owned sheet drawing cache. A job may publish only into the
//! generation that requested it. The previous drawing stays on the page
//! while gathering geometry and drawing its replacement.
use pyo3::{
    prelude::*,
    types::{PyDict, PyTuple},
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    time::{Duration, Instant},
};

type Obj<'p> = Bound<'p, PyAny>;
type Id = u64;
mod activity;
mod index;
pub mod record;
use index::{ScopeIndex, WorldBox};
type PlaneScope = ([[f64; 3]; 3], [f64; 2]);

#[derive(Default)]
struct Frame {
    signature: String,
    saved_view: Option<Id>,
    named: bool,
    generation: u64,
    drawn: Option<u64>,
    product: Option<Py<PyDict>>,
    plane: Option<PlaneScope>,
    frozen: bool,
    paused: bool,
    vector: bool,
    follows_bounds: bool,
    picture: Option<Py<PyAny>>,
    annotations: Option<Py<PyAny>>,
    after: Option<Instant>,
    /// A frozen (issued) vector frame is still drawn from the current
    /// model, here, so its sheet knows whether it changed since the issue
    /// (docs/documentation.md §3.2); the paper keeps the issued drawing.
    live: Option<Py<PyDict>>,
    live_drawn: Option<u64>,
    /// Model changes that touched a frozen frame (raster frames are not
    /// redrawn while frozen: this is what says they changed).
    touched: u64,
    /// The hash of `product` (unfrozen) or `live` (frozen) at a generation.
    hash: Option<(u64, String)>,
}

impl Frame {
    fn mark(&mut self, settle: bool) {
        if self.frozen {
            self.generation += 1;
            self.touched += 1;
            self.after = settle.then(|| Instant::now() + Duration::from_millis(300));
            return;
        }
        self.paused = false;
        self.generation += 1;
        self.after = settle.then(|| Instant::now() + Duration::from_millis(300));
    }
    /// Whether this frame has nothing left to draw.
    fn done(&self) -> bool {
        if self.frozen {
            !self.vector || self.live_drawn == Some(self.generation)
        } else {
            self.drawn == Some(self.generation)
        }
    }
}

struct Work {
    id: Id,
    catalog_only: bool,
    generation: u64,
    task: Py<PyAny>,
    version: i64,
    future: Option<Py<PyAny>>,
}

#[pyclass(module = "built_render.sheet_frames")]
#[derive(Default)]
pub struct FrameCache {
    root: Id,
    auto_raster: bool,
    bounds: Option<WorldBox>,
    revision: u64,
    catalog: Option<Py<PyAny>>,
    index: Option<ScopeIndex>,
    version: i64,
    frames: HashMap<Id, Frame>,
    order: VecDeque<(Id, Py<PyAny>)>,
    active: Option<Work>,
    pool: Option<Py<PyAny>>,
    started: Option<Instant>,
    job: Option<Py<PyAny>>,
    /// The issued drawings installed per sheet (sheet key → member), and
    /// the model state they were planned from.
    issued: HashMap<Id, String>,
    issued_plan: Option<(i64, String)>,
    /// Content stamps and statuses per sheet, by the inputs they were made from.
    stamps: HashMap<Id, (String, Option<String>)>,
    statuses: HashMap<Id, (String, Py<PyDict>)>,
    /// Frozen sheets whose issued drawing the model does not hold.
    missing: HashSet<Id>,
    /// The model's plugin data as drawings read it (without the view
    /// templates the model keeps: a template edit restates its views'
    /// fields, so only those redraw).
    plugin_print: Option<u64>,
}

/// A digest of the plugin data that may reach a drawing: everything but
/// the model's view templates (`library.scenes`), set recipes and sheet
/// sets.
fn plugin_print(scene: &Obj<'_>) -> PyResult<u64> {
    use std::hash::{Hash, Hasher};
    let py = scene.py();
    let data = scene.getattr("plugin_data")?;
    let copy = PyDict::new(py);
    for (k, v) in data.call_method0("items")?.try_iter()?.map(|kv| kv?.extract::<(Obj, Obj)>()).collect::<PyResult<Vec<_>>>()? {
        if k.eq("library")? && v.is_instance_of::<PyDict>() {
            let lib = v.cast::<PyDict>()?.copy()?;
            lib.del_item("scenes").ok();
            // Set recipes and schedules reach no view's drawing.
            lib.del_item("recipes").ok();
            copy.set_item(k, lib)?;
        } else if k.eq("built.sheet_sets")? {
            // A set's state (its recipe, what it made and left out) is no
            // drawing's input: Generate redraws only the views it makes.
            continue;
        } else {
            copy.set_item(k, v)?;
        }
    }
    let kw = PyDict::new(py);
    kw.set_item("sort_keys", true)?;
    kw.set_item("default", py.get_type::<pyo3::types::PyString>())?;
    let text: String = py.import("json")?.getattr("dumps")?.call((copy,), Some(&kw))?.extract()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    Ok(h.finish())
}

fn id(o: &Obj<'_>) -> PyResult<Id> {
    o.getattr("_doc_key")?.extract()
}
pub(super) fn signature(frame: &Obj<'_>) -> PyResult<String> {
    let py = frame.py();
    let mut fields = Vec::new();
    for &k in crate::sheet_workspace::CONTENT_FIELDS.iter().chain(
        [
            "template",
            "template_rev",
            "hand",
            "crop",
            "target",
            "plan_symbols",
            "cut_hatch_mm",
        ]
        .iter(),
    ) {
        fields.push(
            frame
                .getattr_opt(k)?
                .unwrap_or_else(|| py.None().into_bound(py)),
        );
    }
    Ok(PyTuple::new(py, fields)?.repr()?.to_string())
}

fn state<'p>(view: &Obj<'p>) -> PyResult<Bound<'p, FrameCache>> {
    let scene = view.getattr("source_viewport")?.getattr("scene")?;
    let root = id(&scene.getattr("_root")?)?;
    if let Some(cache) = view.getattr_opt("_sheet_frame_cache")? {
        let c = cache.cast_into::<FrameCache>()?;
        if c.borrow().root == root {
            return Ok(c);
        }
    }
    let c = Bound::new(
        view.py(),
        FrameCache {
            root,
            auto_raster: view
                .getattr_opt("_sheet_auto_raster")?
                .map_or(Ok(true), |v| v.is_truthy())?,
            version: -1,
            plugin_print: plugin_print(&scene).ok(),
            ..Default::default()
        },
    )?;
    view.setattr("_sheet_frame_cache", &c)?;
    Ok(c)
}

fn changed_placements<'p>(
    step: &Obj<'p>,
    changes: &mut Vec<(String, bool)>,
    meshes: &mut Vec<Obj<'p>>,
    views: &mut HashSet<Id>,
    sheets: &mut bool,
    plugins: &mut bool,
) -> PyResult<bool> {
    if !step.getattr("complete")?.is_truthy()? {
        return Ok(false);
    }
    for mesh in step.getattr("meshes")?.try_iter()? {
        meshes.push(mesh?);
    }
    for field in step.getattr("scene_fields")?.try_iter()? {
        match field?.extract::<String>()?.as_str() {
            // The sheet record's issue table (sheets/issues.rs) draws nothing.
            "compositions" | "sheet_issues" => *sheets = true,
            // Known once its digest is compared (`plugin_print`).
            "plugin_data" => *plugins = true,
            _ => return Ok(false),
        }
    }
    for (family, ids) in step.getattr("records")?.cast::<PyDict>()?.iter() {
        if ids.is_empty()? {
            continue;
        }
        match family.extract::<String>()?.as_str() {
            "sheets" => *sheets = true,
            "views" => views.extend(ids.extract::<Vec<Id>>()?),
            _ => return Ok(false),
        }
    }
    for key in ["materials", "tags"] {
        for v in step.getattr(key)?.cast::<PyDict>()?.values().iter() {
            if v.is_truthy()? {
                return Ok(false);
            }
        }
    }
    let placements = step.getattr("placements")?;
    for field in ["created", "modified", "removed"] {
        for uid in placements.get_item(field)?.try_iter()? {
            changes.push((uid?.extract()?, field == "removed"));
        }
    }
    Ok(true)
}

impl FrameCache {
    fn sync(&mut self, view: &Obj<'_>, source: &Obj<'_>, scene: &Obj<'_>) -> PyResult<bool> {
        let version = scene.getattr("display_version")?.extract()?;
        let feed = source
            .getattr_opt("history")?
            .and_then(|h| h.getattr("feed").ok());
        let revision = feed
            .as_ref()
            .map(|f| f.getattr("revision")?.extract())
            .transpose()?
            .unwrap_or(0);
        if revision == self.revision && version == self.version {
            return Ok(false);
        }
        let steps = if revision > self.revision {
            feed.map(|f| f.call_method1("since", (self.revision,)))
                .transpose()?
                .filter(|s| {
                    s.get_item("complete")
                        .is_ok_and(|v| v.is_truthy().unwrap_or(false))
                })
        } else {
            None
        };
        let bounds = packed_bounds(view);
        let extents_changed = bounds.is_none() || self.bounds != bounds;
        self.bounds = bounds;
        let mut changes = Vec::new();
        let mut meshes = Vec::new();
        let mut views = HashSet::new();
        let mut sheets = false;
        let mut plugins = false;
        let mut known = steps.is_some();
        if let Some(steps) = steps {
            for step in steps.get_item("steps")?.try_iter()? {
                if !changed_placements(
                    &step?,
                    &mut changes,
                    &mut meshes,
                    &mut views,
                    &mut sheets,
                    &mut plugins,
                )? {
                    known = false;
                    break;
                }
            }
        }
        if plugins {
            // Plugin data reaches drawings (storeys, tag sets…), but a view
            // template edit only restates its views' own fields.
            let print = plugin_print(scene)?;
            if plugins && self.plugin_print != Some(print) {
                known = false;
            }
            self.plugin_print = Some(print);
        }
        let mut mount_boxes = Vec::new();
        if revision == self.revision {
            if let Some(receipt) = scene.getattr_opt("_link_mesh_changes")? {
                if receipt.get_item(0)?.eq(self.version)? && receipt.get_item(1)?.eq(version)? {
                    let swaps = receipt.get_item(2)?;
                    if !swaps.is_none() {
                        known = true;
                        for swap in swaps.try_iter()? {
                            let group = swap?.get_item(0)?;
                            changes.push((group.getattr("uid")?.extract()?, false));
                            if let Some(catalog) = &self.catalog {
                                let result = catalog
                                    .bind(source.py())
                                    .call_method1("current_mesh_box", (&group,))?;
                                if let Some(b) = result.extract::<Option<WorldBox>>()? {
                                    mount_boxes.push(b);
                                } else {
                                    known = false;
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }
        let mut hits = HashSet::new();
        if known {
            let index = self.index.get_or_insert_with(|| {
                ScopeIndex::build(self.frames.iter().map(|(key, f)| (*key, f.plane)))
            });
            if !mount_boxes.is_empty() {
                index.hits(&mount_boxes, &mut hits);
            }
            for mesh in meshes {
                let Some(catalog) = &self.catalog else {
                    known = false;
                    break;
                };
                let result = catalog
                    .bind(source.py())
                    .call_method1("mesh_boxes", (&mesh,))?;
                let Some(boxes) = result.extract::<Option<Vec<WorldBox>>>()? else {
                    known = false;
                    break;
                };
                index.hits(&boxes, &mut hits);
            }
            for (uid, removed) in changes {
                let Some(catalog) = &self.catalog else {
                    known = false;
                    break;
                };
                let got = catalog
                    .bind(source.py())
                    .call_method1("placement_boxes", (&uid, removed))?;
                let Some((before, after)) =
                    got.extract::<Option<(Vec<WorldBox>, Vec<WorldBox>)>>()?
                else {
                    known = false;
                    break;
                };
                index.hits(&before, &mut hits);
                index.hits(&after, &mut hits);
            }
        }
        if !known {
            self.catalog = None;
        }
        let active = self
            .active
            .as_ref()
            .filter(|w| w.future.is_none())
            .map(|w| w.id);
        let mut marked = false;
        for (key, frame) in &mut self.frames {
            if !known
                || hits.contains(key)
                || active == Some(*key)
                || (!views.is_empty()
                    && frame.named
                    && frame.saved_view.is_none_or(|id| views.contains(&id)))
                || (frame.follows_bounds && extents_changed && !sheets)
            {
                let touched = frame.touched;
                frame.mark(true);
                // A frozen shaded view changed only by what is known to
                // reach it (an unexplained version bump redraws, never counts).
                if frame.frozen
                    && !(known && (hits.contains(key) || (!views.is_empty() && frame.named)))
                {
                    frame.touched = touched;
                }
                marked = true;
                if !frame.vector && !self.auto_raster && frame.drawn.is_some() {
                    frame.paused = true;
                }
            }
        }
        // Capture references mutable document columns until its last slice.
        if self.active.as_ref().is_some_and(|w| w.future.is_none()) {
            self.active = None;
        }
        self.version = version;
        self.revision = revision;
        Ok(sheets || !views.is_empty() || !known || marked || active.is_some())
    }

    fn observe(&mut self, f: &Obj<'_>) -> PyResult<Id> {
        let key = id(f)?;
        let frame = self.frames.entry(key).or_default();
        if !frame.frozen {
            let sig = signature(f)?;
            if sig != frame.signature {
                self.index = None;
                frame.plane = None;
                frame.signature = sig;
                frame.mark(false);
            }
        }
        Ok(key)
    }

    fn queue(&mut self, scene: &Obj<'_>, front: Option<&Obj<'_>>) -> PyResult<()> {
        self.order.clear();
        let mut sheets = Vec::new();
        if let Some(sheet) = front {
            sheets.push(sheet.clone());
        }
        for sheet in scene.getattr("compositions")?.try_iter()? {
            let sheet = sheet?;
            if !front.is_some_and(|s| s.is(&sheet)) {
                sheets.push(sheet);
            }
        }
        let mut seen = HashSet::new();
        for sheet in sheets {
            for f in sheet.getattr("frames")?.try_iter()? {
                let f = f?;
                let key = self.observe(&f)?;
                seen.insert(key);
                let frame = self.frames.get_mut(&key).unwrap();
                frame.named = f
                    .getattr("view_key")?
                    .extract::<String>()?
                    .starts_with("scene:");
                frame.saved_view = if frame.named {
                    let saved = scene
                        .py()
                        .import("built_render.sheet_frames")?
                        .call_method1("saved_view", (scene, &f))?;
                    saved
                        .getattr_opt("_doc_key")?
                        .and_then(|v| v.extract().ok())
                } else {
                    None
                };
                // A view following a template looks at its target from the
                // model's box (a storey's plan, a façade): it moves with it.
                frame.follows_bounds = (f.getattr("cam_target")?.is_none()
                    && f.getattr("view_key")?
                        .extract::<String>()?
                        .starts_with("std:"))
                    || f.getattr_opt("template")?
                        .is_some_and(|t| t.is_truthy().unwrap_or(false));
                frame.vector = f.getattr("style")?.eq("vectorial")?
                    && !f.getattr("perspective")?.is_truthy()?;
                if !frame.done() && (frame.frozen || !frame.paused) {
                    self.order.push_back((key, f.unbind()));
                }
            }
        }
        self.frames.retain(|key, _| seen.contains(key));
        Ok(())
    }

    fn advance(&mut self, view: &Obj<'_>, source: &Obj<'_>) -> PyResult<bool> {
        let py = source.py();
        if self.active.is_none() {
            let Some((id, f)) = self.order.front() else {
                return Ok(false);
            };
            let Some(frame) = self.frames.get(id) else {
                self.order.pop_front();
                return Ok(true);
            };
            if frame.after.is_some_and(|after| Instant::now() < after) {
                return Ok(true);
            }
            if frame.done() {
                self.order.pop_front();
                return Ok(!self.order.is_empty());
            }
            if !frame.vector {
                let key = *id;
                let module = py.import("built_render.sheet_frames")?;
                let f = f.bind(py);
                let geometry = if !f.getattr("perspective")?.is_truthy()? {
                    Some(module.call_method1("prepare_drawing", (source, f, packed_bounds(view)))?)
                        .filter(|v| !v.is_none())
                } else {
                    None
                };
                let scope = geometry
                    .as_ref()
                    .map(|g| g.call_method0("plane_scope")?.extract())
                    .transpose()?
                    .flatten();
                // The renderer owns keyed textures for every sheet. Avoid GPU
                // readback during model navigation, even for an offscreen sheet.
                module.call_method1("render", (view, f, key))?;
                let entry = self.frames.get_mut(&key).unwrap();
                entry.picture = None;
                entry.plane = scope;
                entry.drawn = Some(entry.generation);
                self.index = None;
                self.order.pop_front();
                if self.catalog.is_none() && !self.frames.values().any(|f| f.vector && !f.frozen) {
                    if let Some(task) = geometry {
                        self.active = Some(Work {
                            id: key,
                            generation: self.frames[&key].generation,
                            version: self.version,
                            catalog_only: true,
                            task: task.unbind(),
                            future: None,
                        });
                        return Ok(true);
                    }
                }
                return Ok(!self.order.is_empty());
            }
            let generation = frame.generation;
            let task = py
                .import("built_render.sheet_frames")?
                .call_method1("prepare_drawing", (source, f.bind(py), packed_bounds(view)))?;
            let id = *id;
            self.order.pop_front();
            if !task.is_none() {
                self.active = Some(Work {
                    id,
                    version: self.version,
                    catalog_only: false,
                    generation,
                    task: task.unbind(),
                    future: None,
                });
                return Ok(true);
            } else {
                let frame = self.frames.get_mut(&id).unwrap();
                if frame.frozen {
                    frame.live = None;
                    frame.live_drawn = Some(generation);
                } else {
                    frame.product = None;
                    frame.drawn = Some(generation);
                }
                return Ok(!self.order.is_empty());
            }
        }
        let work = self.active.as_mut().unwrap();
        let Some(frame) = self.frames.get_mut(&work.id) else {
            self.active = None;
            return Ok(true);
        };
        if let Some(future) = &work.future {
            if !future.bind(py).call_method0("done")?.is_truthy()? {
                return Ok(true);
            }
            let work = self.active.take().unwrap();
            if frame.frozen && !work.catalog_only && work.generation == frame.generation {
                let result = work
                    .future
                    .unwrap()
                    .bind(py)
                    .call_method0("result")?
                    .cast_into::<PyDict>()?;
                frame.live = Some(result.unbind());
                frame.live_drawn = Some(work.generation);
                frame.plane = work.task.bind(py).call_method0("plane_scope")?.extract()?;
                // Its capture places later edits as any drawing's does.
                if work.version == self.version {
                    self.catalog = Some(work.task);
                }
                self.index = None;
            } else if !frame.frozen && work.generation == frame.generation {
                if work.catalog_only {
                    work.future.unwrap().bind(py).call_method0("result")?;
                    if work.version == self.version {
                        self.catalog = Some(work.task);
                    }
                    return Ok(!self.order.is_empty());
                }
                let result = work
                    .future
                    .unwrap()
                    .bind(py)
                    .call_method0("result")?
                    .cast_into::<PyDict>()?;
                frame.product = Some(result.unbind());
                frame.plane = work.task.bind(py).call_method0("plane_scope")?.extract()?;
                if work.version == self.version {
                    self.catalog = Some(work.task);
                }
                self.index = None;
                frame.drawn = Some(work.generation);
            }
        } else if work.generation != frame.generation || (frame.frozen && work.catalog_only) {
            self.active = None;
        } else if work.task.bind(py).call_method0("advance")?.is_truthy()? {
            work.future = Some(
                submit(
                    py,
                    &mut self.pool,
                    work.task.bind(py),
                    if work.catalog_only {
                        "finish_scope"
                    } else {
                        "draw"
                    },
                )?
                .unbind(),
            );
            // Wake the window even when the user stopped moving the pointer.
            let window = py
                .import("views.wgpu_ui")?
                .call_method1("_window", (view,))?;
            if !window.is_none() && window.hasattr("_host")? {
                let weak = py.import("weakref")?.call_method1("ref", (view,))?.unbind();
                let wake = pyo3::types::PyCFunction::new_closure(
                    py,
                    None,
                    None,
                    move |args, _kw| -> PyResult<()> {
                        let view = weak.bind(args.py()).call0()?;
                        if !view.is_none() {
                            view.call_method0("update")?;
                        }
                        Ok(())
                    },
                )?;
                py.import("built_render")?
                    .getattr("WindowJob")?
                    .call_method1("submit", (&window, work.future.as_ref(), &wake, &wake))?;
            }
        }
        Ok(self.active.is_some() || !self.order.is_empty())
    }
}

fn submit<'p>(
    py: Python<'p>,
    pool: &mut Option<Py<PyAny>>,
    task: &Obj<'p>,
    method: &str,
) -> PyResult<Obj<'p>> {
    if pool.is_none() {
        *pool = Some(
            py.import("concurrent.futures")?
                .call_method1("ThreadPoolExecutor", (1,))?
                .unbind(),
        );
    }
    pool.as_ref()
        .unwrap()
        .bind(py)
        .call_method1("submit", (task.getattr(method)?,))
}

fn packed_bounds(view: &Obj<'_>) -> Option<[[f64; 3]; 2]> {
    let scene = view
        .getattr("source_viewport")
        .ok()?
        .getattr("scene")
        .ok()?;
    let token = view.getattr("_content_token").ok()?;
    if token.get_item(0).ok()?.extract::<usize>().ok()? != scene.as_ptr() as usize {
        return None;
    }
    let current = scene
        .getattr("display_version")
        .ok()?
        .sub(scene.getattr("_placement_context_bumps").ok()?)
        .ok()?;
    if !token.get_item(1).ok()?.get_item(0).ok()?.eq(current).ok()? {
        return None;
    }
    let packed = view.getattr("packed").ok()?;
    let origin: [f64; 3] = packed.getattr("origin").ok()?.extract().ok()?;
    let mut bounds: [[f64; 3]; 2] = packed.getattr("world_bounds").ok()?.extract().ok()?;
    for corner in &mut bounds {
        for i in 0..3 {
            corner[i] += origin[i];
        }
    }
    Some(bounds)
}

/// The generation of the drawing a frame shows now (None: not drawn yet):
/// what follows its drawing (the annotations' re-snap) runs again when it moves.
pub fn drawn_generation(view: &Obj<'_>, f: &Obj<'_>) -> PyResult<Option<u64>> {
    let c = state(view)?;
    let mut cache = c.borrow_mut();
    let k = cache.observe(f)?;
    Ok(cache.frames.get(&k).and_then(|e| e.drawn))
}

pub fn raster<'p>(view: &Obj<'p>, f: &Obj<'p>) -> PyResult<(Option<u64>, Option<Obj<'p>>, bool)> {
    let c = state(view)?;
    let mut cache = c.borrow_mut();
    let key = cache.observe(f)?;
    let entry = &cache.frames[&key];
    let dirty = entry.drawn != Some(entry.generation) && !entry.frozen;
    if dirty && !entry.paused && !cache.order.iter().any(|(i, _)| *i == key) {
        view.setattr("_sheet_rescan", true)?;
    }
    Ok((
        entry.drawn,
        entry.picture.as_ref().map(|p| p.bind(view.py()).clone()),
        dirty,
    ))
}

/// Read pixels once when a file needs them. Page navigation normally uses
/// the GPU texture directly.
pub fn export_picture<'p>(view: &Obj<'p>, f: &Obj<'p>) -> PyResult<Option<Obj<'p>>> {
    let source = view.getattr("source_viewport")?;
    let c = state(view)?;
    let mut cache = c.borrow_mut();
    if cache.sync(view, &source, &source.getattr("scene")?)? {
        view.setattr("_sheet_rescan", true)?;
    }
    let id = cache.observe(f)?;
    let frame = cache.frames.get_mut(&id).unwrap();
    if frame.frozen || frame.drawn == Some(frame.generation) {
        if let Some(picture) = &frame.picture {
            return Ok(Some(picture.bind(view.py()).clone()));
        }
        if frame.frozen {
            return Ok(None);
        }
    }
    let picture = view
        .py()
        .import("built_render.sheet_frames")?
        .call_method1("picture", (view, f))?;
    if picture.is_none() {
        return Ok(None);
    }
    frame.picture = Some(picture.clone().unbind());
    frame.drawn = Some(frame.generation);
    Ok(Some(picture))
}

pub fn issued_value<'p>(view: &Obj<'p>, f: &Obj<'p>, picture: bool) -> PyResult<Option<Obj<'p>>> {
    let c = state(view)?;
    let cache = c.borrow();
    Ok(cache
        .frames
        .get(&id(f)?)
        .filter(|e| e.frozen)
        .and_then(|e| {
            if picture {
                e.picture.as_ref()
            } else {
                e.annotations.as_ref()
            }
        })
        .map(|v| v.bind(view.py()).clone()))
}

fn keep_textures(view: &Obj<'_>, keys: Vec<Id>) -> PyResult<()> {
    if let Some(renderer) = view.getattr_opt("renderer")? {
        if renderer.hasattr("page_cache_frames")? {
            renderer.call_method1("page_cache_frames", (keys,))?;
        }
    }
    Ok(())
}

/// Called once per presented frame, including model navigation.
#[pyfunction(name="_redraw_tick",signature=(view,front=None))]
pub fn tick(view: &Obj<'_>, front: Option<&Obj<'_>>) -> PyResult<bool> {
    let Some(source) = view
        .getattr_opt("source_viewport")?
        .filter(|s| !s.is_none())
    else {
        return Ok(false);
    };
    let scene = source.getattr("scene")?;
    if scene.getattr("compositions")?.is_empty()? {
        if view.hasattr("_sheet_frame_cache")? {
            keep_textures(view, Vec::new())?;
            view.delattr("_sheet_frame_cache")?;
        }
        return Ok(false);
    }
    // Issued sheets show their issued drawing (sheet record, S1).
    if let Err(e) = record::plan(view, &scene) {
        e.print(view.py());
    }
    let c = state(view)?;
    let mut cache = c.borrow_mut();
    let changed = cache.sync(view, &source, &scene)?;
    let front_key = front.map(id).transpose()?;
    let previous = view
        .getattr_opt("_redraw_front")?
        .and_then(|v| v.extract::<Id>().ok());
    let switched = previous != front_key;
    if switched {
        view.setattr("_redraw_front", front_key)?;
    }
    if changed
        || switched
        || cache.frames.is_empty()
        || view
            .getattr_opt("_sheet_rescan")?
            .is_some_and(|v| v.is_truthy().unwrap_or(false))
    {
        cache.queue(&scene, front)?;
        keep_textures(view, cache.frames.keys().copied().collect())?;
        view.setattr("_sheet_rescan", false)?;
    }
    let pending = cache.advance(view, &source)?;
    cache.activity(view, pending)?;
    drop(cache);
    // Placed schedules (sheets/items_e.rs): made again once a change that
    // touches them settles, on the model thread, as views redraw.
    let history = source.getattr_opt("history")?.filter(|h| !h.is_none());
    let (_, waiting) = view
        .py()
        .import("built_core")?
        .call_method1("sheet_schedules_sync", (&scene, history))?
        .extract::<(bool, bool)>()?;
    Ok(pending || waiting)
}

pub fn page<'p>(view: &Obj<'p>, f: &Obj<'p>) -> PyResult<(u64, Option<Bound<'p, PyDict>>, bool)> {
    let c = state(view)?;
    let mut cache = c.borrow_mut();
    let key = cache.observe(f)?;
    let entry = &cache.frames[&key];
    if !entry.frozen
        && !entry.paused
        && entry.drawn != Some(entry.generation)
        && !cache.order.iter().any(|(i, _)| *i == key)
        && !cache
            .active
            .as_ref()
            .is_some_and(|w| w.id == key && w.generation == entry.generation)
    {
        view.setattr("_sheet_rescan", true)?;
    }
    Ok((
        entry.drawn.unwrap_or(0),
        entry.product.as_ref().map(|p| p.bind(view.py()).clone()),
        !entry.frozen && entry.drawn != Some(entry.generation),
    ))
}

pub fn export<'p>(view: &Obj<'p>, f: &Obj<'p>) -> PyResult<Option<Bound<'p, PyDict>>> {
    let py = view.py();
    let source = view.getattr("source_viewport")?;
    let c = state(view)?;
    let mut cache = c.borrow_mut();
    if cache.sync(view, &source, &source.getattr("scene")?)? {
        view.setattr("_sheet_rescan", true)?;
    }
    let key = cache.observe(f)?;
    let entry = &cache.frames[&key];
    if entry.frozen || entry.drawn == Some(entry.generation) {
        return entry
            .product
            .as_ref()
            .map(|p| p.bind(py).copy())
            .transpose();
    }
    // A cold export may precede the first screen frame. Adopt its capture
    // or outstanding draw, so an export races neither a second HLR nor a
    // stale completion.
    let work = if cache
        .active
        .as_ref()
        .is_some_and(|w| w.id == key && w.generation == entry.generation)
    {
        cache.active.take()
    } else {
        None
    };
    let (task, future) = match work {
        Some(w) => (w.task.into_bound(py), w.future),
        None => (
            py.import("built_render.sheet_frames")?
                .call_method1("prepare_drawing", (&source, f, packed_bounds(view)))?,
            None,
        ),
    };
    if task.is_none() {
        return Ok(None);
    }
    let data = match future {
        Some(fut) => fut.bind(py).call_method0("result")?,
        None => {
            while !task.call_method0("advance")?.is_truthy()? {}
            submit(py, &mut cache.pool, &task, "draw")?.call_method0("result")?
        }
    }
    .cast_into::<PyDict>()?;
    let entry = cache.frames.get_mut(&key).unwrap();
    entry.named = f
        .getattr("view_key")?
        .extract::<String>()?
        .starts_with("scene:");
    entry.follows_bounds = f.getattr("cam_target")?.is_none()
        && f.getattr("view_key")?
            .extract::<String>()?
            .starts_with("std:");
    entry.drawn = Some(entry.generation);
    entry.plane = task.call_method0("plane_scope")?.extract()?;
    entry.product = Some(data.clone().unbind());
    cache.catalog = Some(task.unbind());
    cache.index = None;
    Ok(Some(data.copy()?))
}

pub fn auto_raster(view: &Obj<'_>, on: bool) -> PyResult<()> {
    if view.is_none() {
        return Ok(());
    }
    view.setattr("_sheet_auto_raster", on)?;
    if let Some(cache) = view.getattr_opt("_sheet_frame_cache")? {
        let c = cache.cast_into::<FrameCache>()?;
        let mut c = c.borrow_mut();
        if on && !c.auto_raster {
            for f in c.frames.values_mut().filter(|f| !f.vector) {
                f.paused = false;
            }
        }
        c.auto_raster = on;
        view.setattr("_sheet_rescan", true)?;
    }
    Ok(())
}

pub fn forget(view: &Obj<'_>, f: &Obj<'_>) -> PyResult<()> {
    if view.is_none() {
        return Ok(());
    }
    let c = state(view)?;
    if let Some(entry) = c.borrow_mut().frames.get_mut(&id(f)?) {
        entry.mark(false);
    }
    view.setattr("_sheet_rescan", true)
}

/// The revision owner keeps this frame-UID keyed payload with its revision.
/// Restoring it in another window never consults the current model geometry.
#[pyfunction]
#[pyo3(signature=(view,sheet,issued,providers=None,*,snapshot=None))]
pub fn set_sheet_issued<'p>(
    view: &Obj<'p>,
    sheet: &Obj<'p>,
    issued: bool,
    providers: Option<&Obj<'p>>,
    snapshot: Option<&Bound<'p, PyDict>>,
) -> PyResult<Option<Bound<'p, PyDict>>> {
    let py = view.py();
    let cache = state(view)?;
    let module = py.import("built_render.sheet_frames")?;
    let source = view.getattr("source_viewport")?;
    let payload = PyDict::new(py);
    let mut keys = Vec::new();
    let mut seen = HashSet::new();
    for (index, frame) in sheet.getattr("frames")?.try_iter()?.enumerate() {
        let f = frame?;
        let key = id(&f)?;
        let name = f.getattr("uid")?.extract::<String>()?;
        // Older sheets can contain empty or repeated UIDs. Keep their paper
        // order in the revision payload without changing the model record.
        let uid = if !name.is_empty() && seen.insert(name.clone()) {
            name.into_pyobject(py)?.into_any()
        } else {
            index.into_pyobject(py)?.into_any()
        };
        keys.push((key, uid.clone()));
        if !issued {
            continue;
        }
        let held = cache
            .borrow()
            .frames
            .get(&key)
            .filter(|e| e.frozen)
            .map(|e| {
                (
                    e.product.as_ref().map(|p| p.clone_ref(py)),
                    e.picture.as_ref().map(|p| p.clone_ref(py)),
                    e.annotations.as_ref().map(|p| p.clone_ref(py)),
                )
            });
        let row = if let Some(stored) = snapshot {
            // Validate every row before installing any of the restored sheet.
            // A frame the issued drawing does not have (added after, through
            // an undo past the issue) keeps following the model.
            let Some(row) = stored.get_item(&uid)?.or(stored.get_item(index)?) else {
                continue;
            };
            py.import("copy")?.call_method1("deepcopy", (row,))?
        } else if let Some((drawing, picture, annotations)) = held {
            (drawing, picture, annotations)
                .into_pyobject(py)?
                .into_any()
        } else {
            let vector =
                f.getattr("style")?.eq("vectorial")? && !f.getattr("perspective")?.is_truthy()?;
            let drawing = if vector { export(view, &f)? } else { None };
            let picture = if vector {
                None
            } else {
                Some(export_picture(view, &f)?.ok_or_else(|| {
                    pyo3::exceptions::PyValueError::new_err("sheet picture unavailable")
                })?)
            };
            let annotations = module.call_method1("annotations", (&source, &f, providers))?;
            (drawing, picture, annotations)
                .into_pyobject(py)?
                .into_any()
        };
        let _: (Option<Bound<PyDict>>, Option<Obj>, Obj) = row.extract()?;
        payload.set_item(&uid, row)?;
    }
    let mut state = cache.borrow_mut();
    for (key, uid) in keys {
        let frame = state.frames.entry(key).or_default();
        if issued {
            let Some(row) = payload.get_item(&uid)? else {
                continue;
            };
            let (drawing, picture, annotations): (
                Option<Py<PyDict>>,
                Option<Py<PyAny>>,
                Py<PyAny>,
            ) = row.extract()?;
            let current = if frame.frozen {
                frame.live_drawn == Some(frame.generation)
            } else {
                // The current drawing stays known: what "changed since" compares.
                frame.live = if frame.drawn == Some(frame.generation) {
                    frame.product.as_ref().map(|p| p.clone_ref(py))
                } else {
                    None
                };
                frame.touched = 0;
                frame.live.is_some()
            };
            frame.product = drawing;
            frame.picture = picture;
            frame.annotations = Some(annotations);
            frame.generation += 1;
            frame.drawn = Some(frame.generation);
            frame.live_drawn = current.then_some(frame.generation);
            frame.hash = None;
            frame.frozen = true;
        } else if frame.frozen {
            frame.frozen = false;
            frame.annotations = None;
            frame.hash = None;
            if frame.vector && frame.live_drawn == Some(frame.generation) {
                // Drawn from the current model while frozen: shown at once.
                frame.product = frame.live.take();
                frame.drawn = Some(frame.generation);
            } else {
                frame.live = None;
                frame.mark(false);
            }
        }
    }
    view.setattr("_sheet_rescan", true)?;
    if issued {
        Ok(Some(
            py.import("copy")?
                .call_method1("deepcopy", (payload,))?
                .cast_into()?,
        ))
    } else {
        Ok(None)
    }
}
