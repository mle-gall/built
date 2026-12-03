// SPDX-License-Identifier: GPL-3.0-or-later
//! Flat faces of a section, in its drawing coordinates (mm, left to right,
//! bottom to top). Roots and toes name their adjoining flats.
#[derive(Clone, Copy)]
pub(super) struct Face {
    pub name: &'static str,
    pub across: bool,
    pub sign: i8,
    pub level: f64,
    pub span: [f64; 2],
}

pub(super) fn faces(
    family: &str,
    w: f64,
    h: f64,
    web: f64,
    flange: f64,
) -> impl Iterator<Item = Face> {
    let edge = |name, across, sign, level, a, b| Face {
        name,
        across,
        sign,
        level,
        span: [a, b],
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
        flange
    };
    let high = if !open || angle { h } else { h - flange };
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
        (open && bottom_left < l).then(|| edge("toe", true, -1, 0., 0., low)),
        (open && bottom_right > r).then(|| edge("toe", true, 1, w, 0., low)),
        (open && top_left < l).then(|| edge("toe", true, -1, 0., high, h)),
        (open && top_right > r).then(|| edge("toe", true, 1, w, high, h)),
        (open && bottom_left < l).then(|| edge("flange_inner", false, 1, low, bottom_left, l)),
        (open && bottom_right > r).then(|| edge("flange_inner", false, 1, low, r, bottom_right)),
        (open && top_left < l).then(|| {
            edge(
                if tee { "underside" } else { "flange_inner" },
                false,
                -1,
                high,
                top_left,
                l,
            )
        }),
        (open && top_right > r).then(|| {
            edge(
                if tee { "underside" } else { "flange_inner" },
                false,
                -1,
                high,
                r,
                top_right,
            )
        }),
    ]
    .into_iter()
    .flatten()
    .filter(|e| e.span[1] > e.span[0])
}

/// Centre, outward normal, transverse tangent and half width of a flat.
pub(super) type Flat = (glam::DVec3, glam::DVec3, glam::DVec3, f64);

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
pub(super) fn matches(family: &str, wanted: &str, actual: &str) -> bool {
    wanted == actual
        || family == "channel"
            && match wanted {
                "top" => matches!(actual, "flange_outer" | "flange_inner"),
                "side" => matches!(actual, "web" | "toe"),
                _ => false,
            }
}
