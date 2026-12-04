// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Marco Sumari Tellez and IngeTrazo contributors.
//! What a vector sheet frame draws, read from the document and the mesh
//! stores: world-space triangles, hard edges
//! and soft edges with their faces' normals, each with the tag it is inked
//! with. It is `built_core.hlr.collect_geometry` under the frame's saved view,
//! without the view ever being applied to the live scene:
//!
//! * the loose geometry: a face shows when it is not hidden and its tag
//!   shows; an edge when its tag shows and it is not a hidden edge;
//! * each top-level placement the frame shows (not Hide, tag shown, not a
//!   billboard), with the nested placements `visible_placements` keeps (a
//!   hidden subtree stays out, an untagged child takes the nearest tag
//!   above, a hidden or locked tag forces its tag on everything below),
//!   each through its world matrix; inside them only Hide on a face counts;
//! * a line's tag is its own, else its top-level object's.
//!
//! Face attributes (tag, Hide) live in the mesh's Python attribute table;
//! they are read once per table row, not per face.

use super::visibility::{own_hidden, Tags, ViewState, DEFAULT_LAYER};
use crate::doc::{self, value::Value, Data, Key};
use crate::store::geometry::{face_normal, triangles, Hypot, V3};
use crate::store::keys::Kind;
use crate::store::py::PyMeshStore;
use crate::store::{Store, HIDDEN, SOFT};
use glam::{DMat4, DVec3};
use numpy::{PyArray1, PyArrayMethods};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use std::collections::HashMap;

#[path = "redraw/filter.rs"]
mod filter;
#[path = "redraw/scope.rs"]
mod scope;

/// One mesh to read: its geometry, world matrix, owner tag, and whether it
/// is the loose geometry (whose faces and edges answer to their tags).
struct Part {
    occurrence: Option<(String, Key, bool)>,
    geometry: Py<PyAny>,
    world: Option<DMat4>,
    owner: String,
    loose: bool,
}

#[derive(Default)]
pub struct Collected {
    pub tris: Vec<[[f64; 3]; 3]>,
    pub hard: Vec<[[f64; 3]; 2]>,
    pub soft: Vec<[[f64; 3]; 2]>,
    pub soft_n: Vec<[[f64; 3]; 2]>,
    pub tri_tags: Vec<String>,
    pub hard_tags: Vec<String>,
    pub soft_tags: Vec<String>,
}

fn tag_of(t: Option<&str>) -> Option<String> {
    t.filter(|s| !s.is_empty()).map(str::to_string)
}

pub(super) fn matrix(p: &doc::PlacementData) -> Option<DMat4> {
    p.xform
        .as_ref()
        .map(|x| DMat4::from_cols_array(&x.doubles()))
}

fn billboard(p: &doc::PlacementData) -> bool {
    match p.billboard.as_deref() {
        None | Some(Value::None) | Some(Value::Bool(false)) | Some(Value::Int(0)) => false,
        Some(_) => true,
    }
}

/// A stack of child-list cursors lets a single assembly span many slices.
struct Children {
    key: Key,
    uid: Option<String>,
    next: usize,
    world: Option<DMat4>,
    owner: String,
    inherited: Option<String>,
    forced: Option<String>,
}
impl Children {
    fn root(key: Key) -> Self {
        Self {
            key,
            uid: None,
            next: 0,
            world: None,
            owner: String::new(),
            inherited: None,
            forced: None,
        }
    }
}

fn visit(
    py: Python<'_>,
    d: &doc::Doc,
    stack: &mut Vec<Children>,
    key: Key,
    tags: &Tags,
    view: &ViewState,
) -> Option<Part> {
    let n = d.node(key)?;
    let Data::Placement(p) = &n.data else {
        return None;
    };
    let parent = stack.last()?;
    let top = stack.len() == 1;
    let layer = parent
        .forced
        .clone()
        .or_else(|| tag_of(p.tag.as_deref()))
        .or_else(|| parent.inherited.clone());
    if own_hidden(p, view)
        || !tags.shown(layer.as_deref().unwrap_or(DEFAULT_LAYER))
        || (top && billboard(p))
    {
        return None;
    }
    let world = match (parent.world, matrix(p)) {
        (Some(a), Some(b)) => Some(a * b),
        (a, b) => a.or(b),
    };
    let owner = if top {
        layer.clone().unwrap_or_else(|| DEFAULT_LAYER.to_owned())
    } else {
        parent.owner.clone()
    };
    if !n.children.is_empty() {
        let forced = parent
            .forced
            .clone()
            .or_else(|| layer.clone().filter(|l| tags.blocking(l)));
        stack.push(Children {
            key,
            uid: p.uid.clone(),
            next: 0,
            world,
            owner: owner.clone(),
            inherited: layer,
            forced,
        });
    }
    let def = p.definition.as_ref()?;
    Some(Part {
        occurrence: p.uid.clone().map(|u| (u, key, n.children.is_empty())),
        geometry: def.0.bind(py).get().geometry.clone_ref(py),
        world,
        owner,
        loose: false,
    })
}

// One node or one pop, even when a large subtree contains no visible parts.
fn next_part(
    py: Python<'_>,
    d: &doc::Doc,
    stack: &mut Vec<Children>,
    roots: Option<&[Key]>,
    tags: &Tags,
    view: &ViewState,
) -> Option<Part> {
    let root = stack.len() == 1;
    let parent = stack.last_mut()?;
    let children = if root { roots } else { None }
        .or_else(|| d.node(parent.key).map(|n| n.children.as_slice()));
    let key = children.and_then(|rows| rows.get(parent.next)).copied();
    match key {
        Some(key) => {
            parent.next += 1;
            visit(py, d, stack, key, tags, view)
        }
        None => {
            stack.pop();
            None
        }
    }
}

fn parts(
    py: Python<'_>,
    root: Key,
    roots: &[Key],
    view: &ViewState,
) -> PyResult<(Vec<Part>, Tags)> {
    let d = doc::lock();
    let tags = Tags::read(&d, root, view)?;
    let mut stack = vec![Children::root(root)];
    let mut out = Vec::new();
    while !stack.is_empty() {
        out.extend(next_part(py, &d, &mut stack, Some(roots), &tags, view));
    }
    Ok((out, tags))
}

/// A face's (Hide, tag) per attribute row: the face's own dict when it has
/// one, else its table row.
struct Attrs<'py> {
    own: Option<Bound<'py, PyDict>>,
    table: Option<Bound<'py, PyList>>,
    rows: HashMap<u32, (bool, Option<String>)>,
}

fn look(d: &Bound<'_, PyAny>) -> PyResult<(bool, Option<String>)> {
    let hidden = match d.get_item("hidden") {
        Ok(v) => v.is_truthy()?,
        Err(_) => false,
    };
    let layer = match d.get_item("layer") {
        Ok(v) if v.is_truthy()? => Some(v.extract::<String>()?),
        _ => None,
    };
    Ok((hidden, layer))
}

impl<'py> Attrs<'py> {
    fn of(mesh: &Bound<'py, PyAny>) -> PyResult<Attrs<'py>> {
        let dict = mesh.getattr("__dict__")?.cast_into::<PyDict>()?;
        let owner = match dict.get_item("_instance_definition")? {
            Some(o) => o.getattr("__dict__")?.cast_into::<PyDict>()?,
            None => dict,
        };
        Ok(Attrs {
            own: owner
                .get_item("_attr_own")?
                .and_then(|o| o.cast_into::<PyDict>().ok()),
            table: owner
                .get_item("_attr_table")?
                .and_then(|t| t.cast_into::<PyList>().ok()),
            rows: HashMap::new(),
        })
    }
    fn face(&mut self, store: &Store, f: u32) -> PyResult<(bool, Option<String>)> {
        if let Some(own) = &self.own {
            if !own.is_empty() {
                if let Some(d) = own.get_item(store.key(Kind::Face, f))? {
                    return look(&d);
                }
            }
        }
        let row = *store.state.fattr.get(f as usize);
        if row == 0 {
            return Ok((false, None));
        }
        if let Some(hit) = self.rows.get(&row) {
            return Ok(hit.clone());
        }
        let got = match &self.table {
            Some(t) => match t.get_item(row as usize - 1) {
                Ok(d) => look(&d)?,
                Err(_) => (false, None),
            },
            None => (false, None),
        };
        self.rows.insert(row, got.clone());
        Ok(got)
    }
}

fn arr(p: DVec3) -> [f64; 3] {
    p.to_array()
}

#[allow(clippy::too_many_arguments)]
fn emit(
    store: &Store,
    world: Option<DMat4>,
    owner: &str,
    loose: bool,
    tags: &Tags,
    h: Hypot,
    out: &mut Collected,
    tagged: bool,
    crop: Option<&filter::Crop>,
    lines: bool,
    cut: Option<&[[f64; 3]; 2]>,
    mut face: impl FnMut(u32) -> PyResult<(bool, Option<String>)>,
) -> PyResult<Option<[DVec3; 2]>> {
    let below = |tri: &[[f64; 3]; 3]| {
        cut.is_none_or(|[at, n]| {
            tri.iter().all(|p| (DVec3::from_array(*p) - DVec3::from_array(*at)).dot(DVec3::from_array(*n)) < -1e-9)
        })
    };
    let st = &store.state;
    let mut shown = HashMap::new();
    let mut bounds = None;
    let mut map = |p: &[f64; 3]| -> DVec3 {
        let v = DVec3::from_array(*p);
        let b = bounds.get_or_insert([v, v]);
        b[0] = b[0].min(v);
        b[1] = b[1].max(v);
        match world {
            Some(m) => m.transform_point3(v),
            None => v,
        }
    };
    let mirror = world.is_some_and(|m| m.determinant() < 0.0);
    let tag_for = |own: Option<String>| -> String {
        match own {
            Some(t) if t != DEFAULT_LAYER => t,
            _ => owner.to_owned(),
        }
    };
    // Faces: shown, their world rings and normals (for the soft edges).
    for f in store.live_slots(Kind::Face) {
        let (hide, layer) = face(f)?;
        let visible = !hide && (!loose || tags.shown(layer.as_deref().unwrap_or(DEFAULT_LAYER)));
        if !visible {
            continue;
        }
        let rings = store.face_rings(f);
        if rings.first().is_none_or(|r| r.len() < 3) {
            shown.insert(f, None);
            continue;
        }
        let mut pos = Vec::new();
        // A mirrored copy runs its rings backwards (built_core.group._ring), so
        // its front stays the front.
        let local: Vec<Vec<u32>> = rings
            .iter()
            .map(|ring| {
                let mut r: Vec<u32> = ring
                    .iter()
                    .map(|&v| {
                        let w = map(st.vpos.get(v as usize));
                        pos.push(V3(w.x, w.y, w.z));
                        (pos.len() - 1) as u32
                    })
                    .collect();
                if mirror {
                    r.reverse();
                }
                r
            })
            .collect();
        let refs: Vec<&[u32]> = local.iter().map(Vec::as_slice).collect();
        let n = face_normal(&pos, refs[0], h);
        let tag = tag_for(layer);
        for t in triangles(&pos, &refs, n, h) {
            let tri = t.map(|i| {
                let V3(x, y, z) = pos[i as usize];
                [x, y, z]
            });
            if crop.is_some_and(|c| !c.triangle(&tri)) || !below(&tri) {
                continue;
            }
            out.tris.push(tri);
            if tagged {
                out.tri_tags.push(tag.clone());
            }
        }
        shown.insert(f, Some([n.0, n.1, n.2]));
    }
    if !lines {
        return Ok(bounds);
    }
    let nan = [f64::NAN; 3];
    for e in store.live_slots(Kind::Edge) {
        let flags = *st.eflags.get(e as usize);
        let li = *st.elayer.get(e as usize);
        let own = st.layers.get(li as usize).cloned();
        if loose && !tags.shown(own.as_deref().unwrap_or(DEFAULT_LAYER)) {
            continue;
        }
        if flags & HIDDEN != 0 {
            continue;
        }
        let [a, b] = *st.ends.get(e as usize);
        let seg = [
            arr(map(st.vpos.get(a as usize))),
            arr(map(st.vpos.get(b as usize))),
        ];
        if crop.is_some_and(|c| !c.sees(&seg)) {
            continue;
        }
        let tag = tag_for(own);
        if flags & SOFT != 0 {
            let fs: Vec<[f64; 3]> = store
                .edge_faces(e)
                .iter()
                .filter(|f| shown.contains_key(f))
                .map(|f| shown[f].unwrap_or([0.0, 0.0, 1.0]))
                .collect();
            let Some(&na) = fs.first() else { continue };
            out.soft.push(seg);
            out.soft_n.push([na, fs.get(1).copied().unwrap_or(nan)]);
            if tagged {
                out.soft_tags.push(tag);
            }
        } else {
            out.hard.push(seg);
            if tagged {
                out.hard_tags.push(tag);
            }
        }
    }
    Ok(bounds)
}

/// Everything the frame draws: the loose mesh (``loose``), then the parts.
pub fn collect(
    py: Python<'_>,
    root: Key,
    roots: &[Key],
    loose: Option<Py<PyAny>>,
    view: &ViewState,
    h: Hypot,
) -> PyResult<Collected> {
    let (mut list, tags) = parts(py, root, roots, view)?;
    if let Some(geometry) = loose {
        list.insert(
            0,
            Part {
                occurrence: None,
                geometry,
                world: None,
                owner: DEFAULT_LAYER.to_string(),
                loose: true,
            },
        );
    }
    let mut out = Collected::default();
    for part in &list {
        let mesh = part.geometry.bind(py);
        let store = mesh.getattr("_store")?.cast_into::<PyMeshStore>()?;
        let store = store.try_borrow()?;
        let mut attrs = Attrs::of(mesh)?;
        emit(
            &store.inner,
            part.world,
            &part.owner,
            part.loose,
            &tags,
            h,
            &mut out,
            true,
            None,
            true,
            None,
            |f| attrs.face(&store.inner, f),
        )?;
    }
    Ok(out)
}

type Arrays<'py> = (
    Bound<'py, PyAny>,
    Bound<'py, PyAny>,
    Bound<'py, PyAny>,
    Bound<'py, PyAny>,
);

fn stack<'py, const N: usize>(
    py: Python<'py>,
    rows: Vec<[[f64; 3]; N]>,
) -> PyResult<Bound<'py, PyAny>> {
    let n = rows.len();
    Ok(
        PyArray1::from_vec(py, rows.into_flattened().into_flattened())
            .reshape([n, N, 3])?
            .into_any(),
    )
}

/// ``built_core.hlr.collect_geometry`` for a sheet frame, as the arrays
/// ``DocumentInteraction.hlr_geometry`` hands out: ``(tris (T,3,3),
/// hard (E,2,3), soft (S,2,3), soft_n (S,2,3))`` (``soft_n[:, 1]`` NaN for
/// a soft edge with one face), plus with ``tags`` the tag of each
/// triangle, hard and soft edge as three lists. ``root`` the scene root,
/// ``roots`` its top level, ``loose`` the loose mesh, ``view`` the frame's
/// saved view or None, ``hypot`` as ``core._native.qt_hypot()``.
#[pyfunction]
#[pyo3(signature = (root, roots, loose, view=None, hypot="libc++-fma", tags=false))]
#[allow(clippy::type_complexity)]
pub fn sheet_frame_geometry<'py>(
    py: Python<'py>,
    root: &Bound<'py, PyAny>,
    roots: Vec<Bound<'py, PyAny>>,
    loose: Option<Bound<'py, PyAny>>,
    view: Option<Bound<'py, PyAny>>,
    hypot: &str,
    tags: bool,
) -> PyResult<(Arrays<'py>, Option<(Vec<String>, Vec<String>, Vec<String>)>)> {
    py.import("built_core.doc_model")?.call_method0("flush")?;
    let state = match view.filter(|v| !v.is_none()) {
        Some(v) => ViewState::of_view(&super::model::read_fields(doc::py::handle_key(&v)?)?),
        None => ViewState::default(),
    };
    let root = doc::py::handle_key(root)?;
    let roots: Vec<Key> = roots
        .iter()
        .map(doc::py::handle_key)
        .collect::<PyResult<_>>()?;
    let h = crate::hypot_of(hypot)?;
    let c = collect(
        py,
        root,
        &roots,
        loose.filter(|l| !l.is_none()).map(Bound::unbind),
        &state,
        h,
    )?;
    let arrays = (
        stack(py, c.tris)?,
        stack(py, c.hard)?,
        stack(py, c.soft)?,
        stack(py, c.soft_n)?,
    );
    Ok((
        arrays,
        tags.then_some((c.tri_tags, c.hard_tags, c.soft_tags)),
    ))
}

#[path = "redraw/capture.rs"]
mod capture;
pub use capture::SheetCapture;
