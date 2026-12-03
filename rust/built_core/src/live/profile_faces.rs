// SPDX-License-Identifier: GPL-3.0-or-later
//! Flat faces of a section, in its drawing coordinates (mm, left to right,
//! bottom to top). Roots and toes name their adjoining flats.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Face<N = &'static str> {
    pub name: N,
    pub label: Option<N>,
    pub across: bool,
    pub sign: i8,
    mid: glam::DVec2,
    normal: glam::DVec2,
    tangent: glam::DVec2,
    half: f64,
}

pub(super) fn faces<'a>(
    family: &str,
    w: f64,
    h: f64,
    web: f64,
    flange: [f64; 2],
    segments: usize,
) -> impl Iterator<Item = Face<&'a str>> {
    use glam::DVec2;
    let centre = DVec2::new(w, h) * 0.5;
    let edge = move |name, across, sign: i8, level, a: f64, b: f64| {
        let (axis, tangent) = if across {
            (DVec2::X, DVec2::Y)
        } else {
            (DVec2::Y, DVec2::X)
        };
        Face {
            name,
            label: None,
            across,
            sign,
            mid: axis * level + tangent * ((a + b) * 0.5) - centre,
            normal: axis * f64::from(sign),
            tangent,
            half: (b - a) * 0.5,
        }
    };
    let (l, r) = match family {
        "channel" | "angle" => (0., web),
        _ => ((w - web) / 2., (w + web) / 2.),
    };
    let tee = family == "tee";
    let angle = family == "angle";
    let open = matches!(family, "i" | "channel" | "tee" | "angle" | "zed");
    let low = if !open || tee {
        0.
    } else if angle {
        web
    } else {
        flange[1]
    };
    let high = if !open || angle { h } else { h - flange[1] };
    let bottom_left = if tee { l } else { 0. };
    let bottom_right = if tee || family == "zed" { r } else { w };
    let top_left = if family == "zed" { l } else { 0. };
    let top_right = if angle { r } else { w };
    let bottom = if tee {
        "toe"
    } else if open {
        "flange_outer"
    } else {
        "bottom"
    };
    let top = if tee || !open {
        "top"
    } else if angle {
        "toe"
    } else {
        "flange_outer"
    };
    let toe_low = if angle { web } else { flange[0] };
    let toe_high = h - flange[0];
    let inside = |name, sign, left: bool, a, b| {
        let z = if sign < 0 { high } else { low };
        let tip = if sign < 0 { toe_high } else { toe_low };
        let (za, zb) = if left { (tip, z) } else { (z, tip) };
        let d = DVec2::new(b - a, zb - za);
        let tangent = d.normalize_or_zero();
        Face {
            mid: DVec2::new((a + b) * 0.5, (za + zb) * 0.5) - centre,
            tangent,
            normal: tangent.perp() * f64::from(sign),
            half: d.length() * 0.5,
            ..edge(name, false, sign, z, a, b)
        }
    };
    let has_catalogue_faces = !matches!(family, "sketch" | "rhs");
    let round = matches!(family, "round" | "chs");
    let rings = if family == "chs" {
        2
    } else if round {
        1
    } else {
        0
    };
    let facets = (0..rings * segments).map(move |i| {
        let half_angle = std::f64::consts::PI / segments as f64;
        let inside = i >= segments;
        let radius = w * 0.5 - if inside { web } else { 0. };
        let half = radius * half_angle.sin();
        let normal = DVec2::from_angle((2 * (i % segments) + 1) as f64 * half_angle);
        Face {
            label: None,
            name: if inside { "bore" } else { "side" },
            across: normal.x.abs() >= normal.y.abs(),
            sign: if inside { -1 } else { 1 },
            mid: normal * radius * half_angle.cos(),
            normal: if inside { -normal } else { normal },
            tangent: normal.perp(),
            half,
        }
    });
    [
        Some(edge(bottom, false, -1, 0., bottom_left, bottom_right)),
        Some(edge(top, false, 1, h, top_left, top_right)),
        Some(edge(
            if open { "web" } else { "side" },
            true,
            -1,
            if open { l } else { 0. },
            if l == 0. { 0. } else { low },
            if l == 0. { h } else { high },
        )),
        Some(edge(
            if open { "web" } else { "side" },
            true,
            1,
            if open { r } else { w },
            low,
            high,
        )),
        (open && bottom_left < l).then(|| edge("toe", true, -1, 0., 0., toe_low)),
        (open && bottom_right > r).then(|| edge("toe", true, 1, w, 0., toe_low)),
        (open && top_left < l).then(|| edge("toe", true, -1, 0., toe_high, h)),
        (open && top_right > r).then(|| edge("toe", true, 1, w, toe_high, h)),
        (open && bottom_left < l).then(|| inside("flange_inner", 1, true, bottom_left, l)),
        (open && bottom_right > r).then(|| inside("flange_inner", 1, false, r, bottom_right)),
        (open && top_left < l).then(|| {
            inside(
                if tee { "underside" } else { "flange_inner" },
                -1,
                true,
                top_left,
                l,
            )
        }),
        (open && top_right > r).then(|| {
            inside(
                if tee { "underside" } else { "flange_inner" },
                -1,
                false,
                r,
                top_right,
            )
        }),
    ]
    .into_iter()
    .flatten()
    .filter(move |e| has_catalogue_faces && !round && e.half > 0.)
    .chain(facets)
}

/// Straight sketch edges in the same centred frame as catalogue faces.
pub(super) fn drawn(outline: &super::profile::Outline) -> Vec<Face<String>> {
    let centre = glam::DVec2::new(outline.width, outline.height) * 0.5;
    let mut flats = Vec::new();
    for (ring_index, ring) in outline.rings.iter().enumerate() {
        for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            if a.arc.is_some() {
                continue;
            }
            let edge = b.p - a.p;
            let Some(tangent) = edge.try_normalize() else { continue };
            // Drawn rings are counterclockwise, including holes.
            let normal = if ring_index == 0 {
                -tangent.perp()
            } else {
                tangent.perp()
            };
            let across = normal.x.abs() >= normal.y.abs();
            let sign = if (if across { normal.x } else { normal.y }) > 0. {
                1
            } else {
                -1
            };
            let name = if outline.family == "rhs" {
                match (ring_index == 0, across, sign) {
                    (true, true, _) => "side",
                    (true, false, 1) => "top",
                    (true, false, _) => "bottom",
                    (false, true, _) => "inner_side",
                    (false, false, -1) => "inner_top",
                    (false, false, _) => "inner_bottom",
                }
                .to_owned()
            } else {
                outline
                    .face_labels
                    .get(&a.role)
                    .cloned()
                    .unwrap_or_else(|| built_draft2d::regions::flat_name(normal, a.role.trim_matches('"')))
            };
            let (name, label) = if outline.family == "sketch" {
                (format!("curve/{}/{}", outline.sketch_uid, a.role), Some(name))
            } else {
                (name, None)
            };
            flats.push(Face {
                name,
                label,
                across,
                sign,
                mid: (a.p + b.p) * 0.5 - centre,
                normal,
                tangent,
                half: edge.length() * 0.5,
            });
        }
    }
    flats
}

/// Centre, outward normal, transverse tangent and half width of a flat.
pub(super) type Flat = (glam::DVec3, glam::DVec3, glam::DVec3, f64);

impl<N> Face<N> {
    pub(super) fn with_name<M>(&self, name: M) -> Face<M> {
        Face { name, label: None, across: self.across, sign: self.sign, mid: self.mid, normal: self.normal,
            tangent: self.tangent, half: self.half }
    }

    /// Pose the flat relative to the centre, with length units determined
    /// by the two section basis vectors (world displacement per mm).
    pub(super) fn flat(&self, centre: glam::DVec3, x: glam::DVec3, y: glam::DVec3) -> Flat {
        let vector = |v: glam::DVec2| x * v.x + y * v.y;
        let tangent = vector(self.tangent);
        (
            centre + vector(self.mid),
            vector(self.normal).normalize_or_zero(),
            tangent.normalize_or_zero(),
            tangent.length() * self.half,
        )
    }
}

pub(super) fn contact(
    a: Flat,
    b: Flat,
    dir: glam::DVec3,
    length: f64,
    other_run: glam::DVec3,
    tol: f64,
) -> Option<(glam::DVec3, f64)> {
    let (p, n, t, h) = a;
    let (q, v, u, k) = b;
    if dir.dot(other_run.normalize_or_zero()).abs() < 10_f64.to_radians().cos() {
        return None;
    }
    let step = other_run / other_run.dot(dir);
    if n.dot(v) > -10_f64.to_radians().cos() {
        return None;
    }
    let start = (q - p).dot(dir);
    let end = start + (other_run).dot(dir);
    let (mut lo, mut hi) = (start.min(end).max(0.), start.max(end).min(length));
    let delta = q - p - step * start;
    for (axis, limit) in [(n, tol), (t, h + k * u.dot(t).abs())] {
        let (d, s) = (delta.dot(axis), step.dot(axis));
        if s.abs() < 1e-10 {
            if d.abs() >= limit {
                hi = lo;
                break;
            }
        } else {
            let (x, y) = ((-limit - d) / s, (limit - d) / s);
            lo = lo.max(x.min(y));
            hi = hi.min(x.max(y));
        }
    }
    if hi - lo <= tol {
        return None;
    }
    let mid = (lo + hi) * 0.5;
    let w = (delta + step * mid).dot(t);
    let reach = k * u.dot(t).abs();
    let at = p + dir * mid + t * ((w - reach).max(-h) + (w + reach).min(h)) * 0.5;
    Some((at, hi - lo))
}

/// Earlier channel rules used envelope axes. Keep those rules usable on
/// embedded details while new rules can specify individual section faces.
pub(super) fn matches(legacy: bool, family: &str, wanted: &str, actual: &str) -> bool {
    wanted == actual
        || legacy && family == "channel"
            && match wanted {
                "top" => matches!(actual, "flange_outer" | "flange_inner"),
                "side" => matches!(actual, "web" | "toe"),
                _ => false,
            }
}
