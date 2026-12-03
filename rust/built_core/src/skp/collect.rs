// SPDX-License-Identifier: GPL-3.0-or-later
//! Resolve a definition's rings and flagged segments once in local metres.
//! A transformed placement borrows a read-only span for each resulting ring.
use super::tree::{attr, either, flagged, none, values, Obj};
use glam::{DMat4, DVec3};
use numpy::{ndarray::Array2, IntoPyArray, PyReadonlyArray2};
use pyo3::{
    prelude::*,
    types::{PyDict, PyList, PySet, PyTuple},
};
use std::collections::HashSet;
fn array<'p>(py: Python<'p>, coords: Vec<f64>) -> Obj<'p> {
    Array2::from_shape_vec((coords.len() / 3, 3), coords)
        .expect("complete coordinate triples")
        .into_pyarray(py)
        .into_any()
}
fn cache<'p>(d: &Obj<'p>, key: &str, v: &Obj<'p>, bytes: usize) -> PyResult<()> {
    d.py()
        .import("built_core")?
        .call_method1("skp_remember", (d, key, v, bytes))?;
    Ok(())
}
// File entity ids can be wider than machine integers. Number them once in
// definition order so a flattened occurrence can carry compact references.
pub(super) fn vertex_slots<'p>(d: &Obj<'p>) -> PyResult<Bound<'p, PyDict>> {
    if let Some(slots) = d.getattr_opt("_vertex_slots")? { return Ok(slots.cast_into()?); }
    let slots = PyDict::new(d.py());
    if let Some(vertices) = d.getattr_opt("vertices")? {
        for (i, key) in vertices.try_iter()?.enumerate() { slots.set_item(key?, i)?; }
    }
    cache(d, "_vertex_slots", slots.as_any(), slots.len() * 64)?;
    Ok(slots)
}
#[pyfunction]
pub fn skp_defn_geom<'p>(d: &Obj<'p>) -> PyResult<Obj<'p>> {
    let py = d.py();
    if let Some(v) = d.getattr_opt("_geom")? {
        return Ok(v);
    }
    let slots = vertex_slots(d)?;
    let mut skipped = 0usize;
    let mut keys = Vec::new();
    let flat = PyList::empty(py);
    let meta = PyList::empty(py);
    let mut coords = Vec::new();
    let mut holes = 0;
    for (i, f) in d
        .getattr("faces")?
        .call_method0("values")?
        .try_iter()?
        .enumerate()
    {
        if i % 256 == 0 {
            crate::file_open::skp_checkpoint(py)?;
        }
        let f = f?;
        let loops = values(&f, "loops")?;
        if loops.is_empty() {
            skipped += 1;
        }
        let mut spans = Vec::new();
        for (i, l) in loops.iter().enumerate() {
            let mut ids = Vec::new();
            let raw = super::surface::ring_records(d, l, Some((&slots, &mut ids)))?;
            let Some(raw) = raw.filter(|r| r.len() >= 3) else {
                skipped += 1;
                if i == 0 {
                    break;
                }
                continue;
            };
            keys.extend(ids);
            let start = flat.len();
            for p in raw {
                let xyz = p.extract::<[f64; 3]>()?;
                coords.extend(xyz.map(|x| x * 0.0254));
                flat.append(p)?;
            }
            spans.push((start, flat.len()));
        }
        if let Some((outer, inner)) = spans.split_first() {
            holes += inner.len();
            meta.append((f, outer.0, outer.1, inner.to_vec()))?;
        }
    }
    let bytes = coords.len() * 8 + flat.len() * 96 + meta.len() * 256 + holes * 128;
    let geom = (array(py, coords), flat, meta, keys.into_pyarray(py), skipped)
        .into_pyobject(py)?
        .into_any();
    cache(d, "_geom", &geom, bytes)?;
    Ok(geom)
}
pub(super) fn face_keys<'p>(geom: &Obj<'p>, face: &Obj<'p>, out: &Obj<'p>) -> PyResult<()> {
    let keys = geom.get_item(3)?;
    let rings = std::iter::once(Ok(face.get_item(0)?)).chain(face.get_item(1)?.try_iter()?);
    let mut ids = Vec::new();
    for ring in rings {
        let span = ring?.call_method0("_coordinate_span")?.get_item(1)?;
        let view = keys.extract::<numpy::PyReadonlyArray1<u64>>()?;
        let rows = view.as_slice()?;
        let mut i: isize = span.getattr("start")?.extract()?;
        let step: isize = span.getattr("step")?.extract()?;
        for _ in 0..span.len()? {
            ids.push(rows[i as usize]);
            i += step;
        }
    }
    out.call_method1("append", (ids,))?;
    Ok(())
}
fn mapped<'p>(arr: &Obj<'p>, xf: &Obj<'p>) -> PyResult<Obj<'p>> {
    if xf.call_method0("isIdentity")?.is_truthy()? {
        return Ok(arr.clone());
    }
    let m = DMat4::from_cols_array(&xf.call_method0("data")?.extract()?);
    let a = arr.extract::<PyReadonlyArray2<f64>>()?;
    let points = a
        .as_array()
        .outer_iter()
        .map(|p| DVec3::new(p[0], p[1], p[2]))
        .collect::<Vec<_>>();
    let coords = arr.py().detach(|| {
        points
            .into_iter()
            .flat_map(|p| m.transform_point3(p).to_array())
            .collect()
    });
    Ok(array(arr.py(), coords))
}
#[pyfunction]
pub fn skp_world_points<'p>(arr: &Obj<'p>, xf: &Obj<'p>) -> PyResult<Obj<'p>> {
    arr.py()
        .import("built_core")?
        .call_method1("PointRows", (mapped(arr, xf)?,))
}
pub(super) fn ends(edge: &Obj<'_>, verts: &Bound<'_, PyDict>) -> PyResult<Option<[[f64; 3]; 2]>> {
    let mut p = [[0.; 3]; 2];
    for (i, key) in ["v1_id", "v2_id"].iter().enumerate() {
        let Some(v) = verts.get_item(edge.getattr(key)?)? else {
            return Ok(None);
        };
        for (j, k) in ["x", "y", "z"].iter().enumerate() {
            p[i][j] = v.getattr(k)?.extract::<f64>()? * 0.0254;
        }
    }
    Ok(Some(p))
}
fn append_pairs(arr: &Obj<'_>, xf: &Obj<'_>, out: &Obj<'_>, soft: bool) -> PyResult<()> {
    if arr.len()? == 0 {
        return Ok(());
    }
    let world = mapped(arr, xf)?;
    if soft && out.hasattr("add")? {
        out.call_method1("add", (world,))?;
        return Ok(());
    }
    let coords = world.extract::<PyReadonlyArray2<f64>>()?;
    let a = coords.as_array();
    for i in (0..a.nrows()).step_by(2) {
        let p = |i: usize| (a[[i, 0]], a[[i, 1]], a[[i, 2]]);
        out.call_method1("append", ((p(i), p(i + 1)),))?;
    }
    Ok(())
}
pub(super) fn segments(d: &Obj<'_>, xf: &Obj<'_>, out: &Obj<'_>, soft: bool, labels: Option<&Obj<'_>>) -> PyResult<usize> {
    let py = d.py();
    let key = if soft { "_soft_arr" } else { "_loose_arr" };
    let id_key = if soft { "_soft_edge_ids" } else { "_loose_edge_ids" };
    let mut skipped = 0usize;
    let cached = d.getattr_opt(key)?;
    let saved_ids = d.getattr_opt(id_key)?;
    let a = if let Some(a) = cached.filter(|_| labels.is_none() || saved_ids.is_some()) {
        if let (Some(out), Some(saved)) = (labels, saved_ids) {
            out.call_method1("extend", (saved.get_item(0)?,))?;
            skipped = saved.get_item(1)?.extract()?;
        }
        a
    } else {
        let mut coords = vec![];
        let mut ids = Vec::<[u64; 2]>::new();
        let slots = labels.map(|_| vertex_slots(d)).transpose()?;
        let used = PySet::empty(py)?;
        let mut hidden = none(py);
        if !soft {
            let cache = py
                .import("built_core.formats.skp_reader")?
                .getattr("_geometry_cache")?
                .call_method0("get")?;
            hidden = attr(&cache, "hidden_tags")?;
            if let Some(faces) = d.getattr_opt("faces")? {
                for f in faces.call_method0("values")?.try_iter()? {
                    for l in values(&f?, "loops")? {
                        for u in l.try_iter()? {
                            used.add(u?.get_item(0)?)?;
                        }
                    }
                }
            }
        }
        if let Some(edges) = d.getattr_opt("edges")? {
            for (i, (k, e)) in edges.cast::<PyDict>()?.iter().enumerate() {
                if i % 256 == 0 {
                    crate::file_open::skp_checkpoint(py)?;
                }
                if soft {
                    if !(flagged(&e, "soft")? || flagged(&e, "smooth")? || flagged(&e, "hidden")?) {
                        continue;
                    }
                } else if used.contains(k)?
                    || flagged(&e, "hidden")?
                    || (!hidden.is_none() && hidden.contains(attr(&e, "layer")?)?)
                {
                    continue;
                }
                if let Some(points) = ends(&e, d.getattr("vertices")?.cast()?)? {
                    if let Some(slots) = &slots {
                        ids.push(edge_ids(&e, slots)?);
                    }
                    coords.extend(points.into_iter().flatten());
                } else if !soft {
                    // A soft flag also visits its wire. Count the missing wire once.
                    skipped += 1;
                }
            }
        }
        if let Some(out) = labels {
            let bytes = ids.len() * 16;
            let ids = PyList::new(py, ids)?;
            out.call_method1("extend", (&ids,))?;
            let saved = (ids, skipped).into_pyobject(py)?;
            cache(d, id_key, saved.as_any(), bytes)?;
        }
        let bytes = coords.len() * 8;
        let a = array(py, coords);
        cache(d, key, &a, bytes)?;
        a
    };
    append_pairs(&a, xf, out, soft)?;
    Ok(skipped)
}
#[pyfunction]
pub fn skp_soft_segments(d: &Obj<'_>, xf: &Obj<'_>, out: &Obj<'_>) -> PyResult<()> {
    segments(d, xf, out, true, None).map(|_| ())
}
#[pyfunction]
pub fn skp_loose_segments(d: &Obj<'_>, xf: &Obj<'_>, out: &Obj<'_>) -> PyResult<()> {
    segments(d, xf, out, false, None).map(|_| ())
}
#[pyfunction]
pub fn skp_curve_segments(d: &Obj<'_>, xf: &Obj<'_>, out: &Obj<'_>) -> PyResult<()> {
    curve_segments(d, xf, out, None)
}
fn edge_ids(edge: &Obj<'_>, slots: &Bound<'_, PyDict>) -> PyResult<[u64;2]> {
    Ok([slots.as_any().get_item(edge.getattr("v1_id")?)?.extract()?,
        slots.as_any().get_item(edge.getattr("v2_id")?)?.extract()?])
}
pub(super) fn curve_segments(d: &Obj<'_>, xf: &Obj<'_>, out: &Obj<'_>, labels: Option<&Obj<'_>>) -> PyResult<()> {
    let py = d.py();
    let slots = labels.map(|_| vertex_slots(d)).transpose()?;
    let mut keys: Vec<Vec<[u64;2]>> = vec![];
    let mut curves: Vec<Vec<f64>> = vec![];
    let ids = PyDict::new(py);
    if let Some(edges) = d.getattr_opt("edges")? {
        for (_, e) in edges.cast::<PyDict>()? {
            let cid = attr(&e, "curve_id")?;
            if cid.is_none() {
                continue;
            }
            if let Some(p) = ends(&e, d.getattr("vertices")?.cast()?)? {
                let i = match ids.get_item(&cid)? {
                    Some(i) => i.extract()?,
                    None => {
                        let i = curves.len();
                        ids.set_item(cid, i)?;
                        curves.push(vec![]);
                        keys.push(vec![]);
                        i
                    }
                };
                if let Some(slots) = &slots { keys[i].push(edge_ids(&e, slots)?); }
                curves[i].extend(p.into_iter().flatten());
            }
        }
    }
    if let Some(out) = labels { out.call_method1("extend", (keys,))?; }
    for coords in curves {
        let pairs = PyList::empty(py);
        let world = mapped(&array(py, coords), xf)?;
        let a = world.extract::<PyReadonlyArray2<f64>>()?;
        let a = a.as_array();
        for i in (0..a.nrows()).step_by(2) {
            pairs.append((a.row(i).to_vec(), a.row(i + 1).to_vec()))?;
        }
        out.call_method1("append", (pairs,))?;
    }
    Ok(())
}
#[pyfunction]
pub fn skp_instance_identity<'p>(parent: &Obj<'p>, instance: &Obj<'p>) -> PyResult<Obj<'p>> {
    let pid = attr(instance, "persistent_id")?;
    if parent.is_none() || !pid.is_truthy()? {
        return Ok(none(parent.py()));
    }
    parent.add((pid.str()?,))
}
struct Collect<'a, 'p> {
    by_id: &'a Bound<'p, PyDict>,
    attrs: &'a Bound<'p, PyDict>,
    out: &'a Obj<'p>,
    ids: Option<&'a Obj<'p>>,
    uses: Option<&'a Obj<'p>>,
    images: Option<&'a Obj<'p>>,
    edges: Option<&'a Obj<'p>>,
    layers: Option<&'a Obj<'p>>,
    group_layer: &'a Obj<'p>,
    lines: Option<&'a Obj<'p>>,
    curves: Option<&'a Obj<'p>>,
    arcs: Option<&'a Obj<'p>>,
    release: Option<&'a Obj<'p>>,
    sources: Option<&'a Obj<'p>>,
}
impl<'p> Collect<'_, 'p> {
    fn walk(
        &self,
        d: &Obj<'p>,
        xf: &Obj<'p>,
        depth: usize,
        path: &mut HashSet<usize>,
        paint: &Obj<'p>,
        layer: &Obj<'p>,
        id: &Obj<'p>,
    ) -> PyResult<()> {
        let py = d.py();
        let ptr = d.as_ptr() as usize;
        if depth > 32 || !path.insert(ptr) {
            return Ok(());
        }
        let chunk = PyDict::new(py);
        let labels = |key| -> PyResult<Option<Obj>> {
            if self.sources.is_none() { return Ok(None); }
            let list = PyList::empty(py);
            chunk.set_item(key, &list)?;
            Ok(Some(list.into_any()))
        };
        let face_ids = labels("faces")?;
        chunk.set_item("start", (self.out.len()?, self.lines.map_or(Ok(0), |x| x.len())?,
            self.edges.map_or(Ok(0), |x| x.len())?, self.curves.map_or(Ok(0), |x| x.len())?))?;
        {
            let geom = skp_defn_geom(d)?;
            chunk.set_item("repairs", geom.get_item(4)?)?;
            let rows = geom.get_item(2)?;
            if rows.is_truthy()? {
                let wl = skp_world_points(&geom.get_item(0)?, xf)?;
                let mirrored = xf.call_method0("determinant")?.extract::<f64>()? < 0.;
                for (i, row) in rows.try_iter()?.enumerate() {
                    if i % 256 == 0 {
                        crate::file_open::skp_checkpoint(py)?;
                    }
                    let r = row?;
                    let f = super::skp_face_entry(
                        &r.get_item(0)?,
                        &wl,
                        &geom.get_item(1)?,
                        r.get_item(1)?.extract()?,
                        r.get_item(2)?.extract()?,
                        r.get_item(3)?.extract()?,
                        self.attrs,
                        Some(paint),
                        Some(layer),
                        mirrored,
                    )?;
                    if !f.is_none() {
                        if let Some(ids) = &face_ids { face_keys(&geom, &f, ids)?; }
                        self.out.call_method1("append", (f,))?;
                    }
                }
            }
        }
        if let Some(out)=self.arcs{super::arcs::collect(d,xf,out)?;}
        if let Some(out) = self.curves {
            curve_segments(d, xf, out, labels("curves")?.as_ref())?;
        }
        if let Some(out) = self.edges {
            segments(d, xf, out, true, labels("soft")?.as_ref())?;
        }
        if let Some(out) = self.lines {
            let skipped = segments(d, xf, out, false, labels("loose")?.as_ref())?;
            if skipped > 0 {
                let current = chunk.as_any().get_item("repairs")?.extract::<usize>()?;
                chunk.set_item("repairs", current + skipped)?;
            }
        }
        if let Some(out) = self.sources { out.call_method1("append", (chunk,))?; }
        if let Some(release) = self.release {
            release.call1((d,))?;
        }
        for ins in values(d, "instances")? {
            let Some(child) = self.by_id.get_item(attr(&ins, "ref_idx")?)? else {
                continue;
            };
            let placed = xf.mul(super::skp_instance_matrix(
                ins.getattr("matrix")?.extract()?,
            )?)?;
            let ident = skp_instance_identity(id, &ins)?;
            let mat = either(attr(&ins, "material_id")?, paint)?;
            let child_layer = either(attr(&ins, "layer")?, layer)?;
            let tag = either(child_layer.clone(), self.group_layer)?;
            let image = flagged(&child, "is_image")?;
            if image || flagged(&child, "always_faces_camera")? {
                if let Some(images) = self.images {
                    images.call_method1("append", ((&child, placed, mat, tag, ident),))?;
                    continue;
                }
                if image {
                    self.out.call_method1(
                        "extend",
                        (super::skp_image_faces(&child, &placed, self.attrs, &mat)?,),
                    )?;
                    continue;
                }
            }
            let cid = attr(&child, "id")?;
            if let (Some(ids), Some(uses)) = (self.ids, self.uses) {
                if ids.contains(&cid)? {
                    let p = uses.call_method1("setdefault", ((&cid, &mat), PyList::empty(py)))?;
                    p.call_method1(
                        "append",
                        ((placed, tag, either(attr(&ins, "name")?, &none(py))?, ident),),
                    )?;
                    continue;
                }
            }
            if let Some(layers) = self.layers {
                if flagged(&ins, "layer")? {
                    layers.call_method1("append", ((&child, placed, mat, child_layer, ident),))?;
                    continue;
                }
            }
            self.walk(&child, &placed, depth + 1, path, &mat, &child_layer, &ident)?;
        }
        path.remove(&ptr);
        Ok(())
    }
}
#[pyfunction(signature=(defn,xform,by_id,attr_map,out,depth,stack,proto_ids=None,proto_uses=None,inherited=None,image_uses=None,edges_out=None,layer=None,layer_uses=None,group_layer=None,loose_out=None,curves_out=None,identity=None,release=None,arcs_out=None,sources=None))]
pub fn skp_collect<'p>(
    defn: &Obj<'p>,
    xform: &Obj<'p>,
    by_id: &Bound<'p, PyDict>,
    attr_map: &Bound<'p, PyDict>,
    out: &Obj<'p>,
    depth: usize,
    stack: &Obj<'p>,
    proto_ids: Option<&Obj<'p>>,
    proto_uses: Option<&Obj<'p>>,
    inherited: Option<&Obj<'p>>,
    image_uses: Option<&Obj<'p>>,
    edges_out: Option<&Obj<'p>>,
    layer: Option<&Obj<'p>>,
    layer_uses: Option<&Obj<'p>>,
    group_layer: Option<&Obj<'p>>,
    loose_out: Option<&Obj<'p>>,
    curves_out: Option<&Obj<'p>>,
    identity: Option<&Obj<'p>>,
    release: Option<&Obj<'p>>,
    arcs_out:Option<&Obj<'p>>,
    sources:Option<&Obj<'p>>,
) -> PyResult<()> {
    let py = defn.py();
    let n = none(py);
    let mut path = stack.extract::<HashSet<usize>>()?;
    let identity = identity
        .cloned()
        .unwrap_or_else(|| PyTuple::empty(py).into_any());
    Collect {
        by_id,
        attrs: attr_map,
        out,
        ids: proto_ids,
        uses: proto_uses,
        images: image_uses,
        edges: edges_out,
        layers: layer_uses,
        group_layer: group_layer.unwrap_or(&n),
        lines: loose_out,
        curves: curves_out,
        arcs:arcs_out,
        sources,
        release,
    }
    .walk(
        defn,
        xform,
        depth,
        &mut path,
        inherited.unwrap_or(&n),
        layer.unwrap_or(&n),
        &identity,
    )
}
