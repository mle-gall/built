// SPDX-License-Identifier: GPL-3.0-or-later
//! Queries on the view's Python document records. The machine-facing result
//! stays in Rust; the view only supplies the pick, camera or record.
use super::{
    host_geometry::Projection,
    view_queries::{classify, hit, ViewportToolHost},
    P3,
};
use crate::math::{xyz, Vec3};
use glam::{DMat4, DVec3};
use pyo3::{exceptions::PyValueError, prelude::*, types::PyTuple};
use serde_json::{json, Value};
use std::collections::HashMap;

fn args<T: serde::de::DeserializeOwned>(value: &Value) -> PyResult<T> {
    serde_json::from_value(value.clone()).map_err(|e| PyValueError::new_err(e.to_string()))
}

fn nearest_span_end(points: &[P3], spans: usize, point: DVec3) -> (usize, bool) {
    let segments = points.iter().zip(points.iter().cycle().skip(1)).take(spans);
    segments.enumerate().filter_map(|(index, (a, b))| {
        let a = DVec3::from(*a);
        let axis = DVec3::from(*b) - a;
        let length_squared = axis.length_squared();
        if length_squared < 1e-18 { return None; }
        let t = ((point - a).dot(axis) / length_squared).clamp(0., 1.);
        Some((index, t < 0.5, point.distance_squared(a + t * axis)))
    }).min_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(span, start, _)| (span, start))
        .unwrap_or_default()
}

pub(crate) fn local_plane(
    face: &Bound<'_, PyAny>,
    matrix: Option<&Bound<'_, PyAny>>,
) -> PyResult<(DVec3, DVec3)> {
    if let Some(matrix) = matrix.filter(|m| !m.is_none()) {
        let m = DMat4::from_cols_array(&matrix.call_method0("data")?.extract()?);
        let mut points = Vec::new();
        for p in face.getattr("vertices")?.try_iter()? {
            points.push(m.transform_point3(xyz(&p?)?).to_array());
        }
        let (center, n) = crate::snap_planes::face_plane(points).unwrap_or_default();
        let normal = if n == [0.; 3] {
            m.transform_vector3(xyz(&face.call_method0("normal")?)?)
                .normalize_or_zero()
        } else {
            n.into()
        };
        return Ok((center.into(), normal));
    }
    Ok((
        xyz(&face.call_method0("centroid")?)?,
        xyz(&face.call_method0("normal")?)?,
    ))
}

#[pyfunction]
#[pyo3(signature=(face, xform=None))]
pub fn face_plane_world(
    face: &Bound<'_, PyAny>,
    xform: Option<&Bound<'_, PyAny>>,
) -> PyResult<(Vec3, Vec3)> {
    let (p, n) = local_plane(face, xform)?;
    Ok((p.into(), n.into()))
}

#[pyfunction]
pub fn clicked_back_side(
    viewport: &Bound<'_, PyAny>,
    face: &Bound<'_, PyAny>,
    group: &Bound<'_, PyAny>,
    x: f64,
    y: f64,
) -> PyResult<bool> {
    let Some(ray) = hit(viewport, "_pixel_to_ray", (x, y))? else {
        return Ok(false);
    };
    if ray.get_item(0)?.is_none() || ray.get_item(1)?.is_none() {
        return Ok(false);
    }
    let (_, n) = local_plane(face, group.getattr_opt("xform")?.as_ref())?;
    Ok(n.dot(xyz(&ray.get_item(1)?)?) > 0.)
}

/// The part of a template's edit context under the pointer: the face
/// picked in it, else (the template's generated parts are drawn as a
/// preview, not picked) the nearest part whose extent the ray crosses.
fn template_part_at<'py>(view: &Bound<'py, PyAny>, context: &Bound<'py, PyAny>, px: (f64, f64)) -> PyResult<Option<Bound<'py, PyAny>>> {
    fn holds(g: &Bound<'_, PyAny>, target: &Bound<'_, PyAny>) -> PyResult<bool> {
        if g.is(target) {
            return Ok(true);
        }
        let kids = g.getattr("children")?;
        if kids.is_none() {
            return Ok(false);
        }
        for c in kids.try_iter()? {
            if holds(&c?, target)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
    let kids: Vec<Bound<'py, PyAny>> = context.getattr("children")?.try_iter()?.collect::<PyResult<_>>()?;
    if let Some(pair) = hit(view, "pick_face_placement", px)? {
        let placement = pair.get_item(1)?;
        if !placement.is_none() {
            let owner = placement.getattr_opt("source_occurrence")?.filter(|o| !o.is_none()).unwrap_or(placement);
            for c in &kids {
                if holds(c, &owner)? {
                    return Ok(Some(c.clone()));
                }
            }
        }
    }
    // Only the template's own copy is drawn unpicked; a master's parts were picked above.
    let preview = view.getattr_opt("_template_session")?.filter(|s| !s.is_none())
        .map(|s| s.getattr("copy")).transpose()?.is_some_and(|c| c.is(context));
    if !preview {
        return Ok(None);
    }
    let Some(ray) = hit(view, "_pixel_to_ray", px)? else { return Ok(None) };
    if ray.get_item(0)?.is_none() || ray.get_item(1)?.is_none() {
        return Ok(None);
    }
    let (o, d) = (xyz(&ray.get_item(0)?)?, xyz(&ray.get_item(1)?)?);
    let matrix = |g: &Bound<'_, PyAny>| -> PyResult<glam::DMat4> {
        match g.getattr_opt("xform")?.filter(|x| !x.is_none()) {
            Some(x) => crate::math::mat(&x),
            None => Ok(glam::DMat4::IDENTITY),
        }
    };
    let base = matrix(context)?;
    let mut best: Option<(f64, Bound<'py, PyAny>)> = None;
    for c in kids {
        if c.getattr("hidden")?.is_truthy()? {
            continue;
        }
        let Some((lo, hi)) = crate::live::component::extent(&c, base * matrix(&c)?)? else { continue };
        let (mut t0, mut t1) = (0.0_f64, f64::INFINITY);
        for i in 0..3 {
            if d[i].abs() < 1e-12 {
                if o[i] < lo[i] || o[i] > hi[i] {
                    t0 = f64::INFINITY;
                }
                continue;
            }
            let (a, b) = ((lo[i] - o[i]) / d[i], (hi[i] - o[i]) / d[i]);
            t0 = t0.max(a.min(b));
            t1 = t1.min(a.max(b));
        }
        if t0 <= t1 && best.as_ref().is_none_or(|(t, _)| t0 < *t) {
            best = Some((t0, c));
        }
    }
    Ok(best.map(|(_, c)| c))
}

/// Whether `p` (on the polygon's plane, normal `n`) is inside `ring`.
pub(crate) fn inside_ring(ring: &[DVec3], n: DVec3, p: DVec3) -> bool {
    // Drop the normal's largest axis: the polygon as seen along it.
    let a = n.abs();
    let flat = |v: DVec3| if a.x >= a.y && a.x >= a.z { (v.y, v.z) } else if a.y >= a.z { (v.z, v.x) } else { (v.x, v.y) };
    let (px, py) = flat(p);
    let mut inside = false;
    for (u, v) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        let ((x1, y1), (x2, y2)) = (flat(*u), flat(*v));
        if (y1 > py) != (y2 > py) && px < x1 + (py - y1) * (x2 - x1) / (y2 - y1) {
            inside = !inside;
        }
    }
    inside
}

/// The face of `mesh` (seen through `matrix`) whose plane holds `at`
/// within the model's tolerance and whose outline contains it.
fn face_holding<'p>(mesh: &Bound<'p, PyAny>, matrix: Option<&Bound<'p, PyAny>>, at: DVec3) -> PyResult<Option<(Bound<'p, PyAny>, DVec3, DVec3)>> {
    let m = match matrix.filter(|m| !m.is_none()) {
        Some(x) => DMat4::from_cols_array(&x.call_method0("data")?.extract()?),
        None => DMat4::IDENTITY,
    };
    for f in mesh.getattr("faces")?.try_iter()? {
        let f = f?;
        let (c, n) = local_plane(&f, matrix)?;
        if n == DVec3::ZERO || (at - c).dot(n).abs() > crate::store::WELD_TOLERANCE_M {
            continue;
        }
        let ring = f.getattr("vertices")?.try_iter()?.map(|v| Ok(m.transform_point3(xyz(&v?)?))).collect::<PyResult<Vec<_>>>()?;
        if inside_ring(&ring, n, at) {
            return Ok(Some((f, c, n)));
        }
    }
    Ok(None)
}

/// Whether a face (its outer loop, definition coordinates) is a section
/// face of a sweep along `path`: it faces along the first or last span and
/// sits at that end (square and mitred ends alike, never a side face).
pub(crate) fn is_cap(path: &[[f64; 3]], ring: &[DVec3]) -> bool {
    if path.len() < 2 || ring.len() < 3 {
        return false;
    }
    let Some((_, n)) = crate::snap_planes::face_plane(ring.iter().map(|p| p.to_array()).collect()) else { return false };
    let n = DVec3::from(n);
    let centre = ring.iter().copied().sum::<DVec3>() / ring.len() as f64;
    let last = path.len() - 1;
    [(path[0], path[1]), (path[last], path[last - 1])].into_iter().any(|(end, next)| {
        let span = DVec3::from(next) - DVec3::from(end);
        let Some(d) = span.try_normalize() else { return false };
        n.dot(d).abs() > 0.3 && (centre - DVec3::from(end)).dot(d).abs() < 0.25 * span.length()
    })
}

impl ViewportToolHost {
    /// None delegates to the extension or the UI callback supplied by the host.
    pub(super) fn service(
        &self,
        py: Python<'_>,
        verb: &str,
        arg: &Value,
    ) -> PyResult<Option<Value>> {
        let view = self.vp.bind(py);
        if matches!(verb, "grab" | "preview" | "park" | "revert" | "move" | "copy") {
            if let Some(result) = self.move_service(py, verb, arg)? {
                return Ok(Some(result));
            }
        }
        if verb.starts_with("junction_") {
            return Ok(Some(self.junction_service(py, verb, arg)?));
        }
        Ok(Some(match verb {
            "begin_paste_preview" | "pose_paste_preview" | "end_paste_preview" | "can_stamp" =>
                self.paste_service(py, verb, arg)?,
            "sampler_armed" | "probe_container" | "pick_paint_face" | "clear_paint_hover"
            | "mark_paint_face" | "sample_image" | "sample_face" | "paint_targets"
            | "tape_source" => self.paint_service(py, verb, arg)?,
            "edge_under" | "corner_edges" | "rounded_corners" | "two_edge_corners"
            | "vertex_degree" | "tangent_at" => self.arc_service(py, verb, arg)?,
            "sweep_face_profile"=>{
                let px:(f64,f64)=args(arg)?;
                let Some(pair)=hit(view,"pick_face_placement",px)? else{return Ok(Some(Value::Null))};
                let face=pair.get_item(0)?;
                if face.is_none(){return Ok(Some(Value::Null));}
                let placement=pair.get_item(1)?;
                let matrix=placement.getattr_opt("xform")?.filter(|m|!m.is_none()).map(|m|m.call_method0("data")?.extract::<[f64;16]>()).transpose()?.map(|a|DMat4::from_cols_array(&a)).unwrap_or(DMat4::IDENTITY);
                let mut curves=Vec::new();
                let mut basis=None;
                for ring in std::iter::once(Ok(face.getattr("loop")?)).chain(face.getattr("holes")?.try_iter()?){
                    let vertices=ring?.try_iter()?.map(|v|Ok(matrix.transform_point3(DVec3::from(ring_point(&v?)?)))).collect::<PyResult<Vec<_>>>()?;
                    if vertices.len()<3{return Ok(Some(Value::Null));}
                    if basis.is_none(){
                        let Some((_,n))=crate::snap_planes::face_plane(vertices.iter().map(|p|p.to_array()).collect()) else{return Ok(Some(Value::Null));};
                        let x=(vertices[1]-vertices[0]).normalize();
                        basis=Some((vertices[0],x,DVec3::from(n).cross(x)));
                    }
                    let (o,x,y)=basis.unwrap();
                    let xy=|v:DVec3|[(v-o).dot(x)*1000.,(v-o).dot(y)*1000.];
                    for (a,b) in vertices.iter().zip(vertices.iter().cycle().skip(1)){
                        curves.push(json!({"id":curves.len()+1,"kind":"line","a":xy(*a),"b":xy(*b)}));
                    }
                }
                json!({"name":"Face profile","use":"profile","curves":curves,"next_id":curves.len()+1})
            }
            // What an extrusion or a sized-from preset takes under the
            // pointer: a swept member (the host of a footing), else a face
            // (the outline of a slab), in world coordinates.
            "sweep_target" => {
                let px: (f64, f64) = args(&arg["px"])?;
                let Some(pair) = hit(view, "pick_face_placement", px)? else { return Ok(Some(Value::Null)) };
                let (face, placement) = (pair.get_item(0)?, pair.get_item(1)?);
                if face.is_none() {
                    return Ok(Some(Value::Null));
                }
                let scene = view.getattr("scene")?;
                let owner = if placement.is_none() { None } else {
                    Some(placement.getattr_opt("source_occurrence")?.filter(|o| !o.is_none()).unwrap_or(placement.clone()))
                };
                let mut host = Value::Null;
                let mut run = Value::Null;
                let mut live = false;
                if let Some(owner) = &owner {
                    if let Some(uid) = owner.getattr_opt("uid")?.and_then(|u| u.extract::<String>().ok()) {
                        host = crate::live::fit::host(&scene, &uid)?;
                        // A wall: the run of walls it is drawn in.
                        if !host.is_null() {
                            run = crate::live::along::wall_run(&scene, &uid)?;
                        }
                        live = !host.is_null() || owner.getattr_opt("ext")?.is_some_and(|e| !e.is_none() && e.contains("built.live").unwrap_or(false));
                    }
                }
                let matrix = placement.getattr_opt("xform")?.filter(|m| !m.is_none()).map(|m| m.call_method0("data")?.extract::<[f64; 16]>()).transpose()?.map(|a| DMat4::from_cols_array(&a)).unwrap_or(DMat4::IDENTITY);
                let mut rings = Vec::new();
                for ring in std::iter::once(Ok(face.getattr("loop")?)).chain(face.getattr("holes")?.try_iter()?) {
                    let ring = ring?.try_iter()?.map(|v| Ok(matrix.transform_point3(DVec3::from(ring_point(&v?)?)).to_array())).collect::<PyResult<Vec<_>>>()?;
                    if ring.len() < 3 {
                        return Ok(Some(Value::Null));
                    }
                    rings.push(ring);
                }
                let Some((_, normal)) = crate::snap_planes::face_plane(rings[0].clone()) else { return Ok(Some(Value::Null)) };
                // The side the pointer sees is the face's front.
                let mut normal = DVec3::from(normal);
                if let Some(ray) = hit(view, "_pixel_to_ray", px)? {
                    let direction = ray.get_item(1)?;
                    if !direction.is_none() && xyz(&direction)?.dot(normal) > 0. {
                        normal = -normal;
                    }
                }
                // A loose face's store key: an outline taken from it consumes it.
                let key = if owner.is_none() { face.getattr("key")?.str()?.to_string() } else { String::new() };
                json!({"host": host, "run": run, "face": {"rings": rings, "normal": normal.to_array(), "live": live, "loose": owner.is_none(), "key": key}})
            }
            "sweep_fit" => crate::live::fit::resolve(&arg["values"], &arg["dims"]),
            // Members picked for an extrusion over them (a deck over beams):
            // the polygon over their footprints at their top.
            "sweep_over" => match serde_json::from_value::<Vec<String>>(arg["placements"].clone()) {
                Ok(owners) => crate::live::along::over_members(&view.getattr("scene")?, &owners)?,
                Err(_) => Value::Null,
            },
            // The ring of walls around a point (a slab clicked in the room).
            "sweep_room" => match serde_json::from_value::<[f64; 3]>(arg["at"].clone()) {
                Ok(at) => crate::live::along::room_at(&view.getattr("scene")?, at)?,
                Err(_) => Value::Null,
            },
            "repeat_edge" => {
                let px: (f64, f64) = args(arg)?;
                let Some(edge) = hit(view, "pick_edge_any", px)? else {
                    return Ok(Some(Value::Null));
                };
                let scene = view.getattr("scene")?;
                let group = edge.getattr_opt("group")?.filter(|g| !g.is_none());
                let (mesh, path) = if let Some(g) = group {
                    let g = g.getattr_opt("source_occurrence")?.unwrap_or(g);
                    (
                        g.getattr("mesh")?,
                        scene
                            .call_method1("occurrence_path", (&g,))?
                            .extract::<Vec<String>>()?,
                    )
                } else {
                    (scene.getattr("mesh")?, Vec::new())
                };
                let Some(slot) = edge.getattr_opt("edge_id")? else {
                    return Ok(Some(Value::Null));
                };
                let store = mesh.getattr("_store")?;
                let Ok(key) = store.call_method1("key_at", ("edge", slot)) else {
                    return Ok(Some(Value::Null));
                };
                let id = crate::element_ids::to_text('e', store.call_method1("id_of", ("edge", key))?.extract()?);
                // On a Repeat's copy: that copy's edge (audit M16).
                crate::live::copy_reference(&scene, &path, |path| json!({"path":path,"id":id}))?
            }
            "sweep_face_ref"=>{
                let px:(f64,f64)=args(&arg["px"])?;
                let Some(pair)=hit(view,"pick_face_inference",px)? else{return Ok(Some(Value::Null))};
                let face=pair.get_item(0)?;let placement=pair.get_item(1)?;
                if face.is_none(){return Ok(Some(Value::Null))}
                let xform=placement.getattr_opt("xform")?;
                let (centre,mut normal)=local_plane(&face,xform.as_ref())?;
                let at:DVec3=args(&arg["at"])?;
                let scene=view.getattr("scene")?;
                // An end on a face is anchored to that face (council FL2):
                // the point against the plane within the model's tolerance;
                // when the face under the pixel is not the one holding the
                // snapped point (a web seen past a flange's edge), the
                // placement's face that holds it.
                let mut face=face;
                if (at-centre).dot(normal).abs()>crate::store::WELD_TOLERANCE_M{
                    let mesh=if placement.is_none(){scene.getattr("mesh")?}else{placement.getattr("mesh")?};
                    let Some((f,_,n))=face_holding(&mesh,xform.as_ref(),at)? else{return Ok(Some(Value::Null))};
                    (face,normal)=(f,n);
                }
                let (mesh,path)=if placement.is_none(){(scene.getattr("mesh")?,Vec::new())}else{
                    let owner=placement.getattr_opt("source_occurrence")?.unwrap_or(placement);
                    (owner.getattr("mesh")?,scene.call_method1("occurrence_path",(&owner,))?.extract::<Vec<String>>()?)
                };
                let id=mesh.getattr("_store")?.call_method1("id_of",("face",face.getattr("key")?))?.extract()?;
                // A plate started on a member's face near where another
                // member meets it snaps to that meeting's centre.
                let mut snap=Value::Null;
                if arg["plate"]==true {
                    if let Some(member)=path.last() {
                        let meetings=py.import("built_core.command_protocol")?.call_method1("meetings",(&scene,))?;
                        let mut best=0.4;
                        for m in super::py::py_to_json(&meetings)?.as_array().into_iter().flatten(){
                            if !m["members"].as_array().is_some_and(|u|u.iter().any(|u|u==member.as_str())){continue;}
                            // Where the other member's axis meets this face.
                            for (i,axis) in m["axes"].as_array().into_iter().flatten().enumerate(){
                                if m["members"][i]==member.as_str(){continue;}
                                let (Ok(a),Ok(b))=(serde_json::from_value::<[f64;3]>(axis[0].clone()),serde_json::from_value::<[f64;3]>(axis[1].clone())) else{continue};
                                let (a,b)=(DVec3::from(a),DVec3::from(b));
                                let den=(b-a).dot(normal);
                                if den.abs()<1e-9{continue;}
                                let on=a+(b-a)*((at-a).dot(normal)/den);
                                let d=on.distance(at);
                                if d<best{best=d;snap=json!(on.to_array());}
                            }
                        }
                    }
                }
                let face=crate::element_ids::to_text('f',id);
                // On a Repeat's copy: that copy's face (audit M16).
                let to=crate::live::copy_reference(&scene,&path,|path|json!({"path":path,"id":face}))?;
                json!({"to":to,"normal":normal,"snap":snap})
            }
            "cut_error" => {view.call_method1("flash_status",(arg.as_str().unwrap_or("Cut failed"),))?; Value::Null}
            "cut_sections" => {
                let rows=py.import("built_core.command_protocol")?.call_method1("live_rows",(view.getattr("scene")?,))?;
                let mut ids=Vec::new();
                for row in rows.try_iter()? {
                    let row=row?;
                    if row.get_item("kind")?.eq("sketch")? && row.get_item("state")?.eq("ok")?{
                        ids.push(row.get_item("uid")?.extract::<String>()?);
                    }
                }
                json!(ids)
            }
            "cut_drag" => {
                let at: DVec3 = args(&arg["at"])?;
                let axis: DVec3 = args(&arg["axis"])?;
                let [x,y]: [f64;2] = args(&arg["px"])?;
                if let (Some(project), Some(direction)) = (view.getattr_opt("_project_to_lock_line")?, axis.try_normalize()) {
                    let p = project.call1((Vec3::from(at), Vec3::from(direction), x, y))?;
                    if !p.is_none() { json!(xyz(&p)?) } else { Value::Null }
                } else { Value::Null }
            }
            "cut_grip" => {
                let items=crate::live::live_cut_display(&view.getattr("scene")?)?;
                if items.len()?==0 {return Ok(Some(Value::Null));}
                let camera=Projection::from_view(view)?;
                let cursor=glam::DVec2::from(args::<[f64;2]>(arg)?);
                let mut nearest=9.;
                let mut hit=Value::Null;
                for item in items.try_iter()? {
                    let item=item?;
                    for grip in item.get_item("grips")?.try_iter()?{
                        let grip=grip?;
                        let at=grip.get_item("at")?.extract::<P3>()?;
                        if let Some(px)=camera.pixel(at.into())?{
                            let distance=cursor.distance(px.into());
                            if distance<nearest{
                                nearest=distance;
                                hit=json!({"kind":grip.get_item("kind")?.extract::<String>()?, "at":at,"row":super::py::py_to_json(&item.get_item("row")?)?,"axis":item.get_item("axis")?.extract::<P3>()?,"radius":item.get_item("radius")?.extract::<f64>()?});
                            }
                        }
                    }
                }
                if hit.is_null() {
                    // Project the visible wires without a depth query. A foreground
                    // face cannot swallow a pick on the cutter behind it.
                    for item in items.try_iter()? {
                        let item=item?;
                        for line in item.get_item("lines")?.extract::<Vec<[P3;2]>>()? {
                            let (Some(a),Some(b))=(camera.pixel(line[0].into())?,camera.pixel(line[1].into())?) else {continue;};
                            let a=glam::DVec2::from(a);
                            let ab=glam::DVec2::from(b)-a;
                            let u=((cursor-a).dot(ab)/ab.length_squared().max(1e-9)).clamp(0.,1.);
                            let d=cursor.distance(a+u*ab);
                            if d>=nearest.min(5.) {continue;}
                            let row=item.get_item("row")?;
                            let at=item.get_item("centre")?.extract::<P3>()?;
                            let grips=item.get_item("grips")?;
                            if grips.len()? > 0 {
                                nearest=d;
                                hit=json!({"kind":"offset","row":super::py::py_to_json(&row)?,"at":at,"axis":item.get_item("axis")?.extract::<P3>()?,"radius":item.get_item("radius")?.extract::<f64>()?});
                            } else {
                                let cutter=row.get_item("cutter")?;
                                if let Ok(repeat)=cutter.get_item("repeat") {
                                    nearest=d;
                                    hit=json!({"placement":item.get_item("repeat_source")?.extract::<String>()?, "repeat":repeat.extract::<String>()?});
                                } else if let Ok(body)=cutter.get_item("body").or_else(|_| cutter.get_item("opening")?.get_item("fill")) {
                                    nearest=d;
                                    hit=json!({"placement":body.extract::<String>()?});
                                }
                            }
                        }
                    }
                }
                hit
            }
            "cut_has_sketch" => json!(crate::live::has_sketch(&view.getattr("scene")?, arg.as_str().unwrap_or(""))?),
            "cut_shortcuts" => super::py::py_to_json(&py.import("built_render.wgpu_library")?.call_method1("cut_shortcuts", (view.getattr("scene")?,))?)?,
            "cut_body_preview" => crate::live::cut_display::body_preview(&view.getattr("scene")?, arg)?,
            "cut_corner" => crate::live::cut_fit::corner(&view.getattr("scene")?, arg)?,
            "cut_end_fit" => crate::live::cut_fit::offer(&view.getattr("scene")?, arg)?,
            "cut_feedback" => json!(crate::live::cut_feedback(&view.getattr("scene")?, &args::<Vec<String>>(arg)?)?),
            "cut_solid" => {
                let scene = view.getattr("scene")?;
                let group = scene.call_method1("resolve_occurrence", (args::<Vec<String>>(arg)?,))?;
                json!(py.import("built_core.solids")?.call_method1("is_solid", (group,))?.is_truthy()?)
            }
            "cut_pick" => {
                let px:(f64,f64)=args(arg)?;
                let Some(pair)=hit(view,"pick_face_placement",px)? else{return Ok(Some(Value::Null));};
                let face=pair.get_item(0)?;let placed=pair.get_item(1)?;
                if face.is_none(){return Ok(Some(Value::Null));}
                if placed.is_none(){return Ok(Some(json!({"reason":"Group the loose geometry before cutting"})));}
                let matrix=placed.getattr("xform")?;
                let xf=if matrix.is_none(){DMat4::IDENTITY}else{DMat4::from_cols_array(&matrix.call_method0("data")?.extract()?)};
                let group=placed.getattr_opt("source_occurrence")?.filter(|v| !v.is_none()).unwrap_or(placed);
                let scene=view.getattr("scene")?;
                let path:Vec<String>=scene.call_method1("occurrence_path",(&group,))?.extract()?;
                let id=group.getattr("mesh")?.getattr("_store")?.call_method1("id_of",("face",face.getattr("key")?))?.extract()?;
                let ring=face.getattr("vertices")?.try_iter()?.map(|v|Ok(xf.transform_point3(xyz(&v?)?).to_array())).collect::<PyResult<Vec<_>>>()?;
                let centre = xyz(&face.call_method0("centroid")?)?;
                let normal = xyz(&face.call_method0("normal")?)?;
                let mut local = centre;
                if let Some(ray) = hit(view, "_pixel_to_ray", px)? {
                    let origin = ray.get_item(0)?;
                    let direction = ray.get_item(1)?;
                    if !origin.is_none() && !direction.is_none() {
                        let inverse = xf.inverse();
                        let origin = inverse.transform_point3(xyz(&origin)?);
                        let direction = inverse.transform_vector3(xyz(&direction)?);
                        let denominator = direction.dot(normal);
                        if denominator.abs() > 1e-9 {
                            local = origin + direction * (centre - origin).dot(normal) / denominator;
                        }
                    }
                }
                let metadata = group.getattr("ext")?;
                let ends = metadata.get_item("built.live").unwrap_or_else(|_| py.None().into_bound(py));
                let points=match ends.get_item("path").and_then(|p|p.extract::<Vec<[f64;3]>>()) {
                    Ok(path) => path, Err(_) => crate::live::solid_axis(&group.getattr("mesh")?)?,
                };
                let repeat = group.getattr("ext")?.get_item("built.repeat").ok()
                    .and_then(|m|m.get_item("row").ok()).and_then(|id|id.extract::<String>().ok());
                let spans = ends.get_item("zones").and_then(|zones| zones.len())
                    .unwrap_or(points.len().saturating_sub(1));
                let (span, start) = nearest_span_end(&points, spans, local);
                use crate::store::{keys::Kind, py::PyMeshStore};
                let store = group.getattr("mesh")?.getattr("_store")?.cast_into::<PyMeshStore>()?;
                let store = store.try_borrow()?;
                let mesh = &store.inner;
                let mut open_edges = 0;
                let outline: Vec<_> = mesh.live_slots(Kind::Edge).into_iter().map(|edge| {
                    open_edges += usize::from(mesh.edge_faces(edge).len() == 1);
                    mesh.state.ends.get(edge as usize).map(|v| {
                        let p = mesh.state.frame.definition_point(*mesh.state.vpos.get(v as usize));
                        xf.transform_point3(p.into()).to_array()
                    })
                }).collect();
                json!({"point":xf.transform_point3(local),"outline":outline,"open_edges":open_edges,"repeat":repeat,"placement":group.getattr("uid")?.extract::<String>()?,"ring":ring,"face":{"path":path,"id":crate::element_ids::to_text('f',id)},"span":span,"end":if start {"start"}else{"end"}})
            }
            "marker_junction" => {
                // The marker within 8 px of the pointer, nearest first.
                let scene = view.getattr("scene")?;
                let (x, y) = (arg["px"][0].as_f64().unwrap_or(f64::NAN), arg["px"][1].as_f64().unwrap_or(f64::NAN));
                let vec3 = py.import("built_core")?.getattr("Vec3")?;
                let mut best: Option<(f64, String)> = None;
                for m in py.import("built_core.command_protocol")?.call_method1("junction_markers", (&scene,))?.try_iter()? {
                    let m = m?;
                    let [a, b, c]: [f64; 3] = m.get_item(0)?.extract()?;
                    let Ok((px, py_)) = view.call_method1("_world_to_pixel", (vec3.call1((a, b, c))?,))?.extract::<(f64, f64)>() else { continue };
                    let d = ((px - x).powi(2) + (py_ - y).powi(2)).sqrt();
                    if d <= 8. && best.as_ref().is_none_or(|(e, _)| d < *e) {
                        best = Some((d, m.get_item(2)?.extract()?));
                    }
                }
                let Some((_, owner)) = best else { return Ok(Some(json!(false))) };
                let Ok(g) = scene.call_method0("groups_by_uid")?.get_item(&owner) else { return Ok(Some(json!(false))) };
                if arg["open"] == true {
                    let parents = py.import("built_core.outliner")?.call_method1("path_to", (scene.getattr("groups")?, &g))?;
                    let path = if parents.is_none() { pyo3::types::PyList::empty(py) } else { pyo3::types::PyList::new(py, parents.try_iter()?.collect::<PyResult<Vec<_>>>()?)? };
                    path.append(&g)?;
                    py.import("built_render.tree_navigation")?.call_method1("open_to", (view, path))?;
                } else {
                    scene.call_method1("select", (vec![g],))?;
                }
                json!(true)
            }
            "cut_context" => {
                let scene = view.getattr("scene")?;
                let open = scene.getattr("edit_group")?;
                if open.is_none() { return Ok(Some(Value::Null)); }
                let uid: String = open.getattr("uid")?.extract()?;
                match py.import("built_core.command_protocol")?.call_method1("junction_record", (&scene, uid)) {
                    Ok(record) => {
                        let j: String = record.get_item("uid")?.extract()?;
                        let record: Value = serde_json::from_str(&py.import("json")?.call_method1("dumps", (&record,))?.extract::<String>()?).unwrap_or_default();
                        // What a cut made here may belong to: the junction's
                        // members and its own parts.
                        let mut members: Vec<Value> = record["roles"].as_array().into_iter().flatten().map(|r| r["member"].clone()).filter(|m| m.is_string()).collect();
                        members.extend(record["contents"].as_array().into_iter().flatten().map(|c| c["placement"].clone()).filter(|m| m.is_string()));
                        json!({"junction": j, "key": format!("cut_{}", &crate::element_ids::new_uid()[..6]), "members": members})
                    }
                    Err(_) => Value::Null,
                }
            }
            "cut_selection" => {
                let selected=view.getattr("scene")?.getattr("selection")?;
                if selected.len()?==1 {
                    let g=selected.try_iter()?.next().transpose()?;
                    if let Some(g) = g {
                        if py.import("built_core.solids")?.call_method1("is_solid", (&g,))?.is_truthy()? {
                            json!(g.getattr("uid")?.extract::<String>()?)
                        } else { Value::Null }
                    } else { Value::Null }
                } else {Value::Null}
            }
            "cut_draw_section" => {
                let win=view.call_method0("window")?;
                let workspace=py.import("built_render.sketch_workspace")?;
                if let (Some(path),Some(id))=(arg["face"]["path"].as_array(),arg["face"]["id"].as_str()){
                    let path=path.iter().filter_map(|p|p.as_str()).collect::<Vec<_>>().join("/");
                    workspace.call_method1("enter",(win,"section",format!("{path}|{id}")))?;
                }else{
                    workspace.call_method1("enter",(win,"new","section"))?;
                }
                Value::Null
            }
            "sweep_default" => crate::live::default_preset(&view.getattr("scene")?)?,
            // The pointer's ray (origin, unit direction) at `px`, world.
            "sweep_ray" => {
                let px: (f64, f64) = args(arg)?;
                match hit(view, "_pixel_to_ray", px)? {
                    Some(ray) if !ray.get_item(1)?.is_none() => json!([xyz(&ray.get_item(0)?)?.to_array(), xyz(&ray.get_item(1)?)?.to_array()]),
                    _ => Value::Null,
                }
            }
            // The axis the view's lock holds (↑ → → ←), or null.
            "view_axis_lock" => {
                let target = view.getattr_opt("source_viewport")?.filter(|v| !v.is_none()).unwrap_or_else(|| view.clone());
                match target.getattr_opt("axis_lock")?.and_then(|a| a.extract::<String>().ok()) {
                    Some(a) => json!(a),
                    None => Value::Null,
                }
            }
            // An upright member's first point: the view's axis lock holds
            // the pointer to the vertical, as ↑ does.
            "sweep_axis_lock" => {
                if let Some(axis) = arg.as_str().filter(|a| matches!(*a, "x" | "y" | "z")) {
                    // The document viewport holds the lock (keys.rs sets it
                    // there for ↑); a tool host's view stands in for it.
                    let target = view.getattr_opt("source_viewport")?.filter(|v| !v.is_none()).unwrap_or_else(|| view.clone());
                    target.setattr("axis_lock", axis)?;
                    if target.hasattr("_refresh_snap")? {
                        target.call_method0("_refresh_snap")?;
                    }
                }
                Value::Null
            }
            "cut_picker" => {
                let canvas=view.call_method0("window")?.getattr("_host")?.getattr("view")?;
                canvas.getattr("renderer")?.call_method1("ui_open_commands",("", "Cut presets"))?;
                canvas.call_method0("update")?;
                Value::Null
            }
            // Sweep › D: draw the profile in the Sketch workspace; Done
            // comes back to the Sweep tool with it (sketch_workspace.rs).
            "sweep_draw" => {
                let win = view.call_method0("window")?;
                json!(py.import("built_render.sketch_workspace")?.call_method1("enter", (win, "sweep", ""))?.is_truthy()?)
            }
            // Inside a template, a click on a generated part (drawn from the
            // template, not the document) selects that part; true when it did.
            "template_part" => {
                let Some(context) = view.getattr_opt("_template_context")?.filter(|c| !c.is_none()) else { return Ok(Some(json!(false))) };
                let px: (f64, f64) = args(&arg["px"])?;
                let Some(part) = template_part_at(view, &context, px)? else { return Ok(Some(json!(false))) };
                let scene = view.getattr("scene")?;
                scene.call_method1("select", (pyo3::types::PyList::new(py, [part])?,))?;
                view.call_method0("notify_scene_changed")?;
                json!(true)
            }
            // A double-click on a swept member's section face (an end cap)
            // opens its profile in the Sketch workspace; true when it did.
            "sweep_cap_profile" => {
                let px: (f64, f64) = args(&arg["px"])?;
                let Some(pair) = hit(view, "pick_face_placement", px)? else { return Ok(Some(json!(false))) };
                let (face, placement) = (pair.get_item(0)?, pair.get_item(1)?);
                if face.is_none() || placement.is_none() {
                    return Ok(Some(json!(false)));
                }
                let owner = placement.getattr_opt("source_occurrence")?.filter(|o| !o.is_none()).unwrap_or(placement);
                let uid = owner.getattr("uid")?;
                let scene = view.getattr("scene")?;
                // Only a member at the level being edited: a sweep inside a
                // component is a part of it, and the double-click opens that.
                if let Ok(path) = scene.call_method1("occurrence_path", (&owner,))?.extract::<Vec<String>>() {
                    let edit = scene.getattr("edit_group")?;
                    let parent = (path.len() >= 2).then(|| path[path.len() - 2].clone());
                    let here = if edit.is_none() { parent.is_none() } else { parent == Some(edit.getattr("uid")?.extract::<String>()?) };
                    if !here {
                        return Ok(Some(json!(false)));
                    }
                }
                let row = py.import("built_core.command_protocol")?.call_method1("live_sweep", (&scene, &uid))?;
                let Some(path) = row.getattr_opt("get")?.map(|g| g.call1(("resolved_points",))).transpose()?.filter(|p| !p.is_none()) else {
                    return Ok(Some(json!(false)));
                };
                let path: Vec<[f64; 3]> = path.extract()?;
                let ring: Vec<DVec3> = face
                    .getattr("loop")?
                    .try_iter()?
                    .map(|v| Ok(DVec3::from(v?.call_method0("position_tuple")?.extract::<[f64; 3]>()?)))
                    .collect::<PyResult<_>>()?;
                if !is_cap(&path, &ring) {
                    return Ok(Some(json!(false)));
                }
                let win = view.call_method0("window")?;
                json!(py.import("built_render.sketch_workspace")?.call_method1("enter", (win, "member", uid))?.is_truthy()?)
            }
            // Sweep › L with a typed profile: its item's types (chrome_actions.rs).
            "sweep_types" => {
                let canvas=view.call_method0("window")?.getattr("_host")?.getattr("view")?;
                canvas.getattr("renderer")?.call_method1("ui_open_commands",("", "Sweep types"))?;
                canvas.call_method0("update")?;
                json!(true)
            }
            "sweep_picker" => {
                let canvas=view.call_method0("window")?.getattr("_host")?.getattr("view")?;
                canvas.getattr("renderer")?.call_method1("ui_open_commands",("", "Sweep presets"))?;
                canvas.call_method0("update")?;
                Value::Null
            }
            "sweep_edges" => {
                let scene=view.getattr("scene")?;
                let owner=scene.getattr("edit_group")?;
                let path=if owner.is_none(){Vec::new()}else{scene.call_method1("occurrence_path",(&owner,))?.extract::<Vec<String>>()?};
                let store=scene.getattr("mesh")?.getattr("_store")?;
                let mut paths=Vec::new();
                for edge in scene.getattr("selection")?.try_iter()?{
                    let edge=edge?;
                    if edge.hasattr("v0")? && edge.hasattr("v1")? {
                        if owner.is_none() {
                            // Loose lines become the members (as Follow Me's
                            // path does): drawn along them, then erased in
                            // the same step; one undo brings them back.
                            let a:P3=edge.getattr("v0")?.call_method0("position_tuple")?.extract()?;
                            let b:P3=edge.getattr("v1")?.call_method0("position_tuple")?.extract()?;
                            paths.push(json!({"points":[a,b],"consume":{"edges":[edge.getattr("key")?.str()?.to_string()]}}));
                            continue;
                        }
                        let id=store.call_method1("id_of",("edge",edge.getattr("key")?))?.extract()?;
                        paths.push(json!({"chain":[{"path":path,"id":crate::element_ids::to_text('e',id)}]}));
                    }
                }
                json!(paths)
            }
            "surface_path" => {
                // A line over a curved face follows its surface (world
                // points in and out; the store keeps them from its origin).
                let a: P3 = serde_json::from_value(arg["a"].clone()).map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
                let b: P3 = serde_json::from_value(arg["b"].clone()).map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
                let store = view
                    .getattr_opt("scene")?
                    .and_then(|s| s.getattr_opt("mesh").ok().flatten())
                    .and_then(|m| m.getattr_opt("_store").ok().flatten())
                    .filter(|s| !s.is_none());
                let Some(store) = store else { return Ok(Some(Value::Null)) };
                let Ok(st) = store.cast::<crate::store::py::PyMeshStore>() else { return Ok(Some(Value::Null)) };
                let st = st.borrow();
                let o: [f64; 3] = store.getattr("frame_origin")?.extract()?;
                let local = |p: P3| [p[0] - o[0], p[1] - o[1], p[2] - o[2]];
                let world = |v: &Vec<[f64; 3]>| v.iter().map(|p| [p[0] + o[0], p[1] + o[1], p[2] + o[2]]).collect::<Vec<_>>();
                match st.inner.surface_path(local(a), local(b)) {
                    Some(p) => json!({"path": world(&p.path), "curve": world(&p.curve)}),
                    None => Value::Null,
                }
            }
            "north_pixels" | "to_px" => {
                if !view.hasattr("_world_to_pixel")? {
                    return Ok(Some(Value::Null));
                }
                let camera = Projection::from_view(view)?;
                let points: Vec<P3> = args(if verb == "to_px" { &arg["points"] } else { arg })?;
                let pixels = points
                    .into_iter()
                    .map(|p| camera.pixel(p.into()))
                    .collect::<PyResult<Vec<_>>>()?;
                json!(pixels)
            }
            "geo_project" => {
                json!(Projection::from_view(view)?.pixel(DVec3::from(args::<P3>(arg)?))?)
            }
            "geo_elevation" => {
                let p: P3 = args(arg)?;
                super::py::py_to_json(&view.call_method1("ground_elevation", (p[0], p[1]))?)?
            }
            "geo_nodes" => {
                let camera = Projection::from_view(view)?;
                let mut nodes = Vec::new();
                for path in view.getattr("scene")?.getattr("geo_paths")?.try_iter()? {
                    let path = path?;
                    for (i, p) in path.getattr("points")?.try_iter()?.enumerate() {
                        let p = p?;
                        if let Some(px) = camera.pixel(xyz(&view.call_method1("drape", (&p,))?)?)? {
                            nodes.push(json!([self.id(&path)?, i, xyz(&p)?.to_array(), px]));
                        }
                    }
                }
                Value::Array(nodes)
            }
            "geo_index" => {
                let path = self.object(py, args(arg)?)?;
                let paths = view.getattr("scene")?.getattr("geo_paths")?;
                if paths.contains(&path)? {
                    json!(paths.call_method1("index", (path,))?.extract::<usize>()?)
                } else {
                    Value::Null
                }
            }
            "geo_highlight" => {
                let marker: Option<(u64, usize)> = args(arg)?;
                view.setattr(
                    "_hover_geo_node",
                    marker
                        .map(|(id, i)| self.object(py, id).map(|p| (p, i)))
                        .transpose()?,
                )?;
                Value::Null
            }
            "opening_feedback" => {
                let (invalid, warn, missing, edge): (bool, bool, bool, bool) = args(arg)?;
                if let Some(tool)=&self.tool {
                    tool.bind(py).setattr("wireframe_color",if invalid {(0.85,0.16,0.16,1.)}else{(0.96,0.72,0.29,1.)})?;
                }
                if warn { view.call_method0("window")?.call_method1("notify",("warning",py.import("built_core.i18n")?.call_method1("tr",(if missing { "Select an unlocked face of a compatible host." } else if edge { "Opening extends beyond the host face." } else { "Opening overlaps another opening." },))?))?; }
                Value::Null
            }
            // The host face under the cursor for a hosted copy: any planar
            // face of an element whose class the copy's role names (walls
            // when it names none), upright, sloped or level.
            "family_wall" => {
                let (px, hosts): ((f64, f64), Vec<String>) = match arg {
                    Value::Object(o) => (args(&o["px"])?, args(&o["hosts"]).unwrap_or_default()),
                    _ => (args(arg)?, vec![]),
                };
                let fill_class = arg["class"].as_str().unwrap_or("").to_owned();
                let named = arg["detail"].as_str().map(str::to_owned);
                let hosts = if hosts.is_empty() {
                    crate::hosted_openings::DEFAULT_HOSTS.iter().map(|s| (*s).to_owned()).collect()
                } else {
                    hosts
                };
                let ray = view.call_method1("_pixel_to_ray", px)?;
                let origin = xyz(&ray.get_item(0)?)?;
                let dir = xyz(&ray.get_item(1)?)?;
                let Some(pair) = hit(view, "pick_face_placement", px)? else { return Ok(Some(Value::Null)); };
                let face = pair.get_item(0)?;
                let placement = pair.get_item(1)?;
                let owner = placement.getattr_opt("source_occurrence")?.unwrap_or_else(|| placement.clone());
                let record = owner.getattr_opt("ifc")?.filter(|r| !r.is_none());
                let class = record.and_then(|r| r.get_item("class").ok()).and_then(|v| v.extract::<String>().ok());
                let scene = view.getattr("scene")?;
                let mut selected_host = None;
                let mut interaction = None;
                if !face.is_none() && !owner.getattr_opt("locked")?.is_some_and(|v|v.is_truthy().unwrap_or(true)) {
                    if let Some(tool) = &self.tool {
                        let tool = tool.bind(py);
                        if let Some(copy) = tool.getattr_opt("_group")?.filter(|g|!g.is_none()) {
                            if let Some((assembly,choices)) = crate::live::placement_interactions(&scene,&owner,&copy,&hosts)? {
                                if choices["selected"].is_object() || choices["none"] == true || !assembly.is(&owner) {
                                    interaction = Some(choices["selected"]["uid"].as_str().unwrap_or("").to_owned());
                                    selected_host = Some(assembly);
                                }
                                tool.setattr("_interaction_choices",choices.to_string())?;
                            } else {
                                tool.setattr("_interaction_choices",py.None())?;
                            }
                        }
                    }
                }
                if face.is_none() || (selected_host.is_none() && !class.as_ref().is_some_and(|c| hosts.iter().any(|h| built_types::hosting::is_class(c,h))))
                    || owner.getattr_opt("locked")?.is_some_and(|v| v.is_truthy().unwrap_or(true)) {
                    return Ok(Some(crate::hosted_openings::aperture_at(&scene,origin,dir)?.unwrap_or(Value::Null)));
                }
                let matrix = placement.getattr_opt("xform")?.filter(|m| !m.is_none());
                let (center, normal) = local_plane(&face, matrix.as_ref())?;
                let dot = dir.dot(normal);
                if dot.abs() < 1e-8 { return Ok(Some(Value::Null)); }
                let point = origin + dir * (center-origin).dot(normal)/dot;
                // What the hosted detail cuts here decides which faces take
                // the copy: one that cuts nothing takes any planar face.
                let cut = if selected_host.is_some() {crate::live::HostedCut::Nothing} else {
                    crate::live::cut_for(&scene,named.as_deref(),&fill_class,class.as_deref().unwrap_or(""))?
                };
                if cut == crate::live::HostedCut::Nothing {
                    let m = match &matrix { Some(m) => DMat4::from_cols_array(&m.call_method0("data")?.extract()?), None => DMat4::IDENTITY };
                    let ring = face.getattr("vertices")?.try_iter()?.map(|p| Ok(m.transform_point3(xyz(&p?)?))).collect::<PyResult<Vec<_>>>()?;
                    let mut face = crate::hosted_openings::pick_face(selected_host.as_ref().unwrap_or(&owner), &ring, point, normal)?;
                    if face.is_object() {
                        face["interaction"] = json!(interaction);
                    }
                    face
                } else {
                    let mut v = crate::hosted_openings::pick(&owner,point,normal)?.unwrap_or(Value::Null);
                    if v.is_object() { v["cuts"] = json!(cut.word()); }
                    v
                }

            }
            "section_normal" | "placement_normal" => {
                let method = if verb == "placement_normal" && view.hasattr("pick_face_placement")? {
                    "pick_face_placement"
                } else {
                    "pick_face_any"
                };
                let Some(entity) = hit(view, method, args(arg)?)? else {
                    return Ok(Some(Value::Null));
                };
                let (face, placement) = if entity.is_instance_of::<PyTuple>() {
                    (entity.get_item(0)?, entity.get_item(1)?)
                } else {
                    (entity, py.None().into_bound(py))
                };
                if face.is_none() {
                    Value::Null
                } else if verb == "section_normal" {
                    json!(xyz(&face.call_method0("normal")?)?
                        .normalize_or_zero()
                        .to_array())
                } else {
                    json!(
                        local_plane(&face, placement.getattr_opt("xform")?.as_ref())?
                            .1
                            .to_array()
                    )
                }
            }
            "forward" => json!(xyz(&view.getattr("camera")?.call_method0("forward")?)?.to_array()),
            "view_size" => {
                let size = |name, default| -> PyResult<f64> {
                    Ok(view
                        .getattr_opt(name)?
                        .map(|f| f.call0()?.extract())
                        .transpose()?
                        .unwrap_or(default))
                };
                json!([size("width", 1000.)?, size("height", 700.)?])
            }
            "dimension_lock" => match view.getattr_opt("axis_lock")? {
                Some(lock) => super::py::py_to_json(&lock)?,
                None => Value::Null,
            },
            "dimension_unlock" => {
                if view
                    .getattr_opt("_shift_lock")?
                    .map(|s| s.is_truthy())
                    .transpose()?
                    .unwrap_or(false)
                {
                    view.setattr("_shift_lock", py.None())?;
                }
                Value::Null
            }
            "offset_ray" => super::py::py_to_json(
                &view.call_method1("_pixel_to_ray", args::<(f64, f64)>(arg)?)?,
            )?,
            "eraser_targets" => {
                let mut result: HashMap<&str, Vec<Value>> = HashMap::new();
                let scene = view.getattr("scene")?;
                for id in args::<Vec<u64>>(arg)? {
                    let obj = self.object(py, id)?;
                    let (key, value) = match classify(&obj)? {
                        "edge" => ("edges", json!(obj.getattr("key")?.str()?.to_string())),
                        "group" => (
                            "placements",
                            json!(obj.getattr("uid")?.extract::<String>()?),
                        ),
                        kind => {
                            let field = match kind {
                                "guide" => "guides",
                                "geopath" => "geo_paths",
                                "text_label" => "text_labels",
                                "dimension" => "dimensions",
                                _ => continue,
                            };
                            let items = scene.getattr(field)?;
                            if !items.contains(&obj)? {
                                continue;
                            }
                            (
                                field,
                                json!(items.call_method1("index", (&obj,))?.extract::<usize>()?),
                            )
                        }
                    };
                    result.entry(key).or_default().push(value);
                }
                json!(result)
            }
            "curve_pick" => {
                let obj = self.object(py, args(arg)?)?;
                let edges = view
                    .getattr("scene")?
                    .getattr("mesh")?
                    .call_method1("curve_edges", (obj,))?;
                let ids = edges
                    .try_iter()?
                    .map(|e| self.id(&e?))
                    .collect::<PyResult<Vec<_>>>()?;
                json!(ids)
            }
            _ => return Ok(None),
        }))
    }
}

pub(super) const BOX_EDGES: [[usize; 2]; 12] = [
    [0, 1],
    [1, 3],
    [3, 2],
    [2, 0],
    [4, 5],
    [5, 7],
    [7, 6],
    [6, 4],
    [0, 4],
    [1, 5],
    [2, 6],
    [3, 7],
];

#[cfg(test)]
mod cut_pick_tests {
    use super::*;

    #[test]
    fn picks_both_ends_of_the_closing_segment() {
        let path = [[0., 0., 0.], [2., 0., 0.], [2., 2., 0.], [0., 2., 0.]];
        assert_eq!(nearest_span_end(&path, 4, DVec3::new(0., 1.8, 0.)), (3, true));
        assert_eq!(nearest_span_end(&path, 4, DVec3::new(0., 0.2, 0.)), (3, false));
        assert_eq!(nearest_span_end(&path, 3, DVec3::new(0., 0.2, 0.)), (0, true));
    }
}

#[cfg(test)]
mod cap_tests {
    use super::is_cap;
    use glam::DVec3;

    fn square(at: f64, normal_along_x: bool) -> Vec<DVec3> {
        if normal_along_x {
            vec![DVec3::new(at, -0.1, -0.1), DVec3::new(at, 0.1, -0.1), DVec3::new(at, 0.1, 0.1), DVec3::new(at, -0.1, 0.1)]
        } else {
            vec![DVec3::new(0., 0.1, -0.1), DVec3::new(3., 0.1, -0.1), DVec3::new(3., 0.1, 0.1), DVec3::new(0., 0.1, 0.1)]
        }
    }

    #[test]
    fn a_point_is_inside_a_face_seen_along_its_normal() {
        // A web face (normal -X) of a column: y across, z up.
        let web = [DVec3::new(0., -0.08, 0.), DVec3::new(0., 0.08, 0.), DVec3::new(0., 0.08, 3.), DVec3::new(0., -0.08, 3.)];
        assert!(super::inside_ring(&web, -DVec3::X, DVec3::new(0., 0.03, 1.6)));
        assert!(!super::inside_ring(&web, -DVec3::X, DVec3::new(0., 0.09, 1.6)));
        assert!(!super::inside_ring(&web, -DVec3::X, DVec3::new(0., 0.0, 3.2)));
    }

    #[test]
    fn end_faces_are_section_faces_and_sides_are_not() {
        let path = [[0., 0., 0.], [3., 0., 0.]];
        assert!(is_cap(&path, &square(0., true)));
        assert!(is_cap(&path, &square(3., true)));
        assert!(!is_cap(&path, &square(0., false)));
        // A cross face in the middle of the member is no end.
        assert!(!is_cap(&path, &square(1.5, true)));
        // A mitred end still faces along the member at its end.
        let mitre = vec![DVec3::new(3., -0.1, -0.1), DVec3::new(3.2, 0.1, -0.1), DVec3::new(3.2, 0.1, 0.1), DVec3::new(3., -0.1, 0.1)];
        assert!(is_cap(&path, &mitre));
    }
}

/// A face ring's point: a vertex (its loop) or a plain point (its holes).
fn ring_point(v: &Bound<'_, PyAny>) -> PyResult<P3> {
    match v.getattr_opt("position_tuple")? {
        Some(f) => f.call0()?.extract(),
        None => Ok([v.call_method0("x")?.extract()?, v.call_method0("y")?.extract()?, v.call_method0("z")?.extract()?]),
    }
}
