// SPDX-License-Identifier: GPL-3.0-or-later
//! Controls of the in-place template editor (option A boards): a popover
//! head with its keys, a section caption with its add action, a parameter
//! row, labels on the geometry and the Try cell of a type row.
use super::*;

/// A popover's head: the title at the leading edge, the keys that finish
/// it ("Enter · Esc") faint at the trailing edge.
pub fn popover_head(ui: &mut egui::Ui, title: &str, keys: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let k = ui.painter().layout_no_wrap(keys.to_owned(), meta(), FAINT);
    let kx = r.max.x - k.size().x;
    leading(ui.painter(), r, kx, k, FAINT);
    let t = super::fit(ui, title, strong(TYPE_BODY), INK, (kx - r.min.x - SPACE_S).max(40.0), 1);
    leading(ui.painter(), r, r.min.x, t, INK);
}

/// A section of an inspector: its caption, and at the trailing edge a
/// quiet add action ("+ Parameter"). Returns whether the action was clicked.
pub fn section_head(ui: &mut egui::Ui, title: &str, action: &str) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
    let g = ui.painter().layout_no_wrap(title.to_owned(), caption_font(), DIM);
    leading(ui.painter(), r, r.min.x + SPACE_S, g, DIM);
    if action.is_empty() {
        return false;
    }
    let label = format!("+ {action}");
    let w = ui.painter().layout_no_wrap(label.clone(), meta(), INK).size().x + 20.0;
    let at = Rect::from_min_size(pos2(r.max.x - w, r.center().y - CONTROL_H / 2.0), vec2(w, CONTROL_H));
    ui.scope_builder(egui::UiBuilder::new().max_rect(at), |ui| chip_button(ui, &label)).inner
}

/// The trailing part of a section head as a link ("4 types · Open table ›").
pub fn section_link(ui: &mut egui::Ui, title: &str, note: &str, link: &str) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
    let g = ui.painter().layout_no_wrap(title.to_owned(), caption_font(), DIM);
    leading(ui.painter(), r, r.min.x + SPACE_S, g, DIM);
    let l = ui.painter().layout_no_wrap(format!("{link} ›"), meta(), ACCENT);
    let n = (!note.is_empty()).then(|| ui.painter().layout_no_wrap(format!("{note} · "), meta(), FAINT));
    let lx = r.max.x - SPACE_S - l.size().x;
    let hit = Rect::from_min_max(pos2(lx - 2.0, r.min.y), pos2(r.max.x, r.max.y));
    let resp = ui.interact(hit, ui.id().with(("section link", title)), Sense::click());
    let ink = if resp.hovered() { PRIMARY_HOVER } else { ACCENT };
    leading(ui.painter(), r, lx, l, ink);
    if let Some(n) = n {
        leading(ui.painter(), r, lx - n.size().x, n, FAINT);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// How a parameter is set, as a word that cycles on click (Type → Each
/// copy). A formula is read only: it is set by what it reads.
pub fn set_by_word(ui: &mut egui::Ui, word: &str, cycles: bool) -> bool {
    let g = ui.painter().layout_no_wrap(word.to_owned(), meta(), if cycles { ACCENT } else { FAINT });
    let (rect, resp) = ui.allocate_exact_size(vec2(62.0, CONTROL_H), if cycles { Sense::click() } else { Sense::hover() });
    let st = state_of(&resp, false, true);
    if cycles {
        paint_state(ui, rect, st, R_ROW);
    }
    leading(ui.painter(), rect, rect.min.x + 4.0, g, if cycles { ACCENT } else { FAINT });
    let resp = if cycles { resp.on_hover_text("Set by the type, or by each copy · click to switch") } else { resp };
    cycles && resp.clicked()
}

/// A label on the geometry: a small tinted chip with its text, painted
/// where a part or plane is (`tone`: ACCENT for a preview, ERROR for a
/// failure, WARN for a part that takes no role). Returns its rect.
pub fn geometry_tag(painter: &egui::Painter, at: Pos2, text: &str, tone: Color32) -> Rect {
    let g = painter.layout_no_wrap(text.to_owned(), meta(), BRIGHT);
    let rect = Rect::from_min_size(at, g.size() + vec2(12.0, 6.0));
    let fill = Color32::from_rgba_unmultiplied(tone.r(), tone.g(), tone.b(), 215);
    painter.rect_filled(rect, CornerRadius::same(R_INSET), fill);
    painter.galley(rect.min + vec2(6.0, 3.0), g, BRIGHT);
    rect
}

/// A plane in the viewport: a translucent quad with a dashed rim.
pub fn plane_quad(painter: &egui::Painter, corners: &[Pos2], tone: Color32) {
    if corners.len() != 4 {
        return;
    }
    let fill = Color32::from_rgba_unmultiplied(tone.r(), tone.g(), tone.b(), 46);
    painter.add(egui::Shape::convex_polygon(corners.to_vec(), fill, Stroke::NONE));
    for i in 0..4 {
        painter.extend(egui::Shape::dashed_line(&[corners[i], corners[(i + 1) % 4]], Stroke::new(1.2_f32, tone), 6.0, 4.0));
    }
}

/// A type's Try result: "✓ fits" or "× " and the failing term.
pub fn try_cell(ui: &mut egui::Ui, width: f32, failure: Option<&str>) {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, PROP_H + 2.0), Sense::hover());
    let (text, ink) = match failure {
        None => ("✓ fits".to_owned(), OK),
        Some(why) => (format!("× {why}"), ERROR),
    };
    let g = super::fit(ui, &text, meta(), ink, width - 6.0, 1);
    leading(ui.painter(), rect, rect.min.x + 4.0, g, ink);
    if let Some(why) = failure {
        resp.on_hover_text(why);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_head_and_popover_head_paint_their_words() {
        let ctx = crate::ui::test_context();
        let mut seen = Vec::new();
        for _ in 0..2 {
            let out = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    popover_head(ui, "Make a parameter", "Enter · Esc");
                    section_head(ui, "Parameters", "Parameter");
                    section_link(ui, "Types", "4 types", "Open table");
                    set_by_word(ui, "Type", true);
                    try_cell(ui, 120.0, Some("Right legs need W ≥ 990"));
                });
            });
            seen = out.shapes.into_iter().filter_map(|s| match s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            }).collect::<Vec<_>>();
        }
        for want in ["Make a parameter", "Enter · Esc", "Parameters", "+ Parameter", "Open table ›", "4 types · ", "Type"] {
            assert!(seen.iter().any(|s| s == want), "{want:?} in {seen:?}");
        }
    }
}
