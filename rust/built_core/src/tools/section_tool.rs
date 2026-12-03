//! Place a clipping plane facing the camera, with inferred, arrow or Shift orientation.
use super::{
    add, dot, json_p3,
    plane::{plane_axes, Axes},
    scale, sub, Command, Preview, Reply, Tool, ToolEvent, ToolHost, ToolInfo, P3,
};
use serde_json::{json, Value as Json};
static INFO: ToolInfo = ToolInfo::basic(
    "section",
    "Section Plane",
    "",
    "Place a plane that cuts the model open to show its inside.",
    true,
    None,
);
const UP: P3 = [0., 0., 1.];
/// The stretch-plane mode (docs/components.md, the stretch-plane tool): the
/// section plane's gesture on a parametric copy. Click a face of the copy:
/// the plane takes the copy's axis nearest the face and starts on it; move
/// the cursor (the plane slides along that axis) and click, or type its
/// distance in from the face. What lies between the plane and that face
/// moves; Tab moves the other side, S makes it symmetric.
#[derive(Clone, Debug, serde::Deserialize)]
struct Stretch {
    placement: String,
    /// The copy's axes in world space (x, y, z) and its box corners.
    axes: [P3; 3],
    corners: Vec<P3>,
    #[serde(default)]
    flip: bool,
    #[serde(default)]
    both: bool,
    /// The picked face: the copy's axis out of it and a point on it.
    #[serde(skip)]
    picked: Option<(P3, P3)>,
}
impl Stretch {
    /// The copy's axis nearest a picked face normal, signed like it.
    fn snap(&self, n: P3) -> P3 {
        let (i, d) = (0..3)
            .map(|i| (i, dot(self.axes[i], n)))
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
            .unwrap_or((2, 1.));
        if d < 0. { scale(self.axes[i], -1.) } else { self.axes[i] }
    }
    /// The side that moves: out of the picked face, or the other with Tab.
    fn moving(&self, axis: P3) -> P3 {
        if self.flip { scale(axis, -1.) } else { axis }
    }
    /// Where the plane is for a cursor point: on the picked face's axis.
    fn slide(&self, cursor: P3) -> Option<P3> {
        let (axis, at) = self.picked?;
        Some(add(at, scale(axis, dot(sub(cursor, at), axis))))
    }
}
pub struct Section {
    hover: Option<P3>,
    normal: P3,
    eye: Option<P3>,
    axis: Option<usize>,
    hold: Option<P3>,
    axes: Axes,
    stretch: Option<Stretch>,
}
impl Default for Section {
    fn default() -> Self {
        Self {
            hover: None,
            normal: UP,
            eye: None,
            axis: None,
            hold: None,
            axes: Axes::world(),
            stretch: None,
        }
    }
}
impl Section {
    fn facing(&self, n: P3) -> P3 {
        if self
            .eye
            .zip(self.hover)
            .is_some_and(|(e, p)| dot(n, sub(e, p)) < 0.)
        {
            scale(n, -1.)
        } else {
            n
        }
    }
    fn current(&self) -> P3 {
        self.hold.unwrap_or_else(|| {
            self.axis
                .map(|i| self.facing(self.axes.axis(i).into()))
                .unwrap_or(self.normal)
        })
    }
}
impl Tool for Section {
    fn info(&self) -> &'static ToolInfo {
        &INFO
    }
    fn state(&self) -> Json {
        json!({"hover_point":self.hover,"normal":self.normal,"current":self.current(),"axis":self.axis.map(|i|["x","y","z"][i]),
            "stretch":self.stretch.as_ref().map(|s| json!({"placement":s.placement,"flip":s.flip,"both":s.both}))})
    }
    fn set(&mut self, k: &str, v: &Json) -> bool {
        if k == "stretch" {
            self.stretch = serde_json::from_value(v.clone()).ok();
            return true;
        }
        if k == "normal" {
            if let Some(n) = json_p3(v) {
                self.normal = n;
                return true;
            }
        }
        false
    }
    fn event(&mut self, ev: &ToolEvent, h: &mut dyn ToolHost) -> Reply {
        if self.stretch.is_some() {
            return self.stretch_event(ev, h);
        }
        match ev {
            ToolEvent::Activate => {
                self.hover = None;
                self.hold = None;
                self.axis = None;
            }
            ToolEvent::Deactivate => self.hover = None,
            ToolEvent::Frame { axes, .. } => {
                self.axes = Axes {
                    o: axes[0].into(),
                    x: axes[1].into(),
                    y: axes[2].into(),
                    z: axes[3].into(),
                };
            }
            ToolEvent::Hover(p) => {
                self.hover = p.world;
                self.eye = h.eye();
                if p.mods.shift {
                    if self.hold.is_none() {
                        self.hold = Some(self.current());
                    }
                } else {
                    self.hold = None;
                    if self.axis.is_none() {
                        self.normal = json_p3(&h.call("section_normal", json!(p.px)))
                            .unwrap_or_else(|| self.facing(UP));
                    }
                }
            }
            ToolEvent::Key { key, .. } => {
                self.eye = h.eye();
                self.axis = match key.as_str() {
                    "ArrowRight" => Some(0),
                    "ArrowLeft" => Some(1),
                    "ArrowUp" => Some(2),
                    "ArrowDown" => None,
                    _ => return Reply::ignored(),
                };
            }
            ToolEvent::Click(p) => {
                self.eye = h.eye();
                if let Some(point) = p.world {
                    let answer = h.run(&Command {
                        name: "place_section_plane",
                        args: json!({"point":point,"normal":self.current()}),
                    });
                    if answer.ok {
                        return Reply::committed();
                    }
                }
            }
            _ => return Reply::ignored(),
        }
        Reply::redraw()
    }
    fn preview(&self) -> Preview {
        if let Some(st) = &self.stretch {
            return Self::stretch_preview(st, self.hover, self.normal);
        }
        let mut p = Preview::default();
        let Some(c) = self.hover else { return p };
        let n = self.current();
        let (u, v) = plane_axes(n.into(), &self.axes);
        let u = scale(u.into(), 1.2);
        let v = scale(v.into(), 1.2);
        let q = [
            sub(sub(c, u), v),
            sub(add(c, u), v),
            add(add(c, u), v),
            add(sub(c, u), v),
        ];
        for i in 0..4 {
            p.lines.push(Preview::rubber(q[i], q[(i + 1) % 4]));
        }
        p.lines.push(Preview::rubber(c, add(c, scale(n, 0.6))));
        p
    }
}

impl Section {
    fn stretch_event(&mut self, ev: &ToolEvent, h: &mut dyn ToolHost) -> Reply {
        let st = self.stretch.as_mut().unwrap();
        let commit = |st: &Stretch, h: &mut dyn ToolHost, point: P3| {
            let (axis, _) = st.picked.unwrap();
            h.run(&Command {
                name: "component_stretch_plane",
                args: json!({"placement": st.placement, "point": point, "normal": st.moving(axis),
                             "side": if st.both { "both" } else { "far" }}),
            })
            .ok
        };
        match ev {
            ToolEvent::Deactivate | ToolEvent::Cancel => {
                if st.picked.take().is_none() || matches!(ev, ToolEvent::Deactivate) {
                    self.stretch = None;
                }
                self.hover = None;
                return Reply::redraw();
            }
            ToolEvent::Hover(p) => {
                self.hover = p.world;
                if st.picked.is_none() {
                    if let Some(n) = json_p3(&h.call("placement_normal", json!(p.px))) {
                        self.normal = n;
                    }
                }
            }
            ToolEvent::Key { key, .. } if key == "Tab" => st.flip = !st.flip,
            ToolEvent::Key { key, .. } if key.eq_ignore_ascii_case("s") => st.both = !st.both,
            ToolEvent::Click(p) => {
                let Some(point) = p.world else { return Reply::ignored() };
                match st.picked {
                    None => st.picked = Some((st.snap(self.normal), point)),
                    Some(_) => {
                        let at = st.slide(point).unwrap();
                        if commit(st, h, at) {
                            self.stretch = None;
                            return Reply::committed();
                        }
                    }
                }
            }
            // The plane's distance in from the picked face.
            ToolEvent::Value(super::Value::Length(d)) if d.is_finite() && st.picked.is_some() => {
                let (axis, at) = st.picked.unwrap();
                if commit(st, h, sub(at, scale(axis, *d))) {
                    self.stretch = None;
                    return Reply::committed();
                }
            }
            _ => return Reply::ignored(),
        }
        Reply::redraw()
    }

    /// The plane across the copy's box at the hover point, and arrows on
    /// the side that moves (both sides when symmetric).
    fn stretch_preview(st: &Stretch, hover: Option<P3>, face: P3) -> Preview {
        let mut p = Preview::default();
        let Some(c) = hover else { return p };
        let (axis, c) = match st.picked {
            Some((axis, _)) => (axis, st.slide(c).unwrap_or(c)),
            None => (st.snap(face), c),
        };
        let n = st.moving(axis);
        let at = dot(c, n);
        // The two in-plane axes of the copy, and the box's extent along them.
        let others: Vec<P3> = st.axes.iter().copied().filter(|a| dot(*a, n).abs() < 0.5).collect();
        let [u, v] = [others.first().copied().unwrap_or([1., 0., 0.]), others.get(1).copied().unwrap_or([0., 1., 0.])];
        let span = |a: P3| {
            st.corners.iter().map(|q| dot(*q, a)).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(x), hi.max(x)))
        };
        let ((u0, u1), (v0, v1)) = (span(u), span(v));
        if !u0.is_finite() || !v0.is_finite() {
            return p;
        }
        let pt = |a: f64, b: f64| add(add(scale(u, a), scale(v, b)), scale(n, at));
        let q = [pt(u0, v0), pt(u1, v0), pt(u1, v1), pt(u0, v1)];
        for i in 0..4 {
            p.lines.push(Preview::rubber(q[i], q[(i + 1) % 4]));
        }
        let mid = pt((u0 + u1) / 2., (v0 + v1) / 2.);
        let len = ((u1 - u0).min(v1 - v0) / 3.).clamp(0.05, 0.6);
        for side in if st.both { vec![1., -1.] } else { vec![1.] } {
            let tip = add(mid, scale(n, side * len));
            p.lines.push(Preview::rubber(mid, tip));
            let back = add(mid, scale(n, side * len * 0.7));
            p.lines.push(Preview::rubber(tip, add(back, scale(u, len * 0.15))));
            p.lines.push(Preview::rubber(tip, add(back, scale(u, -len * 0.15))));
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_stretch_plane_snaps_to_the_copys_axis_and_tab_flips_the_moving_side() {
        let mut st = Stretch {
            placement: "c".into(),
            axes: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            corners: vec![[0., 0., 0.], [1.8, 0., 0.], [1.8, 0.7, 0.9], [0., 0.7, 0.9]],
            flip: false,
            both: false,
            picked: None,
        };
        assert_eq!(st.snap([0.9, 0.1, 0.2]), [1., 0., 0.]);
        assert_eq!(st.snap([-0.9, 0.1, 0.2]), [-1., 0., 0.]);
        // Picked on the right end: the plane slides along x with the cursor.
        st.picked = Some(([1., 0., 0.], [1.8, 0.3, 0.4]));
        assert_eq!(st.slide([1.2, 0.0, 0.9]), Some([1.2, 0.3, 0.4]));
        assert_eq!(st.moving([1., 0., 0.]), [1., 0., 0.]);
        st.flip = true;
        assert_eq!(st.moving([1., 0., 0.]), [-1., 0., 0.]);
        st.flip = false;
        st.picked = None;
        let p = Section::stretch_preview(&st, Some([0.9, 0.3, 0.4]), [1., 0., 0.]);
        assert_eq!(p.lines.len(), 4 + 3, "the plane and one arrow");
        st.both = true;
        let p = Section::stretch_preview(&st, Some([0.9, 0.3, 0.4]), [1., 0., 0.]);
        assert_eq!(p.lines.len(), 4 + 6, "symmetric: an arrow each way");
    }
}
