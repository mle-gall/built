// SPDX-License-Identifier: GPL-3.0-or-later
//! Build one definition-local mesh before any occurrence can see its store.
use crate::math::xyz;
use crate::store::{
    build::{Block, Points},
    py::PyMeshStore,
    Store, SOFT,
};
use crate::weld::CoordinateIndex;
use numpy::{PyReadonlyArray2, PyReadonlyArray3};
use pyo3::{exceptions::PyValueError, prelude::*, types::PyDict};

type Point = [f64; 3];
type Segment = [Point; 2];

struct Face {
    rings: Vec<Vec<Point>>,
    attribute: i64,
}

fn read_ring(ring: &Bound<'_, PyAny>) -> PyResult<Vec<Point>> {
    if ring.hasattr("_coordinate_span")? {
        let (array, indices) = ring
            .call_method0("_coordinate_span")?
            .extract::<(Bound<PyAny>, Bound<PyAny>)>()?;
        let start: isize = indices.getattr("start")?.extract()?;
        let step: isize = indices.getattr("step")?.extract()?;
        let count = indices.len()?;
        macro_rules! rows {
            ($array:expr) => {{
                let a = $array.as_array();
                if a.shape()[1] != 3 {
                    return Err(PyValueError::new_err("expected three coordinates"));
                }
                let mut points = Vec::with_capacity(count);
                for k in 0..count {
                    let i = step
                        .checked_mul(k as isize)
                        .and_then(|n| start.checked_add(n))
                        .and_then(|n| usize::try_from(n).ok())
                        .filter(|&i| i < a.shape()[0])
                        .ok_or_else(|| PyValueError::new_err("invalid coordinate span"))?;
                    points.push([a[[i, 0]] as f64, a[[i, 1]] as f64, a[[i, 2]] as f64]);
                }
                return Ok(points);
            }};
        }
        if let Ok(a) = array.extract::<PyReadonlyArray2<f32>>() {
            rows!(a);
        }
        if let Ok(a) = array.extract::<PyReadonlyArray2<f64>>() {
            rows!(a);
        }
    }
    ring.try_iter()?.map(|p| Ok(xyz(&p?)?.to_array())).collect()
}

fn segments(source: &Bound<'_, PyAny>) -> PyResult<Vec<Segment>> {
    if source.is_none() {
        return Ok(Vec::new());
    }
    if let Some(chunks) = source.getattr_opt("chunks")? {
        let mut out = Vec::with_capacity(source.len()?);
        for chunk in chunks.try_iter()? {
            let chunk = chunk?;
            macro_rules! append {
                ($array:expr) => {{
                    let arr = $array.as_array();
                    if arr.shape()[1..] != [2, 3] {
                        return Err(PyValueError::new_err("expected pairs of three coordinates"));
                    }
                    for pair in arr.outer_iter() {
                        out.push(std::array::from_fn(|i| {
                            std::array::from_fn(|j| pair[[i, j]] as f64)
                        }));
                    }
                }};
            }
            if let Ok(arr) = chunk.extract::<PyReadonlyArray3<f32>>() {
                append!(arr);
            } else {
                let arr = chunk.extract::<PyReadonlyArray3<f64>>()?;
                append!(arr);
            }
        }
        return Ok(out);
    }
    source
        .try_iter()?
        .map(|row| {
            let (a, b) = row?.extract::<(Bound<PyAny>, Bound<PyAny>)>()?;
            Ok([xyz(&a)?.to_array(), xyz(&b)?.to_array()])
        })
        .collect()
}

// A flattened occurrence has its own source namespace. Generated image faces
// and coordinate-only plugin records lack a source id and use exact positions.
#[derive(Clone, Copy, Hash, Eq, PartialEq)]
enum VertexKey {
    Source(usize, u64),
    Position([u64; 3]),
}

#[derive(Default)]
struct Topology {
    repairs: usize,
    faces: std::collections::HashMap<usize, (usize, Vec<u64>)>,
    loose: std::collections::HashMap<usize, [VertexKey; 2]>,
    soft: std::collections::HashMap<usize, [VertexKey; 2]>,
    curves: std::collections::HashMap<usize, Vec<[VertexKey; 2]>>,
}

impl Topology {
    fn read(chunks: Option<&Bound<'_, PyAny>>) -> PyResult<Self> {
        let mut out = Self::default();
        let Some(chunks) = chunks.filter(|v| !v.is_none()) else { return Ok(out); };
        for (scope, chunk) in chunks.try_iter()?.enumerate() {
            let chunk = chunk?;
            out.repairs += chunk.get_item("repairs")?.extract::<usize>()?;
            let [face, loose, soft, curve] = chunk.get_item("start")?.extract::<[usize; 4]>()?;
            for (i, ks) in chunk.get_item("faces")?.try_iter()?.enumerate() {
                out.faces.insert(face+i, (scope, ks?.extract()?));
            }
            let pair = |ids: [u64;2]| ids.map(|id| VertexKey::Source(scope, id));
            for (key, start, target) in [("loose", loose, &mut out.loose), ("soft", soft, &mut out.soft)] {
                for (i, ids) in chunk.get_item(key)?.try_iter()?.enumerate() {
                    target.insert(start+i, pair(ids?.extract()?));
                }
            }
            for (i, rows) in chunk.get_item("curves")?.try_iter()?.enumerate() {
                let rows = rows?.extract::<Vec<[u64;2]>>()?;
                out.curves.insert(curve+i, rows.into_iter().map(pair).collect());
            }
        }
        Ok(out)
    }
}

fn position(p: Point) -> VertexKey { VertexKey::Position(CoordinateIndex::key(p)) }

fn build(
    initial: Store, faces: &[Face], soft: Vec<Segment>, loose: Vec<Segment>,
    curves: Vec<(i64, Vec<Segment>)>, source: Topology,
) -> Result<(Store, usize), String> {
    let mut repairs = source.repairs;
    let mut points = Vec::new();
    let mut slots = std::collections::HashMap::new();
    let mut vertex = |key, point| *slots.entry(key).or_insert_with(|| {
        let slot = points.len() as i64;
        points.push(point);
        slot
    });
    let mut rings = Vec::new();
    let mut sizes = Vec::new();
    let mut counts = Vec::new();
    let mut attrs = Vec::new();
    for (i, face) in faces.iter().enumerate() {
        if face.rings.iter().any(|r| r.len() < 3 || !r.iter().flatten().all(|v| v.is_finite())) {
            repairs += 1;
            continue;
        }
        let ids = source.faces.get(&i);
        if ids.is_some_and(|(_, ids)| ids.len() != face.rings.iter().map(Vec::len).sum::<usize>()) {
            return Err("invalid source face references".into());
        }
        counts.push(face.rings.len() as i64);
        attrs.push(face.attribute);
        let mut corner = 0;
        for ring in &face.rings {
            sizes.push(ring.len() as i64);
            for &p in ring {
                let key = ids.map_or_else(|| position(p), |(scope, keys)| VertexKey::Source(*scope, keys[corner]));
                rings.push(vertex(key, p));
                corner += 1;
            }
        }
    }
    let mut wires = Vec::new();
    for (i, edge) in loose.into_iter().enumerate() {
        let keys = source.loose.get(&i).copied().unwrap_or_else(|| edge.map(position));
        if keys[0] == keys[1] || !edge.iter().flatten().all(|v| v.is_finite()) {
            repairs += 1;
            continue;
        }
        wires.push([vertex(keys[0], edge[0]) as u32, vertex(keys[1], edge[1]) as u32]);
    }
    let block = Block { pos: Points::Double(&points), rings: &rings, sizes: &sizes,
        counts: &counts, face_attr: Some(&attrs), ..Default::default() };
    let mut store = Store::from_indexed_block(initial.state.ns, &block, initial.weld)?;
    let mut change = crate::store::edit::Change::default();
    for [a,b] in wires {
        if store.find_edge(a,b).is_some() { repairs += 1; }
        else { store.link_edge(a,b,&mut change).map_err(|e| format!("edge: {e:?}"))?; }
    }
    store.finish(change);
    let resolve = |store: &Store, edge: Segment, keys: Option<&[VertexKey;2]>| {
        let [a,b] = keys.copied().unwrap_or_else(|| edge.map(position));
        store.find_edge(*slots.get(&a)? as u32, *slots.get(&b)? as u32)
    };
    for (i, edge) in soft.into_iter().enumerate() {
        if let Some(e) = resolve(&store, edge, source.soft.get(&i)) { store.set_edge_flags(e, SOFT); }
    }
    for (i, (id, edges)) in curves.into_iter().enumerate() {
        for (j, edge) in edges.into_iter().enumerate() {
            if let Some(e) = resolve(&store, edge, source.curves.get(&i).and_then(|v| v.get(j))) {
                store.set_edge_curve(e, id.into());
            }
        }
    }
    Ok((store, repairs))
}

#[pyfunction(signature=(mesh, faces, soft, loose, curves, sources=None))]
pub fn skp_definition<'py>(
    py: Python<'py>,
    mesh: Bound<'py, PyAny>,
    faces: &Bound<'py, PyAny>,
    soft: &Bound<'py, PyAny>,
    loose: &Bound<'py, PyAny>,
    curves: &Bound<'py, PyAny>,
    sources: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let store = mesh.getattr("_store")?.cast_into::<PyMeshStore>()?;
    let initial = {
        let s = store.try_borrow()?;
        if s.inner.revision != 0 || !s.inner.state.vpos.is_empty() {
            return Err(PyValueError::new_err("expected an empty definition"));
        }
        Store::empty(s.inner.state.ns, s.inner.weld)
    };
    let table = mesh.getattr("_attr_table")?;
    let index = PyDict::new(py);
    let mut rows = Vec::new();
    for (i, face) in faces.try_iter()?.enumerate() {
        if i % 1024 == 0 && i != 0 {
            py.detach(std::thread::yield_now);
        }
        let (outer, holes, attr) = face?.extract::<(Bound<PyAny>, Bound<PyAny>, Bound<PyAny>)>()?;
        let mut rings = vec![read_ring(&outer)?];
        if !holes.is_none() {
            for hole in holes.try_iter()? {
                rings.push(read_ring(&hole?)?);
            }
        }
        let attribute = if attr.is_truthy()? {
            crate::kernel::store_views::bulk::table_index(table.as_any(), index.as_any(), &attr)?
                as i64
        } else {
            -1
        };
        rows.push(Face { rings, attribute });
    }
    let soft = segments(soft)?;
    let loose = segments(loose)?;
    let mut strokes = Vec::new();
    if !curves.is_none() {
        for curve in curves.try_iter()? {
            strokes.push((
                mesh.call_method0("next_curve_id")?.extract()?,
                segments(&curve?)?,
            ));
        }
    }
    let source = Topology::read(sources)?;
    let (result, repairs) = py
        .detach(move || build(initial, &rows, soft, loose, strokes, source))
        .map_err(PyValueError::new_err)?;
    store.try_borrow_mut()?.inner = result;
    mesh.setattr("_source_repairs", repairs)?;
    mesh.call_method0("_bump")?;
    Ok(mesh)
}
