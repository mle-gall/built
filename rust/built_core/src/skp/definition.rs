// SPDX-License-Identifier: GPL-3.0-or-later
//! Build one definition-local mesh before any occurrence can see its store.
use crate::math::xyz;
use crate::store::{
    build::{Block, Points},
    fillet::maximal_holes,
    geometry::{Hypot, V3},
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

fn build(
    mut store: Store,
    faces: &[Face],
    soft: Vec<Segment>,
    loose: Vec<Segment>,
    curves: Vec<(i64, Vec<Segment>)>,
) -> Result<Store, String> {
    let mut vertices = CoordinateIndex::default();
    let mut rings = Vec::new();
    let mut sizes = Vec::new();
    let mut counts = Vec::new();
    let mut attrs = Vec::new();
    for face in faces {
        counts.push(face.rings.len() as i64);
        attrs.push(face.attribute);
        for ring in &face.rings {
            sizes.push(ring.len() as i64);
            rings.extend(ring.iter().map(|&p| vertices.insert(p)));
        }
    }
    let block = Block {
        pos: Points::Double(&vertices.points),
        rings: &rings,
        sizes: &sizes,
        counts: &counts,
        face_attr: Some(&attrs),
        ..Default::default()
    };
    store = Store::from_indexed_block(store.state.ns, &block, store.weld)?;
    for [a, b] in loose {
        let mut change = crate::store::edit::Change::default();
        let mut slot = |p| -> Result<u32, String> {
            if let Some(i) = vertices.get(p) {
                return Ok(i);
            }
            let v = store
                .shell_vertex(p, &mut change)
                .map_err(|e| format!("vertex: {e:?}"))?;
            vertices.insert(p);
            Ok(v)
        };
        let (a, b) = (slot(a)?, slot(b)?);
        if a != b {
            store
                .link_edge(a, b, &mut change)
                .map_err(|e| format!("edge: {e:?}"))?;
        }
        store.finish(change);
    }
    for [a, b] in soft {
        if let Some(e) = vertices
            .get(a)
            .zip(vertices.get(b))
            .and_then(|(a, b)| store.find_edge(a, b))
        {
            store.set_edge_flags(e, SOFT);
        }
    }
    for (id, segments) in curves {
        for [a, b] in segments {
            if let Some(e) = vertices
                .get(a)
                .zip(vertices.get(b))
                .and_then(|(a, b)| store.find_edge(a, b))
            {
                store.set_edge_curve(e, id.into());
            }
        }
    }
    Ok(store)
}

#[pyfunction]
pub fn skp_definition<'py>(
    py: Python<'py>,
    mesh: Bound<'py, PyAny>,
    faces: &Bound<'py, PyAny>,
    soft: &Bound<'py, PyAny>,
    loose: &Bound<'py, PyAny>,
    curves: &Bound<'py, PyAny>,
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
        if rings.len() > 2 {
            if rings[1..].iter().any(|r| r.len() < 3) {
                continue;
            }
            let polygons = rings[1..]
                .iter()
                .map(|r| r.iter().map(|&[x, y, z]| V3(x, y, z)).collect())
                .collect::<Vec<_>>();
            let mask = py.detach(|| maximal_holes(&polygons, Hypot::LibStdCxx));
            let mut keep = std::iter::once(true).chain(mask);
            rings.retain(|_| keep.next().unwrap_or(false));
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
    let result = py
        .detach(move || build(initial, &rows, soft, loose, strokes))
        .map_err(PyValueError::new_err)?;
    store.try_borrow_mut()?.inner = result;
    mesh.call_method0("_bump")?;
    Ok(mesh)
}
