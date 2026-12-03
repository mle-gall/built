// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use std::ops::Range;

/// Simple predicates have editable tokens. Keep quoted values together and
/// leave compound expressions available as a single text field.
fn tokens(source: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let mut iter = source.char_indices().peekable();
    while let Some((start, c)) = iter.next() {
        if c.is_whitespace() {
            continue;
        }
        if matches!(c, '(' | ')' | '[' | ']') {
            return vec![0..source.len()];
        }
        if matches!(c, '\'' | '"') {
            if !iter.by_ref().any(|(_, next)| next == c) {
                return vec![0..source.len()];
            }
        } else {
            let operator = |c: char| matches!(c, '<' | '>' | '=' | '!');
            while iter.peek().is_some_and(|(_, next)| {
                !next.is_whitespace()
                    && !matches!(next, '\'' | '"' | '(' | ')' | '[' | ']')
                    && operator(*next) == operator(c)
            }) {
                iter.next();
            }
        }
        let end = iter.peek().map_or(source.len(), |(i, _)| *i);
        if &source[start..end] == "not" {
            return vec![0..source.len()];
        }
        spans.push(start..end);
    }
    spans
}

pub fn condition_field(ui: &mut egui::Ui, source: &str) -> Option<String> {
    let id = ui.make_persistent_id("condition edit");
    let mut edit = ui.data(|d| d.get_temp::<(Range<usize>, String)>(id));
    let mut result = None;
    ui.horizontal_wrapped(|ui| {
        for span in tokens(source) {
            if chip_button(ui, &source[span.clone()]) {
                edit = Some((span.clone(), source[span].to_owned()));
            }
        }
        if quiet(ui, "Edit condition").clicked() {
            edit = Some((0..source.len(), source.into()));
        }
    });
    if let Some((span, text)) = &mut edit {
        let response = ui.add(field(text));
        if quiet(ui, "Apply").clicked()
            || response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
        {
            if source.get(span.clone()).is_some() {
                let mut next = source.to_owned();
                next.replace_range(span.clone(), text);
                result = Some(next);
            }
            edit = None;
        }
    }
    ui.data_mut(|d| {
        if let Some(e) = edit {
            d.insert_temp(id, e);
        } else {
            d.remove::<(Range<usize>, String)>(id);
        }
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chips_preserve_quoted_spaces_and_raw_conditions() {
        let source = "Drawer  == 'Left side' or Drawer=='Both'";
        let spans = tokens(source);
        assert_eq!(
            spans.iter().map(|r| &source[r.clone()]).collect::<Vec<_>>(),
            [
                "Drawer",
                "==",
                "'Left side'",
                "or",
                "Drawer",
                "==",
                "'Both'"
            ]
        );
        let mut edited = source.to_string();
        edited.replace_range(spans[2].clone(), "'Right side'");
        assert_eq!(edited, "Drawer  == 'Right side' or Drawer=='Both'");
        for raw in ["not (on == 1)", "inside(zone)"] {
            assert_eq!(tokens(raw), vec![0..raw.len()]);
        }
    }
}
