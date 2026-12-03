// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::live::profile::{label, Profile};
use glam::{DVec2, DVec3};
use serde_json::{json, Value as Json};
const INFO: ToolInfo = ToolInfo {
    axis_source: true,
    axis_source_empty_only: true,
    magnetic_axis_deg: Some(3.),
    screen_axis_px: Some(9.),
    ..ToolInfo::basic(
        "sweep",
        "Sweep",
        "",
        "Draw a profiled member along a path.",
        true,
        Some("Length"),
    )
};
const ATTACH: [(&str, [f64; 2]); 9] = [
    ("centre", [0.5, 0.5]),
    ("bottom", [0.5, 0.]),
    ("bottom_left", [0., 0.]),
    ("left", [0., 0.5]),
    ("top_left", [0., 1.]),
    ("top", [0.5, 1.]),
    ("top_right", [1., 1.]),
    ("right", [1., 0.5]),
    ("bottom_right", [1., 0.]),
];
struct PathEdit {
    row: Json,
    frame: glam::DMat4,
    points: Vec<P3>,
    grip: Option<usize>,
}
impl PathEdit {
    fn from_row(row: Json) -> Option<Self> {
        let m: [f64; 16] = serde_json::from_value(row["parent_frame"].clone()).ok()?;
        let frame = glam::DMat4::from_cols_array(&m);
        let resolved = row.get("resolved_points");
        let local: Vec<P3> =
            serde_json::from_value(resolved.unwrap_or(&row["path"]["points"]).clone()).ok()?;
        let display_frame = if resolved.is_some() {
            glam::DMat4::from_cols_array(&serde_json::from_value(row["owner_frame"].clone()).ok()?)
        } else {
            frame
        };
        Some(Self {
            row,
            frame,
            points: local
                .iter()
                .map(|p| display_frame.transform_point3((*p).into()).to_array())
                .collect(),
            grip: None,
        })
    }
    fn click(&mut self, p: &Pointer, host: &mut dyn ToolHost) -> Reply {
        if let Some(i) = self.grip {
            let Some(end) = p.world else {
                return Reply::ignored();
            };
            let mut row = self.row.clone();
            let pos = self.frame.inverse().transform_point3(end.into());
            if row["path"]["depth"].is_number() {
                // An extrusion: its far end sets the thickness, its near
                // end moves it (unless a host holds it).
                let (a, b) = (DVec3::from(self.points[0]), DVec3::from(self.points[1]));
                let Some(dir) = (b - a).try_normalize() else {
                    return Reply::ignored();
                };
                if i == 1 {
                    let depth = (DVec3::from(end) - a).dot(dir) * 1000.;
                    if depth < 1. {
                        return Reply::ignored();
                    }
                    row["path"]["depth"] = json!(depth);
                } else if row["path"]["points"][0].is_array() {
                    row["path"]["points"][0] = json!(pos);
                    if row["path"]["points"][1].is_array() {
                        let reach = self.frame.inverse().transform_vector3(b - a);
                        row["path"]["points"][1] = json!((pos + reach).to_array());
                    }
                } else {
                    return Reply::ignored();
                }
            } else if row["path"]["ends"].is_array() && row["path"]["ends"][i].is_object() {
                let Some(dir) =
                    (DVec3::from(self.points[1 - i]) - DVec3::from(self.points[i])).try_normalize()
                else {
                    return Reply::ignored();
                };
                let distance = (DVec3::from(end) - DVec3::from(self.points[i])).dot(dir) * 1000.;
                let anchor = &mut row["path"]["ends"][i];
                anchor["offset"] = json!(anchor["offset"].as_f64().unwrap_or(0.) + distance);
            } else {
                row["path"]["points"][i] = json!(pos);
                if row["path"]["ends"].is_array() {
                    row["path"]["ends"][i] = json!(pos);
                }
            }
            if host
                .run(&Command {
                    name: "live_set",
                    args: json!({"row":row}),
                })
                .ok
            {
                self.points[i] = end;
                self.row = row;
                self.grip = None;
                return Reply::committed();
            }
        } else {
            let pixels: Vec<Option<[f64; 2]>> =
                serde_json::from_value(host.call("to_px", json!({"points":self.points})))
                    .unwrap_or_default();
            self.grip = pixels
                .iter()
                .enumerate()
                .filter_map(|(i, v)| {
                    let d = DVec2::from((*v)?).distance(p.px.into());
                    (d < 12.).then_some((i, d))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i);
        }
        Reply::redraw()
    }
}
pub struct SweepTool {
    edit: Option<PathEdit>,
    start_anchor: Option<Json>,
    start: Option<P3>,
    hover: Option<P3>,
    profile: Profile,
    attachment: usize,
    inset: bool,
    chosen: Option<Json>,
    rotation: f64,
    mirror: bool,
    /// An extrusion preset's thickness in millimetres: the pointer then
    /// draws the outline, or picks the face or the host that gives it.
    depth: Option<f64>,
    picked_outline: bool,
    /// The preset's edge profile and its sized-from expressions.
    edge: Json,
    fit: Json,
    /// What the pointer is over (`sweep_target`): a host member, a face.
    target: Json,
    /// The plane of the outline being drawn (its normal).
    normal: Option<P3>,
    /// The Library item whose type the profile is (HEA › 200): its row with
    /// the type table, for ↑↓, L and to embed with the first member.
    type_item: Option<Json>,
    /// The preset's `direction` is `vertical` (a Column): after the first
    /// point the path keeps to the vertical, a click gives the top and a
    /// typed length the height; each base makes its own member.
    vertical: bool,
    /// Which faces of a run of walls an extrusion follows (Tab): 0 inner,
    /// 1 outer, 2 centre, 3 over.
    face_mode: usize,
    /// Members picked with Shift for an extrusion over them (a deck over
    /// beams, boards over joists): their placements.
    over: Vec<String>,
}
impl Default for SweepTool {
    fn default() -> Self {
        Self {
            edit: None,
            start_anchor: None,
            start: None,
            hover: None,
            profile: Profile { type_ref: None,
                catalogue: None,
                sketch: None,
                drawing: None,
                library: "basic/i".into(),
                params: Default::default(),
                family: String::new(),
            },
            attachment: 0,
            inset: false,
            chosen: None,
            rotation: 0.,
            mirror: false,
            depth: None,
            picked_outline: false,
            edge: Json::Null,
            fit: Json::Null,
            target: Json::Null,
            normal: None,
            type_item: None,
            vertical: false,
            face_mode: 0,
            over: Vec::new(),
        }
    }
}
/// The faces of a run an extrusion may follow, in Tab order: within it,
/// under its outer faces, to its centres, or over it (at its top).
const FACES: [&str; 4] = ["inner", "outer", "centre", "over"];
/// The point of the vertical through `a` nearest the ray from `o` along
/// `d`; None when the ray runs along the vertical.
fn vertical_from_ray(a: DVec3, o: DVec3, d: DVec3) -> Option<DVec3> {
    let d = d.try_normalize()?;
    let b = DVec3::Z.dot(d);
    let denom = 1. - b * b;
    if denom < 1e-9 {
        return None;
    }
    let w = a - o;
    let t = (b * d.dot(w) - DVec3::Z.dot(w)) / denom;
    Some(a + DVec3::Z * t)
}
/// The section frame the generator gives a path direction (live/sweep.rs).
fn section_frame(dir: DVec3) -> (DVec3, DVec3) {
    let across = DVec3::Z.cross(dir).try_normalize().unwrap_or(DVec3::X);
    (across, dir.cross(across))
}
fn vec3(v: &Json) -> Option<DVec3> {
    json_p3(v).map(DVec3::from)
}
impl SweepTool {
    /// The base of every member this tool makes: the preset and the section.
    fn spec(&self, path: Json) -> Json {
        let mut spec = json!({
            "preset":self.preset(),"preset_definition":self.chosen,"preset_uid":self.chosen.as_ref().map(|p|&p["uid"]),"profile":self.profile,"path":path,
            "rotation":self.rotation,"mirror":self.mirror,"attachment":self.attachment_name()
        });
        if self.edge.is_object() {
            spec["edge"] = self.edge.clone();
        }
        if let (Some(item), Some(r)) = (&self.type_item, &self.profile.type_ref) {
            if item["uid"] == r.item.as_str() {
                spec["type_item"] = item.clone();
            }
        }
        spec
    }
    fn run_specs(&self, specs: Vec<Json>, host: &mut dyn ToolHost) -> bool {
        !specs.is_empty()
            && host
                .run(&Command {
                    name: "create_sweeps",
                    args: if self.walls() { json!({"sweeps":specs,"wall_junctions":true}) } else { json!({"sweeps":specs}) },
                })
                .ok
    }
    /// The way an extrusion goes from a plane seen from `normal`: into it
    /// (a slab below the outline), or out of it once flipped (F).
    /// What is drawn is a wall: the armed preset's class says so (any
    /// section), or with no preset the Wall profile.
    fn walls(&self) -> bool {
        let class = self.chosen.as_ref().and_then(|p| p["record"]["class"].as_str());
        self.depth.is_none() && crate::live::kind::wall_class(class, &self.profile.library)
    }
    fn extrude_dir(&self, normal: DVec3) -> DVec3 {
        if self.mirror { normal } else { -normal }
    }
    fn rectangular(&self) -> bool {
        self.profile.drawing.is_none() && self.profile.outline(24).is_ok_and(|o| o.family == "rectangle")
    }
    /// An extrusion from two opposite corners on a plane.
    fn rectangle_spec(&self, a: DVec3, c: DVec3, normal: DVec3) -> Option<Json> {
        let dir = self.extrude_dir(normal);
        let (across, up) = section_frame(dir);
        let (dx, dy) = ((c - a).dot(across), (c - a).dot(up));
        if dx.abs() < 1e-3 || dy.abs() < 1e-3 {
            return None;
        }
        let mut spec = self.spec(json!({"points":[a.to_array()],"depth":self.depth?,"dir":dir.to_array()}));
        spec["profile"] = json!({"library":self.profile.library,"params":{"width":dx.abs()*1000.,"height":dy.abs()*1000.}});
        spec["attachment"] = json!(match (dx >= 0., dy >= 0.) {
            (true, true) => "bottom_left",
            (false, true) => "bottom_right",
            (true, false) => "top_left",
            (false, false) => "top_right",
        });
        spec["rotation"] = json!(0.);
        spec["mirror"] = json!(false);
        Some(spec)
    }
    /// An extrusion of a face's outline, holes included, from where it is.
    fn face_spec(&self, face: &Json) -> Option<Json> {
        let rings: Vec<Vec<P3>> = serde_json::from_value(face["rings"].clone()).ok()?;
        let normal = vec3(&face["normal"])?;
        let dir = self.extrude_dir(normal);
        let (across, up) = section_frame(dir);
        let origin = DVec3::from(*rings.first()?.first()?);
        let mut curves = Vec::new();
        for ring in &rings {
            let xy = |p: &P3| { let v = DVec3::from(*p) - origin; [v.dot(across) * 1000., v.dot(up) * 1000.] };
            for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                curves.push(json!({"id":curves.len()+1,"kind":"line","a":xy(a),"b":xy(b)}));
            }
        }
        let name = format!("{} outline", self.title());
        let mut spec = self.spec(json!({"points":[origin.to_array()],"depth":self.depth?,"dir":dir.to_array()}));
        spec["profile"] = json!({"drawing":{"name":name,"use":"profile","curves":curves,"next_id":curves.len()+1,"origin":[0.,0.]}});
        spec["attachment"] = json!("origin");
        spec["rotation"] = json!(0.);
        spec["mirror"] = json!(false);
        // A loose face becomes the element (as Push/Pull's does): it would
        // stay behind as a stray face on the slab.
        if face["loose"] == true && face["key"].as_str().is_some_and(|k| !k.is_empty()) {
            spec["consume"] = json!({"face": face["key"]});
        }
        Some(spec)
    }
    /// The preset's profile as it is, extruded at a point.
    fn point_spec(&self, at: DVec3, normal: DVec3) -> Option<Json> {
        let dir = self.extrude_dir(normal);
        let mut spec = self.spec(json!({"points":[at.to_array()],"depth":self.depth?,"dir":dir.to_array()}));
        // Under a point the mirror key means the side, not the section.
        spec["mirror"] = json!(false);
        Some(spec)
    }
    /// A member sized from `host` (`sweep_target`): an extrusion under its
    /// lower end (a pad), else a run along its axis under its section (a
    /// strip). The relation is kept: `fit` and the anchored path.
    fn host_spec(&self, host: &Json) -> Option<Json> {
        let points: Vec<P3> = serde_json::from_value(host["points"].clone()).ok()?;
        let (hx, hy, centre) = (vec3(&host["x"])?, vec3(&host["y"])?, vec3(&host["centre"])?);
        let row = host["row"].as_str()?;
        // The host's axis, in its Repeat copy when it is one (audit M16).
        let axis = |at: &str| {
            let of = json!({"sweep": row, "at": at});
            match host["copy"].as_object() {
                Some(c) => json!({"repeat": c["repeat"], "copy": c["copy"], "part": c["part"], "of": of}),
                None => of,
            }
        };
        let mut values = self.fit["values"].clone();
        let turn = |across: DVec3, up: DVec3| hx.dot(up).atan2(hx.dot(across)).to_degrees();
        let mut spec;
        if let Some(depth) = self.depth {
            let (first, last) = (DVec3::from(*points.first()?), DVec3::from(*points.last()?));
            let at = if first.z <= last.z { "start" } else { "end" };
            let dir = self.extrude_dir(DVec3::Z);
            let (across, up) = section_frame(dir);
            let anchor = json!({"to":axis(at)});
            spec = self.spec(json!({"ends":[anchor, anchor],"depth":depth,"dir":dir.to_array()}));
            spec["attachment"] = json!("centre");
            spec["rotation"] = json!(turn(across, up));
            spec["shift"] = json!([centre.dot(across) * 1000., centre.dot(up) * 1000.]);
            spec["fit"] = json!({"host":axis(at),"values":values});
        } else {
            let dir = (DVec3::from(*points.get(1)?) - DVec3::from(points[0])).try_normalize()?;
            let (across, up) = section_frame(dir);
            let height = host["dims"]["height"].as_f64()?;
            let width = host["dims"]["width"].as_f64()?;
            // Under the section: its centre, down half its height.
            let under = centre - hy * (height / 2000.);
            let shift = [under.dot(across) * 1000., under.dot(up) * 1000.];
            // Resting on one of the nine points with a square section, the
            // shift follows the host's size as well.
            if let (Some(uv), true) = (serde_json::from_value::<[f64; 2]>(host["attach"].clone()).ok(), host["rotation"].as_f64() == Some(0.)) {
                let mx = if host["mirror"] == true { -1. } else { 1. };
                for (field, k, dim, now) in [("shift.x", (0.5 - uv[0]) * mx, "width", shift[0]), ("shift.y", -uv[1], "height", shift[1])] {
                    let size = if dim == "width" { width } else { height };
                    if k != 0. && (k * size - now).abs() < 1e-6 && values.is_object() {
                        values[field] = json!(format!("host.{dim} * {k}"));
                    }
                }
            }
            let resolved = self.fitted(host);
            let reach = resolved["profile.params.width"].as_f64().map_or(0., |w| ((w - width) / 2.).max(0.));
            let path = if points.len() == 2 {
                json!({"ends":[{"to":axis("start"),"offset":-reach,"extend":true},{"to":axis("end"),"offset":-reach,"extend":true}]})
            } else {
                json!({"points":points})
            };
            spec = self.spec(path);
            spec["attachment"] = json!("top");
            spec["rotation"] = json!(turn(across, up));
            spec["mirror"] = json!(false);
            spec["shift"] = json!(shift);
            spec["fit"] = json!({"host":axis("start"),"values":values});
        }
        Some(spec)
    }
    /// The preset's fitted fields for this host, as numbers.
    fn fitted(&self, host: &Json) -> Json {
        let dims: std::collections::BTreeMap<String, f64> = serde_json::from_value(host["dims"].clone()).unwrap_or_default();
        crate::live::fit::resolve(&self.fit["values"], &json!(dims))
    }
    /// Ghost lines of what a click would make: an extrusion's two outlines
    /// and their risers, or a run's section along its host.
    fn ghost(&self, spec: &Json, out: &mut Preview) {
        let host = &self.target["host"];
        if spec["path"]["along"].is_object() && spec["path"]["depth"].is_null() {
            // A strip along a run: its centre line and its two sides.
            let pts: Vec<P3> = serde_json::from_value(spec["path"]["points"].clone()).unwrap_or_default();
            let width = self.fitted(host)["profile.params.width"].as_f64()
                .or_else(|| self.profile.params.get("width").copied()).unwrap_or(500.) / 1000.;
            let closed = spec["path"]["closed"] == true;
            let n = pts.len();
            let segs = if closed { n } else { n.saturating_sub(1) };
            for i in 0..segs {
                let (a, b) = (DVec3::from(pts[i]), DVec3::from(pts[(i + 1) % n]));
                let Some(d) = (b - a).try_normalize() else { continue };
                let side = DVec3::Z.cross(d) * (width / 2.);
                out.lines.push(Preview::rubber(a.to_array(), b.to_array()));
                for s in [side, -side] {
                    out.lines.push(Preview::rubber((a + s).to_array(), (b + s).to_array()));
                }
            }
            return;
        }
        let fitted = if spec["fit"].is_object() { self.fitted(host) } else { Json::Null };
        let mut profile = spec["profile"].clone();
        for (field, n) in fitted.as_object().into_iter().flatten() {
            if let Some(name) = field.strip_prefix("profile.params.") {
                profile["params"][name] = n.clone();
            }
        }
        let Ok(profile) = serde_json::from_value::<Profile>(profile) else { return };
        let Ok(outline) = profile.outline(24) else { return };
        let host_points: Vec<P3> = serde_json::from_value(host["points"].clone()).unwrap_or_default();
        let depth = spec["path"]["depth"].as_f64();
        // The run: from the first outline to the second.
        let (start, run) = if let (Some(depth), Some(dir)) = (depth, vec3(&spec["path"]["dir"])) {
            let start = json_p3(&spec["path"]["points"][0]).map(DVec3::from).or_else(|| {
                let (first, last) = (DVec3::from(*host_points.first()?), DVec3::from(*host_points.last()?));
                Some(if first.z <= last.z { first } else { last })
            });
            let Some(start) = start else { return };
            (start, dir * depth / 1000.)
        } else if host_points.len() == 2 {
            let (a, b) = (DVec3::from(host_points[0]), DVec3::from(host_points[1]));
            let Some(dir) = (b - a).try_normalize() else { return };
            let reach = -spec["path"]["ends"][0]["offset"].as_f64().unwrap_or(0.) / 1000.;
            (a - dir * reach, b - a + dir * (2. * reach))
        } else {
            return;
        };
        let Some(dir) = run.try_normalize() else { return };
        let (across, up) = section_frame(dir);
        let mut origin = outline.attachment(spec["attachment"].as_str().unwrap_or("centre")).unwrap_or_default();
        if spec["attachment"] == "origin" {
            origin = outline.named.get("origin").copied().unwrap_or(origin);
        }
        let turn = DVec2::from_angle(spec["rotation"].as_f64().unwrap_or(0.).to_radians());
        let mut shift = serde_json::from_value::<[f64; 2]>(spec["shift"].clone()).unwrap_or_default();
        for (i, key) in ["shift.x", "shift.y"].into_iter().enumerate() {
            if let Some(n) = fitted[key].as_f64() {
                shift[i] = n;
            }
        }
        for ring in &outline.rings {
            let pts: Vec<DVec3> = ring.iter().map(|n| {
                let p = turn.rotate((n.p - origin) / 1000.) + DVec2::from(shift) / 1000.;
                start + across * p.x + up * p.y
            }).collect();
            let sharp = pts.len() <= 16;
            for i in 0..pts.len() {
                let k = (i + 1) % pts.len();
                out.lines.push(Preview::rubber(pts[i].to_array(), pts[k].to_array()));
                out.lines.push(Preview::rubber((pts[i] + run).to_array(), (pts[k] + run).to_array()));
                if sharp {
                    out.lines.push(Preview::rubber(pts[i].to_array(), (pts[i] + run).to_array()));
                }
            }
        }
    }
    /// The run of walls under the pointer (a wall of it, or the room it
    /// rings), when one applies to the armed preset: a closed ring for an
    /// extrusion (a slab within its walls), two walls or more for a member
    /// sized from its host (a strip footing under the whole run). Err: the
    /// preset is already placed along that run.
    fn along(&self) -> Option<Result<&Json, &'static str>> {
        let run = &self.target["run"];
        if !run.is_object() || self.start.is_some() || self.edit.is_some() {
            return None;
        }
        let n = run["members"].as_array().map_or(0, Vec::len);
        let applies = match (self.depth.is_some(), self.fit.is_object()) {
            (true, false) => run["picked"] == true || run["closed"] == true && n >= 3,
            (false, true) => n >= 2,
            _ => false,
        };
        if !applies {
            return None;
        }
        let uid = self.chosen.as_ref().map(|c| &c["uid"]);
        if uid.is_some_and(|u| run["taken"].as_array().is_some_and(|t| t.contains(u))) {
            return Some(Err(match run["noun"].as_str() {
                Some("walls") | None => "already along these walls",
                Some("beams") => "already along these beams",
                _ => "already along these members",
            }));
        }
        Some(Ok(run))
    }
    fn along_spec(&self, run: &Json) -> Option<Json> {
        // A row uid, or already a reference (a member of a Repeat's copy).
        let members: Vec<Json> = run["members"].as_array()?.iter().map(|m| if m.is_string() { json!({"sweep": m, "at": "start"}) } else { m.clone() }).collect();
        if self.depth.is_some() {
            let face = if run["picked"] == true { "over" } else { FACES[self.face_mode % FACES.len()] };
            let corners: Vec<P3> = serde_json::from_value(run["faces"][face].clone()).ok()?;
            if corners.len() < 3 {
                return None;
            }
            // Over the members it lies on them, its thickness upwards.
            let dir = if face == "over" { DVec3::Z } else { self.extrude_dir(DVec3::Z) };
            let (across, up) = section_frame(dir);
            let origin = DVec3::from(corners[0]);
            let xy = |p: &P3| { let v = DVec3::from(*p) - origin; [v.dot(across) * 1000., v.dot(up) * 1000.] };
            let curves: Vec<Json> = (0..corners.len())
                .map(|i| json!({"id": i + 1, "kind": "line", "a": xy(&corners[i]), "b": xy(&corners[(i + 1) % corners.len()])}))
                .collect();
            let closed = run["closed"] == true || face != "over";
            let mut spec = self.spec(json!({"points": [corners[0]], "depth": self.depth?, "dir": dir.to_array(),
                                            "along": {"members": members, "face": face, "closed": closed}}));
            spec["profile"] = json!({"drawing": {"name": format!("{} outline", self.title()), "use": "profile", "curves": curves, "next_id": corners.len() + 1, "origin": [0., 0.]}});
            spec["attachment"] = json!("origin");
            spec["rotation"] = json!(0.);
            spec["mirror"] = json!(false);
            return Some(spec);
        }
        // Under the run's centre lines, at their base: one element, mitred.
        let corners: Vec<P3> = serde_json::from_value(run["faces"]["centre"].clone()).ok()?;
        let closed = run["closed"] == true;
        let mut spec = self.spec(json!({"points": corners, "closed": closed,
                                        "along": {"members": members, "face": "centre", "closed": closed}}));
        spec["attachment"] = json!("top");
        spec["rotation"] = json!(0.);
        spec["mirror"] = json!(false);
        spec["fit"] = json!({"host": members[0], "values": self.fit["values"]});
        Some(spec)
    }
    /// What a click would make, here and now, in the extrusion and
    /// sized-from modes (None: the path mode's own points).
    fn pending(&self) -> Option<Json> {
        if self.picked_outline && self.depth.is_some() {
            return self.point_spec(self.hover?.into(), vec3(&self.target["face"]["normal"]).unwrap_or(DVec3::Z));
        }
        match self.along() {
            Some(Ok(run)) => return self.along_spec(run),
            Some(Err(_)) => return None,
            None => {}
        }
        let host = &self.target["host"];
        if self.fit.is_object() && host.is_object() && self.start.is_none() {
            return self.host_spec(host);
        }
        self.depth?;
        let hover = DVec3::from(self.hover?);
        if let Some(a) = self.start {
            return self.rectangle_spec(a.into(), hover, self.normal.map_or(DVec3::Z, DVec3::from));
        }
        let face = &self.target["face"];
        if !self.fit.is_object() && face.is_object() && face["live"] != true {
            return self.face_spec(face);
        }
        if self.rectangular() && !self.fit.is_object() {
            return None;
        }
        self.point_spec(hover, DVec3::Z)
    }
}
impl SweepTool {
    /// An extrusion over the floor of a ring of walls: that ring.
    fn room(&mut self, at: Option<P3>, host: &mut dyn ToolHost) {
        if self.depth.is_none() || self.fit.is_object() || self.target["run"].is_object() {
            return;
        }
        if self.target["face"].is_object() && self.target["face"]["live"] != true {
            return; // a drawn face: its outline
        }
        if let Some(at) = at {
            let room = host.call("sweep_room", json!({"at": at}));
            if room.is_object() {
                if !self.target.is_object() {
                    self.target = json!({});
                }
                self.target["run"] = room;
            }
        }
    }
    /// The member under the pointer an extrusion may lie over: a linear
    /// member (not a wall, not an extrusion), its placement.
    fn overable(&self) -> Option<String> {
        let h = &self.target["host"];
        let class = h["class"].as_str().filter(|c| !c.is_empty());
        if !h.is_object() || h["extruded"] == true || crate::live::kind::wall_class(class, "") {
            return None;
        }
        h["placement"].as_str().map(str::to_owned)
    }
    /// The members an extrusion goes over: those picked with Shift and the
    /// one under the pointer (a ring of members under the pointer with
    /// nothing picked keeps its own Tab faces).
    fn over_run(&mut self, host: &mut dyn ToolHost) {
        if self.depth.is_none() || self.fit.is_object() {
            return;
        }
        let ring = self.target["run"]["closed"] == true && self.target["run"]["members"].as_array().is_some_and(|m| m.len() >= 3);
        if self.over.is_empty() && ring {
            return;
        }
        let mut owners = self.over.clone();
        if let Some(m) = self.overable() {
            if !owners.contains(&m) {
                owners.push(m);
            }
        }
        if owners.is_empty() {
            return;
        }
        let mut run = host.call("sweep_over", json!({"placements": owners}));
        if run.is_object() {
            run["picked"] = json!(true);
            if !self.target.is_object() {
                self.target = json!({});
            }
            self.target["run"] = run;
        }
    }
    /// The armed preset gives no profile of its own: it acts on the profile
    /// in hand (a Column preset on HEA 200).
    fn preset_keeps_profile(&self) -> bool {
        self.chosen.as_ref().is_some_and(|p| p["values"]["profile"].is_null())
    }
    /// Where the pointer puts the top of an upright member: on the vertical
    /// through the first point, at the height of what it snapped to (an
    /// end, a midpoint, an edge), else where the pointer's ray passes
    /// closest to that vertical (the view's axis lock does the same for ↑).
    fn upright(&self, p: &Pointer, host: &mut dyn ToolHost) -> Option<P3> {
        let (Some(a), true) = (self.start, self.vertical) else { return p.world };
        let snapped = p.snap.as_ref().filter(|s| matches!(s.kind.as_str(), "endpoint" | "midpoint" | "on_edge" | "intersection" | "center" | "guide"));
        if let Some(s) = snapped {
            return Some([a[0], a[1], s.point[2]]);
        }
        let ray: Option<[P3; 2]> = serde_json::from_value(host.call("sweep_ray", json!(p.px))).ok();
        if let Some([o, d]) = ray {
            if let Some(top) = vertical_from_ray(a.into(), o.into(), d.into()) {
                return Some(top.to_array());
            }
        }
        p.world.map(|w| [a[0], a[1], w[2]])
    }
    fn attachment_name(&self) -> &str {
        ATTACH
            .get(self.attachment)
            .map(|a| a.0)
            .or_else(|| {
                self.extra_attachments()
                    .nth(self.attachment.saturating_sub(9))
            })
            .unwrap_or("centre")
    }
    fn extra_attachments(&self) -> impl Iterator<Item = &str> {
        self.profile.drawing.iter().flat_map(|d| {
            std::iter::once("origin").chain(
                d["points"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p["name"].as_str()),
            )
        })
    }
    /// The profile the chip names: a drawing by its name, a size by its
    /// label, a size the preset re-dimensions by its own width and height.
    fn profile_name(&self) -> std::borrow::Cow<'_, str> {
        if self.profile.drawing.is_none() {
            if let (Some(w), Some(h)) = (self.profile.params.get("width"), self.profile.params.get("height")) {
                return format!("{w:.0} × {h:.0}").into();
            }
        }
        self.profile
            .drawing
            .as_ref()
            .and_then(|d| d["name"].as_str())
            .filter(|n| !n.is_empty())
            .or_else(|| self.profile.name())
            .unwrap_or(if self.profile.drawing.is_some() { "Drawn profile" } else { "Sweep" })
            .into()
    }
    /// *preset · profile · attachment · rotation*; a profile size picked
    /// from the Library is its own preset, so its name shows once.
    fn chip(&self) -> String {
        let named = if let Some(r) = &self.profile.type_ref {
            let ty = format!("{} {}", r.item_name, r.shown(&self.profile.params));
            match self.preset() { Some(p) => format!("{p} · {ty}"), None => ty }
        } else {
            let profile = self.profile_name();
            match self.preset() {
                Some(preset) if preset != profile => format!("{preset} · {profile}"),
                _ => profile.into_owned(),
            }
        };
        let upright = if self.vertical { " · upright" } else { "" };
        format!("{named}{upright} · {} · {}°{}", self.attachment_name(), self.rotation, if self.mirror { " · ↔" } else { "" })
    }
    /// The armed preset's name; None when no preset is armed (the profile
    /// is then its own name, as a type is).
    fn preset(&self) -> Option<&str> {
        self.chosen.as_ref().and_then(|p| p["name"].as_str()).filter(|n| !n.is_empty())
    }
    /// What names the element: the preset, else the profile.
    fn title(&self) -> std::borrow::Cow<'_, str> {
        self.preset().map_or_else(|| self.profile_name(), Into::into)
    }
    fn run_paths(&self, paths: Vec<Json>, host: &mut dyn ToolHost) -> bool {
        let specs = paths
            .into_iter()
            .map(|mut path| {
                // What the path consumes (loose lines it was drawn on).
                let consume = path.as_object_mut().and_then(|o| o.remove("consume"));
                let mut spec = self.spec(path);
                if let Some(c) = consume {
                    spec["consume"] = c;
                }
                spec
            })
            .collect();
        self.run_specs(specs, host)
    }
    fn commit(
        &self,
        paths: Vec<Vec<P3>>,
        anchors: Option<[Option<Json>; 2]>,
        host: &mut dyn ToolHost,
    ) -> bool {
        if paths.is_empty() {
            return false;
        }
        let paths = paths
            .iter()
            .map(|points| {
                let mut path = json!({"points":points});
                if let Some(ends) = &anchors {
                    if points.len() == 2 {
                        let dir = DVec3::from(points[1]) - DVec3::from(points[0]);
                        let ends = std::array::from_fn::<_, 2, _>(|i| {
                            if let Some(hit) = &ends[i] {
                                if json_p3(&hit["normal"])
                                    .is_some_and(|n| DVec3::from(n).dot(dir).abs() > 1e-9)
                                {
                                    return json!({"to":hit["to"],"extend":true});
                                }
                            }
                            json!(points[i])
                        });
                        if ends.iter().any(Json::is_object) {
                            path["ends"] = json!(ends);
                        }
                    }
                }
                path
            })
            .collect();
        self.run_paths(paths, host)
    }
}
impl Tool for SweepTool {
    fn info(&self) -> &'static ToolInfo {
        &INFO
    }
    fn busy(&self) -> bool {
        self.start.is_some() || self.edit.is_some()
    }
    fn state(&self) -> Json {
        let inset = if self.inset && self.edit.is_none() {
            self.profile.outline(24).ok().map(|outline| {
                let centre = DVec2::new(outline.width, outline.height) * 0.5;
                let scale = 48. / outline.width.max(outline.height);
                outline
                    .rings
                    .iter()
                    .map(|ring| {
                        ring.iter()
                            .map(|node| {
                                let mut p = (node.p - centre) * scale;
                                if self.mirror {
                                    p.x = -p.x;
                                }
                                let p = DVec2::from_angle(self.rotation.to_radians()).rotate(p);
                                [p.x, -p.y]
                            })
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>()
            })
        } else {
            None
        };
        let extruding = self.depth.is_some();
        // The start is the tool's own while an outline is drawn: the
        // inference must not pull the opposite corner onto an axis from it.
        let length = match self.depth {
            Some(depth) => Some(depth / 1000.),
            None => self.start.zip(self.hover).map(|(a, b)| DVec3::from(a).distance(b.into())),
        };
        let chip = if extruding || (self.fit.is_object() && self.target["host"].is_object()) {
            let walls = self.target["run"]["members"].as_array().map_or(0, Vec::len);
            // The run's members by their kind: walls, beams, members.
            let noun = self.target["run"]["noun"].as_str().unwrap_or("walls");
            let what = if self.picked_outline {
                self.profile_name().into_owned()
            } else if let Some(Err(why)) = self.along() {
                why.to_owned()
            } else if self.along().is_some() && self.depth.is_some() && self.target["run"]["picked"] == true {
                let one = noun.strip_suffix('s').unwrap_or(noun);
                if walls == 1 { format!("over this {one} · Shift adds") } else { format!("over {walls} {noun} · Shift adds") }
            } else if self.along().is_some() && self.depth.is_some() {
                match FACES[self.face_mode % FACES.len()] {
                    "inner" => format!("within the {noun} · Tab"),
                    "outer" => format!("under the {noun} · Tab"),
                    "over" => format!("over the {noun} · Tab"),
                    _ => format!("to the {noun}' centres · Tab"),
                }
            } else if self.along().is_some() {
                format!("along {walls} {noun}")
            } else if self.target["host"].is_object() && self.fit.is_object() && self.start.is_none() {
                "sized from the member".to_owned()
            } else if self.start.is_some() {
                match self.pending() {
                    Some(spec) => format!("{:.0} × {:.0} mm", spec["profile"]["params"]["width"].as_f64().unwrap_or(0.), spec["profile"]["params"]["height"].as_f64().unwrap_or(0.)),
                    None => "opposite corner".to_owned(),
                }
            } else if !self.fit.is_object() && self.target["face"].is_object() && self.target["face"]["live"] != true {
                "from this face".to_owned()
            } else if self.rectangular() && !self.fit.is_object() {
                "first corner, or a face".to_owned()
            } else if self.rectangular() {
                // A free pad: its catalogue size.
                let o = self.profile.outline(24).ok();
                o.map_or_else(|| self.profile_name().into_owned(), |o| format!("{:.0} × {:.0} mm", o.width, o.height))
            } else {
                self.profile_name().into_owned()
            };
            let edge = match self.edge["shape"].as_str() {
                Some("chamfer") => " · chamfered edge",
                Some("round") => " · rounded edge",
                Some("step") => " · stepped edge",
                Some("downstand") => " · edge beam",
                _ => "",
            };
            format!("{} · {}{}{}", self.title(), what, edge, if self.mirror && extruding { " · above" } else { "" })
        } else {
            self.chip()
        };
        json!({"section_inset":inset,"length":length,"start_point":if extruding { None } else { self.start },"corner_point":if extruding { self.start } else { None },"hover_point":self.hover,"profile":self.profile.library,"chip":chip,"attachment":self.attachment_name(),"rotation":self.rotation,"mirror":self.mirror,
            "caption":if extruding && self.start.is_some() { "Width;height" } else if extruding { "Thickness" } else if self.vertical { "Height" } else { "Length" },"vertical":self.vertical,
            "on_profile":if self.preset_keeps_profile() { self.chosen.as_ref().map(|p| p["name"].clone()) } else { None },"depth":self.depth,
            "type":self.profile.type_ref.as_ref().map(|r| json!({"item":r.item,"id":r.id,"item_name":r.item_name,"label":r.shown(&self.profile.params),"custom":r.custom(&self.profile.params),"steps":self.type_item.is_some()})),"extruding":extruding,"sized":self.fit.is_object() && self.edit.is_none(),"target":if self.target["host"].is_object() && self.fit.is_object() { "host" } else if self.target["face"].is_object() { "face" } else { "" }})
    }
    fn set(&mut self, key: &str, value: &Json) -> bool {
        // Choosing an outline in the extrusion picker keeps the thickness,
        // edge treatment and record supplied by its preset.
        if let Some(field) = key.strip_prefix("picker:") {
            if !matches!(field, "dimensions" | "type" | "profile" | "sketch") { return false; }
            let extrusion = self.depth.map(|depth| (depth, self.edge.clone(), self.chosen.clone()));
            if !self.set(field, value) { return false; }
            if let Some((depth, edge, preset)) = extrusion {
                self.depth = Some(depth);
                self.edge = edge;
                self.chosen = preset;
                self.fit = Json::Null;
                self.picked_outline = true;
                self.start = None;
                self.over.clear();
            }
            return true;
        }
        match key {
            "preset" => {
                let fields = &value["values"];
                if value["primitive"] != "sweep" {
                    return false;
                }
                // A preset with no profile acts on the profile in hand.
                if !fields["profile"].is_null() {
                    let Ok(profile) = serde_json::from_value::<Profile>(fields["profile"].clone())
                    else {
                        return false;
                    };
                    if profile.outline(24).is_err() {
                        return false;
                    }
                    self.profile = profile;
                    self.type_item = None;
                }
                self.vertical = fields["direction"] == "vertical";
                self.edit = None;
                self.rotation = fields["rotation"].as_f64().unwrap_or(0.);
                self.mirror = fields["mirror"] == true;
                let index = ATTACH
                    .iter()
                    .map(|a| a.0)
                    .chain(self.extra_attachments())
                    .position(|s| fields["attachment"] == s)
                    .unwrap_or(0);
                if !fields["profile"].is_null() || fields["attachment"].is_string() {
                    self.attachment = index;
                }
                self.chosen = Some(value.clone());
                self.over.clear();
                self.picked_outline = false;
                self.depth = fields["depth"].as_f64().filter(|d| *d > 0.);
                self.edge = if fields["edge"].is_object() { fields["edge"].clone() } else { Json::Null };
                self.fit = if fields["fit"]["values"].is_object() { fields["fit"].clone() } else { Json::Null };
                self.start = None;
                self.normal = None;
                self.target = Json::Null;
            }
            // A type of a Library item (HEA › 200): the profile is the type's,
            // the item rides along to step through and to embed.
            "type" => {
                let (item, id) = (&value["item"], value["id"].as_str().unwrap_or(""));
                let mut profile = Profile::default();
                if crate::live::types::apply_json(&mut profile, item, id, false).is_err() || profile.outline(24).is_err() {
                    return false;
                }
                self.profile = profile;
                self.type_item = Some(item.clone());
                self.edit = None;
                // A preset that keeps the profile in hand stays armed: a
                // Column takes HEA 200 as its section. Upright stays: it is
                // the tool's mode, not the profile's.
                if !self.preset_keeps_profile() {
                    self.chosen = None;
                }
                (self.depth, self.edge, self.fit) = (None, Json::Null, Json::Null);
                self.start = None;
                self.normal = None;
                self.target = Json::Null;
            }
            "type_step" => {
                let (Some(item), Some(r)) = (&self.type_item, &self.profile.type_ref) else { return false };
                let Some(next) = crate::live::types::step(item, &r.id, value.as_i64().unwrap_or(1)) else { return false };
                let mut profile = self.profile.clone();
                if crate::live::types::apply_json(&mut profile, item, &next, false).is_err() || profile.outline(24).is_err() {
                    return false;
                }
                self.profile = profile;
            }
            "depth" => {
                let Some(depth) = value.as_f64().filter(|d| *d > 0.) else { return false };
                if self.depth.is_none() {
                    return false;
                }
                self.depth = Some(depth);
            }
            "target" => self.target = value.clone(),
            "edit" => {
                self.edit = PathEdit::from_row(value.clone());
                return self.edit.is_some();
            }
            "sketch" => {
                let profile = Profile { type_ref: None,
                    catalogue: None,
                    library: String::new(),
                    sketch: value["uid"].as_str().map(str::to_owned),
                    drawing: Some(value.clone()),
                    params: Default::default(),
                    family: String::new(),
                };
                if profile.outline(24).is_err() {
                    return false;
                }
                self.edit = None;
                self.chosen = None;
                self.type_item = None;
                (self.depth, self.edge, self.fit) = (None, Json::Null, Json::Null);
                self.profile = profile;
                let name = match value["attach"].as_str().unwrap_or("centre") {
                    "middle_left" => "left",
                    "middle_right" => "right",
                    "bottom_centre" => "bottom",
                    "top_centre" => "top",
                    n => n,
                };
                let index = ATTACH
                    .iter()
                    .map(|a| a.0)
                    .chain(self.extra_attachments())
                    .position(|n| n == name)
                    .unwrap_or(0);
                self.attachment = index;
            }
            "dimensions" => {
                let Ok(profile) = serde_json::from_value::<Profile>(value.clone()) else { return false };
                if profile.outline(24).is_err() { return false; }
                self.edit = None;
                self.chosen = None;
                self.type_item = None;
                self.attachment = if profile.library == "basic/wall" { 2 } else { 0 };
                self.profile = profile;
            }
            "profile" => {
                self.edit = None;
                let Some(k) = value.as_str().filter(|k| label(k).is_some()) else {
                    return false;
                };
                self.chosen = None;
                self.type_item = None;
                (self.depth, self.edge, self.fit) = (None, Json::Null, Json::Null);
                self.profile = Profile { type_ref: None,
                    catalogue: None,
                    library: k.into(),
                    sketch: None,
                    drawing: None,
                    params: Default::default(),
                    family: String::new(),
                };
                self.attachment = if k == "basic/wall" { 2 } else { 0 };
            }
            // Back to the plain Sweep on the same profile (leave a Column).
            "plain" => {
                if !self.preset_keeps_profile() {
                    return false;
                }
                self.chosen = None;
                self.vertical = false;
                self.start = None;
            }
            // Upright: a placement mode for any profile and preset (posts,
            // piles, hangers): the base, then the height. Off: two points;
            // a preset that only made it upright (a Column on the profile in
            // hand) is left with it.
            "upright" => {
                let on = value == &json!(true);
                if self.depth.is_some() || self.fit.is_object() || self.edit.is_some() || on == self.vertical {
                    return false;
                }
                if !on && self.preset_keeps_profile() && self.chosen.as_ref().is_some_and(|p| p["values"]["direction"] == "vertical") {
                    self.chosen = None;
                }
                self.vertical = on;
                self.start = None;
            }
            "hover_point" => self.hover = json_p3(value),
            "start_point" | "corner_point" => self.start = json_p3(value),
            _ => return false,
        }
        true
    }
    fn event(&mut self, ev: &ToolEvent, host: &mut dyn ToolHost) -> Reply {
        match ev {
            ToolEvent::Cancel | ToolEvent::Deactivate => {
                self.start = None;
                self.start_anchor = None;
                self.hover = None;
                self.edit = None;
                self.normal = None;
                self.target = Json::Null;
                self.over.clear();
            }
            ToolEvent::DoubleClick(_) => {
                self.start = None;
                self.start_anchor = None;
            }
            ToolEvent::Activate => {
                let p = host.call("sweep_default", Json::Null);
                if !p.is_null() {
                    self.set("preset", &p);
                }
            }
            ToolEvent::Hover(p) => {
                self.hover = self.upright(p, host);
                self.inset = false;
                let aware = self.depth.is_some() || self.fit.is_object();
                if aware && self.edit.is_none() && self.start.is_none() {
                    self.target = host.call("sweep_target", json!({"px":p.px}));
                    self.room(p.world, host);
                    self.over_run(host);
                }
                if self.edit.is_none() && self.hover.is_some() && self.depth.is_none() {
                    let pre = self.preview();
                    let section: Vec<_> = pre
                        .lines
                        .iter()
                        .take(
                            pre.lines
                                .len()
                                .saturating_sub(usize::from(self.start.is_some())),
                        )
                        .map(|line| line.a)
                        .collect();
                    if let Ok(pixels) = serde_json::from_value::<Vec<Option<[f64; 2]>>>(
                        host.call("to_px", json!({"points":section})),
                    ) {
                        let mut lo = DVec2::splat(f64::INFINITY);
                        let mut hi = -lo;
                        for p in pixels.into_iter().flatten() {
                            lo = lo.min(p.into());
                            hi = hi.max(p.into());
                        }
                        self.inset = (hi - lo).min_element() < 22.;
                    }
                }
            }
            ToolEvent::Click(p) => {
                if let Some(edit) = self.edit.as_mut() {
                    return edit.click(p, host);
                }
                if self.depth.is_some() || self.fit.is_object() {
                    if self.start.is_none() {
                        self.target = host.call("sweep_target", json!({"px":p.px}));
                        self.room(p.world, host);
                        // Shift on a member picks it for a plate over several.
                        if p.mods.shift && self.depth.is_some() && !self.picked_outline && !self.fit.is_object() {
                            if let Some(m) = self.overable() {
                                match self.over.iter().position(|o| *o == m) {
                                    Some(i) => { self.over.remove(i); }
                                    None => self.over.push(m),
                                }
                                self.over_run(host);
                                return Reply::redraw();
                            }
                        }
                        self.over_run(host);
                        // Alt keeps a plain point: the face only gives its plane.
                        if p.mods.alt && self.target["face"].is_object() {
                            self.target["face"]["live"] = json!(true);
                            self.target["host"] = Json::Null;
                            self.target["run"] = Json::Null;
                        }
                    }
                    self.hover = p.world.or(self.hover);
                    let walled = self.along().is_some() && !p.mods.alt;
                    if walled && self.pending().is_none() {
                        // Already placed along these walls: nothing to add.
                        return Reply::redraw();
                    }
                    let hosted = walled || (self.fit.is_object() && self.target["host"].is_object());
                    let from_face = self.depth.is_some() && !self.fit.is_object() && self.target["face"].is_object() && self.target["face"]["live"] != true;
                    let drawn = self.depth.is_some() && !self.picked_outline && self.rectangular() && !self.fit.is_object();
                    if self.start.is_some() || hosted || from_face || (self.depth.is_some() && !drawn) {
                        if let Some(spec) = self.pending() {
                            if self.run_specs(vec![spec], host) {
                                self.start = None;
                                self.normal = None;
                                self.target = Json::Null;
                                self.over.clear();
                                return Reply::committed();
                            }
                        }
                        return Reply::redraw();
                    }
                    if self.depth.is_some() {
                        let Some(at) = p.world else { return Reply::ignored() };
                        self.start = Some(at);
                        self.normal = json_p3(&self.target["face"]["normal"]);
                        return Reply::redraw();
                    }
                }
                if p.mods.alt && self.start.is_none() {
                    let sketch = host.call("sweep_face_profile", json!(p.px));
                    if self.set("sketch", &sketch) {
                        return Reply::redraw();
                    }
                }
                if let (true, Some(a)) = (self.vertical, self.start) {
                    // The top of an upright member: the click's height on
                    // the vertical through the base.
                    let Some(top) = self.upright(p, host) else { return Reply::ignored() };
                    if (top[2] - a[2]).abs() > 1e-6 && self.commit(vec![vec![a, top]], Some([self.start_anchor.clone(), None]), host) {
                        self.start = None;
                        self.start_anchor = None;
                        return Reply::committed();
                    }
                    return Reply::redraw();
                }
                if let Some(mut end) = p.world {
                    let plate = self.chosen.as_ref().is_some_and(|c| c["record"]["class"] == "IfcPlate");
                    let anchor = if p.mods.alt {
                        None
                    } else {
                        let hit = host.call("sweep_face_ref", json!({"px":p.px,"at":end,"plate":plate && self.start.is_none()}));
                        (!hit.is_null()).then_some(hit)
                    };
                    if let Some(snap) = anchor.as_ref().and_then(|h| json_p3(&h["snap"])) {
                        end = snap;
                    }
                    if let Some(a) = self.start {
                        if a != end
                            && self.commit(
                                vec![vec![a, end]],
                                Some([self.start_anchor.clone(), anchor.clone()]),
                                host,
                            )
                        {
                            self.start = Some(end);
                            self.start_anchor = anchor;
                            return Reply::committed();
                        }
                    } else {
                        self.start = Some(end);
                        self.start_anchor = anchor;
                        if self.vertical {
                            // The pointer keeps to the vertical (the blue
                            // axis, as ↑ would): no key needed for a column.
                            host.call("sweep_axis_lock", json!("z"));
                        }
                    }
                }
            }
            // An extrusion: a typed length is its thickness, a typed pair
            // the outline's two sides from the first corner.
            ToolEvent::Value(Value::Length(n)) if self.depth.is_some() => {
                if *n <= 0. {
                    return Reply::ignored();
                }
                self.depth = Some(*n * 1000.);
            }
            ToolEvent::Value(Value::Pair(w, h)) if self.depth.is_some() => {
                let (Some(a), Some(b)) = (self.start, self.hover) else { return Reply::ignored() };
                let normal = self.normal.map_or(DVec3::Z, DVec3::from);
                let (across, up) = section_frame(self.extrude_dir(normal));
                let v = DVec3::from(b) - DVec3::from(a);
                let sign = |x: f64| if x < 0. { -1. } else { 1. };
                let c = DVec3::from(a) + across * (sign(v.dot(across)) * w.abs()) + up * (sign(v.dot(up)) * h.abs());
                if let Some(spec) = self.rectangle_spec(a.into(), c, normal) {
                    if self.run_specs(vec![spec], host) {
                        self.start = None;
                        self.normal = None;
                        return Reply::committed();
                    }
                }
            }
            ToolEvent::Value(Value::Length(n)) if self.vertical && self.start.is_some() => {
                // An upright member's height, up from its base.
                let a = self.start.unwrap_or_default();
                let top = [a[0], a[1], a[2] + *n];
                if *n != 0. && self.commit(vec![vec![a, top]], Some([self.start_anchor.clone(), None]), host) {
                    self.start = None;
                    self.start_anchor = None;
                    return Reply::committed();
                }
            }
            ToolEvent::Value(Value::Length(n)) => {
                // A plate started on a face: its thickness goes along the
                // face's normal, wherever the pointer is.
                let plate = self.chosen.as_ref().is_some_and(|p| p["record"]["class"] == "IfcPlate");
                let normal = self.start_anchor.as_ref().and_then(|h| json_p3(&h["normal"])).map(DVec3::from).and_then(|n| n.try_normalize());
                if let (Some(a), Some(n_dir), true) = (self.start, normal, plate) {
                    let end = (DVec3::from(a) + n_dir * *n).to_array();
                    if *n != 0. && self.commit(vec![vec![a, end]], Some([self.start_anchor.clone(), None]), host) {
                        self.start = None;
                        self.start_anchor = None;
                        return Reply::committed();
                    }
                }
                if let (Some(a), Some(b)) = (self.start, self.hover) {
                    // An axis locked after the last pointer move (↑ then a
                    // typed length): the length goes along the lock, not the
                    // stale hover (a column drawn as a beam lying on the
                    // ground, read back as a Beam).
                    let towards = DVec3::from(b) - DVec3::from(a);
                    let locked = match host.call("view_axis_lock", Json::Null).as_str() {
                        Some("x") => Some(DVec3::X),
                        Some("y") => Some(DVec3::Y),
                        Some("z") => Some(DVec3::Z),
                        _ => None,
                    };
                    let dir = match locked {
                        Some(axis) => Some(if towards.dot(axis) < -1e-9 { -axis } else { axis }),
                        None => towards.try_normalize(),
                    };
                    if let Some(dir) = dir {
                        let end = (DVec3::from(a) + dir * *n).to_array();
                        if *n != 0.
                            && self.commit(
                                vec![vec![a, end]],
                                Some([self.start_anchor.clone(), None]),
                                host,
                            )
                        {
                            self.start = Some(end);
                            self.start_anchor = None;
                            return Reply::committed();
                        }
                    }
                }
            }
            ToolEvent::Key { key, .. } => match key.to_lowercase().as_str() {
                // Along a ring of walls: the faces it follows; else the
                // section's point on the path.
                "tab" if self.depth.is_some() && matches!(self.along(), Some(Ok(_))) => self.face_mode = (self.face_mode + 1) % FACES.len(),
                "tab" => {
                    self.attachment = (self.attachment + 1) % (9 + self.extra_attachments().count())
                }
                "r" => self.rotation = (self.rotation + 90.) % 360.,
                "f" => self.mirror = !self.mirror,
                // L: the current item's types at the chip; L again (or with no
                // typed profile) the presets and other items.
                "l" => {
                    if self.type_item.is_some() && host.call("sweep_types", self.state()) == json!(true) {
                        return Reply::redraw();
                    }
                    host.call("sweep_picker", Json::Null);
                }
                // ↑↓ before the first point: the next or previous type.
                "arrowup" | "arrowdown" | "up" | "down" if self.start.is_none() && self.edit.is_none() && self.type_item.is_some() => {
                    let delta = if key.to_lowercase().ends_with("up") { -1 } else { 1 };
                    if !self.set("type_step", &json!(delta)) {
                        return Reply::ignored();
                    }
                }
                // Draw the profile now: the Sketch workspace, then back here
                // with it in the chip (sketch_workspace.rs, `sketch:sweep`).
                "d" if self.start.is_none() && self.edit.is_none() => {
                    host.call("sweep_draw", Json::Null);
                }
                "enter" | "return" => {
                    if let Ok(paths) = serde_json::from_value(host.call("sweep_edges", Json::Null))
                    {
                        if self.run_paths(paths, host) {
                            return Reply::committed();
                        }
                    }
                }
                _ => return Reply::ignored(),
            },
            _ => return Reply::ignored(),
        }
        Reply::redraw()
    }
    fn preview(&self) -> Preview {
        let mut out = Preview::default();
        if let Some(edit) = &self.edit {
            let mut points = edit.points.clone();
            if let (Some(i), Some(p)) = (edit.grip, self.hover) {
                points[i] = p;
            }
            for pair in points.windows(2) {
                out.lines.push(Preview::rubber(pair[0], pair[1]));
            }
            let size = points
                .windows(2)
                .map(|p| DVec3::from(p[0]).distance(p[1].into()))
                .fold(f64::INFINITY, f64::min)
                * 0.018;
            for p in &points {
                for axis in [DVec3::X, DVec3::Y, DVec3::Z] {
                    let d = axis * size;
                    out.lines.push(Preview::rubber(
                        (DVec3::from(*p) - d).to_array(),
                        (DVec3::from(*p) + d).to_array(),
                    ));
                }
            }
            return out;
        }
        if self.depth.is_some() || (self.fit.is_object() && self.target["host"].is_object() && self.start.is_none()) {
            if let Some(spec) = self.pending() {
                self.ghost(&spec, &mut out);
            }
            if self.depth.is_some() || !out.lines.is_empty() {
                if let Some(b) = self.hover {
                    out.value = Some(preview::ValueAnchor { at: b, label: if self.depth.is_some() { "Thickness" } else { "Sweep" } });
                }
                return out;
            }
        }
        let Some(b) = self.hover else { return out };
        let dir = self
            .start
            .and_then(|a| (DVec3::from(b) - DVec3::from(a)).try_normalize())
            .unwrap_or(DVec3::X);
        let x = DVec3::Z.cross(dir).try_normalize().unwrap_or(DVec3::X);
        if let Ok(outline) = self.profile.outline(24) {
            let origin = outline
                .attachment(self.attachment_name())
                .unwrap_or_default();
            for ring in outline.rings {
                let pts: Vec<_> = ring
                    .iter()
                    .map(|n| {
                        let mut p = (n.p - origin) / 1000.;
                        if self.mirror {
                            p.x = -p.x
                        }
                        let p = DVec2::from_angle((self.rotation as f64).to_radians()).rotate(p);
                        (DVec3::from(b) + x * p.x + dir.cross(x) * p.y).to_array()
                    })
                    .collect();
                for i in 0..pts.len() {
                    out.lines
                        .push(Preview::rubber(pts[i], pts[(i + 1) % pts.len()]))
                }
            }
        }
        if let Some(a) = self.start {
            out.lines.push(Preview::rubber(a, b));
        }
        out.value = Some(preview::ValueAnchor {
            at: b,
            label: label(&self.profile.library).unwrap_or("Sweep"),
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Host {
        made: Vec<Json>,
        ray: Option<[P3; 2]>,
    }
    impl ToolHost for Host {
        fn run(&mut self, cmd: &Command) -> Answer {
            if cmd.name == "create_sweeps" {
                self.made.extend(cmd.args["sweeps"].as_array().cloned().unwrap_or_default());
            }
            Answer { ok: true, ..Default::default() }
        }
        fn call(&mut self, verb: &str, _args: Json) -> Json {
            match verb {
                "sweep_ray" => self.ray.map_or(Json::Null, |r| json!(r)),
                _ => Json::Null,
            }
        }
    }
    fn at(p: P3) -> Pointer {
        Pointer { world: Some(p), ..Default::default() }
    }
    fn column() -> Json {
        json!({"uid": "5c01a0000000c01a", "name": "Column", "primitive": "sweep",
               "values": {"direction": "vertical", "attachment": "centre"}, "record": {"class": "IfcColumn"}})
    }
    fn path(spec: &Json) -> Vec<P3> {
        serde_json::from_value(spec["path"]["points"].clone()).unwrap()
    }

    #[test]
    fn picking_an_extrusion_outline_keeps_its_thickness() {
        let mut tool = SweepTool::default();
        assert!(tool.set("preset", &json!({"primitive":"sweep", "name":"Plate", "values":{"depth":35}})));
        assert!(tool.set("picker:profile", &json!("basic/round")));
        let mut host = Host::default();
        tool.event(&ToolEvent::Click(at([1., 2., 0.])), &mut host);
        assert_eq!(host.made[0]["path"]["depth"], 35.);
        assert_eq!(host.made[0]["profile"]["library"], "basic/round");
    }

    #[test]
    fn a_column_preset_starts_upright_on_the_profile_in_hand() {
        // Steel template's Column (fix/presets-1129): no ↑ needed. Click the
        // base, type the height or click the top; each base its own member.
        let mut t = SweepTool::default();
        assert!(t.set("profile", &json!("basic/tube")));
        assert!(t.set("preset", &column()));
        assert_eq!(t.profile.library, "basic/tube", "the profile in hand stays");
        assert!(t.chip().starts_with("Column · "), "{}", t.chip());
        assert_eq!(t.state()["caption"], "Height");
        let mut h = Host::default();
        t.event(&ToolEvent::Click(at([1., 2., 0.])), &mut h);
        // The pointer anywhere: a typed length is the height, upwards.
        t.event(&ToolEvent::Hover(at([5., 9., 0.])), &mut h);
        t.event(&ToolEvent::Value(Value::Length(3.)), &mut h);
        assert_eq!(path(&h.made[0]), vec![[1., 2., 0.], [1., 2., 3.]]);
        assert!(t.start.is_none(), "a column does not chain into the next");
        // The top by the pointer: where its ray passes the base's vertical.
        h.ray = Some([[14., 0., 10.], [-10., 0., -7.]]);
        t.event(&ToolEvent::Click(at([4., 0., 0.])), &mut h);
        t.event(&ToolEvent::Hover(at([2., 0., 0.])), &mut h);
        assert_eq!(t.hover.map(|p| [p[0], p[1]]), Some([4., 0.]));
        t.event(&ToolEvent::Click(at([2., 0., 0.])), &mut h);
        let top = path(&h.made[1]);
        assert_eq!(top.len(), 2);
        assert!((top[1][2] - 3.).abs() < 1e-9 && top[1][0] == 4. && top[1][1] == 0., "{top:?}");
        // A snapped end gives its height.
        h.ray = None;
        t.event(&ToolEvent::Click(at([8., 0., 0.])), &mut h);
        let snapped = Pointer { world: Some([9., 1., 2.5]), snap: Some(Snap { point: [9., 1., 2.5], kind: "endpoint".into() }), ..Default::default() };
        t.event(&ToolEvent::Click(snapped), &mut h);
        assert_eq!(path(&h.made[2]), vec![[8., 0., 0.], [8., 0., 2.5]]);
        // Upright is the tool's mode: another profile keeps it; Two points
        // (upright off) leaves it, and with it the Column that only made it.
        assert!(t.set("profile", &json!("basic/i")));
        assert!(t.vertical);
        assert!(t.set("upright", &json!(false)));
        assert!(!t.vertical);
    }

    #[test]
    fn upright_is_a_mode_of_any_profile_and_preset_without_a_column_preset() {
        let mut t = SweepTool::default();
        assert!(t.set("profile", &json!("basic/tube")));
        assert!(!t.set("upright", &json!(false)), "already two points");
        assert!(t.set("upright", &json!(true)));
        assert_eq!(t.state()["caption"], "Height");
        assert!(t.chip().contains(" · upright · "), "{}", t.chip());
        let mut h = Host::default();
        t.event(&ToolEvent::Click(at([1., 2., 0.])), &mut h);
        t.event(&ToolEvent::Hover(at([5., 9., 0.])), &mut h);
        // Downwards as well: a pile or a hanger.
        t.event(&ToolEvent::Value(Value::Length(-2.)), &mut h);
        let made = path(&h.made[0]);
        assert_eq!((made[0], [made[1][0], made[1][1]]), ([1., 2., 0.], [1., 2.]));
        assert!(t.start.is_none(), "each base its own member");
        // A preset that names a direction decides it; one that does not
        // (a beam preset) draws two points.
        assert!(t.set("preset", &json!({"uid": "aa00000000000001", "name": "Beam", "primitive": "sweep",
                                        "values": {"profile": {"library": "basic/i"}}})));
        assert!(!t.vertical);
        assert!(t.set("upright", &json!(true)), "and any preset can be drawn upright");
        // Extrusions have their own placement.
        assert!(t.set("preset", &json!({"uid": "aa00000000000002", "name": "Slab", "primitive": "sweep",
                                        "values": {"profile": {"library": "basic/flat"}, "depth": 200}})));
        assert!(!t.set("upright", &json!(true)));
    }

    #[test]
    fn with_no_preset_the_chip_names_the_profile_only() {
        let t = SweepTool::default();
        assert!(t.chip().starts_with("I section · centre"), "{}", t.chip());
        assert!(!t.chip().contains("Member"), "{}", t.chip());
        let mut wall = SweepTool::default();
        assert!(wall.set("profile", &json!("basic/wall")));
        assert!(!wall.chip().starts_with("Wall · Wall"), "{}", wall.chip());
        assert!(wall.spec(json!({"points": []}))["preset"].is_null(), "no invented preset name on the row");
    }
}

#[cfg(test)]
mod plain_tests {
    use super::*;

    #[test]
    fn plain_leaves_a_preset_on_the_profile_in_hand() {
        let mut t = SweepTool::default();
        assert!(t.set("profile", &json!("basic/tube")));
        assert!(!t.set("plain", &json!(true)), "nothing to leave");
        assert!(t.set("preset", &json!({"uid": "5c01a0000000c01a", "name": "Column", "primitive": "sweep",
                                        "values": {"direction": "vertical"}, "record": {"class": "IfcColumn"}})));
        assert_eq!(t.state()["on_profile"], "Column");
        assert!(t.set("plain", &json!(true)));
        assert!(!t.vertical && t.chosen.is_none());
        assert_eq!(t.profile.library, "basic/tube");
        assert!(t.state()["on_profile"].is_null());
    }
}

#[cfg(test)]
mod lock_tests {
    use super::*;

    struct Locked(Vec<Json>);
    impl ToolHost for Locked {
        fn run(&mut self, cmd: &Command) -> Answer {
            self.0.extend(cmd.args["sweeps"].as_array().cloned().unwrap_or_default());
            Answer { ok: true, ..Default::default() }
        }
        fn call(&mut self, verb: &str, _args: Json) -> Json {
            if verb == "view_axis_lock" { json!("z") } else { Json::Null }
        }
    }

    #[test]
    fn a_length_typed_after_a_lock_follows_the_locked_axis() {
        // The garage beat: base clicked, pointer moved on the ground, ↑,
        // then 2400 typed. The hover predates the lock: the member went
        // along the ground and read as a Beam.
        let mut t = SweepTool::default();
        let mut h = Locked(Vec::new());
        t.event(&ToolEvent::Click(Pointer { world: Some([0., 0., 0.]), ..Default::default() }), &mut h);
        t.event(&ToolEvent::Hover(Pointer { world: Some([3., 4., 0.]), ..Default::default() }), &mut h);
        t.event(&ToolEvent::Value(Value::Length(2.4)), &mut h);
        let pts: Vec<P3> = serde_json::from_value(h.0[0]["path"]["points"].clone()).unwrap();
        assert_eq!(pts, vec![[0., 0., 0.], [0., 0., 2.4]]);
    }
}
