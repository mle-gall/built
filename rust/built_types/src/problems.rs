// SPDX-License-Identifier: GPL-3.0-or-later
//! The words of the Junctions › Problems view: one table from a failure's
//! key (the criterion a junction misses, or a row's state when it names no
//! criterion) to the heading a person reads. Every heading and every
//! fallback term comes from here, never from a key with its underscores
//! replaced.

/// (key, heading). Headings stay short: the dock shows them on one row.
/// Keys are the `criterion` a reason carries, then the row
/// states that stand in for one.
const HEADINGS: &[(&str, &str)] = &[
    // A Repeat a member was bound to lost the copy (made shorter).
    ("copy_gone", "Repeat copy removed"),
    // A role no member fills any more.
    ("role", "Member missing"),
    ("detail_missing", "Detail removed"),
    ("stations", "No stations left"),
    ("expression", "Formula error"),
    ("part", "Part cannot be made"),
    ("limit", "Value at its limit"),
    // A check the detail's template states (templates: `checks`).
    ("check", "Detail check not met"),
    // Terms of the detail's rule the meeting misses (meetings.rs).
    ("meeting", "Members no longer meet"),
    ("arrangement", "Different arrangement"),
    ("class", "Member of another class"),
    ("profile", "Section not in detail"),
    ("types", "Type not in the detail"),
    ("size", "Size out of range"),
    ("face", "Met on another face"),
    ("end", "Met at another end"),
    ("angle", "Angle out of range"),
    ("mirror", "Mirror of the detail"),
    ("overlap", "Lap too short"),
    ("cover", "Too little cover"),
    ("offset", "Offset out of range"),
    ("gap", "Gap out of range"),
    // Hosted openings.
    ("wall_path", "Wall path unreadable"),
    ("wall_edge", "Opening past wall edge"),
    ("wall_faces", "Wall faces hand-edited"),
    ("opening_overlap", "Openings overlap"),
    // Row states, for a reason that names no criterion.
    ("lost", "Member lost"),
    ("failed", "Could not be made"),
    ("outside", "Outside its detail"),
    ("cut_misses", "Cut misses its target"),
    ("stale", "Out of date"),
    ("ref_lost", "Reference lost"),
    ("end_unresolved", "End not found"),
    ("invalid_profile", "Section cannot be drawn"),
    // Sheets: a hand annotation whose model point is gone (sheet sets, G1).
    ("annotation_lost", "Annotation lost its point"),
];

/// The heading for a failure key. An unknown key (a newer file, a plugin's
/// criterion) still reads as words: its first letter upper case, `_` as
/// spaces.
pub fn heading(key: &str) -> String {
    if let Some((_, words)) = HEADINGS.iter().find(|(k, _)| *k == key) {
        return (*words).to_owned();
    }
    let mut words = key.replace('_', " ");
    if let Some(first) = words.get(..1) {
        words = first.to_uppercase() + &words[1..];
    }
    words
}

/// The failed term of a row whose reason says nothing in words: its
/// heading, with the state when the state is not already the key.
pub fn term(state: &str, criterion: Option<&str>) -> String {
    match criterion.filter(|c| *c != state) {
        Some(c) => format!("{} · {}", heading(state), heading(c).to_lowercase()),
        None => heading(state),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_heading_reads_as_words() {
        for (key, words) in HEADINGS {
            assert!(!words.contains('_'), "{key}");
            assert!(words.chars().next().is_some_and(char::is_uppercase), "{key}");
            assert!(words.chars().count() <= 24, "{key}: a heading fits the dock");
            assert_ne!(heading(key), key.replace('_', " "), "{key} reads as its key");
        }
        assert_eq!(heading("copy_gone"), "Repeat copy removed");
        let keys: std::collections::HashSet<_> = HEADINGS.iter().map(|(k, _)| k).collect();
        assert_eq!(keys.len(), HEADINGS.len(), "one heading per key");
    }

    #[test]
    fn an_unknown_key_still_reads_as_words() {
        assert_eq!(heading("plugin_rule"), "Plugin rule");
        assert_eq!(heading(""), "");
        assert_eq!(term("outside", Some("size")), "Outside its detail · size out of range");
        assert_eq!(term("lost", Some("lost")), "Member lost");
        assert_eq!(term("failed", None), "Could not be made");
    }

    /// Every criterion the junction code writes has a heading: a new one
    /// added without its words fails here.
    #[test]
    fn every_criterion_written_in_the_code_has_a_heading() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../built_core/src");
        let mut missing = Vec::new();
        let pattern = ["\"criterion\":\"", "\"criterion\": \"", "json!(\"", "Err(\""];
        for file in ["live/junction.rs", "live/meetings.rs", "live/junction/hosting.rs", "hosted_openings.rs"] {
            let text = std::fs::read_to_string(root.join(file)).unwrap();
            for line in text.lines().filter(|l| l.contains("criterion") || l.contains("Ok(Err(\"") || l.contains("\"wall_edge\"") || l.contains("\"wall_faces\"")) {
                for p in pattern {
                    for piece in line.split(p).skip(1) {
                        let key: String = piece.chars().take_while(|c| c.is_ascii_lowercase() || *c == '_').collect();
                        if !key.is_empty() && piece[key.len()..].starts_with('"') && !HEADINGS.iter().any(|(k, _)| *k == key) {
                            missing.push(format!("{file}: {key}"));
                        }
                    }
                }
            }
        }
        // Rule terms (meetings::miss): their names are the rule's keys.
        let meetings = std::fs::read_to_string(root.join("live/meetings.rs")).unwrap();
        for piece in meetings.split("miss(\"").skip(1) {
            let key: String = piece.chars().take_while(|c| c.is_ascii_lowercase() || *c == '_').collect();
            if !HEADINGS.iter().any(|(k, _)| *k == key) {
                missing.push(format!("meetings.rs miss: {key}"));
            }
        }
        missing.sort();
        missing.dedup();
        assert!(missing.is_empty(), "criteria without a heading: {missing:?}");
    }
}
