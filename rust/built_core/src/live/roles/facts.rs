// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;

pub(super) fn bounds(mut points: impl Iterator<Item = DVec3>) -> Option<(DVec3, DVec3)> {
    let first = points.next()?;
    Some(points.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p))))
}

pub(super) struct MemberFacts<'a> {
    pub member: &'a Member,
    pub rule: &'a Rule,
}

impl expr::Facts for MemberFacts<'_> {
    fn number(&self, name: &str) -> Option<f64> {
        let m = self.member;
        if name == "length" {
            return m.axis.map(|_| m.length);
        }
        if let Some(value) = m.stock.as_ref().and_then(|s| s.dims.get(name)) {
            return Some(*value);
        }
        let dims = m.section.get_or_init(|| {
            let profile = m.profile.as_ref()?;
            let mut dims = profile.params.clone();
            types::dims(profile, &mut dims);
            if let Ok(o) = profile.outline(24) {
                dims.extend(
                    [
                        ("width", o.width),
                        ("height", o.height),
                        ("thickness", o.width),
                        ("web", o.web),
                        ("flange", o.flange),
                        ("radius", o.radius),
                    ]
                    .map(|(k, v)| (k.into(), v)),
                );
            }
            Some(dims)
        });
        dims.as_ref()?.get(name).copied()
    }
    fn text(&self, name: &str) -> Option<Cow<'_, str>> {
        let m = self.member;
        let value = match name {
            "band" => band(m.axis?, self.rule.tolerance),
            "at" => {
                let ((lo, hi), (min, max)) = m.place?;
                let tol = self.rule.tolerance_mm / 1000. + 1e-9;
                let side = usize::from(max.y - min.y > max.x - min.x);
                if hi.z <= min.z + tol {
                    "bottom"
                } else if lo.z >= max.z - tol {
                    "top"
                } else if hi[side] <= min[side] + tol {
                    "start"
                } else if lo[side] >= max[side] - tol {
                    "end"
                } else {
                    "middle"
                }
            }
            "class" => m.record_inputs()[0]?,
            "predefined_type" => m.record_inputs()[1]?,
            "object_type" => m.record_inputs()[2]?,
            "role" => m.manual.as_deref()?,
            "profile" => {
                let p = m.profile.as_ref()?;
                if p.library.is_empty() {
                    &p.family
                } else {
                    &p.library
                }
            }
            "type" => &m.profile.as_ref()?.type_ref.as_ref()?.id,
            "item" => &m.profile.as_ref()?.type_ref.as_ref()?.item,
            "template" => m.template.as_deref()?,
            _ => return None,
        };
        Some(Cow::Borrowed(value))
    }
    fn set(&self, name: &str) -> Option<&[String]> {
        (name == "tags").then_some(&self.member.tags)
    }
    fn zone(&self, _: expr::ZoneTest, _: &str, _: f64) -> Option<bool> {
        None
    }
}

/// Read sibling stocks only for assemblies testing place. A moved outer
/// member can turn an untouched sibling into the new top or bottom.
pub(super) fn candidates(
    t: &LiveTable,
    owners: &[String],
    rules: &[Assembly],
    include_siblings: bool,
) -> Vec<Member> {
    let mut result = members(t, owners);
    let groups: HashSet<String> = result
        .iter()
        .filter_map(|m| {
            let (a, uid) = m.assembly(rules)?;
            a.rule
                .roles
                .iter()
                .any(|r| {
                    r.condition
                        .takes
                        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                        .any(|w| w == "at")
                })
                .then(|| uid.to_owned())
        })
        .collect();
    if groups.is_empty() {
        return result;
    }
    let selected: HashSet<_> = owners.iter().collect();
    let mut extra = Vec::new();
    {
        let d = doc::lock();
        let mut stack: Vec<_> = groups
            .iter()
            .filter_map(|uid| t.groups.get(uid).copied())
            .collect();
        let mut seen = HashSet::new();
        while let Some(k) = stack.pop() {
            if !seen.insert(k) {
                continue;
            }
            let Some(n) = d.node(k) else { continue };
            if let Data::Placement(p) = &n.data {
                if let Some(uid) = &p.uid {
                    if t.owners.contains_key(uid) && !selected.contains(uid) {
                        extra.push(uid.clone());
                    }
                }
            }
            stack.extend(&n.children);
        }
    }
    let count = result.len();
    result.extend(members(t, &extra));
    let mut boxes = HashMap::<String, (DVec3, DVec3)>::new();
    for m in &result {
        for (uid, &(lo, hi)) in &m.extents {
            if groups.contains(uid) {
                let b = boxes.entry(uid.clone()).or_insert((lo, hi));
                *b = (b.0.min(lo), b.1.max(hi));
            }
        }
    }
    if !include_siblings {
        result.truncate(count);
    }
    for m in &mut result {
        m.place = m
            .assembly(rules)
            .and_then(|(_, uid)| Some((*m.extents.get(uid)?, *boxes.get(uid)?)));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use expr::Facts;

    #[test]
    fn place_is_measured_in_the_holders_frame_in_millimetres() {
        let rule = Rule::default();
        let bounds = (DVec3::ZERO, DVec3::new(1., 4., 3.));
        for (start, end, expected) in [
            ([0., 0., 0.004], [0., 4., 0.004], "bottom"),
            ([0., 0., 2.996], [0., 4., 2.996], "top"),
            ([0., 0.003, 0.], [0., 0.003, 3.], "start"),
            ([0., 3.999, 0.], [0., 3.999, 3.], "end"),
            ([0., 2., 0.], [0., 2., 3.], "middle"),
        ] {
            let member = Member {
                place: Some(((DVec3::from(start), DVec3::from(end)), bounds)),
                ..Default::default()
            };
            assert_eq!(
                MemberFacts {
                    member: &member,
                    rule: &rule
                }
                .text("at")
                .as_deref(),
                Some(expected)
            );
        }
    }
}
