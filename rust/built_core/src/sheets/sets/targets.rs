// SPDX-License-Identifier: GPL-3.0-or-later
//! What a rule makes pages for (docs/documentation.md §1.3): the model's
//! storeys by elevation, its four façades (each replaced by an elevation
//! plane placed on its side, owner Q2), its section planes (filtered by
//! tag), the schedules it lists. Each target has a stable key (the storey's
//! registry key, `N|E|S|W` or a plane's uid, the plane's uid, the
//! schedule's Library id), so a page made for it is found again after a
//! rename. The same lists the sheet views' *Shows* reads
//! (`template::targets`).
use crate::sheets::template::{self, Plane, Storey};

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    /// `storey`, `facade`, `plane` or `schedule`.
    pub kind: String,
    pub key: String,
    pub label: String,
    /// A storey's band (its elevation to the next one's), for what its
    /// plan dimensions and tags; else unbounded.
    pub band: Option<(f64, f64)>,
}

impl Target {
    /// The view target a frame keeps (`{kind, key}`); a schedule has none.
    pub fn view(&self) -> serde_json::Value {
        serde_json::json!({"kind": self.kind, "key": self.key})
    }
    /// The key a page and a frame are matched by.
    pub fn source(&self) -> String {
        format!("{}:{}", self.kind, self.key)
    }
}

/// The targets of kind `kind` in a model with `storeys`, `planes` and
/// `schedules` (`(id, name)` the model keeps, in its order). `tag`: only
/// planes on that tag (`tags` maps tag keys to names, so a recipe may name
/// either). `items`: only those schedules, in that order.
pub fn of_kind(kind: &str, storeys: &[Storey], planes: &[Plane], schedules: &[(String, String)], tag: &str,
               tags: &[(String, String)], items: &[String]) -> Vec<Target> {
    let mut sorted = storeys.to_vec();
    sorted.sort_by(|a, b| a.elevation.total_cmp(&b.elevation));
    let band = |key: &str| -> Option<(f64, f64)> {
        let i = sorted.iter().position(|s| s.key == key)?;
        let lo = sorted[i].elevation;
        let hi = sorted.get(i + 1).map_or(f64::INFINITY, |s| s.elevation);
        Some((lo, hi))
    };
    match kind {
        "storey" | "facade" | "plane" => template::targets(storeys, planes)
            .into_iter()
            .filter(|(k, _, _)| k == kind)
            .filter(|(k, key, _)| {
                k != "plane" || tag.is_empty() || planes.iter().any(|p| {
                    &p.uid == key && (p.tag == tag || tags.iter().any(|(tk, tn)| *tk == p.tag && tn == tag))
                })
            })
            .map(|(kind, key, label)| {
                let band = if kind == "storey" { band(&key).or(Some((f64::NEG_INFINITY, f64::INFINITY))) } else { None };
                Target { kind, key, label, band }
            })
            .collect(),
        "schedule" => {
            let pick: Vec<&(String, String)> = if items.is_empty() {
                schedules.iter().collect()
            } else {
                items.iter().filter_map(|id| schedules.iter().find(|(s, _)| s == id)).collect()
            };
            pick.into_iter()
                .map(|(id, name)| Target { kind: "schedule".into(), key: id.clone(), label: name.clone(), band: None })
                .collect()
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn storeys() -> Vec<Storey> {
        vec![
            Storey { key: "L1".into(), label: "Level 1".into(), elevation: 3.0 },
            Storey { key: "L0".into(), label: "Ground".into(), elevation: 0.0 },
        ]
    }

    fn plane(uid: &str, normal: [f64; 3], elevation: bool, tag: &str) -> Plane {
        Plane { uid: uid.into(), label: uid.to_uppercase(), point: [0.0; 3], normal, elevation, tag: tag.into() }
    }

    #[test]
    fn storeys_come_by_elevation_with_their_band() {
        let t = of_kind("storey", &storeys(), &[], &[], "", &[], &[]);
        assert_eq!(t.iter().map(|t| t.key.as_str()).collect::<Vec<_>>(), ["L0", "L1"]);
        assert_eq!(t[0].band, Some((0.0, 3.0)));
        assert_eq!(t[1].band, Some((3.0, f64::INFINITY)));
        assert_eq!(t[0].source(), "storey:L0");
        // A model without storeys has its lowest level.
        let none = of_kind("storey", &[], &[], &[], "", &[], &[]);
        assert_eq!((none.len(), none[0].key.as_str(), none[0].label.as_str()), (1, "", "Lowest level"));
    }

    #[test]
    fn facades_are_four_and_planes_filter_by_tag() {
        let planes = [plane("a", [1.0, 0.0, 0.0], false, "t1"), plane("b", [0.0, 1.0, 0.0], false, "t2"),
                      plane("e", [0.0, -1.0, 0.0], true, "")];
        let f = of_kind("facade", &[], &planes, &[], "", &[], &[]);
        assert_eq!(f.iter().map(|t| t.key.as_str()).collect::<Vec<_>>(), ["N", "E", "S", "W"]);
        assert!(f[2].label.contains("E"), "the south side is the elevation plane's: {}", f[2].label);
        let all = of_kind("plane", &[], &planes, &[], "", &[], &[]);
        assert_eq!(all.iter().map(|t| t.key.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        let tagged = of_kind("plane", &[], &planes, &[], "Sections", &[("t2".into(), "Sections".into())], &[]);
        assert_eq!(tagged.iter().map(|t| t.key.as_str()).collect::<Vec<_>>(), ["b"]);
        assert_eq!(of_kind("plane", &[], &planes, &[], "t1", &[], &[])[0].key, "a");
    }

    #[test]
    fn schedules_are_listed_in_the_rule_order() {
        let s = [("w".to_owned(), "Windows".to_owned()), ("d".to_owned(), "Doors".to_owned())];
        let t = of_kind("schedule", &[], &[], &s, "", &[], &["d".into(), "gone".into(), "w".into()]);
        assert_eq!(t.iter().map(|t| t.label.as_str()).collect::<Vec<_>>(), ["Doors", "Windows"]);
        assert_eq!(of_kind("schedule", &[], &[], &s, "", &[], &[]).len(), 2);
    }
}
