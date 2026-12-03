// SPDX-License-Identifier: GPL-3.0-or-later
pub fn identifier_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '.')
}
use std::ops::Range;

/// The template supplies parameter and role names and the values seen in
/// this model. Positions and replacement ranges are UTF-8 byte offsets.
#[derive(Default)]
pub struct Vocabulary {
    pub parameters: Vec<String>,
    pub dimensions: Vec<String>,
    pub facts: Vec<String>,
    pub values: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Completion {
    pub replace: Range<usize>,
    pub insert: String,
    pub label: String,
}

const FUNCTIONS: &[(&str, &str)] = &[
    ("abs", "abs(value)"),
    ("min", "min(a, b)"),
    ("max", "max(a, b)"),
    ("clamp", "clamp(value, min, max)"),
    ("round", "round(value, step)"),
    ("floor", "floor(value, step)"),
    ("ceil", "ceil(value, step)"),
    ("pick", "pick(list, value)"),
    ("sum", "sum(ply.dimension)"),
    ("inside", "inside(zone)"),
    ("crosses", "crosses(zone)"),
    ("touches", "touches(zone, tolerance)"),
];

pub fn complete(text: &str, cursor: usize, vocab: &Vocabulary) -> Vec<Completion> {
    let Some(before) = text.get(..cursor) else {
        return Vec::new();
    };
    let after = &text[cursor..];
    let mut quote = None;
    for (i, c) in before.char_indices() {
        match quote {
            Some((q, _)) if c == q => quote = None,
            None if matches!(c, '\'' | '"') => quote = Some((c, i + 1)),
            _ => {}
        }
    }
    let range = match quote {
        Some((q, start)) => start..cursor + after.find(q).unwrap_or(after.len()),
        None => {
            before.trim_end_matches(identifier_char).len()
                ..text.len() - after.trim_start_matches(identifier_char).len()
        }
    };
    let prefix = text[range.start..cursor].to_lowercase();
    let mut choices = Vec::new();
    let mut add = |name: &str, insert: String, label: &str| {
        if name.to_lowercase().starts_with(&prefix) {
            choices.push(Completion {
                replace: range.clone(),
                insert,
                label: label.to_owned(),
            });
        }
    };
    if let Some((q, _)) = quote {
        for value in &vocab.values {
            if !value.contains(q) {
                add(value, value.clone(), value);
            }
        }
    } else {
        for name in vocab
            .parameters
            .iter()
            .chain(&vocab.dimensions)
            .chain(&vocab.facts)
        {
            add(name, name.clone(), name);
        }
        let has_paren = text[range.end..].trim_start().starts_with('(');
        for &(name, signature) in FUNCTIONS {
            add(
                name,
                if has_paren {
                    name.into()
                } else {
                    format!("{name}(")
                },
                signature,
            );
        }
    }
    choices.sort_by(|a, b| a.label.cmp(&b.label));
    choices.dedup();
    choices
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cursor_replaces_whole_token_and_preserves_surrounding_expression() {
        let v = Vocabulary {
            parameters: vec!["gap".into()],
            dimensions: vec!["host.width".into()],
            facts: vec!["tags".into()],
            values: vec!["Fire rated".into()],
        };
        for (text, cursor, insert, range) in [
            ("gap + gaX", 8, "gap", 6..9),
            ("host.w + gap", 6, "host.width", 0..6),
            ("tags has 'Fi'", 12, "Fire rated", 10..12),
            ("ta", 2, "tags", 0..2),
            ("cl", 2, "clamp(", 0..2),
            ("min(a, b)", 2, "min", 0..3),
        ] {
            assert!(complete(text, cursor, &v)
                .iter()
                .any(|c| c.insert == insert && c.replace == range));
        }
        assert!(complete("é", 1, &v).is_empty());
    }
}
