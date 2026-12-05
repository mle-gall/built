//! Place a detached component with its front on a picked surface.
use super::{
    add, json_p3, scale, sub, Command, Preview, Reply, Tool, ToolEvent, ToolHost, ToolInfo, P3,
};
use glam::DVec3;
use serde_json::{json, Value as Json};
static INFO: ToolInfo = ToolInfo::basic("place_group", "Place component", "", "", true, None);
fn basis(n: Option<P3>) -> [P3; 3] {
    let Some(n) = n else {
        return [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
    };
    let n = DVec3::from(n).normalize_or_zero();
    let hint = if n.z.abs() > 0.99 { DVec3::Y } else { DVec3::Z };
    let r = hint.cross(n).try_normalize().unwrap_or(DVec3::X);
    [r.into(), (-n).into(), n.cross(r).normalize_or_zero().into()]
}
/// A hosted copy's basis on its host face: x along the face, y into it,
/// z "up" the face (the host frame's), so the copy and its opening agree
/// on a level face too. Upright faces give `basis(n)`.
fn host_basis(n: P3, up: P3) -> [P3; 3] {
    let n = DVec3::from(n).normalize_or_zero();
    let up = DVec3::from(up).normalize_or_zero();
    let r = up.cross(n).try_normalize().unwrap_or(DVec3::X);
    [r.into(), (-n).into(), up.into()]
}
fn rotate(b: [P3; 3], p: P3) -> P3 {
    add(add(scale(b[0], p[0]), scale(b[1], p[1])), scale(b[2], p[2]))
}
#[derive(serde::Deserialize)]
struct WallFace {
    uid: String,
    point: P3,
    normal: P3,
    corners: Vec<P3>,
    #[serde(default)]
    occupied: Vec<[P3; 4]>,
    /// "Up" on the face (the host frame's z): world Z on an upright face,
    /// the host's own side on a level one.
    #[serde(default)]
    up: Option<P3>,
    /// What the hosted detail cuts here: `opening`, `recess` or `none`.
    /// A detail that cuts nothing fits any planar face, inside its outline
    /// or not (a hanger under a beam, a bracket on a column).
    #[serde(default)]
    cuts: Option<String>,
    #[serde(default)]
    interaction: Option<String>,
}
impl WallFace {
    fn up(&self) -> DVec3 {
        self.up
            .map(DVec3::from)
            .and_then(|u| u.try_normalize())
            .or_else(|| crate::hosted_openings::face_up(self.normal.into()))
            .unwrap_or(DVec3::Y)
    }
}

#[derive(Default)]
pub struct PlaceGroup {
    template: Option<String>,
    anchor: P3,
    offset: P3,
    align: bool,
    normal: Option<P3>,
    segments: Vec<[P3; 2]>,
    hosted: bool,
    /// The host classes the hosted role may sit in.
    hosts: Vec<String>,
    /// The copy's plan symbol (its template's), in the copy's frame
    /// relative to the anchor like `segments`: previewed where it lands.
    symbol: Vec<[P3; 2]>,
    /// The copy's class and the hosted detail it names.
    class: String,
    detail: Option<String>,
    dimensions: Option<[f64; 2]>,
    invalid: bool,
    beyond_edge: bool,
    wall: Option<WallFace>,
    sill: f64,
    reveal: f64,
    flipped: bool,
    opening: Option<[P3; 4]>,
    /// "Up" on the host face while hosted (the copy's z).
    up: Option<P3>,
    /// A sill typed in (`sill;offset`): on a level face it wins over the
    /// cursor until another host face is picked.
    typed: Option<String>,
}
impl PlaceGroup {
    fn fit_opening(&mut self) {
        self.opening = None;
        self.invalid = true;
        self.beyond_edge = true;
        let Some(wall) = &self.wall else { return };
        let free = wall.cuts.as_deref() == Some("none");
        if (!free && wall.corners.len() != 4) || wall.corners.is_empty() || self.segments.is_empty() {
            return;
        }
        let n = DVec3::from(wall.normal);
        let up = wall.up();
        let right = up.cross(n).normalize_or_zero();
        let at = DVec3::from(wall.point);
        let mut left = f64::INFINITY;
        let mut right_bound = f64::NEG_INFINITY;
        let mut base = f64::INFINITY;
        let mut top = f64::NEG_INFINITY;
        for corner in &wall.corners {
            let p = DVec3::from(*corner);
            let u = (p - at).dot(right);
            left = left.min(u);
            right_bound = right_bound.max(u);
            base = base.min(p.dot(up));
            top = top.max(p.dot(up));
        }
        // Restrict hosting to rectangular faces until arbitrary loops support cuts.
        if !free && wall.corners.iter().any(|p| {
            let u = (DVec3::from(*p) - at).dot(right);
            let z = DVec3::from(*p).dot(up);
            (u - left).abs().min((u - right_bound).abs()) > 1e-5
                || (z - base).abs().min((z - top).abs()) > 1e-5
        }) {
            return;
        }
        let width = self
            .segments
            .iter()
            .flatten()
            .map(|p| p[0].abs())
            .fold(0., f64::max);
        let height = self
            .segments
            .iter()
            .flatten()
            .map(|p| p[2])
            .fold(0., f64::max);
        let [width, height] = self
            .dimensions
            .map(|[w, h]| [w * 0.5, h])
            .unwrap_or([width, height]);
        // On a level face (a slab's top) nothing is "below": the opening
        // follows the cursor, centred on it, and the sill is where it lands.
        let level = crate::hosted_openings::face_up(n).is_none();
        if level && self.typed.as_deref() != Some(wall.uid.as_str()) {
            self.sill = (at.dot(up) - height * 0.5 - base).max(0.);
        }
        let bottom = base + self.sill;
        self.beyond_edge = !free && (left >= -width - 1e-6
            || right_bound <= width + 1e-6
            || bottom + height >= top - 1e-6);
        self.invalid = self.beyond_edge || (!free && wall.occupied.iter().any(|loop_| {
                let mut lo = f64::INFINITY;
                let mut hi = -lo;
                let mut z = f64::INFINITY;
                let mut t = -z;
                for p in loop_ {
                    let u = (DVec3::from(*p) - at).dot(right);
                    lo = lo.min(u);
                    hi = hi.max(u);
                    z = z.min(DVec3::from(*p).dot(up));
                    t = t.max(DVec3::from(*p).dot(up));
                }
                lo <= width + 1e-6
                    && hi >= -width - 1e-6
                    && z <= bottom + height + 1e-6
                    && t >= bottom - 1e-6
            }));
        let point = at + up * (base + self.sill - at.dot(up));
        let a = point - right * width;
        let b = point + right * width;
        self.opening = Some([
            a.into(),
            b.into(),
            (b + up * height).into(),
            (a + up * height).into(),
        ]);
        self.normal = Some(if self.flipped { (-n).into() } else { n.into() });
        self.up = Some(up.into());
        self.offset = sub(
            (point - n * self.reveal).into(),
            rotate(self.basis(), self.anchor),
        );
    }
}

impl PlaceGroup {
    fn basis(&self) -> [P3; 3] {
        match (self.hosted, self.normal, self.up) {
            (true, Some(n), Some(up)) => host_basis(n, up),
            _ => basis(self.normal),
        }
    }
}

impl Tool for PlaceGroup {
    fn info(&self) -> &'static ToolInfo {
        &INFO
    }
    fn state(&self) -> Json {
        json!({"normal":self.normal,"offset":self.offset})
    }
    fn set(&mut self, k: &str, v: &Json) -> bool {
        match k {
            "load" => {
                let Ok((uid, anchor, align, lines)) = serde_json::from_value(v.clone()) else {
                    return false;
                };
                self.template = Some(uid);
                self.anchor = anchor;
                self.align = align;
                self.segments = lines;
            }
            "dimensions" => self.dimensions = serde_json::from_value(v.clone()).ok(),
            "plan_symbol" => self.symbol = serde_json::from_value(v.clone()).unwrap_or_default(),
            // The copy's hosted role: {hosts, sill (mm)}.
            "host_role" => {
                let Some(role) = crate::hosted_openings::HostRole::from_json(v) else {
                    return false;
                };
                self.hosted = true;
                self.sill = role.sill;
                self.reveal = role.offset;
                self.hosts = role.hosts;
                self.class = role.class;
                self.detail = role.detail;
            }
            "normal" => self.normal = json_p3(v),
            _ => return false,
        }
        true
    }
    fn query(&self, k: &str, v: &Json) -> Json {
        if k == "wall_values" {
            return self
                .opening
                .filter(|_| self.hosted && self.template.is_some())
                .map(|outline| {
                    json!([
                        outline[1],
                        self.sill,
                        self.reveal,
                        DVec3::from(outline[1]).distance(outline[0].into()),
                        DVec3::from(outline[2]).distance(outline[1].into()),
                        self.wall.as_ref().and_then(|w| w.cuts.clone()).unwrap_or_else(|| "opening".into())
                    ])
                })
                .unwrap_or(Json::Null);
        }
        if k == "basis" {
            json!(basis(json_p3(v)))
        } else {
            Json::Null
        }
    }
    fn event(&mut self, ev: &ToolEvent, h: &mut dyn ToolHost) -> Reply {
        if matches!(ev, ToolEvent::Deactivate | ToolEvent::Cancel) {
            self.template = None;
            self.segments.clear();
            self.typed = None;
            return Reply::redraw();
        }
        let Some(uid) = self.template.clone() else {
            return Reply::ignored();
        };
        if self.hosted {
            match ev {
                ToolEvent::Hover(p) | ToolEvent::Click(p) => {
                    self.wall = serde_json::from_value(
                        h.call("family_wall", json!({"px": p.px, "hosts": self.hosts, "class": self.class, "detail": self.detail})),
                    )
                    .ok();
                }
                ToolEvent::Key { key, .. } if key == "Tab" => self.flipped = !self.flipped,
                ToolEvent::Value(super::Value::Pair(sill, reveal))
                    if sill.is_finite() && *sill >= 0. && reveal.is_finite() =>
                {
                    self.sill = *sill;
                    self.reveal = *reveal;
                    self.typed = self.wall.as_ref().map(|w| w.uid.clone());
                }
                ToolEvent::Value(super::Value::Length(sill)) if sill.is_finite() && *sill >= 0. => {
                    self.sill = *sill;
                    self.typed = self.wall.as_ref().map(|w| w.uid.clone());
                }
                _ => return Reply::ignored(),
            }
            self.fit_opening();
            let click = matches!(ev, ToolEvent::Click(_));
            h.call(
                "opening_feedback",
                json!([self.invalid, click && self.invalid, self.wall.is_none(), self.beyond_edge]),
            );
            if click && self.opening.is_some() && !self.invalid {
                let wall = self.wall.as_ref().unwrap();
                let args = json!({"template":uid,"offset":self.offset,"basis":self.basis(),
                    "wall_host":{"uid":wall.uid,"interaction":wall.interaction,"outline":self.opening,"normal":wall.normal,"up":wall.up().to_array(),"initial_offset":self.reveal,"sill":self.sill,"offset":self.reveal,"flipped":self.flipped}});
                if h.run(&Command {
                    name: "place_group",
                    args,
                })
                .ok
                {
                    self.template = None;
                    return Reply::committed();
                }
            }
            return Reply::redraw();
        }
        let (world, drop) = match ev {
            ToolEvent::Hover(p) | ToolEvent::Click(p) => {
                if self.align {
                    self.normal = json_p3(&h.call("placement_normal", json!(p.px)));
                }
                (p.world, matches!(ev, ToolEvent::Click(_)))
            }
            ToolEvent::PasteAt(p) => (Some(*p), true),
            _ => return Reply::ignored(),
        };
        let Some(at) = world else {
            return Reply::ignored();
        };
        let b = basis(self.normal);
        self.offset = sub(at, rotate(b, self.anchor));
        if drop {
            let ok = h
                .run(&Command {
                    name: "place_group",
                    args: json!({"template":uid,"basis":b,"offset":self.offset,"point":at}),
                })
                .ok;
            if ok {
                self.template = None;
                self.segments.clear();
                return Reply::committed();
            }
        }
        Reply::redraw()
    }
    fn preview(&self) -> Preview {
        let mut p = Preview::default();
        if self.hosted && self.template.is_some() {
            let Some(outline) = self.opening else {
                return p;
            };
            for i in 0..4 {
                p.lines
                    .push(Preview::rubber(outline[i], outline[(i + 1) % 4]));
            }
            p.value = Some(super::preview::ValueAnchor {
                at: outline[1],
                label: "Along face from base ; Offset from face",
            });
        }
        if self.template.is_some() {
            let b = self.basis();
            let map = |v: P3| add(rotate(b, add(self.anchor, v)), self.offset);
            p.lines.extend(
                self.segments
                    .iter()
                    .chain(&self.symbol)
                    .map(|[a, b]| Preview::rubber(map(*a), map(*b))),
            );
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hosted_family_fits_above_wall_base_and_flips_about_the_opening() {
        let mut t = PlaceGroup {
            hosted: true,
            template: Some("type".into()),
            sill: 0.8,
            reveal: 0.1,
            segments: vec![[[-0.5, 0., 0.], [0.5, 0., 1.2]]],
            wall: Some(WallFace {
                uid: "wall".into(),
                point: [2., 0., 4.],
                normal: [0., -1., 0.],
                occupied: vec![],
                corners: vec![[0., 0., 3.], [4., 0., 3.], [4., 0., 6.], [0., 0., 6.]],
                up: None,
                cuts: None,
                interaction: None,
            }),
            ..Default::default()
        };
        t.fit_opening();
        assert_eq!(t.offset, [2., 0.1, 3.8]);
        let outline = t.opening.unwrap();
        assert_eq!(outline[0], [1.5, 0., 3.8]);
        assert_eq!(t.preview().value.unwrap().label, "Along face from base ; Offset from face");
        t.flipped = true;
        t.fit_opening();
        assert_eq!(t.normal, Some([0., 1., 0.]));
        assert_eq!(t.opening, Some(outline));
        t.sill = 2.5;
        t.fit_opening();
        assert!(t.invalid && !t.preview().lines.is_empty());
    }
    #[test]
    fn a_hosted_role_fits_a_level_face_under_the_cursor() {
        // A sleeve in a slab's top (4 × 3 m at z 0.25), "up" along the
        // slab's y side: on a level face the opening is centred on the
        // cursor (nothing is below), and the copy turns with the face.
        let face = |y: f64| WallFace {
            uid: "slab".into(),
            point: [2., y, 0.25],
            normal: [0., 0., 1.],
            occupied: vec![],
            corners: vec![[0., 0., 0.25], [4., 0., 0.25], [4., 3., 0.25], [0., 3., 0.25]],
            up: Some([0., 1., 0.]),
            cuts: None,
            interaction: None,
        };
        let mut t = PlaceGroup {
            hosted: true,
            template: Some("sleeve".into()),
            segments: vec![[[-0.1, 0., 0.], [0.1, 0., 0.2]]],
            wall: Some(face(1.5)),
            ..Default::default()
        };
        t.fit_opening();
        assert!(!t.invalid);
        let o = t.opening.unwrap();
        assert!((DVec3::from(o[0]) - DVec3::new(1.9, 1.4, 0.25)).length() < 1e-9, "{o:?}");
        assert!((DVec3::from(o[2]) - DVec3::new(2.1, 1.6, 0.25)).length() < 1e-9, "{o:?}");
        assert!((t.sill - 1.4).abs() < 1e-9);
        // The copy's z runs up the face, its y into the slab.
        let b = t.basis();
        assert_eq!(b[1], [0., 0., -1.]);
        assert_eq!(b[2], [0., 1., 0.]);
        assert!(t.preview().lines.len() >= 4, "no symbol: the outline only");
        t.wall = Some(face(2.95));
        t.fit_opening();
        assert!(t.invalid, "past the slab's far side");
    }

    #[test]
    fn the_copys_plan_symbol_is_previewed_where_it_lands() {
        // A door's arc (its own frame, relative to the anchor) goes with
        // the copy's wire, mapped the same way.
        let mut t = PlaceGroup { template: Some("door".into()), segments: vec![[[0., 0., 0.], [0.9, 0., 0.]]], ..Default::default() };
        let without = t.preview().lines.len();
        assert!(t.set("plan_symbol", &json!([[[0.06, 0., 0.], [0.06, -0.78, 0.]], [[0.06, -0.78, 0.], [0.84, 0., 0.]]])));
        assert_eq!(t.preview().lines.len(), without + 2);
    }

    struct Host(Json);
    impl ToolHost for Host {
        fn call(&mut self, verb: &str, _: Json) -> Json {
            if verb == "family_wall" { self.0.clone() } else { Json::Null }
        }
        fn run(&mut self, _: &Command) -> super::super::Answer {
            super::super::Answer { ok: true, ..Default::default() }
        }
    }

    #[test]
    fn a_typed_sill_and_offset_reach_upright_sloped_and_level_faces() {
        // `1.4;0.05` typed while hovering: the sill is measured up the face
        // from its lower edge on every face; on a level face it wins over
        // the cursor until another host is picked.
        let s = 0.5f64.sqrt();
        for (normal, up, corners) in [
            ([0., -1., 0.], None, vec![[0., 0., 0.], [4., 0., 0.], [4., 0., 3.], [0., 0., 3.]]),
            ([0., -s, s], None, vec![[0., 0., 0.], [4., 0., 0.], [4., 3., 3.], [0., 3., 3.]]),
            ([0., 0., 1.], Some([0., 1., 0.]), vec![[0., 0., 0.], [4., 0., 0.], [4., 3., 0.], [0., 3., 0.]]),
        ] {
            let point = DVec3::from(corners[0]).lerp(DVec3::from(corners[2]), 0.5).to_array();
            let pick = json!({"uid": "host", "point": point, "normal": normal, "corners": corners, "up": up});
            let mut h = Host(pick);
            let mut t = PlaceGroup {
                hosted: true,
                template: Some("copy".into()),
                segments: vec![[[-0.1, 0., 0.], [0.1, 0., 0.2]]],
                ..Default::default()
            };
            let at = super::super::Pointer { px: [0., 0.], ..Default::default() };
            t.event(&ToolEvent::Hover(at.clone()), &mut h);
            t.event(&ToolEvent::Value(super::super::Value::Pair(1.4, 0.05)), &mut h);
            t.event(&ToolEvent::Hover(at), &mut h);
            assert!((t.sill - 1.4).abs() < 1e-9, "{normal:?}: sill {}", t.sill);
            assert!((t.reveal - 0.05).abs() < 1e-9);
            let o = t.opening.expect("an outline");
            let wall = t.wall.as_ref().unwrap();
            let base = wall.corners.iter().map(|c| DVec3::from(*c).dot(wall.up())).fold(f64::INFINITY, f64::min);
            assert!((DVec3::from(o[0]).dot(wall.up()) - base - 1.4).abs() < 1e-9, "{normal:?}: {o:?}");
            assert!(!t.invalid, "{normal:?}");
        }
    }

    #[test]
    fn a_detail_that_cuts_nothing_fits_any_face_past_its_outline() {
        // A hanger under a beam's web: its outline runs past the face; a
        // detail that cuts an opening refuses it, one that cuts nothing not.
        let face = |cuts: &str| WallFace {
            uid: "beam".into(),
            point: [1., 0., 0.1],
            normal: [0., -1., 0.],
            occupied: vec![],
            corners: vec![[0., 0., 0.], [4., 0., 0.], [4., 0., 0.2], [0., 0., 0.2]],
            up: None,
            cuts: Some(cuts.into()),
            interaction: None,
        };
        let mut t = PlaceGroup {
            hosted: true,
            template: Some("hanger".into()),
            segments: vec![[[-0.05, 0., 0.], [0.05, 0., 0.4]]],
            wall: Some(face("opening")),
            ..Default::default()
        };
        t.fit_opening();
        assert!(t.invalid);
        t.wall = Some(face("none"));
        t.fit_opening();
        assert!(!t.invalid && t.opening.is_some());
    }
}
