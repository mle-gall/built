// SPDX-License-Identifier: GPL-3.0-or-later
//! What a parameter made from a measured dimension moves: the split plane
//! halfway between the two faces, the parts wholly on either side and the
//! parts it crosses (they stretch). Read once, when the second face is
//! picked, so the popup can say it and the viewport can show the plane.
use glam::{DMat4, DVec3};
use pyo3::prelude::*;
use serde_json::{json, Value};

type Obj<'p> = Bound<'p, PyAny>;

/// A part's extent in the edit context's frame (mm) and its own parts.
pub(crate) struct Part {
    pub name: String,
    pub lo: DVec3,
    pub hi: DVec3,
    pub parts: Vec<Part>,
}

/// Where each part lies against the plane through `at` with `normal`
/// (towards the second face): `first`, `second`, `split` name lists. A
/// group the plane crosses is read by its own parts, so the legs of a
/// table on either side are named, not the whole table.
pub(crate) fn classify(parts: &[Part], at: DVec3, normal: DVec3) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut out = (Vec::new(), Vec::new(), Vec::new());
    for p in parts {
        sort(p, at, normal, &mut out);
    }
    out
}

fn sort(p: &Part, at: DVec3, n: DVec3, out: &mut (Vec<String>, Vec<String>, Vec<String>)) {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for i in 0..8 {
        let c = DVec3::new(
            if i & 1 == 0 { p.lo.x } else { p.hi.x },
            if i & 2 == 0 { p.lo.y } else { p.hi.y },
            if i & 4 == 0 { p.lo.z } else { p.hi.z },
        );
        let d = (c - at).dot(n);
        lo = lo.min(d);
        hi = hi.max(d);
    }
    // A face on the plane does not make a part cross it.
    let eps = 1e-3;
    if lo >= -eps {
        out.1.push(p.name.clone());
    } else if hi <= eps {
        out.0.push(p.name.clone());
    } else if !p.parts.is_empty() {
        for c in &p.parts {
            sort(c, at, n, out);
        }
    } else {
        out.2.push(p.name.clone());
    }
}

/// "Leg ×2, Rail ×2 and Shelf slats": names in first-seen order, repeats counted.
pub(crate) fn listed(names: &[String]) -> String {
    let mut seen: Vec<(&str, usize)> = Vec::new();
    for n in names {
        match seen.iter_mut().find(|(s, _)| *s == n) {
            Some(e) => e.1 += 1,
            None => seen.push((n, 1)),
        }
    }
    let words: Vec<String> = seen
        .iter()
        .map(|(n, k)| if *k > 1 { format!("{n} ×{k}") } else { (*n).to_owned() })
        .collect();
    match words.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The name of a face by the way it looks: its outward normal's main
/// direction in the model ("Right face", "Top face").
pub(crate) fn face_name(normal: DVec3) -> &'static str {
    let a = normal.abs();
    if a.x >= a.y && a.x >= a.z {
        if normal.x >= 0. { "Right face" } else { "Left face" }
    } else if a.y >= a.z {
        if normal.y >= 0. { "Back face" } else { "Front face" }
    } else if normal.z >= 0. {
        "Top face"
    } else {
        "Bottom face"
    }
}

/// The plane's rectangle inside the context's extent, a little larger, in
/// the context's frame (mm).
pub(crate) fn plane_rect(lo: DVec3, hi: DVec3, at: DVec3, normal: DVec3) -> [DVec3; 4] {
    let n = normal.normalize_or(DVec3::X);
    let u = n.any_orthonormal_vector();
    let v = n.cross(u);
    let (mut u0, mut u1, mut v0, mut v1) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
    for i in 0..8 {
        let c = DVec3::new(
            if i & 1 == 0 { lo.x } else { hi.x },
            if i & 2 == 0 { lo.y } else { hi.y },
            if i & 4 == 0 { lo.z } else { hi.z },
        ) - at;
        u0 = u0.min(c.dot(u));
        u1 = u1.max(c.dot(u));
        v0 = v0.min(c.dot(v));
        v1 = v1.max(c.dot(v));
    }
    let (pu, pv) = ((u1 - u0) * 0.08 + 20., (v1 - v0) * 0.08 + 20.);
    let (u0, u1, v0, v1) = (u0 - pu, u1 + pu, v0 - pv, v1 + pv);
    [at + u * u0 + v * v0, at + u * u1 + v * v0, at + u * u1 + v * v1, at + u * u0 + v * v1]
}

fn read(g: &Obj<'_>, to: DMat4) -> PyResult<Option<Part>> {
    let Some((lo, hi)) = super::component::extent(g, to)? else { return Ok(None) };
    let mut parts = Vec::new();
    let kids = g.getattr("children")?;
    if !kids.is_none() {
        for c in kids.try_iter()? {
            let c = c?;
            if c.getattr("hidden")?.is_truthy()? {
                continue;
            }
            if let Some(p) = read(&c, to * matrix(&c)?)? {
                parts.push(p);
            }
        }
    }
    let name = g
        .getattr("name")?
        .extract::<Option<String>>()?
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| "Part".into());
    Ok(Some(Part { name, lo: lo * 1000., hi: hi * 1000., parts }))
}

fn matrix(g: &Obj<'_>) -> PyResult<DMat4> {
    let x = g.getattr("xform")?;
    if x.is_none() {
        Ok(DMat4::IDENTITY)
    } else {
        crate::math::mat(&x)
    }
}

/// The split of the context `g` (the parts drawn in it) between faces at
/// `a` and `b` (mm, the context's frame), the plane's corners mapped to the
/// world by `world`, and both faces' names.
pub(crate) fn describe(g: &Obj<'_>, a: (DVec3, DVec3), b: (DVec3, DVec3), world: DMat4, fraction: f64) -> PyResult<Value> {
    let mut parts = Vec::new();
    let mesh = g.getattr("mesh")?;
    let kids = g.getattr("children")?;
    if !kids.is_none() {
        for c in kids.try_iter()? {
            let c = c?;
            if c.getattr("hidden")?.is_truthy()? {
                continue;
            }
            if let Some(p) = read(&c, matrix(&c)?)? {
                parts.push(p);
            }
        }
    }
    let whole = super::component::extent(g, DMat4::IDENTITY)?.map(|(lo, hi)| (lo * 1000., hi * 1000.));
    // Loose geometry drawn in the context is one part of its own.
    if !mesh.is_none() && parts.is_empty() {
        if let Some((lo, hi)) = whole {
            parts.push(Part { name: "Loose geometry".into(), lo, hi, parts: Vec::new() });
        }
    }
    // The plane between the faces: halfway, or where it was dragged.
    let fraction = fraction.clamp(0., 1.);
    let at = a.0 + (b.0 - a.0) * fraction;
    let toward = (b.0 - a.0).dot(a.1).signum();
    let n = a.1.normalize_or(DVec3::X) * if toward == 0. { 1. } else { toward };
    let (first, second, split) = classify(&parts, at, n);
    let plane: Vec<[f64; 3]> = whole
        .map(|(lo, hi)| plane_rect(lo, hi, at, n))
        .into_iter()
        .flatten()
        .map(|p| world.transform_point3(p / 1000.).to_array())
        .collect();
    Ok(json!({
        "plane": plane,
        "faces": [face_name(-n), face_name(n)],
        "first": listed(&first), "second": listed(&second), "split": listed(&split),
        "at": (b.0 - a.0).dot(n).abs() * fraction,
        "fraction": fraction,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(name: &str, lo: [f64; 3], hi: [f64; 3]) -> Part {
        Part { name: name.into(), lo: lo.into(), hi: hi.into(), parts: Vec::new() }
    }

    #[test]
    fn halfway_plane_moves_far_parts_and_stretches_crossed_ones() {
        let legs = Part {
            name: "Legs".into(),
            lo: DVec3::ZERO,
            hi: DVec3::new(1800., 700., 860.),
            parts: vec![
                part("Leg", [0., 0., 0.], [40., 40., 860.]),
                part("Leg", [0., 660., 0.], [40., 700., 860.]),
                part("Leg", [1760., 0., 0.], [1800., 40., 860.]),
                part("Leg", [1760., 660., 0.], [1800., 700., 860.]),
            ],
        };
        let parts = [legs, part("Top", [0., 0., 860.], [1800., 700., 900.]), part("Rail", [1700., 0., 700.], [1800., 30., 800.])];
        let (first, second, split) = classify(&parts, DVec3::new(900., 0., 0.), DVec3::X);
        assert_eq!(listed(&first), "Leg ×2");
        assert_eq!(listed(&second), "Leg ×2 and Rail");
        assert_eq!(listed(&split), "Top");
        assert_eq!(face_name(DVec3::X), "Right face");
        assert_eq!(face_name(-DVec3::Z), "Bottom face");
        let rect = plane_rect(DVec3::ZERO, DVec3::new(1800., 700., 900.), DVec3::new(900., 0., 0.), DVec3::X);
        assert!(rect.iter().all(|p| (p.x - 900.).abs() < 1e-9));
    }
}
