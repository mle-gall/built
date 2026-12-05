// SPDX-License-Identifier: GPL-3.0-or-later
//! IFC classes in words: the kind a node, a placement or a Repeat shows
//! ("Assembly", "Floor / slab"), never the class name itself. The table
//! names the classes people meet; any other class of the IFC vocabulary
//! reads as its words ("IfcFlowController" → "Flow controller").

/// Plain-language kinds for the IFC classes a node promises.
#[rustfmt::skip]
pub const KINDS: &[(&str, &str)] = &[
    ("IfcSlab", "Floor / slab"), ("IfcWall", "Wall"), ("IfcWallStandardCase", "Wall"), ("IfcBeam", "Beam"), ("IfcColumn", "Column"),
    ("IfcMember", "Member"), ("IfcPlate", "Plate"), ("IfcRailing", "Railing"), ("IfcStair", "Stair"), ("IfcStairFlight", "Stair flight"),
    ("IfcRamp", "Ramp"), ("IfcRoof", "Roof"), ("IfcDoor", "Door"), ("IfcWindow", "Window"), ("IfcCovering", "Covering"),
    ("IfcFooting", "Footing"), ("IfcPile", "Pile"), ("IfcCurtainWall", "Curtain wall"), ("IfcFurnishingElement", "Furniture"),
    ("IfcFurniture", "Furniture"), ("IfcSpace", "Space"), ("IfcBuildingElementProxy", "Generic object"),
    ("IfcDistributionElement", "Services"), ("IfcFlowSegment", "Pipe / duct"), ("IfcFlowFitting", "Fitting"),
    ("IfcFlowTerminal", "Terminal"), ("IfcMechanicalFastener", "Fastener"), ("IfcDiscreteAccessory", "Accessory"),
    ("IfcElementAssembly", "Assembly"),
    ("IfcBuildingStorey", "Level"), ("IfcBuilding", "Building"), ("IfcSite", "Site"),
];

/// The words of a class name: "IfcBuildingElementProxy" → "Building
/// element proxy", "IfcBeamStandardCase" → "Beam standard case".
pub fn class_words(class: &str) -> String {
    let mut words = String::new();
    for c in class.strip_prefix("Ifc").unwrap_or(class).chars() {
        if c.is_uppercase() && !words.is_empty() {
            words.push(' ');
            words.push(c.to_ascii_lowercase());
        } else {
            words.push(c);
        }
    }
    words
}

/// The kind `class` shows: its word from [`KINDS`], else its words.
pub fn kind_words(class: &str) -> String {
    KINDS.iter().find(|(c, _)| *c == class).map_or_else(|| class_words(class), |(_, w)| (*w).to_owned())
}

/// A template's Library use, shared by the model editor and the catalogue.
pub fn template_use(primitive: &str, roles: Option<&serde_json::Value>, assembly: bool, meeting: bool) -> Option<&'static str> {
    if !matches!(primitive, "template" | "component" | "junction") { return None; }
    let roles = roles.and_then(serde_json::Value::as_object);
    Some(if roles.is_some_and(|r| r.values().any(|v| v["relation"] == "part_of")) {
        "assembly"
    } else if roles.is_some_and(|r| r.values().any(|v| v["count"] == "many")) {
        "interaction"
    } else if assembly {
        "assembly"
    } else if primitive == "junction" || meeting || roles.is_some_and(|r| r.iter().any(|(key, v)| v["required"].as_bool().unwrap_or(key != "host"))) {
        "detail"
    } else {
        "component"
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_is_words_never_a_raw_class() {
        assert_eq!(kind_words("IfcElementAssembly"), "Assembly");
        assert_eq!(kind_words("IfcSlab"), "Floor / slab");
        assert_eq!(kind_words("IfcFlowController"), "Flow controller");
        assert_eq!(kind_words("IfcBeamStandardCase"), "Beam standard case");
        assert_eq!(class_words("IfcBuildingElementProxy"), "Building element proxy");
        for (class, _) in KINDS {
            assert!(!kind_words(class).starts_with("Ifc"));
        }
    }
}
