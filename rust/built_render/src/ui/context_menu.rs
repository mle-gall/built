//! The viewport right-click menu (docs/context-menu.md; Python builds it in
//! viewport_menu.rs). There is no More › and there are no submenus.
//! A header names what was hit and where it is filed. Each row is one verb,
//! or a family of verbs as segments ("Intersect: Model | Selection |
//! Context"). A click reports `ctx:<id>` and closes the menu.
//!
//! The menu opens at the pointer. It flips left when it would cover the
//! project dock, and it moves up to stay above the bottom bar.

use super::*;

/// One verb: (id, label, key hint, enabled, checked: -1 none / 0 / 1).
pub type Seg = (String, String, String, bool, i8);

/// A row: a family label ("" for a plain row) and its verbs.
pub type Row = (String, Vec<Seg>);

pub struct Menu {
    at: Pos2,
    title: String,
    subtitle: String,
    rows: Vec<Row>,
}

/// The width of the menu (points) and the least a segmented row gives its
/// family label.
const WIDTH: f32 = 272.0;
const FAMILY_W: f32 = 84.0;

/// The column a family label takes: what the label measures (12 points in,
/// 12 before the first segment), at least `FAMILY_W`. A type row's label is
/// an item's name ("Rectangular section"), not a short verb.
fn family_column(label_width: f32) -> f32 {
    (label_width + 24.0).max(FAMILY_W)
}

impl Ui {
    /// Python's menu for the right-click at (x, y); no rows closes it.
    pub fn set_context_menu(&mut self, x: f32, y: f32, title: String, subtitle: String, rows: Vec<Row>) {
        self.ctx_menu = (!rows.is_empty()).then(|| Menu { at: pos2(x, y), title, subtitle, rows });
    }

    pub fn context_menu_open(&self) -> bool { self.ctx_menu.is_some() }

    pub fn close_context_menu(&mut self) { self.ctx_menu = None; }

    /// The row labels as drawn, for tests and harnesses ("Hide",
    /// "Intersect: Model | Selection | Context").
    pub fn context_menu_rows(&self) -> Vec<String> {
        self.ctx_menu.as_ref().map_or_else(Vec::new, |m| m.rows.iter().map(|(family, segs)| {
            if family.is_empty() {
                segs.first().map_or(String::new(), |s| s.1.clone())
            } else {
                format!("{family}: {}", segs.iter().map(|s| s.1.as_str()).collect::<Vec<_>>().join(" | "))
            }
        }).collect())
    }

    pub(super) fn context_menu(&mut self, ctx: &egui::Context, screen: Rect) {
        let Some(menu) = &self.ctx_menu else { return };
        // Last frame's size places it: flipped left off the dock, up off
        // the bottom bar, never over the top bar.
        let right = self.free_right(ctx, screen);
        // Keep every segment readable, including the five selection queries
        // available on a mixed selection. Narrow viewports keep hover labels.
        let desired_width = ctx.fonts(|fonts| {
            menu.rows.iter().filter(|(_, verbs)| verbs.len() > 1).fold(WIDTH, |width, (family, verbs)| {
                let family_width = if family.is_empty() { 0.0 } else {
                    family_column(fonts.layout_no_wrap(family.clone(), body(), DIM).size().x)
                };
                let padding = if family.is_empty() { 24.0 } else { 10.0 };
                let longest = verbs.iter().map(|seg|
                    fonts.layout_no_wrap(seg.1.clone(), body(), INK).size().x
                ).fold(0.0_f32, f32::max);
                let columns = if family.is_empty() { verbs.len().min(2) } else { verbs.len() };
                width.max(family_width + columns as f32 * (longest + padding))
            })
        });
        let width = desired_width.min((right - screen.min.x - 2.0 * GUT - 12.0).max(WIDTH));
        let size = ctx.memory(|m| m.area_rect(egui::Id::new("ctx_menu"))).map_or(vec2(width + 12.0, 300.0), |r| r.size());
        let mut x = menu.at.x + 2.0;
        if x + size.x > right && menu.at.x - size.x - 2.0 > GUT {
            x = menu.at.x - size.x - 2.0;
        }
        x = x.clamp(screen.min.x + GUT, (right - width - 12.0).max(screen.min.x + GUT));
        let bottom = if self.review { screen.max.y - GUT } else { screen.max.y - BOT_H - GUT };
        let y = (menu.at.y + 2.0).min(bottom - size.y).max(TOP_H + GUT);
        let mut clicked: Option<String> = None;
        egui::Area::new(egui::Id::new("ctx_menu"))
            .fixed_pos(pos2(x, y))
            .order(egui::Order::Tooltip)
            .show(ctx, |ui| {
                glass(Surface::Raised).inner_margin(Margin::same(6)).show(ui, |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing = vec2(0.0, 1.0);
                    clicked = menu_contents(ui, width, &menu.title, &menu.subtitle, &menu.rows, &[]);
                });
            });
        if let Some(id) = clicked {
            self.ctx_menu = None;
            if self.sheets.shown {
                if let Some(command) = id.strip_prefix("page:") {
                    self.page.command(command, &mut self.actions);
                } else {
                    self.actions.push(id);
                }
            } else {
                self.actions.push(format!("ctx:{id}"));
            }
        }
    }
}

pub(super) fn menu_contents(ui: &mut egui::Ui, width: f32, heading: &str, subtitle: &str,
    rows: &[Row], reasons: &[(String, String, String)]) -> Option<String> {
    let mut clicked = None;
    // The header: what was hit, and where it is filed.
    ui.add_space(SPACE_XS);
    let title = ui.painter().layout_no_wrap(heading.to_owned(), strong(TYPE_BODY), INK);
    let mut job = egui::text::LayoutJob::single_section(subtitle.to_owned(), egui::TextFormat {
        font_id: meta(), color: FAINT, ..Default::default() });
    job.wrap = egui::text::TextWrapping { max_width: width - 24.0, max_rows: 1, break_anywhere: true,
                                          overflow_character: Some('…') };
    let sub = ui.painter().layout_job(job);
    let h = title.size().y + if subtitle.is_empty() { 0.0 } else { sub.size().y + 2.0 } + 8.0;
    let (r, _) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
    ui.painter().galley(pos2(r.min.x + 12.0, r.min.y + 3.0), title.clone(), INK);
    if !subtitle.is_empty() {
        ui.painter().galley(pos2(r.min.x + 12.0, r.min.y + 5.0 + title.size().y), sub, FAINT);
    }
    divider(ui);
    for (i, (family, segs)) in rows.iter().enumerate() {
        if family == "-" { divider(ui); continue; }
        if family.is_empty() && segs.len() == 1 {
            let Some((id, label, key, enabled, checked)) = segs.first() else { continue };
            let lane = if *checked >= 0 { "check" } else { "" };
            let item = (id.clone(), label.clone(), key.clone(), lane.to_owned(), *checked, *enabled);
            let response = menu_row_resp(ui, &item).0;
            if response.clicked() && *enabled { clicked = Some(id.clone()); }
            if let Some((_, _, why)) = reasons.iter().find(|(verb, _, why)| verb == id && !why.is_empty()) {
                response.on_hover_text(why);
            }
        } else if family.is_empty() {
            for pair in segs.chunks(2) {
                if let Some(id) = segment_row(ui, family, pair) { clicked = Some(id); }
            }
        } else if let Some(id) = segment_row(ui, family, segs) {
            clicked = Some(id);
        }
        // Repeat stands apart from the verbs under it.
        if i == 0 && rows.len() > 1 && segs.first().is_some_and(|s| s.0 == "repeat") {
            divider(ui);
        }
    }
    clicked
}

fn divider(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 7.0), Sense::hover());
    ui.painter().hline(r.x_range().shrink(6.0), r.center().y, Stroke::new(1.0_f32, EDGE));
}

/// A family of verbs on one row: its name, then each verb as a segment
/// sharing the rest of the width. Returns the verb clicked.
pub(super) fn segment_row(ui: &mut egui::Ui, family: &str, segs: &[Seg]) -> Option<String> {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
    // A family ("Intersect") names the row and its segments are its
    // options, centred; without one ("Make group | Make component…") each
    // segment is a verb of its own, read from the left like a row.
    let plain = family.is_empty();
    // The label's own width, so it never runs under the first segment; on a
    // narrow menu it gives up at most 45% of the row and is elided.
    let mut column = 0.0;
    if !plain {
        let label = ui.painter().layout_no_wrap(family.to_owned(), body(), DIM);
        column = family_column(label.size().x).min((row.width() * 0.45).max(FAMILY_W));
        let label = if label.size().x > column - 24.0 {
            let mut job = egui::text::LayoutJob::single_section(family.to_owned(), egui::TextFormat {
                font_id: body(), color: DIM, ..Default::default() });
            job.wrap = egui::text::TextWrapping { max_width: column - 24.0, max_rows: 1, break_anywhere: true,
                                                  overflow_character: Some('…') };
            ui.painter().layout_job(job)
        } else { label };
        ui.painter().galley(pos2(row.min.x + 12.0, row.center().y - label.size().y / 2.0), label, DIM);
    }
    let left = row.min.x + column;
    let n = segs.len().max(1) as f32;
    let w = (row.max.x - left) / n;
    let mut out = None;
    for (i, (id, label, _key, enabled, checked)) in segs.iter().enumerate() {
        let r = Rect::from_min_size(pos2(left + w * i as f32, row.min.y), vec2(w, row.height())).shrink2(vec2(1.0, 0.0));
        let sense = if *enabled { Sense::click() } else { Sense::hover() };
        let resp = ui.interact(r, ui.id().with(("seg", id)), sense);
        let st = state_of(&resp, *checked == 1, *enabled);
        paint_state(ui, r, st, R_ROW);
        let ink = if !*enabled { OFF } else if *checked == 1 { BRIGHT } else { INK };
        let g = ui.painter().layout_no_wrap(label.clone(), body(), ink);
        let truncated = g.size().x > r.width() - if plain { 22.0 } else { 6.0 };
        let g = if truncated {
            let mut job = egui::text::LayoutJob::single_section(label.clone(), egui::TextFormat {
                font_id: body(), color: ink, ..Default::default() });
            job.wrap = egui::text::TextWrapping { max_width: r.width() - 6.0, max_rows: 1, break_anywhere: true,
                                                  overflow_character: Some('…') };
            ui.painter().layout_job(job)
        } else { g };
        let at = if plain { pos2(r.min.x + 11.0, r.center().y - g.size().y / 2.0) } else { r.center() - g.size() / 2.0 };
        ui.painter().galley(at, g, ink);
        if i > 0 {
            ui.painter().vline(r.min.x - 1.0, r.y_range().shrink(6.0), Stroke::new(1.0_f32, EDGE));
        }
        if resp.clicked() && *enabled { out = Some(id.clone()); }
        if truncated { resp.on_hover_text(label); }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each text painted by a segment row `width` wide, with its rect.
    fn painted(width: f32, family: &str, segs: &[Seg]) -> Vec<(String, Rect)> {
        let ctx = super::super::test_context();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1280., 800.));
        let mut out = Vec::new();
        for _ in 0..2 {
            let raw = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let frame = ctx.run(raw, |c| {
                egui::Area::new(egui::Id::new("row")).fixed_pos(pos2(10., 10.)).show(c, |ui| {
                    ui.set_width(width);
                    segment_row(ui, family, segs);
                });
            });
            out = frame.shapes.into_iter().filter_map(|s| match s.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.visual_bounding_rect())),
                _ => None,
            }).collect();
        }
        out
    }

    fn sizes() -> Vec<Seg> {
        ["100×50", "120×60", "150×100", "200×100", "More…"].iter().enumerate()
            .map(|(i, l)| (format!("types.swap.{i}"), (*l).to_owned(), String::new(), true, if i == 1 { 1 } else { -1 }))
            .collect()
    }

    /// A type row's label is an item's name: it ends before the first size
    /// chip begins, at the width the menu gives it and on a narrow one
    /// (polish 2026-12-03, template-core lane's finding).
    #[test]
    fn a_family_label_never_runs_under_its_first_segment() {
        for width in [700., WIDTH] {
            let texts = painted(width, "Rectangular section", &sizes());
            let label = texts.iter().find(|(t, _)| t.starts_with("Rectangular") || t.starts_with("Rect")).expect("label");
            let first = texts.iter().find(|(t, _)| t.starts_with("100") || t.starts_with('1')).expect("first chip");
            assert!(label.1.max.x < first.1.min.x, "{width}: {label:?} overlaps {first:?}");
        }
        // Short families keep the old column.
        let texts = painted(WIDTH, "Flip along", &[("x".into(), "Red".into(), String::new(), true, -1)]);
        let red = texts.iter().find(|(t, _)| t == "Red").unwrap();
        assert!(red.1.min.x > 10. + FAMILY_W);
    }
}
