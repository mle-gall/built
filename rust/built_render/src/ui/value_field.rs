//! The value field on the geometry (Maxence 2026-11-22) and its readback
//! (review council B1, 2026-11-23).
//!
//! Python passes facts each frame: the tool's caption, its live reading or
//! what is typed, where that sits on the geometry, the tool's start point and
//! the revision of what the value acts on (the document; the camera's lens
//! for Zoom). The decisions are here:
//!
//! - **Commit.** Typing stopped and that revision moved: Enter
//!   applied the value. (Esc or Backspace to empty stop typing without a new
//!   revision.)
//! - **Readback.** The committed value stays on the result: the segment from
//!   the old start to the new one when the tool chains on (Line), else where
//!   the typed value stood.
//! - **The next action ends it:** a pointer move or press on the model, wheel zoom, typing again,
//!   another tool, or any other change to the document (undo included).
use egui::{pos2, Pos2, Rect};

/// The live field: caption, value, typing, anchor.
#[derive(Clone, Debug, PartialEq)]
pub struct Live {
    pub caption: String,
    pub value: String,
    pub typing: bool,
    pub at: Pos2,
    pub start: Option<Pos2>,
}

/// A committed value, read back on the result.
#[derive(Clone, Debug, PartialEq)]
pub struct Readback {
    pub caption: String,
    pub value: String,
    pub at: Pos2,
    /// The segment it measures, on screen, when the tool chained on: the
    /// pill goes beside it, never over it (a post drawn straight up).
    segment: Option<(Pos2, Pos2)>,
    revision: u64,
}

#[derive(Default)]
pub struct ValueField {
    pub live: Option<Live>,
    pub readback: Option<Readback>,
    revision: Option<u64>,
}

/// How far above the result the pill sits (points).
const LIFT: f32 = 22.0;

impl ValueField {
    /// An idle retype stays at the result as subsequent digits arrive.
    pub(super) fn retype_anchor(&self, revision: u64) -> Option<Pos2> {
        if self.revision != Some(revision) {
            return None;
        }
        self.readback.as_ref().map(|r| r.at)
            .or_else(|| self.live.as_ref().filter(|l| l.typing).map(|l| l.at))
    }

    /// One frame's facts. `caption` empty and not typing: no live field.
    pub fn set(&mut self, caption: String, value: String, typing: bool, at: Pos2,
               start: Option<Pos2>, revision: u64) {
        let moved = self.revision.is_some_and(|r| r != revision);
        if let Some(prev) = self.live.as_ref().filter(|p| p.typing && !p.value.is_empty()) {
            if !typing && moved {
                let (at, segment) = match (prev.start, start) {
                    // The tool chains on from the new end: the result is the
                    // segment between the two starts.
                    (Some(a), Some(b)) if a.distance(b) > 4.0 => (pos2((a.x + b.x) / 2.0, (a.y + b.y) / 2.0 - LIFT), Some((a, b))),
                    _ => (prev.at, None),
                };
                self.readback = Some(Readback { caption: prev.caption.clone(), value: prev.value.clone(), at, segment, revision });
            }
        }
        if typing || self.readback.as_ref().is_some_and(|r| r.revision != revision) {
            self.readback = None;
        }
        self.revision = Some(revision);
        self.live = (!caption.is_empty() || typing).then(|| Live { caption, value, typing, at, start });
    }

    /// The next action (a press on the model, another tool): the readback goes.
    pub fn end_readback(&mut self) {
        self.readback = None;
    }

    /// Where the pills go inside `free` (points), `size` each: the readback
    /// first; the live one is dropped when it is not being typed and would
    /// cover the readback.
    pub fn place(&self, free: Rect, size: egui::Vec2) -> (Option<Rect>, Option<Rect>) {
        let put = |at: Pos2| {
            let min = pos2((at.x - size.x / 2.0).clamp(free.min.x, (free.max.x - size.x).max(free.min.x)),
                           (at.y - size.y / 2.0).clamp(free.min.y, (free.max.y - size.y).max(free.min.y)));
            Rect::from_min_size(min, size)
        };
        let back = self.readback.as_ref().map(|r| put(beside(r, size)));
        let live = self.live.as_ref()
            .filter(|l| l.typing || !l.value.is_empty())
            .map(|l| put(l.at))
            .filter(|r| back.is_none_or(|b| self.live.as_ref().is_some_and(|l| l.typing) || !b.expand(2.0).intersects(*r)));
        (back, live)
    }
}

/// Where a readback's pill centres: beside its segment, on the side away
/// from it along the segment's screen normal (up, or right of a vertical
/// one), far enough that the pill clears the line.
fn beside(r: &Readback, size: egui::Vec2) -> Pos2 {
    let Some((a, b)) = r.segment else { return r.at };
    let d = (b - a).normalized();
    let mut n = egui::vec2(-d.y, d.x);
    if n.y > 0.0 || (n.y.abs() < 1e-3 && n.x < 0.0) {
        n = -n;
    }
    let reach = n.x.abs() * size.x / 2.0 + n.y.abs() * size.y / 2.0 + 6.0;
    a + (b - a) / 2.0 + n * reach
}

/// "1 800": a measured length in mm, grouped by thousands.
pub(crate) fn grouped(mm: f64) -> String {
    let n = built_types::show_number((mm * 10.).round() / 10.);
    let (int, frac) = n.split_once('.').map_or((n.as_str(), ""), |(a, b)| (a, b));
    let (sign, digits) = int.strip_prefix('-').map_or(("", int), |d| ("-", d));
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 && digits.len() > 3 {
            out.push(' ');
        }
        out.push(c);
    }
    if frac.is_empty() { format!("{sign}{out}") } else { format!("{sign}{out}.{frac}") }
}

/// The short key a parameter's name gives ("Width" → W), unique among `taken`.
pub(crate) fn key_for(name: &str, taken: &[String]) -> String {
    let letters: Vec<char> = name.chars().filter(|c| c.is_alphanumeric()).collect();
    let Some(first) = letters.first().filter(|c| c.is_alphabetic()) else {
        return name.split_whitespace().collect::<Vec<_>>().join("_");
    };
    let mut key = first.to_uppercase().collect::<String>();
    for c in letters.iter().skip(1) {
        if !taken.iter().any(|t| t == &key) {
            return key;
        }
        key.extend(c.to_lowercase());
    }
    let base = key.clone();
    (2..).map(|i| format!("{base}{i}")).find(|k| !taken.iter().any(|t| t == k)).unwrap_or(base)
}

/// What the choices in the popup do, said once: the parts that move, the
/// parts that stretch, and where the measured value goes.
pub(crate) fn consequence(split: &serde_json::Value, moves: usize, by_type: bool, types: usize, distance: Option<f64>) -> String {
    let words = |k: &str| split[k].as_str().unwrap_or("").to_owned();
    let mut out = Vec::new();
    let moving = match moves {
        0 => words("second"),
        1 => words("first"),
        _ => [words("first"), words("second")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" and "),
    };
    if !moving.is_empty() {
        out.push(format!("{moving} {}.", if moves == 2 { "move apart" } else { "move" }));
    }
    let stretch = words("split");
    if !stretch.is_empty() {
        out.push(format!("{stretch} stretch{}.", if stretch.contains(" and ") || stretch.contains('×') { "" } else { "es" }));
    }
    if let Some(mm) = distance {
        let v = grouped(mm);
        out.push(match (by_type, types) {
            (true, 0) => format!("{v} becomes type {v}."),
            (true, _) => format!("Every type starts at {v}."),
            (false, _) => format!("Each copy keeps {v} until it is changed."),
        });
    }
    out.join(" ")
}

/// The popup state: name, which face moves, set by (0 Type, 1 Each copy).
pub(crate) type DimensionDraft = (String, usize, usize);
pub(crate) fn dimension_draft_id() -> egui::Id { egui::Id::new("template dimension draft") }

/// A named dimension is set where its second face was picked.
pub(crate) fn template_dimension(ctx: &egui::Context, anchor: Pos2, distance: Option<f64>, split: &serde_json::Value, taken: &[String], types: usize, out: &mut Vec<String>) {
    use super::{kit, tokens};
    let area = egui::Area::new("template dimension".into()).order(egui::Order::Foreground)
        .fixed_pos(anchor + egui::vec2(16., -24.)).constrain(true).show(ctx, |ui| {
        kit::drawer_frame().show(ui, |ui| {
            ui.set_width(330.);
            let id = dimension_draft_id();
            let fresh = ui.data(|d| d.get_temp::<DimensionDraft>(id)).is_none();
            let (mut name, mut moves, mut scope) = ui.data(|d| d.get_temp::<DimensionDraft>(id)).unwrap_or_default();
            kit::popover_head(ui, "Make a parameter", "Enter · Esc");
            // A narrow label column: the three Moves segments need the room.
            let row = |ui: &mut egui::Ui, label: &str, body: &mut dyn FnMut(&mut egui::Ui)| {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(58., tokens::CONTROL_H), egui::Sense::hover());
                    ui.painter().text(egui::pos2(r.min.x + 4., r.center().y), egui::Align2::LEFT_CENTER, label, tokens::meta(), tokens::DIM);
                    body(ui);
                });
            };
            let field_id = ui.make_persistent_id("dimension parameter name");
            let key = key_for(name.trim(), taken);
            let mut entry = None;
            row(ui, "Name", &mut |ui| {
                let k = if name.trim().is_empty() { String::new() } else { format!("key {key}") };
                let kw = ui.painter().layout_no_wrap(k.clone(), tokens::meta(), tokens::FAINT).size().x + 6.;
                // Focus stays here: Tab and ⇧Tab change the choices below.
                let r = ui.add(kit::field(&mut name).id(field_id).lock_focus(true).hint_text("Width").desired_width(ui.available_width() - kw));
                ui.label(egui::RichText::new(k).font(tokens::meta()).color(tokens::FAINT));
                entry = Some(r);
            });
            let entry = entry.expect("name row");
            if entry.has_focus() {
                if ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::Tab)) { moves = (moves + 1) % 3 }
                if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab)) { scope = 1 - scope }
            }
            name.retain(|c| c != '\t');
            if fresh { entry.request_focus(); }
            row(ui, "Set by", &mut |ui| {
                if let Some(i) = kit::segmented(ui, &["Type", "Each copy"], scope, ui.available_width()) { scope = i; }
            });
            let faces: Vec<&str> = split["faces"].as_array().map(|f| f.iter().filter_map(|v| v.as_str()).collect()).unwrap_or_default();
            let (first, second) = (faces.first().copied().unwrap_or("First face"), faces.get(1).copied().unwrap_or("Second face"));
            row(ui, "Moves", &mut |ui| {
                if let Some(i) = kit::segmented(ui, &[second, first, "Both"], moves, ui.available_width()) { moves = i; }
            });
            if let Some(at) = split["at"].as_f64() {
                row(ui, "Split at", &mut |ui| {
                    let halfway = split["fraction"].as_f64().is_none_or(|f| (f - 0.5).abs() < 1e-3);
                    let where_ = if halfway { format!("halfway · {}", grouped(at)) } else { format!("{} from the {}", grouped(at), first.to_lowercase()) };
                    ui.label(egui::RichText::new(where_).font(tokens::body()).color(tokens::INK));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(egui::RichText::new("drag the plane").font(tokens::meta()).color(tokens::FAINT));
                    });
                });
            }
            let says = consequence(split, moves, scope == 0, types, distance);
            if !says.is_empty() {
                ui.add(egui::Label::new(egui::RichText::new(says).font(tokens::meta()).color(tokens::DIM)).wrap());
            }
            let enter = entry.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                out.push(format!("panel:{}", serde_json::json!(["template.dimension_cancel", null])));
                ui.data_mut(|d| d.remove::<DimensionDraft>(id));
                return;
            }
            if enter && !name.trim().is_empty() {
                let scope = ["type", "copy"][scope];
                let moves = ["second", "first", "both"][moves];
                out.push(format!("panel:{}", serde_json::json!(["template.dimension", {"name": name.trim(), "key": key, "scope": scope, "moves": moves}])));
                ui.data_mut(|d| d.remove::<DimensionDraft>(id));
            } else {
                if enter { entry.request_focus(); }
                ui.data_mut(|d| d.insert_temp(id, (name, moves, scope)));
            }
        });
    });
    super::kit::overlay_hit(ctx, area.response.rect);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::vec2;

    fn typed(f: &mut ValueField, v: &str, rev: u64, start: Option<Pos2>) {
        f.set("Length".into(), v.into(), true, pos2(400., 300.), start, rev);
    }

    #[test]
    fn retyping_without_an_anchor_reuses_the_committed_result() {
        let mut f = ValueField::default();
        let at = pos2(350., 240.);
        f.set("Distance".into(), "2 m".into(), true, at, None, 7);
        f.set(String::new(), String::new(), false, Pos2::ZERO, None, 8);
        assert_eq!(f.retype_anchor(8), Some(at));
        for text in ["3 m", "30 m"] {
            f.set("Distance".into(), text.into(), true, f.retype_anchor(8).unwrap(), None, 8);
        }
        f.set(String::new(), String::new(), false, Pos2::ZERO, None, 9);
        let result = f.readback.as_ref().unwrap();
        assert_eq!((&*result.value, result.at), ("30 m", at));
        assert_eq!(f.retype_anchor(10), None);
    }

    #[test]
    fn enter_keeps_the_committed_value_on_the_result() {
        let mut f = ValueField::default();
        let a = pos2(300., 650.);
        f.set("Length".into(), "1.10 m".into(), false, pos2(360., 640.), Some(a), 7);
        typed(&mut f, "2.35 m", 7, Some(a));
        // Enter: the line chains on from the new end; the live reading is 0.
        let b = pos2(500., 700.);
        f.set("Length".into(), "0.00 m".into(), false, b, Some(b), 8);
        let r = f.readback.clone().expect("readback after Enter");
        assert_eq!(r.value, "2.35 m");
        assert_eq!(r.at, pos2(400., 675. - LIFT));
        // Moving the pointer keeps it (no action yet).
        f.set("Length".into(), "0.40 m".into(), false, pos2(520., 690.), Some(b), 8);
        assert!(f.readback.is_some());
        // The next segment (a new revision) ends it.
        f.set("Length".into(), "0.00 m".into(), false, b, Some(b), 9);
        assert!(f.readback.is_none());
    }

    #[test]
    fn the_readback_never_covers_the_segment_it_reads() {
        let mut f = ValueField::default();
        let size = vec2(170., 30.);
        let free = Rect::from_min_max(pos2(0., 0.), pos2(1600., 900.));
        let line = |r: Rect, a: Pos2, b: Pos2| (0..=20).any(|i| r.contains(a + (b - a) * (i as f32 / 20.0)));
        for (a, b) in [(pos2(400., 500.), pos2(400., 300.)),     // a post straight up
                       (pos2(300., 400.), pos2(700., 400.)),     // a level chord
                       (pos2(300., 500.), pos2(600., 300.))] {   // a rafter
            f.set("Length".into(), "0".into(), false, a, Some(a), 1);
            typed(&mut f, "1500", 1, Some(a));
            f.set("Length".into(), "0".into(), false, b, Some(b), 2);
            let (back, _) = f.place(free, size);
            assert!(!line(back.unwrap(), a, b), "{a:?}→{b:?}: {back:?}");
        }
    }

    #[test]
    fn escape_and_typing_again_leave_no_readback() {
        let mut f = ValueField::default();
        typed(&mut f, "2", 3, None);
        f.set(String::new(), String::new(), false, pos2(0., 0.), None, 3); // Esc: same revision
        assert!(f.readback.is_none());
        typed(&mut f, "2", 3, None);
        f.set(String::new(), String::new(), false, pos2(0., 0.), None, 4); // Enter, tool done
        assert_eq!(f.readback.as_ref().map(|r| r.at), Some(pos2(400., 300.)));
        typed(&mut f, "3", 4, None);
        assert!(f.readback.is_none());
    }

    #[test]
    fn a_stale_live_reading_does_not_cover_the_readback() {
        let mut f = ValueField::default();
        typed(&mut f, "2.35 m", 1, None);
        f.set("Length".into(), "0.00 m".into(), false, pos2(410., 305.), None, 2);
        let free = Rect::from_min_max(pos2(0., 0.), pos2(1280., 800.));
        let (back, live) = f.place(free, vec2(170., 30.));
        assert!(back.is_some() && live.is_none());
        f.set("Length".into(), "1.00 m".into(), false, pos2(700., 500.), None, 2);
        let (back, live) = f.place(free, vec2(170., 30.));
        assert!(back.is_some() && live.is_some());
        f.end_readback();
        assert_eq!(f.place(free, vec2(170., 30.)).0, None);
    }
}
