// SPDX-License-Identifier: GPL-3.0-or-later
//! A condition (a part's Show when, a role's Takes) as chips: each name,
//! operator and value is a chip that edits its own span of the text; the
//! clauses of a compound condition are joined by their `and` / `or` words,
//! which a click swaps. Every edit replaces a span of the raw text, so the
//! condition round-trips exactly as typed; what the chips cannot show
//! (grouping, calls) stays one raw chip, still editable as text.
use super::*;
use std::ops::Range;

/// A piece of a condition as shown.
#[derive(Clone, Debug, PartialEq)]
enum Piece {
    /// A name, operator or value: a chip editing this span.
    Chip(Range<usize>),
    /// `and` / `or` between two clauses: a word a click swaps.
    Join(Range<usize>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tok {
    Word,
    Op,
    Text,
    Open,
    Close,
    Comma,
}

/// The tokens of a condition, or None when a quote is not closed.
fn lex(source: &str) -> Option<Vec<(Tok, Range<usize>)>> {
    let mut out = Vec::new();
    let mut iter = source.char_indices().peekable();
    while let Some((start, c)) = iter.next() {
        if c.is_whitespace() {
            continue;
        }
        let kind = match c {
            '(' | '[' => Tok::Open,
            ')' | ']' => Tok::Close,
            ',' => Tok::Comma,
            '\'' | '"' => {
                if !iter.by_ref().any(|(_, next)| next == c) {
                    return None;
                }
                Tok::Text
            }
            _ => {
                let operator = |c: char| matches!(c, '<' | '>' | '=' | '!' | '+' | '-' | '*' | '/' | '%');
                let op = operator(c);
                while iter.peek().is_some_and(|(_, next)| {
                    !next.is_whitespace() && !matches!(next, '\'' | '"' | '(' | ')' | '[' | ']' | ',') && operator(*next) == op
                }) {
                    iter.next();
                }
                if op { Tok::Op } else { Tok::Word }
            }
        };
        let end = iter.peek().map_or(source.len(), |(i, _)| *i);
        out.push((kind, start..end));
    }
    Some(out)
}

/// The chips and joining words of `source`. A condition the chips cannot
/// show (grouping parentheses, a call, a lone `not`) is one chip of all
/// of it.
fn pieces(source: &str) -> Vec<Piece> {
    let whole = || vec![Piece::Chip(0..source.len())];
    let Some(toks) = lex(source) else { return whole() };
    let word = |i: usize| toks.get(i).filter(|t| t.0 == Tok::Word).map(|t| &source[t.1.clone()]);
    let mut out = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let (kind, span) = toks[i].clone();
        match (kind, word(i)) {
            (Tok::Word, Some("and" | "or")) if !out.is_empty() => out.push(Piece::Join(span)),
            // `not in` is one operator; any other `not` is shown raw.
            (Tok::Word, Some("not")) if word(i + 1) == Some("in") => {
                out.push(Piece::Chip(span.start..toks[i + 1].1.end));
                i += 1;
            }
            (Tok::Word, Some("not")) => return whole(),
            (Tok::Open, _) => {
                // A list of values after `in`: a chip per value.
                let after_in = i > 0 && matches!(word(i - 1), Some("in"));
                if !after_in {
                    return whole();
                }
                let close = toks[i..].iter().position(|t| t.0 == Tok::Close).map(|n| n + i);
                let Some(close) = close else { return whole() };
                let inner = &toks[i + 1..close];
                if inner.iter().any(|t| matches!(t.0, Tok::Open | Tok::Op)) {
                    return whole();
                }
                out.extend(inner.iter().filter(|t| t.0 != Tok::Comma).map(|t| Piece::Chip(t.1.clone())));
                i = close;
            }
            (Tok::Close | Tok::Comma, _) => return whole(),
            _ => out.push(Piece::Chip(span)),
        }
        i += 1;
    }
    if matches!(out.last(), Some(Piece::Join(_))) {
        return whole();
    }
    out
}

/// The other joining word.
fn swapped(word: &str) -> &'static str {
    if word == "and" { "or" } else { "and" }
}

/// A condition's chips, its joining words and, for a compound one, its raw
/// text under them. Returns the new text when one was edited.
pub fn condition_field(ui: &mut egui::Ui, source: &str) -> Option<String> {
    let id = ui.make_persistent_id("condition edit");
    let mut edit = ui.data(|d| d.get_temp::<(Range<usize>, String)>(id));
    let mut result = None;
    let shown = pieces(source);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(SPACE_XS, SPACE_XS);
        for piece in &shown {
            match piece {
                Piece::Chip(span) => {
                    if chip_button(ui, &source[span.clone()]) {
                        edit = Some((span.clone(), source[span.clone()].to_owned()));
                    }
                }
                Piece::Join(span) => {
                    let word = &source[span.clone()];
                    let r = quiet(ui, word).on_hover_text(format!("Click for “{}”", swapped(word)));
                    if r.clicked() {
                        let mut next = source.to_owned();
                        next.replace_range(span.clone(), swapped(word));
                        result = Some(next);
                    }
                }
            }
        }
        if quiet(ui, "Edit condition").clicked() {
            edit = Some((0..source.len(), source.into()));
        }
    });
    // A compound condition also reads as typed: what the file keeps.
    if shown.len() > 1 && (shown.iter().any(|p| matches!(p, Piece::Join(_))) || source.contains('(')) {
        let mut job = egui::text::LayoutJob::single_section(source.to_owned(), egui::TextFormat {
            font_id: egui::FontId::monospace(TYPE_META), color: FAINT, ..Default::default() });
        job.wrap.max_width = ui.available_width();
        let g = ui.painter().layout_job(job);
        let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
        ui.painter().galley(r.min, g, FAINT);
    }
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

    fn shown(source: &str) -> Vec<String> {
        pieces(source).into_iter().map(|p| match p {
            Piece::Chip(r) => source[r].to_owned(),
            Piece::Join(r) => format!("<{}>", &source[r]),
        }).collect()
    }

    #[test]
    fn chips_preserve_quoted_spaces_and_raw_conditions() {
        let source = "Drawer  == 'Left side' or Drawer=='Both'";
        assert_eq!(shown(source), ["Drawer", "==", "'Left side'", "<or>", "Drawer", "==", "'Both'"]);
        let Piece::Chip(value) = pieces(source)[2].clone() else { panic!() };
        let mut edited = source.to_string();
        edited.replace_range(value, "'Right side'");
        assert_eq!(edited, "Drawer  == 'Right side' or Drawer=='Both'");
        for raw in ["not (on == 1)", "inside(zone)", "(a or b) and c", "x == 'open", "a and"] {
            assert_eq!(pieces(raw), vec![Piece::Chip(0..raw.len())], "{raw}");
        }
    }

    #[test]
    fn a_compound_condition_is_clauses_joined_by_and_or() {
        let source = "band == 'horizontal' and at in ('bottom', 'top')";
        assert_eq!(shown(source), ["band", "==", "'horizontal'", "<and>", "at", "in", "'bottom'", "'top'"]);
        // Every chip edits its own span: the rest is kept byte for byte.
        let spans: Vec<_> = pieces(source).into_iter().filter_map(|p| match p { Piece::Chip(r) => Some(r), _ => None }).collect();
        let mut edited = source.to_string();
        edited.replace_range(spans[6].clone(), "'middle'");
        assert_eq!(edited, "band == 'horizontal' and at in ('bottom', 'middle')");
        let Piece::Join(join) = pieces(source)[3].clone() else { panic!() };
        let mut swapped_text = source.to_string();
        swapped_text.replace_range(join, swapped("and"));
        assert_eq!(swapped_text, "band == 'horizontal' or at in ('bottom', 'top')");
        assert_eq!(shown("w not in (1, 2) or w >= 3"), ["w", "not in", "1", "2", "<or>", "w", ">=", "3"]);
        assert_eq!(shown("direction == 'vertical'"), ["direction", "==", "'vertical'"]);
    }

    #[test]
    fn clicking_the_joining_word_swaps_it() {
        let ctx = crate::ui::test_context();
        let source = "band == 'horizontal' and at in ('bottom', 'top')";
        let frame = |events: Vec<egui::Event>| -> (Rect, Option<String>) {
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600., 300.))), events, ..Default::default() };
            let mut result = None;
            let out = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    if let Some(next) = condition_field(ui, source) {
                        result = Some(next);
                    }
                });
            });
            let mut join = Rect::NOTHING;
            for s in out.shapes {
                if let egui::Shape::Text(t) = s.shape {
                    if t.galley.text() == "and" {
                        join = Rect::from_min_size(t.pos, t.galley.size());
                    }
                }
            }
            (join, result)
        };
        frame(vec![]);
        let (join, _) = frame(vec![]);
        assert!(join.is_positive(), "the joining word is painted");
        let at = join.center();
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(vec![egui::Event::PointerMoved(at), press(true)]);
        let (_, result) = frame(vec![press(false)]);
        assert_eq!(result.as_deref(), Some("band == 'horizontal' or at in ('bottom', 'top')"));
    }
}
