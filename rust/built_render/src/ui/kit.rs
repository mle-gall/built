//! Shared egui controls for Built.
//!
//! Every inline control is `CONTROL_H` high and centres its text with
//! [`centered`], so a row of them shares one baseline. State looks come from
//! [`paint_state`]: hover and press are neutral washes, selection is a quiet
//! accent wash (rows add a leading marker), focus is a thin ring outside the
//! control and never a fill.
mod condition;
pub use condition::condition_field;
mod bevel_curve;
pub use bevel_curve::CurveEditor;
pub mod view_gizmo;
pub mod type_list;
pub mod schedule_table;
pub use schedule_table::{schedule_table, ScheduleEvent, ScheduleTable};
mod editor;
pub use editor::{geometry_tag, plane_quad, popover_head, section_head, section_link, set_by_word, try_cell};
/// Register a floating field outside the fixed dock and drawer with native pointer routing.
/// A popup that hangs from a panel (a dropdown's list, a row's menu) is
/// drawn just above that panel, every frame it is open. egui raises a
/// layer that was pressed and one that just appeared with a stable sort:
/// when both happen in one pass (a quick click while the app is busy, as a
/// sheet redraws after its scale changed) the panel could stay on top and
/// hide the list until the window closed.
pub(crate) fn hang(ctx: &egui::Context, panel: egui::LayerId, popup: egui::LayerId) {
    if panel != popup && panel.order == popup.order {
        ctx.set_sublayer(panel, popup);
    }
}

pub(crate) fn overlay_hit(ctx: &egui::Context, rect: egui::Rect) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<egui::Rect>>(egui::Id::new("editor overlay hits")).push(rect));
}

pub use type_list::{filter_chip, split_type, type_grid, type_list, GridEvent, TypeEvent, TypeGrid, TypeList};
use super::tokens::*;
use egui::{pos2, vec2, Color32, CornerRadius, Pos2, Rect, Sense, Stroke};

/// Glass and insets shared by operation and pinned drawers.
pub fn drawer_frame() -> Glass {
    super::glass(super::Surface::Panel).inner_margin(egui::Margin::same(SPACE_M as i8))
}

pub(super) fn drawer(ctx: &egui::Context, bounds: Rect, body: impl FnOnce(&mut egui::Ui)) {
    egui::Area::new("drawer".into()).constrain(false)
        .pivot(egui::Align2::LEFT_BOTTOM).fixed_pos(bounds.left_bottom())
        .order(egui::Order::Foreground).show(ctx, |ui| {
            drawer_frame().show(ui, |ui| {
                ui.set_width((bounds.width() - 2. * SPACE_M).max(100.));
                body(ui);
            });
        });
}

/// The egui style every Built context starts from: the kit's state looks for
/// egui's own widgets (text fields, numbers, choices).
pub fn install_style(s: &mut egui::Style) {
    s.interaction.tooltip_delay = 0.25;
    s.visuals = egui::Visuals::dark();
    s.animation_time = MOTION_QUICK;
    s.visuals.window_fill = POPOVER;
    s.visuals.panel_fill = PANEL;
    s.visuals.override_text_color = Some(INK);
    s.visuals.popup_shadow = egui::Shadow {
        offset: [0, 4],
        blur: 12,
        spread: 0,
        color: POP_SHADOW,
    };
    s.visuals.window_stroke = Stroke::new(1.0_f32, EDGE);
    s.visuals.window_corner_radius = CornerRadius::same(R_CONTROL);
    s.spacing.item_spacing = vec2(SPACE_XS, SPACE_XS);
    s.spacing.button_padding = vec2(8.0, 4.0);
    s.spacing.interact_size.y = CONTROL_H;
    s.visuals.extreme_bg_color = FIELD;
    let w = &mut s.visuals.widgets;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, DIVIDER);
    // At rest a field is a quiet well: no outline. Hover adds a hairline,
    // focus the accent ring (selection.stroke, one point out: expansion 1).
    w.inactive.bg_stroke = Stroke::NONE;
    w.inactive.weak_bg_fill = CONTROL;
    w.inactive.expansion = 0.0;
    w.hovered.bg_stroke = Stroke::new(1.0_f32, HOVER_EDGE);
    w.hovered.weak_bg_fill = PRESS;
    w.hovered.expansion = 0.0;
    w.active.bg_stroke = Stroke::new(1.0_f32, HOVER_EDGE);
    w.active.weak_bg_fill = THUMB;
    w.active.expansion = FOCUS_GAP;
    w.open.bg_stroke = Stroke::new(1.0_f32, HOVER_EDGE);
    w.open.weak_bg_fill = PRESS;
    for v in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        v.corner_radius = CornerRadius::same(R_ROW);
    }
    s.visuals.selection.stroke = Stroke::new(FOCUS_RING_W, FOCUS_RING);
    s.visuals.selection.bg_fill = ACTIVE;
    s.visuals.text_cursor.stroke = Stroke::new(1.5_f32, BRIGHT);
}

pub mod atoms {
    use super::*;
    /// The visibility eye: open, or closed with a slash.
    pub fn paint_eye(ui: &egui::Ui, r: Rect, on: bool) {
        paint_row_eye(ui, r, i8::from(on));
    }
    pub fn paint_row_eye(ui: &egui::Ui, r: Rect, state: i8) {
        let c = r.center();
        let on = state == 1;
        let col = match state { 2 => FAINT, 1 => DIM, _ => WARN };
        let pts: Vec<Pos2> = (0..=16)
            .map(|i| {
                let t = std::f32::consts::PI * i as f32 / 16.0;
                pos2(c.x - 6.0 * t.cos(), c.y - 3.6 * t.sin())
            })
            .chain((0..=16).map(|i| {
                let t = std::f32::consts::PI * i as f32 / 16.0;
                pos2(c.x + 6.0 * t.cos(), c.y + 3.6 * t.sin())
            }))
            .collect();
        ui.painter()
            .add(egui::Shape::closed_line(pts, Stroke::new(1.2_f32, col)));
        ui.painter().circle_filled(c, 1.8, col);
        if !on {
            ui.painter().line_segment(
                [c + vec2(-6.0, 5.0), c + vec2(6.0, -5.0)],
                Stroke::new(1.3_f32, col),
            );
        }
    }

    /// The lock: shackle closed when locked, open when not.
    pub fn paint_lock(ui: &egui::Ui, r: Rect, on: bool) {
        paint_row_lock(ui, r, i8::from(on));
    }
    pub(super) fn paint_row_lock(ui: &egui::Ui, r: Rect, state: i8) {
        let c = r.center();
        let on = state > 0;
        let col = if state == 1 { INK } else { FAINT };
        let body = Rect::from_center_size(c + vec2(0.0, 2.0), vec2(9.0, 7.0));
        ui.painter().rect_filled(body, CornerRadius::same(2), col);
        let shackle =
            Rect::from_center_size(c + vec2(if on { 0.0 } else { 2.5 }, -2.5), vec2(6.0, 7.0));
        ui.painter().rect_stroke(
            shackle,
            CornerRadius::same(3),
            Stroke::new(1.3_f32, col),
            egui::StrokeKind::Middle,
        );
        ui.painter().rect_filled(body, CornerRadius::same(2), col);
    }

    pub fn dot(painter: &egui::Painter, center: Pos2, color: Color32) {
        painter.circle_filled(center, 3., color);
    }
    pub fn label(ui: &mut egui::Ui, text: &str) -> egui::Response {
        ui.label(egui::RichText::new(text).font(body()).color(INK))
    }
    /// Text centred in a control, snapped to whole points: every kit control
    /// places its label through here so a row of controls shares a baseline.
    pub fn centered(painter: &egui::Painter, rect: Rect, galley: std::sync::Arc<egui::Galley>, ink: Color32) {
        let at = rect.center() - galley.size() / 2.0;
        painter.galley_with_override_text_color(pos2(at.x.round(), at.y.round()), galley, ink);
    }
    /// Text at a control's leading edge, vertically centred like [`centered`].
    pub fn leading(painter: &egui::Painter, rect: Rect, x: f32, galley: std::sync::Arc<egui::Galley>, ink: Color32) {
        let y = rect.center().y - galley.size().y / 2.0;
        painter.galley_with_override_text_color(pos2(x.round(), y.round()), galley, ink);
    }
    /// Keyboard focus: a thin accent ring just outside the control.
    pub fn paint_focus(ui: &egui::Ui, rect: Rect, radius: u8) {
        ui.painter().rect_stroke(
            rect.expand(FOCUS_GAP),
            CornerRadius::same(radius.saturating_add(FOCUS_GAP as u8)),
            Stroke::new(FOCUS_RING_W, FOCUS_RING),
            egui::StrokeKind::Inside,
        );
    }
    /// A picked row: a quiet accent wash and a short accent marker at its
    /// leading edge (the project tree's look).
    pub fn paint_selected_row(ui: &egui::Ui, rect: Rect) {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(R_ROW), ACTIVE);
        ui.painter().rect_filled(
            Rect::from_center_size(
                pos2(rect.min.x + MARKER_W / 2.0, rect.center().y),
                vec2(MARKER_W, 12.0),
            ),
            CornerRadius::same(1),
            ACCENT,
        );
    }
    /// A translucent face over the existing panel. The rounded gradient shares
    /// egui's ordinary white atlas texel, so it batches with the surrounding chrome.
    pub(super) fn glass_sheen(ui: &egui::Ui, rect: Rect, radius: u8) {
        if !ui.is_rect_visible(rect) { return; }
        let scale = ui.ctx().pixels_per_point();
        let pixel = 1.0 / scale;
        let snap = |p: Pos2| pos2((p.x * scale).round() / scale, (p.y * scale).round() / scale);
        let face = Rect::from_min_max(snap(rect.min), snap(rect.max)).shrink(pixel * 0.5);
        if !face.is_positive() { return; }
        let mut outline = Vec::new();
        egui::epaint::tessellator::path::rounded_rectangle(
            &mut outline, face, CornerRadius::same(radius).into());
        let mut mesh = egui::Mesh::default();
        for (i, &pos) in outline.iter().enumerate() {
            let depth = ((pos.y - face.top()) / face.height()).clamp(0.0, 1.0);
            mesh.colored_vertex(pos, BUTTON_GLASS_TOP.lerp_to_gamma(BUTTON_GLASS_BOTTOM, depth));
            if i >= 2 { mesh.add_triangle(0, i as u32 - 1, i as u32); }
        }
        ui.painter().add(mesh);
        // Tessellate the entire rim as one antialiased ring, including the corners.
        let rim = egui::epaint::PathStroke::new_uv(pixel, move |_, pos| {
            let depth = ((pos.y - face.top()) / face.height()).clamp(0.0, 1.0);
            BUTTON_RIM_TOP.lerp_to_gamma(BUTTON_RIM_BOTTOM, depth)
        });
        ui.painter().add(egui::epaint::PathShape::closed_line(outline, rim));
    }

    /// An armed tool or active bar toggle keeps its accent tint under the glass.
    pub fn paint_lit(ui: &egui::Ui, rect: Rect, radius: u8) {
        let r = CornerRadius::same(radius);
        ui.painter().rect_filled(rect, r, LIT);
        glass_sheen(ui, rect, radius);
    }
    /// A disclosure chevron: right when closed, down when open.
    pub fn chevron(painter: &egui::Painter, center: Pos2, open: bool, color: Color32) {
        let pts = if open {
            vec![center + vec2(-3.5, -1.75), center + vec2(3.5, -1.75), center + vec2(0.0, 2.25)]
        } else {
            vec![center + vec2(-1.75, -3.5), center + vec2(-1.75, 3.5), center + vec2(2.25, 0.0)]
        };
        painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
    }
    /// The glyph that tells a tree row's kind apart, in a 12-pt box around
    /// `c`: "tag", "folder" (a tag folder), "loose" (loose geometry),
    /// "section", "scene", "sheet", "component", "image", "link"; anything
    /// else is a group.
    /// The two operands and the part retained by a solid operation.
    pub fn solid_glyph(painter: &egui::Painter, rect: Rect, tool: &str, ink: Color32) -> bool {
        let (left, middle, right) = match tool {
            "outer_shell" => (CLEAR, CLEAR, CLEAR),
            "solid_union" => (ACCENT, ACCENT, ACCENT),
            "solid_subtract" => (ACCENT, CLEAR, CLEAR),
            "solid_trim" => (ACCENT, CLEAR, ink.gamma_multiply(0.45)),
            "solid_intersect" => (CLEAR, ACCENT, CLEAR),
            "solid_split" => (ink.gamma_multiply(0.6), ACCENT, ink.gamma_multiply(0.3)),
            _ => return false,
        };
        let point = |x, y| rect.min + vec2(rect.width() * x / 24., rect.height() * y / 24.);
        let path = |points: &[(f32, f32)]| points.iter().map(|&(x,y)| point(x,y)).collect::<Vec<_>>();
        let stroke = Stroke::new(1_f32, ink);
        let a = [(2.,8.), (8.,5.), (14.,8.), (14.,16.), (8.,19.), (2.,16.)];
        let b = [(10.,8.), (16.,5.), (22.,8.), (22.,16.), (16.,19.), (10.,16.)];
        painter.add(egui::Shape::convex_polygon(path(&a),left,stroke));
        painter.add(egui::Shape::convex_polygon(path(&b),right,stroke));
        painter.add(egui::Shape::convex_polygon(path(&[(10.,8.),(12.,7.),(14.,8.),(14.,16.),(12.,17.),(10.,16.)]), middle,stroke));
        for points in [[(2.,8.), (8.,11.), (8.,19.)], [(22.,8.), (16.,11.), (16.,19.)]] {
            painter.add(egui::Shape::line(path(&points), stroke));
        }
        if tool == "outer_shell" {
            painter.add(egui::Shape::closed_line(path(&[(2.,8.),(8.,5.),(12.,7.),(16.,5.),(22.,8.),(22.,16.),(16.,19.),(12.,17.),(8.,19.),(2.,16.)]), Stroke::new(2_f32, ACCENT)));
        }
        true
    }

    pub fn row_glyph(painter: &egui::Painter, c: Pos2, kind: &str, ink: Color32) {
        let line = Stroke::new(1.1_f32, ink);
        let at = |x: f32, y: f32| c + vec2(x, y);
        let path = |points: &[(f32, f32)], closed: bool| {
            let points: Vec<Pos2> = points.iter().map(|&(x, y)| at(x, y)).collect();
            painter.add(if closed { egui::Shape::closed_line(points, line) } else { egui::Shape::line(points, line) });
        };
        match kind {
            "cut" => {
                let stroke = Stroke::new(1.3_f32, WARN);
                for side in [-1., 1.] {
                    painter.circle_stroke(at(-3., side*2.7), 1.7, stroke);
                    painter.line_segment([at(-1.7, side*1.8), at(4.5, -side*3.5)], stroke);
                }
            }
            "tag" => {
                path(&[(-5.0, -3.5), (1.5, -3.5), (5.0, 0.0), (1.5, 3.5), (-5.0, 3.5)], true);
                painter.circle_filled(at(1.6, 0.0), 1.0, ink);
            }
            "folder" => path(&[(-5.0, 4.0), (-5.0, -4.0), (-1.5, -4.0), (0.0, -2.2), (5.0, -2.2), (5.0, 4.0)], true),
            "loose" => {
                path(&[(-4.5, 3.5), (-0.5, -3.5), (4.5, 2.0)], false);
                for (x, y) in [(-4.5, 3.5), (-0.5, -3.5), (4.5, 2.0)] {
                    painter.circle_filled(at(x, y), 1.5, ink);
                }
            }
            "section" => {
                path(&[(-3.5, -4.5), (3.5, -4.5), (3.5, 4.5), (-3.5, 4.5)], true);
                painter.line_segment([at(-6.0, 0.0), at(6.0, 0.0)], line);
            }
            "scene" => {
                path(&[(-5.5, -3.0), (1.5, -3.0), (1.5, 3.0), (-5.5, 3.0)], true);
                path(&[(1.5, 0.0), (5.5, -3.0), (5.5, 3.0)], true);
            }
            "sheet" => {
                path(&[(-4., -5.), (1., -5.), (4., -2.), (4., 5.), (-4., 5.)], true);
                path(&[(1., -5.), (1., -2.), (4., -2.)], false);
                path(&[(-2., 1.), (2., 1.)], false);
            }
            "component" => path(&[(0.0, -5.0), (5.0, 0.0), (0.0, 5.0), (-5.0, 0.0)], true),
            "image" => {
                path(&[(-5.0, -4.0), (5.0, -4.0), (5.0, 4.0), (-5.0, 4.0)], true);
                path(&[(-5.0, 3.0), (-1.5, -0.5), (1.0, 2.0), (2.5, 0.5), (5.0, 3.0)], false);
            }
            "link" => {
                painter.circle_stroke(at(-2.2, 0.0), 2.8, line);
                painter.circle_stroke(at(2.2, 0.0), 2.8, line);
            }
            _ => path(&[(-4.0, -4.0), (4.0, -4.0), (4.0, 4.0), (-4.0, 4.0)], true),
        }
    }
}
pub use atoms::*;
pub mod molecules {
    use super::*;
    /// The one state painter: every control's fill and line come from here.
    #[derive(Clone, Copy, PartialEq, Debug)]
    pub enum State {
        Idle,
        Hover,
        Press,
        On,
        Focus,
        Off,
    }
    /// Apply the same state painters to a whole specimen without synthesizing input.
    pub(crate) fn specimen(ui: &mut egui::Ui, state: State, draw: impl FnOnce(&mut egui::Ui)) {
        let tag = egui::UiStackInfo::default().with_tag_value("kit-specimen", state);
        ui.scope_builder(egui::UiBuilder::new().ui_stack_info(tag), |ui| {
            specimen_visuals(ui, state);
            draw(ui)
        });
    }
    /// The state a gallery specimen forces, if any.
    pub(crate) fn specimen_state(ui: &egui::Ui) -> Option<State> {
        ui.stack()
            .iter()
            .find_map(|node| node.tags().get_downcast::<State>("kit-specimen").copied())
    }
    /// Show egui's own widgets (fields, numbers, choices) in a forced state by
    /// giving their resting look the state's look.
    fn specimen_visuals(ui: &mut egui::Ui, state: State) {
        let v = ui.visuals().clone();
        let w = &mut ui.visuals_mut().widgets;
        match state {
            State::Hover => w.inactive = v.widgets.hovered,
            State::Press => w.inactive = v.widgets.active,
            State::Focus => {
                w.inactive = v.widgets.active;
                w.inactive.bg_stroke = v.selection.stroke;
            }
            _ => {}
        }
    }
    fn control_state(ui: &egui::Ui, resp: &egui::Response, selected: bool) -> State {
        specimen_state(ui).unwrap_or_else(|| state_of(resp, selected, true))
    }
    pub fn state_of(resp: &egui::Response, on: bool, enabled: bool) -> State {
        if !enabled || !resp.enabled() {
            State::Off
        } else if on {
            State::On
        } else if resp.is_pointer_button_down_on() {
            State::Press
        } else if resp.hovered() {
            State::Hover
        } else if resp.has_focus() {
            State::Focus
        } else {
            State::Idle
        }
    }
    /// Hover and press: neutral washes. Selected: a quiet accent wash, no
    /// outline. Focus: the ring outside the control, no fill.
    pub fn paint_state(ui: &egui::Ui, rect: Rect, st: State, radius: u8) {
        let r = CornerRadius::same(radius);
        match st {
            State::Hover => {
                ui.painter().rect_filled(rect, r, HOVER);
            }
            State::Press => {
                ui.painter().rect_filled(rect, r, PRESS);
            }
            State::Focus => paint_focus(ui, rect, radius),
            State::On => {
                ui.painter().rect_filled(rect, r, ACTIVE);
            }
            _ => {}
        }
    }
    pub fn ink_of(st: State) -> Color32 {
        match st {
            State::Off => OFF,
            State::On => BRIGHT,
            State::Idle => INK_2,
            _ => INK,
        }
    }

    /// A section label: 11 medium, sentence case, DIM. Subordinate to a
    /// title (13 semibold INK) by size, weight and ink.
    pub fn caption(ui: &mut egui::Ui, text: &str) {
        caption_at(ui, text, 8.0)
    }
    /// A caption lined up with the text of the rows under it (8 in the column, 12 in menus).
    pub fn caption_at(ui: &mut egui::Ui, text: &str, pad: f32) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
        let g = ui.painter().layout_no_wrap(text.to_owned(), caption_font(), DIM);
        leading(ui.painter(), r, r.min.x + pad, g, DIM);
    }
    pub fn caption_plain(ui: &mut egui::Ui, text: &str) {
        ui.label(egui::RichText::new(text).font(caption_font()).color(DIM));
    }

    /// The shared chip geometry: CONTROL_H high, R_ROW corners, 10 pt of
    /// padding each side of the content.
    fn chip_rect(ui: &mut egui::Ui, content_w: f32, sense: Sense) -> (Rect, egui::Response) {
        ui.allocate_exact_size(vec2(content_w + 20.0, CONTROL_H), sense)
    }

    /// A compact outlined command for inspector next steps.
    pub fn chip_button(ui: &mut egui::Ui, label: &str) -> bool {
        let g = ui.painter().layout_no_wrap(label.to_owned(), meta(), INK);
        let (rect, resp) = chip_rect(ui, g.size().x, Sense::click());
        let st = control_state(ui, &resp, false);
        if st != State::Off {
            super::atoms::glass_sheen(ui, rect, R_ROW);
        }
        paint_state(ui, rect, st, R_ROW);
        centered(ui.painter(), rect, g, if st == State::Off { OFF } else { INK });
        resp.clicked()
    }

    /// A status chip: the chip geometry, a dot carrying the tone, the label
    /// in secondary ink. Not interactive.
    pub fn status_chip(ui: &mut egui::Ui, label: &str, tone: Color32) {
        let g = ui.painter().layout_no_wrap(label.to_owned(), meta(), INK_2);
        let (rect, _) = chip_rect(ui, g.size().x + 10.0, Sense::hover());
        let off = !ui.is_enabled();
        dot(ui.painter(), pos2(rect.min.x + 12.0, rect.center().y), tone);
        leading(ui.painter(), rect, rect.min.x + 20.0, g, if off { OFF } else { INK_2 });
    }

    /// A natural-width panel button with an optional shortcut.
    pub fn sheet_button(ui: &mut egui::Ui, label: &str, hint: &str, role: u8) -> bool {
        panel_button(ui, label, hint, role, None).clicked()
    }

    fn action_outline(ui: &egui::Ui, rect: Rect, radius: u8) {
        ui.painter().rect_stroke(rect, CornerRadius::same(radius),
            Stroke::new(1.0_f32, ACTION_EDGE), egui::StrokeKind::Inside);
    }

    /// A panel action. Only the primary role has a fill at rest.
    pub fn panel_button(ui: &mut egui::Ui, label: &str, hint: &str, role: u8, width: Option<f32>) -> egui::Response {
        let primary = role == 1;
        let font = strong(TYPE_BODY);
        let g = ui.painter().layout_no_wrap(label.to_owned(), font, INK);
        let k = (!hint.is_empty()).then(|| ui.painter().layout_no_wrap(hint.to_owned(), meta(), FAINT));
        let kw = k.as_ref().map_or(0.0, |k| k.size().x + 8.0);
        let (rect, resp) = ui.allocate_exact_size(
            vec2(width.unwrap_or_else(|| (g.size().x + kw + 2.0 * SPACE_M).max(72.0)), BUTTON_H),
            Sense::click(),
        );
        let state = control_state(ui, &resp, false);
        let off = state == State::Off;
        let ink = if off {
            OFF
        } else if primary {
            ON_PRIMARY
        } else if role == 2 {
            ERROR
        } else {
            INK
        };
        let r = CornerRadius::same(R_CONTROL);
        if primary && !off {
            let fill = match state {
                State::Press => PRIMARY_PRESS,
                State::Hover => PRIMARY_HOVER,
                _ => ACCENT,
            };
            ui.painter().rect_filled(rect, r, fill);
            if state == State::Focus {
                paint_focus(ui, rect, R_CONTROL);
            }
        } else {
            if off { action_outline(ui, rect, R_CONTROL); }
            paint_state(ui, rect, state, R_CONTROL);
        }
        if !off {
            super::atoms::glass_sheen(ui, rect, R_CONTROL);
        }
        let x0 = (rect.center().x - (g.size().x + kw) / 2.0).round();
        let mut text = ui.painter().clone();
        if off && ui.is_visible() {
            // OFF already carries the disabled contrast.
            text.set_fade_to_color(None);
        }
        leading(&text, rect, x0, g.clone(), ink);
        if let Some(k) = k {
            let hint_ink = if off { OFF } else if primary { ON_PRIMARY_HINT } else { INK_2 };
            leading(&text, rect, x0 + g.size().x + 8.0, k, hint_ink);
        }
        resp
    }

    /// A navigation or reveal link within a row.
    pub fn row_link(ui: &mut egui::Ui, label: &str) -> egui::Response {
        let g = ui.painter().layout_no_wrap(format!("{label} ›"), body(), ACCENT);
        let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 2.0 * SPACE_S, CONTROL_H), Sense::click());
        let state = control_state(ui, &resp, false);
        if state == State::Focus { paint_focus(ui, rect, R_ROW); }
        centered(ui.painter(), rect, g, if state == State::Off { OFF } else { ACCENT });
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    }

    /// A warning chip: the chip geometry, amber text on an amber wash.
    pub fn amber_button(ui: &mut egui::Ui, label: &str) -> bool {
        let g = ui.painter().layout_no_wrap(label.to_owned(), meta(), WARN);
        let (rect, resp) = chip_rect(ui, g.size().x, Sense::click());
        let st = control_state(ui, &resp, false);
        let fill = match st {
            State::Press => WARNING_PRESS,
            State::Hover => WARNING_HOVER,
            State::Off => CONTROL,
            _ => WARN_FILL,
        };
        ui.painter()
            .rect_filled(rect, CornerRadius::same(R_ROW), fill);
        if st == State::Focus {
            paint_focus(ui, rect, R_ROW);
        }
        centered(ui.painter(), rect, g, if st == State::Off { OFF } else { WARN });
        resp.clicked()
    }

    /// A compact ghost action with a neutral outline at rest.
    pub fn quiet(ui: &mut egui::Ui, label: &str) -> egui::Response {
        let g = ui.painter().layout_no_wrap(label.to_owned(), body(), INK_2);
        let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 16.0, CONTROL_H), Sense::click());
        let st = control_state(ui, &resp, false);
        if st == State::Off { action_outline(ui, rect, R_ROW); }
        else { super::atoms::glass_sheen(ui, rect, R_ROW); }
        paint_state(ui, rect, st, R_ROW);
        centered(ui.painter(), rect, g, ink_of(st));
        resp
    }
    /// A square icon button, CONTROL_H on a side; its name is the tooltip.
    pub fn icon_button(ui: &mut egui::Ui, glyph: &str, name: &str) -> egui::Response {
        let g = ui.painter().layout_no_wrap(glyph.to_owned(), body(), DIM);
        let (rect, resp) = ui.allocate_exact_size(vec2(CONTROL_H, CONTROL_H), Sense::click());
        let st = control_state(ui, &resp, false);
        paint_state(ui, rect, st, R_ROW);
        let ink = match st {
            State::Off => OFF,
            State::Idle => DIM,
            _ => INK,
        };
        centered(ui.painter(), rect, g, ink);
        resp.on_hover_text(name)
    }
    /// The button at the end of a filter field: three shortening bars. It
    /// opens the field's quick choices; `active` lights it while one narrows
    /// or reorders the list.
    pub fn filter_button(ui: &mut egui::Ui, active: bool, open: bool) -> egui::Response {
        let (rect, resp) = ui.allocate_exact_size(vec2(CONTROL_H, CONTROL_H), Sense::click());
        let st = control_state(ui, &resp, open);
        paint_state(ui, rect, if st == State::On { State::Press } else { st }, R_ROW);
        let ink = match st {
            State::Off => OFF,
            _ if active => ACCENT,
            State::Idle => DIM,
            _ => INK,
        };
        let c = rect.center();
        for (dy, half) in [(-4.0, 6.0), (0.0, 4.0), (4.0, 2.0)] {
            ui.painter().line_segment([c + vec2(-half, dy), c + vec2(half, dy)], Stroke::new(1.4_f32, ink));
        }
        resp.on_hover_text("Filter and sort")
    }
    /// A compact dropdown: a quiet caption, the current value and a chevron
    /// on a field well, CONTROL_H high and no wider than `max_width` (the
    /// value is cut to fit). The caller opens its menu under the returned
    /// rect; [`popover_pos`] keeps that menu inside the window.
    pub fn dropdown(ui: &mut egui::Ui, caption: &str, value: &str, open: bool, max_width: f32) -> egui::Response {
        let cap = ui.painter().layout_no_wrap(caption.to_owned(), meta(), DIM);
        let cap_w = if caption.is_empty() { 0.0 } else { cap.size().x + SPACE_XS };
        let room = (max_width - cap_w - 8.0 - 22.0).max(24.0);
        let text = super::fit(ui, value, strong(TYPE_BODY), INK, room, 1);
        let (rect, resp) = ui.allocate_exact_size(vec2(8.0 + cap_w + text.size().x + 22.0, CONTROL_H), Sense::click());
        let st = control_state(ui, &resp, open);
        ui.painter().rect_filled(rect, CornerRadius::same(R_ROW), FIELD);
        paint_state(ui, rect, if st == State::On { State::Press } else { st }, R_ROW);
        let off = st == State::Off;
        leading(ui.painter(), rect, rect.min.x + 8.0, cap, if off { OFF } else { DIM });
        leading(ui.painter(), rect, rect.min.x + 8.0 + cap_w, text, if off { OFF } else { INK });
        chevron(ui.painter(), pos2(rect.max.x - 11.0, rect.center().y), true, if off { OFF } else { DIM });
        resp
    }

    /// A mode or place switch: an inset track, the current segment a raised
    /// neutral thumb. Returns the segment clicked (also when it is the
    /// current one: a click on the lit "Project" while in Problems returns
    /// to the tree). Not to be confused with [`underline_tabs`], which
    /// navigate the sections of one panel.
    pub fn segmented(ui: &mut egui::Ui, labels: &[&str], at: usize, width: f32) -> Option<usize> {
        let (track, control) = ui.allocate_exact_size(vec2(width, CONTROL_H), Sense::hover());
        let forced = specimen_state(ui);
        let off = forced == Some(State::Off) || !ui.is_enabled();
        ui.painter()
            .rect_filled(track, CornerRadius::same(R_ROW), FIELD);
        let n = labels.len().max(1) as f32;
        let seg_w = (width - 4.0) / n;
        let first_other = (0..labels.len()).find(|&i| i != at);
        let mut hit = None;
        for (i, label) in labels.iter().enumerate() {
            let r = Rect::from_min_size(
                pos2(track.min.x + 2.0 + i as f32 * seg_w, track.min.y + 2.0),
                vec2(seg_w, CONTROL_H - 4.0),
            );
            let resp = ui.interact(r, control.id.with(i), Sense::click());
            let on = i == at;
            let st = match forced {
                Some(s) if Some(i) == first_other && s != State::On => s,
                Some(State::Off) => State::Off,
                _ => state_of(&resp, false, !off),
            };
            if on {
                ui.painter()
                    .rect_filled(r, CornerRadius::same(R_INSET), THUMB);
                if st == State::Focus {
                    paint_focus(ui, r, R_INSET);
                }
            } else {
                paint_state(ui, r, st, R_INSET);
            }
            let ink = if off {
                OFF
            } else if on {
                INK
            } else {
                match st {
                    State::Hover | State::Press | State::Focus => INK,
                    _ => DIM,
                }
            };
            let font = if on { strong(TYPE_BODY) } else { body() };
            let g = ui.painter().layout_no_wrap((*label).to_owned(), font, ink);
            centered(ui.painter(), r, g, ink);
            if resp.clicked() && !off {
                hit = Some(i);
            }
        }
        hit
    }

    /// Second-level tabs: text on a hairline, the current one in medium ink
    /// with a 2-pt accent underline across its label. No box in any state:
    /// hover only brightens the ink. (label, count or note, enabled).
    /// Labels shrink to fit the row.
    pub fn underline_tabs(
        ui: &mut egui::Ui,
        tabs: &[(String, String, bool)],
        at: usize,
    ) -> Option<usize> {
        draw_underline_tabs(ui, tabs, at, false)
    }

    /// A sheet header shares the row with verbs and search.
    pub fn inline_underline_tabs(ui: &mut egui::Ui, tabs: &[(String, String, bool)], at: usize) -> Option<usize> {
        draw_underline_tabs(ui, tabs, at, true)
    }

    /// What an inline tab row takes with every label and the current tab's
    /// count: drawn close together (the least), or with its usual room.
    pub fn underline_tabs_width(ui: &egui::Ui, tabs: &[(String, String, bool)], at: usize, least: bool) -> f32 {
        let gap = if least { TAB_GAP_LEAST } else { TAB_GAP };
        tabs.iter()
            .enumerate()
            .map(|(i, t)| {
                let label = ui.painter().layout_no_wrap(t.0.clone(), strong(TYPE_BODY), INK).size().x;
                let count = if i == at && !t.1.is_empty() { ui.painter().layout_no_wrap(t.1.clone(), meta(), FAINT).size().x + 4.0 } else { 0.0 };
                label + count + gap
            })
            .sum()
    }

    /// The width `panel_button` gives a button left to size itself.
    pub fn panel_button_width(ui: &egui::Ui, label: &str, hint: &str) -> f32 {
        let g = ui.painter().layout_no_wrap(label.to_owned(), strong(TYPE_BODY), INK).size().x;
        let k = if hint.is_empty() { 0.0 } else { ui.painter().layout_no_wrap(hint.to_owned(), meta(), FAINT).size().x + 8.0 };
        (g + k + 2.0 * SPACE_M).max(72.0)
    }

    /// The room between two tab labels, and the least it shrinks to when a
    /// row of many tabs has to fit a narrow header.
    const TAB_GAP: f32 = 16.0;
    const TAB_GAP_LEAST: f32 = 8.0;

    fn draw_underline_tabs(ui: &mut egui::Ui, tabs: &[(String, String, bool)], at: usize, inline: bool) -> Option<usize> {
        let forced = specimen_state(ui);
        let first_other = (0..tabs.len()).find(|&i| i != at && tabs[i].2);
        // Measure every label in the current tab's weight so the row does not
        // shift when the current tab changes.
        let measure: Vec<f32> = tabs
            .iter()
            .map(|t| ui.painter().layout_no_wrap(t.0.clone(), strong(TYPE_BODY), INK).size().x)
            .collect();
        let counts: Vec<_> = tabs
            .iter()
            .map(|t| (!t.1.is_empty()).then(|| ui.painter().layout_no_wrap(t.1.clone(), meta(), FAINT)))
            .collect();
        let natural: f32 = measure
            .iter()
            .zip(&counts)
            .map(|(l, c)| l + c.as_ref().map_or(0.0, |c| c.size().x + 4.0) + TAB_GAP)
            .sum();
        // Too wide: drop the counts of the tabs that are not current.
        let width = if inline { natural.min(ui.available_width()) } else { ui.available_width() };
        let (row, _) = ui.allocate_exact_size(vec2(width, CONTROL_H), Sense::hover());
        ui.painter().hline(row.x_range(), row.max.y - 0.5, Stroke::new(1.0_f32, DIVIDER));
        let squeeze = natural > width;
        // Still too wide without them: the tabs draw closer together.
        let gap = if squeeze {
            let labels: f32 = measure.iter().sum::<f32>() + counts.get(at).and_then(|c| c.as_ref()).map_or(0.0, |c| c.size().x + 4.0);
            ((width - labels) / tabs.len().max(1) as f32).clamp(TAB_GAP_LEAST, TAB_GAP)
        } else {
            TAB_GAP
        };
        let mut x = row.min.x;
        let mut hit = None;
        for (i, (t, count)) in tabs.iter().zip(counts).enumerate() {
            let on = i == at;
            let show_count = count.filter(|_| on || !squeeze);
            let lw = measure[i];
            let w = lw + show_count.as_ref().map_or(0.0, |c| c.size().x + 4.0) + gap;
            let r = Rect::from_min_size(pos2(x, row.min.y), vec2(w, row.height()));
            let sense = if t.2 { Sense::click() } else { Sense::hover() };
            let resp = ui.interact(r, ui.id().with(("utab", i)), sense);
            let st = match forced {
                Some(s) if Some(i) == first_other && s != State::On => s,
                Some(State::Off) => State::Off,
                _ => state_of(&resp, false, t.2),
            };
            let ink = match (st, on) {
                (State::Off, _) => OFF,
                (_, true) => INK,
                (State::Hover | State::Press | State::Focus, _) => INK,
                _ => DIM,
            };
            let font = if on { strong(TYPE_BODY) } else { body() };
            let label = ui.painter().layout_no_wrap(t.0.clone(), font, ink);
            let text = Rect::from_min_size(pos2(r.min.x + gap / 2.0, r.min.y), vec2(lw, r.height() - 2.0));
            leading(ui.painter(), text, text.min.x, label, ink);
            if let Some(c) = show_count {
                leading(ui.painter(), text, text.max.x + 4.0, c, if st == State::Off { OFF } else { FAINT });
            }
            let underline = Rect::from_min_max(pos2(r.min.x + gap / 2.0, r.max.y - 2.0), pos2(r.max.x - gap / 2.0, r.max.y));
            if on {
                ui.painter().rect_filled(underline, CornerRadius::same(1), if st == State::Off { OFF } else { ACCENT });
            } else if st == State::Press {
                ui.painter().rect_filled(underline, CornerRadius::same(1), HOVER_EDGE);
            }
            if st == State::Focus {
                paint_focus(ui, text.expand2(vec2(4.0, -2.0)), R_INSET);
            }
            let resp = if t.2 {
                resp
            } else {
                resp.on_hover_text("Coming")
            };
            if resp.clicked() && t.2 {
                hit = Some(i);
            }
            x += w;
        }
        hit
    }

    /// A tile's surface: the card fill, lighter on hover, the ring on focus.
    /// No outline at rest.
    pub fn paint_card(ui: &egui::Ui, r: Rect, hovered: bool, focused: bool) {
        let st = match (hovered, focused) {
            (_, true) => State::Focus,
            (true, _) => State::Hover,
            _ => State::Idle,
        };
        paint_tile(ui, r, st);
    }
    /// A tile (Library item, start-page file) in any state: selected adds the
    /// quiet accent wash, never an accent fill.
    pub fn paint_tile(ui: &egui::Ui, r: Rect, st: State) {
        let cr = CornerRadius::same(R_CONTROL);
        let fill = match st {
            State::Hover | State::Press => CARD_HOVER,
            _ => CARD,
        };
        ui.painter().rect_filled(r, cr, fill);
        match st {
            State::Press => {
                ui.painter().rect_filled(r, cr, HOVER);
            }
            State::On => {
                ui.painter().rect_filled(r, cr, ACTIVE);
            }
            State::Focus => paint_focus(ui, r, R_CONTROL),
            _ => {}
        }
    }

    pub fn menu_row(ui: &mut egui::Ui, item: &super::super::Item) -> bool {
        menu_row_resp(ui, item).0.clicked()
    }

    /// Keep the command name and shortcut readable as the menu path shrinks.
    pub fn command_row(ui: &mut egui::Ui, label: &str, path: &str, keys: &str,
                       enabled: bool, selected: bool) -> egui::Response {
        let sense = if enabled { Sense::click() } else { Sense::hover() };
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), CONTROL_H), sense);
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let state = if enabled { control_state(ui, &response, selected) } else { State::Off };
        if state == State::On {
            paint_selected_row(ui, rect);
        } else {
            paint_state(ui, rect, state, R_ROW);
        }
        let ink = if state == State::Off { OFF } else { INK };
        let available = (rect.width() - 2.0 * SPACE_M).max(0.0);
        let shortcut = fit(ui, keys, meta(), FAINT, available / 2.0, 1);
        let shortcut_x = rect.right() - SPACE_M - shortcut.size().x;
        let mut x = rect.left() + SPACE_M;
        let room = (shortcut_x - x - SPACE_S).max(0.0);
        let title = fit(ui, label, body(), ink, room, 1);
        let path_room = room - title.size().x - SPACE_S;
        if !path.is_empty() && path_room > SPACE_M {
            let trail = fit(ui, path, meta(), FAINT, path_room, 1);
            let width = trail.size().x;
            leading(ui.painter(), rect, x, trail, FAINT);
            x += width + SPACE_S;
        }
        leading(ui.painter(), rect, x, title, ink);
        leading(ui.painter(), rect, shortcut_x, shortcut, FAINT);
        response
    }

    /// A menu row, ROW_H high: optional check lane (only when the menu has checks:
    /// the caller marks that with item.3 == "check"), label, shortcut or › right.
    pub fn menu_row_resp(ui: &mut egui::Ui, item: &super::super::Item) -> (egui::Response, Rect) {
        let (_, label, tip, lane, checked, enabled) = item;
        let sense = if *enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), sense);
        let st = control_state(ui, &resp, false);
        let st = if *enabled { st } else { State::Off };
        paint_state(ui, rect, st, R_ROW);
        let ink = if st == State::Off { OFF } else { INK };
        let x = if lane == "check" || *checked >= 0 {
            28.0
        } else {
            12.0
        };
        if *checked == 1 {
            let g = ui.painter().layout_no_wrap("✓".into(), body(), ACCENT);
            centered(
                ui.painter(),
                Rect::from_center_size(pos2(rect.min.x + 14.0, rect.center().y), vec2(16.0, rect.height())),
                g,
                if st == State::Off { OFF } else { ACCENT },
            );
        }
        let g = ui.painter().layout_no_wrap(label.clone(), body(), ink);
        leading(ui.painter(), rect, rect.min.x + x, g, ink);
        if !tip.is_empty() {
            let g = ui.painter().layout_no_wrap(tip.clone(), meta(), FAINT);
            let w = g.size().x;
            leading(ui.painter(), rect, rect.max.x - 12.0 - w, g, FAINT);
        }
        (resp, rect)
    }
    /// A hairline between groups of menu rows.
    pub fn menu_separator(ui: &mut egui::Ui) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
        ui.painter()
            .hline(r.x_range().shrink(8.0), r.center().y, Stroke::new(1.0_f32, DIVIDER));
    }

    /// A single-line text field: CONTROL_H high, a quiet well at rest.
    pub fn field(text: &mut String) -> egui::TextEdit<'_> {
        egui::TextEdit::singleline(text)
            .font(body())
            .margin(egui::Margin::symmetric(8, 4))
            .min_size(vec2(0.0, CONTROL_H))
            .vertical_align(egui::Align::Center)
    }
    pub fn search<'a>(text: &'a mut String, hint: &str) -> egui::TextEdit<'a> {
        field(text).hint_text(egui::RichText::new(hint).color(FAINT))
    }
    pub fn number<'a>(value: &'a mut f64, units: &str) -> egui::DragValue<'a> {
        egui::DragValue::new(value).suffix(units)
    }
    /// The default uncoloured tag has a slash. Other tags show their model colour.
    pub fn tag_swatch(ui: &egui::Ui, rect: Rect, colour: Option<Color32>) {
        let painter = ui.painter();
        let corners = CornerRadius::same(R_INSET);
        if let Some(colour) = colour {
            painter.rect_filled(rect, corners, colour);
        } else {
            painter.line_segment([rect.left_top(), rect.right_bottom()], Stroke::new(1.5_f32, ERROR));
        }
        painter.rect_stroke(rect, corners, Stroke::new(1_f32, EDGE), egui::StrokeKind::Inside);
    }
    /// Opaque document and plugin colours use the same editable RGB well.
    pub fn colour_well(ui: &mut egui::Ui, rgb: &mut [u8; 3]) -> egui::Response {
        colour_well_fit(ui, rgb, f32::INFINITY)
    }
    /// [`colour_well`] within `width`: the hex field narrows to fit beside
    /// the swatch (down to 44 pt) and leaves when even that does not fit.
    pub fn colour_well_fit(ui: &mut egui::Ui, rgb: &mut [u8; 3], width: f32) -> egui::Response {
        let key = ui.next_auto_id().with("hex");
        ui.horizontal(|ui| {
            let mut picker = ui.color_edit_button_srgb(rgb);
            let room = width - picker.rect.width() - ui.spacing().item_spacing.x - 16.0; // the field's margins
            let hex_w = room.min(68.);
            if hex_w < 44. { return picker; }
            let value = format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
            let mut text = ui.data(|d| d.get_temp::<String>(key)).unwrap_or(value);
            let edit = ui.add(field(&mut text).id(key).desired_width(hex_w).char_limit(7));
            if edit.lost_focus() && !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                let digits = text.trim_start_matches('#');
                if digits.len() == 6 {
                    if let Ok(hex) = u32::from_str_radix(digits, 16) {
                        let next = [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8];
                        if *rgb != next {
                            *rgb = next;
                            picker.mark_changed();
                        }
                    }
                }
            }
            let focused = edit.has_focus();
            ui.data_mut(|d| if focused { d.insert_temp(key, text); } else { d.remove::<String>(key); });
            picker
        }).inner
    }

    /// Keep both ends visible in a narrow path field. Editing always uses
    /// the complete string, including its original UTF-8 boundaries.
    pub fn path_field(ui: &mut egui::Ui, path: &mut String) -> egui::Response {
        let id = ui.make_persistent_id("path_text");
        let focused = ui.memory(|m| m.has_focus(id));
        let mut edit = field(path).id(id).desired_width(ui.available_width());
        if !focused { edit = edit.text_color(CLEAR); }
        let response = ui.add(edit);
        if !focused {
            let bounds = response.rect.shrink2(vec2(4., 0.));
            let paint = ui.painter().with_clip_rect(bounds);
            let chars: Vec<_> = path.chars().collect();
            let layout = |count: usize| {
                let text = if count >= chars.len() { path.clone() } else {
                    format!("{}…{}", chars[..count / 2].iter().collect::<String>(),
                            chars[chars.len() - count.div_ceil(2)..].iter().collect::<String>())
                };
                paint.layout_no_wrap(text, body(), INK)
            };
            let mut lo = 0;
            let mut hi = chars.len();
            while lo < hi {
                let mid = (lo + hi).div_ceil(2);
                if layout(mid).size().x <= bounds.width() { lo = mid; } else { hi = mid - 1; }
            }
            leading(&paint, bounds, bounds.left(), layout(lo), INK);
        }
        response.on_hover_text(path.as_str())
    }

    /// Equal column widths keep the selectable row and its headings aligned.
    pub fn table_row(ui: &mut egui::Ui, cells: &[String], selected: bool, header: bool) -> egui::Response {
        table_row_aligned(ui, cells, selected, header, &[])
    }

    /// Optional fixed widths and numeric alignment shared by every row of a table.
    pub fn table_row_aligned(ui: &mut egui::Ui, cells: &[String], selected: bool, header: bool, columns: &[(f32, bool)]) -> egui::Response {
        let (rect, response) = if header {
            ui.allocate_exact_size(vec2(ui.available_width(), CONTROL_H), Sense::hover())
        } else { list_row(ui, CONTROL_H, selected) };
        let width = rect.width() / cells.len().max(1) as f32;
        let mut start = rect.left();
        for (index, cell) in cells.iter().enumerate() {
            let (width, numeric) = columns.get(index).copied().unwrap_or((width, false));
            let left = start + SPACE_XS;
            start += width;
            let ink = if header { DIM } else { INK };
            let text = super::fit(ui, cell, if header { meta() } else { body() }, ink,
                                  (width - 2. * SPACE_XS).max(1.), 1);
            let x = if numeric { start - SPACE_XS - text.size().x } else { left };
            leading(ui.painter(), rect, x, text, ink);
        }
        ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1_f32, DIVIDER));
        response
    }

    /// The width `review_row` keeps at the right for these actions.
    pub fn review_actions_width(ui: &egui::Ui, actions: &[String]) -> f32 {
        actions
            .iter()
            .map(|a| ui.painter().layout_no_wrap(a.clone(), body(), INK_2).size().x + 16.0 + SPACE_XS)
            .sum()
    }

    /// A table row whose last columns are quiet action buttons (Apply,
    /// Ignore…), the cells sharing what is left of the width. `flag` marks
    /// the row with a warning dot (a conflict). `reserve` is the action
    /// width every row of the table keeps, so the cells line up with the
    /// header (drawn with `header` and no actions). Returns the clicked
    /// action's index.
    pub fn review_row(ui: &mut egui::Ui, cells: &[String], header: bool, flag: bool,
                      actions: &[String], reserve: f32) -> Option<usize> {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), CONTROL_H), Sense::hover());
        let cells_w = (rect.width() - reserve).max(40.0);
        let width = cells_w / cells.len().max(1) as f32;
        let ink = if header { DIM } else { INK };
        for (index, cell) in cells.iter().enumerate() {
            let mut left = rect.left() + width * index as f32 + SPACE_XS;
            if index == 0 && flag {
                dot(ui.painter(), pos2(left + 3.0, rect.center().y), WARN);
                left += 12.0;
            }
            let text = super::fit(ui, cell, if header { meta() } else { body() }, ink,
                                  (width - 2. * SPACE_XS - if index == 0 && flag { 12.0 } else { 0.0 }).max(1.), 1);
            leading(ui.painter(), rect, left, text, ink);
        }
        let mut clicked = None;
        let mut right = rect.right();
        for (index, label) in actions.iter().enumerate().rev() {
            let g = ui.painter().layout_no_wrap(label.clone(), body(), INK_2);
            let w = g.size().x + 16.0;
            let button = Rect::from_min_max(pos2(right - w, rect.top()), pos2(right, rect.bottom()));
            right -= w + SPACE_XS;
            let resp = ui.interact(button, ui.id().with(("review-action", cells.first(), index)), Sense::click());
            let st = control_state(ui, &resp, false);
            paint_state(ui, button, st, R_ROW);
            centered(ui.painter(), button, g, if index == 0 && st != State::Off { ACCENT } else { ink_of(st) });
            if resp.clicked() {
                clicked = Some(index);
            }
        }
        ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1_f32, DIVIDER));
        clicked
    }

    /// A review list row: a tick square (empty when it cannot be ticked),
    /// the label over a DIM line saying why, a status in its tone at the
    /// trailing edge, then quiet actions (Skip, Widen…). Returns whether the
    /// tick was clicked and which action was.
    pub fn check_row(ui: &mut egui::Ui, label: &str, why: &str, status: &str, tone: Color32,
                     ticked: bool, tickable: bool, actions: &[String]) -> (bool, Option<usize>) {
        let why_width = (ui.available_width() - 3.0 * SPACE_S - 14.0).max(1.0);
        let explanation = (!why.is_empty()).then(|| ui.painter().layout(why.to_owned(), meta(), DIM, why_width));
        let height = CONTROL_H + explanation.as_ref().map_or(0.0, |g| g.size().y);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let top = Rect::from_min_size(rect.min, vec2(rect.width(), CONTROL_H));
        let tick = Rect::from_center_size(pos2(rect.left() + SPACE_S + 7.0, top.center().y), vec2(14.0, 14.0));
        let resp = ui.interact(tick.expand(4.0), ui.id().with(("check-row", label)), Sense::click());
        let st = state_of(&resp, false, tickable);
        let r = CornerRadius::same(3);
        if ticked {
            ui.painter().rect_filled(tick, r, if st == State::Hover { PRIMARY_HOVER } else { ACCENT });
            ui.painter().line(vec![pos2(tick.left() + 3.0, tick.center().y), pos2(tick.left() + 6.0, tick.bottom() - 4.0),
                                   pos2(tick.right() - 3.0, tick.top() + 4.0)], Stroke::new(1.8_f32, ON_PRIMARY));
        } else {
            ui.painter().rect_stroke(tick, r, Stroke::new(1.0_f32, if tickable { HOVER_EDGE } else { EDGE }), egui::StrokeKind::Inside);
            if st == State::Hover {
                ui.painter().rect_filled(tick, r, HOVER);
            }
        }
        let mut right = rect.right();
        let mut clicked = None;
        for (index, name) in actions.iter().enumerate().rev() {
            let g = ui.painter().layout_no_wrap(name.clone(), meta(), INK_2);
            let w = g.size().x + 12.0;
            let button = Rect::from_min_max(pos2(right - w, top.top() + 3.0), pos2(right, top.bottom() - 3.0));
            right -= w + SPACE_XS;
            let b = ui.interact(button, ui.id().with(("check-row-action", label, index)), Sense::click());
            let bs = control_state(ui, &b, false);
            paint_state(ui, button, bs, R_ROW);
            centered(ui.painter(), button, g, ink_of(bs));
            if b.clicked() {
                clicked = Some(index);
            }
        }
        let status_g = ui.painter().layout_no_wrap(status.to_owned(), meta(), tone);
        let status_x = right - status_g.size().x - SPACE_XS;
        leading(ui.painter(), top, status_x, status_g, tone);
        let left = tick.right() + SPACE_S;
        let text = super::fit(ui, label, body(), if tickable || ticked { INK } else { INK_2 }, (status_x - left - SPACE_XS).max(1.0), 1);
        leading(ui.painter(), top, left, text, if tickable || ticked { INK } else { INK_2 });
        if let Some(g) = explanation {
            ui.painter().galley(pos2(left, top.bottom() - 2.0), g, DIM);
        }
        (resp.clicked() && tickable, clicked)
    }

    pub fn swatch(ui: &mut egui::Ui, value: &mut Color32) -> egui::Response {
        ui.color_edit_button_srgba(value)
    }
    /// A labelled switch: the label, then a small track; the accent shows
    /// only in the track when on.
    pub fn toggle(ui: &mut egui::Ui, value: &mut bool, label: &str) -> egui::Response {
        let g = ui.painter().layout_no_wrap(label.to_owned(), body(), INK_2);
        let track_w = 26.0;
        let (rect, mut resp) =
            ui.allocate_exact_size(vec2(g.size().x + 12.0 + track_w + 4.0, CONTROL_H), Sense::click());
        if resp.clicked() {
            *value = !*value;
            resp.mark_changed();
        }
        let st = control_state(ui, &resp, false);
        let on = *value || (st == State::On);
        let label_ink = match st {
            State::Off => OFF,
            State::Idle => INK_2,
            _ => INK,
        };
        leading(ui.painter(), rect, rect.min.x + 4.0, g, label_ink);
        let track = Rect::from_min_size(
            pos2(rect.max.x - track_w - 4.0, rect.center().y - 7.0),
            vec2(track_w, 14.0),
        );
        paint_switch(ui, track, on, st);
        resp
    }
    /// The switch's track and knob in a state. Off still shows its track
    /// (TRACK under an edge) and the knob at the leading end, so the off
    /// value reads as a control, not as text.
    fn paint_switch(ui: &egui::Ui, track: Rect, on: bool, st: State) {
        let off = st == State::Off;
        let fill = match (on, off) {
            (true, false) if st == State::Press => PRIMARY_PRESS,
            (true, false) if st == State::Hover => PRIMARY_HOVER,
            (true, false) => ACCENT,
            (false, false) if matches!(st, State::Hover | State::Press) => HOVER_EDGE,
            _ => TRACK,
        };
        ui.painter().rect_filled(track, CornerRadius::same(7), fill);
        if !on {
            ui.painter().rect_stroke(track, CornerRadius::same(7), Stroke::new(1.0_f32, HOVER_EDGE), egui::StrokeKind::Inside);
        }
        let knob_x = if on { track.max.x - 7.0 } else { track.min.x + 7.0 };
        let knob = match (on, off) {
            (_, true) => OFF,
            (true, _) => BRIGHT,
            _ => INK_2,
        };
        ui.painter().circle_filled(pos2(knob_x, track.center().y), 5.0, knob);
        if st == State::Focus {
            paint_focus(ui, track, 7);
        }
    }
    /// The one Boolean row of a form (settings, operation forms, prompts):
    /// the kit switch at the leading edge, then its label, wrapping. The
    /// caller owns the value and flips it on a click. Off shows the empty
    /// track, so an unchecked option never reads as plain text (M14, P9).
    pub fn switch_row(ui: &mut egui::Ui, label: &str, on: bool, enabled: bool) -> egui::Response {
        const TRACK_W: f32 = 26.0;
        let width = ui.available_width();
        let text_x = SPACE_S + TRACK_W + SPACE_S;
        let ink = if enabled { INK } else { OFF };
        let mut job = egui::text::LayoutJob::single_section(label.to_owned(), egui::TextFormat {
            font_id: body(), color: ink, ..Default::default() });
        job.wrap.max_width = (width - text_x - SPACE_S).max(40.0);
        let g = ui.painter().layout_job(job);
        let sense = if enabled { Sense::click() } else { Sense::hover() };
        let (rect, resp) = ui.allocate_exact_size(vec2(width, (g.size().y + 8.0).max(ROW_H)), sense);
        let st = if enabled { control_state(ui, &resp, false) } else { State::Off };
        let st = if st == State::On { State::Idle } else { st };
        if matches!(st, State::Hover | State::Press) {
            paint_state(ui, rect, st, R_ROW);
        }
        let on = on || specimen_state(ui) == Some(State::On);
        let track = Rect::from_min_size(pos2(rect.min.x + SPACE_S, rect.center().y - 7.0), vec2(TRACK_W, 14.0));
        paint_switch(ui, track, on, st);
        let label_ink = if st == State::Off { OFF } else { INK };
        leading(ui.painter(), rect, rect.min.x + text_x, g, label_ink);
        resp
    }
    /// A select with a caller-supplied display value (including custom presets).
    pub fn select(ui: &mut egui::Ui, id: impl std::hash::Hash, current: &str, names: &[&str])
        -> (Option<usize>, Option<egui::Id>) {
        let mut selected = None;
        let popup = egui::ComboBox::from_id_salt(id).selected_text(current)
            .width(ui.available_width().min(160.)).show_ui(ui, |ui| {
                for (index, &name) in names.iter().enumerate() {
                    if ui.selectable_label(current == name, name).clicked() { selected = Some(index); }
                }
                ui.layer_id().id
            });
        if let Some(list) = popup.inner {
            super::hang(ui.ctx(), ui.layer_id(), egui::LayerId::new(egui::Order::Foreground, list));
        }
        (selected, popup.inner)
    }

    pub fn choice(ui: &mut egui::Ui, id: impl std::hash::Hash, value: &mut usize, labels: &[&str]) {
        if labels.is_empty() {
            ui.add_enabled(false, egui::Button::new("—"));
            return;
        }
        *value = (*value).min(labels.len() - 1);
        if let (Some(index), _) = select(ui, id, labels[*value], labels) { *value = index; }
    }
    /// Keep a drag's value local until release so the edit makes one undo step.
    pub fn percent_slider(ui: &mut egui::Ui, id: egui::Id, committed: f64, max: f64) -> Option<f64> {
        let mut value = ui.data(|d| d.get_temp::<f64>(id)).unwrap_or(committed);
        let r = ui.add(
            egui::Slider::new(&mut value, 0.0..=max)
                .step_by(1.0)
                .suffix("%"),
        );
        if r.is_pointer_button_down_on() {
            ui.data_mut(|d| d.insert_temp(id, value));
        }
        if r.drag_stopped() || (r.changed() && !r.is_pointer_button_down_on()) {
            ui.data_mut(|d| d.remove::<f64>(id));
            if value != committed {
                return Some(value);
            }
        }
        None
    }

    pub fn progress(fraction: f32) -> egui::ProgressBar {
        egui::ProgressBar::new(fraction).fill(INK_2)
    }
    /// Measured progress that fits its container: a visible track the full
    /// available width, the done part in secondary ink.
    pub fn progress_bar(ui: &mut egui::Ui, fraction: f32, height: f32) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let cr = CornerRadius::same((height / 2.0).round() as u8);
        ui.painter().rect_filled(r, cr, TRACK);
        let done = Rect::from_min_size(r.min, vec2(r.width() * fraction.clamp(0.0, 1.0), height));
        ui.painter().rect_filled(done, cr, INK_2);
    }
    pub fn ring(ui: &mut egui::Ui) {
        ui.add(egui::Spinner::new().size(14.0).color(INK_2));
    }
    /// Where a library item lives ("My library", a shared library's name):
    /// a small dark chip on the bottom-left corner of its picture.
    pub fn source_chip(painter: &egui::Painter, picture: Rect, label: &str) {
        let max = (picture.width() - 12.0).max(24.0);
        let mut job = egui::text::LayoutJob::single_section(label.to_owned(), egui::TextFormat { font_id: meta(), color: INK, ..Default::default() });
        job.wrap.max_width = max - 8.0;
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let g = painter.layout_job(job);
        let chip = Rect::from_min_size(pos2(picture.left() + 6.0, picture.bottom() - 22.0), vec2(g.size().x + 8.0, 16.0));
        painter.rect_filled(chip, CornerRadius::same(8), IMAGE_BACK);
        painter.galley(chip.center() - g.size() / 2.0, g, INK);
    }
    /// Kept for callers: a status chip.
    pub fn badge(ui: &mut egui::Ui, label: &str, tone: Color32) {
        status_chip(ui, label, tone)
    }
    pub fn empty_state(ui: &mut egui::Ui, text: &str) {
        ui.label(egui::RichText::new(text).font(body()).color(FAINT));
    }
    /// A label and its value on one PROP_H row: the label 11 DIM at the
    /// leading edge, the value 12 INK at the trailing edge.
    pub fn prop_row(ui: &mut egui::Ui, label: &str, value: &str) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), PROP_H), Sense::hover());
        let off = !ui.is_enabled();
        let g = ui.painter().layout_no_wrap(label.to_owned(), meta(), DIM);
        leading(ui.painter(), r, r.min.x + 8.0, g, if off { OFF } else { DIM });
        let mut job = egui::text::LayoutJob::single_section(
            value.to_owned(),
            egui::TextFormat { font_id: body(), color: INK, ..Default::default() },
        );
        job.wrap.max_width = (r.width() * 0.6).max(40.0);
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let v = ui.painter().layout_job(job);
        let x = r.max.x - 8.0 - v.size().x;
        leading(ui.painter(), r, x, v, if off { OFF } else { INK });
    }
    /// The inspector's subject on one line: the title (13 semibold, cut to
    /// fit) and, at the trailing edge, what it is or how many ("Tag · 9
    /// items", "1 group"). Painted, so a long name never widens the panel.
    pub fn inspector_title(ui: &mut egui::Ui, title: &str, subtitle: &str) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
        let mut right = r.max.x - 8.0;
        if !subtitle.is_empty() {
            let g = super::fit(ui, subtitle, meta(), FAINT, (r.width() * 0.6).max(40.0), 1);
            right -= g.size().x;
            leading(ui.painter(), r, right, g, FAINT);
            right -= 10.0;
        }
        let g = super::fit(ui, title, super::title(), INK, (right - r.min.x - 8.0).max(40.0), 1);
        leading(ui.painter(), r, r.min.x + 8.0, g, INK);
    }
    /// Keep the filename suffix visible and reserve the action's measured width.
    pub fn image_file_row(ui: &mut egui::Ui, label: &str, name: &str) -> bool {
        let mut replace = false;
        property_control(ui, label, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                replace = quiet(ui, "Replace…").clicked();
                let width = ui.available_width();
                let layout = |text: String| ui.painter().layout_no_wrap(text, body(), INK);
                let mut text = layout(name.to_owned());
                if text.size().x > width {
                    let chars: Vec<char> = name.chars().collect();
                    let (mut lo, mut hi) = (0, chars.len());
                    text = layout("…".into());
                    while lo < hi {
                        let keep = (lo + hi).div_ceil(2);
                        let first: String = chars[..keep / 2].iter().collect();
                        let last: String = chars[chars.len() - keep.div_ceil(2)..].iter().collect();
                        let candidate = layout(format!("{first}…{last}"));
                        if candidate.size().x <= width { lo = keep; text = candidate; }
                        else { hi = keep - 1; }
                    }
                }
                let (rect, response) = ui.allocate_exact_size(vec2(width, CONTROL_H), Sense::hover());
                leading(&ui.painter().with_clip_rect(rect), rect, rect.left(), text, INK);
                response.on_hover_text(name);
            });
        });
        replace
    }
    pub fn material_readout(ui: &mut egui::Ui, label: &str, color: Color32, hex: &str) {
        property_control(ui, label, |ui| {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(CONTROL_H, CONTROL_H * 0.6), Sense::hover());
                ui.painter().rect_filled(rect, CornerRadius::same(R_ROW), color);
                ui.painter().rect_stroke(rect, CornerRadius::same(R_ROW), Stroke::new(1.0_f32, EDGE), egui::StrokeKind::Inside);
                ui.label(egui::RichText::new(hex).font(body()).color(INK));
            });
        });
    }
    /// One editable property, with a shared leading label and control baseline.
    pub fn property_control(
        ui: &mut egui::Ui, label: &str, control: impl FnOnce(&mut egui::Ui),
    ) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), CONTROL_H), Sense::hover());
        let column = (r.width() * 0.44).min(160.);
        let label_left = r.left() + SPACE_S;
        let text = super::fit(ui, label, meta(), DIM, column - SPACE_S * 2., 1);
        leading(ui.painter(), r, label_left, text, DIM);
        let controls = Rect::from_min_max(pos2(r.left() + column, r.top()), r.max);
        ui.scope_builder(egui::UiBuilder::new().max_rect(controls)
            .layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = SPACE_S;
            control(ui);
        });
    }

    /// A collapsible section: the caption with a chevron; its open state is
    /// kept per id. Returns the body's value when open.
    pub fn disclosure<R>(
        ui: &mut egui::Ui,
        id: impl std::hash::Hash,
        title: &str,
        default_open: bool,
        body: impl FnOnce(&mut egui::Ui) -> R,
    ) -> Option<R> {
        let id = ui.make_persistent_id(id);
        let mut open = ui.data_mut(|d| *d.get_persisted_mut_or(id, default_open));
        if disclosure_toggle(ui, title, open) {
            open = !open;
            ui.data_mut(|d| d.insert_persisted(id, open));
        }
        open.then(|| body(ui))
    }

    /// A disclosure whose open state is owned by the caller.
    pub fn disclosure_toggle(ui: &mut egui::Ui, title: &str, open: bool) -> bool {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
        let st = control_state(ui, &resp, false);
        let ink = match st {
            State::Off => OFF,
            State::Hover | State::Press | State::Focus => INK,
            _ => DIM,
        };
        if st == State::Focus {
            paint_focus(ui, r, R_ROW);
        }
        chevron(ui.painter(), pos2(r.min.x + 12.0, r.center().y), open, ink);
        let g = ui.painter().layout_no_wrap(title.to_owned(), caption_font(), ink);
        leading(ui.painter(), r, r.min.x + 22.0, g, ink);
        resp.clicked()
    }
    pub fn list_row(ui: &mut egui::Ui, height: f32, selected: bool) -> (Rect, egui::Response) {
        let (rect, resp) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
        match control_state(ui, &resp, selected) {
            State::On => paint_selected_row(ui, rect),
            st => paint_state(ui, rect, st, R_ROW),
        }
        (rect, resp)
    }
    pub fn tree_slots(
        ui: &egui::Ui,
        count_right: f32,
        y: f32,
        eye: i8,
        lock: i8,
        show: bool,
    ) -> (Rect, Rect) {
        let slot = |dx| Rect::from_center_size(pos2(count_right - dx, y), vec2(16., 16.));
        let (e, l) = (slot(64.), slot(44.));
        if show && eye >= 0 {
            paint_row_eye(ui, e, eye);
        }
        if show && lock >= 0 {
            atoms::paint_row_lock(ui, l, lock);
        }
        (e, l)
    }
}
pub use molecules::*;
pub mod organisms {
    use super::*;
    use egui::{Margin, Shadow};
    pub fn path_bar(ui: &mut egui::Ui, path: &[(String, String)], actions: &mut Vec<String>) {
        if path.len() < 2 { return; }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x=SPACE_XS;
            if quiet(ui, "↑").on_hover_text("Up one level").clicked() {
                actions.push(path[path.len()-2].1.clone());
            }
            for (index, (label, action)) in path.iter().enumerate() {
                if index > 0 { ui.label(egui::RichText::new("›").color(FAINT)); }
                if ui.link(label).clicked() { actions.push(action.clone()); }
            }
        });
    }

    /// Selection addresses share a fixed label column; the full path remains
    /// available on hover even in the narrow Filing lens.
    pub fn identity_card(ui: &mut egui::Ui, rows: &[(String, String, String, Option<bool>)], actions: &mut Vec<String>) {
        identity_card_with(ui, rows, actions, None);
    }

    /// The identity card with one row drawn by its owner: `swap` names the
    /// row it replaces, its own label, and draws the value (the member's
    /// Role in place of its Kind, which the role decides).
    pub fn identity_card_with(ui: &mut egui::Ui, rows: &[(String, String, String, Option<bool>)], actions: &mut Vec<String>,
                              mut swap: Option<(&str, &str, &mut dyn FnMut(&mut egui::Ui))>) {
        if rows.is_empty() { return; }
        egui::Frame::NONE.fill(CARD).corner_radius(R_ROW).inner_margin(Margin::same(SPACE_XS as i8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.;
            for (label, value, target, visible) in rows {
                if let Some((replaced, own, draw)) = swap.as_mut().filter(|s| s.0 == label.as_str()) {
                    ui.horizontal(|ui| {
                        ui.add_space(SPACE_S);
                        ui.add_sized([62., PROP_H], egui::Label::new(egui::RichText::new(*own).font(meta()).color(DIM))
                            .halign(egui::Align::Min));
                        let _ = replaced;
                        draw(ui);
                    });
                    continue;
                }
                ui.horizontal(|ui| {
                    ui.add_space(SPACE_S);
                    ui.add_sized([62., PROP_H], egui::Label::new(egui::RichText::new(label).font(meta()).color(DIM))
                        .halign(egui::Align::Min));
                    if let Some(on) = visible {
                        let (rect, eye) = ui.allocate_exact_size(vec2(16., PROP_H), Sense::click());
                        paint_eye(ui, rect, *on);
                        ui.add_space(SPACE_XS);
                        if eye.on_hover_text(format!("Show / hide {value}")).clicked() { actions.push(target.clone()); }
                    }
                    let enabled = !target.is_empty();
                    let text = egui::RichText::new(value).font(body()).color(if enabled { ACCENT } else { INK_2 });
                    let response = ui.add(egui::Label::new(text).truncate().sense(if enabled { Sense::click() } else { Sense::hover() }));
                    if response.clicked() { actions.push(target.clone()); }
                    if enabled {
                        let tip = if label == "Tag" { format!("Show / hide {value}") } else { value.clone() };
                        response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip);
                    }
                });
            }
        });
    }

    /// A glass surface with egui content on it: shadow, then the blurred model
    /// through the rounded shape (glass.rs), then the content. Built like an
    /// egui Frame so call sites read the same.
    pub struct Glass {
        surface: Surface,
        margin: Margin,
        radius: u8,
        accent: Option<Color32>,
    }
    pub fn frame() -> Glass {
        glass(Surface::Pill)
    }
    pub fn glass(surface: Surface) -> Glass {
        Glass {
            surface,
            margin: Margin::same(4),
            radius: surface.radius(),
            accent: None,
        }
    }
    impl Glass {
        pub fn inner_margin(mut self, m: Margin) -> Self {
            self.margin = m;
            self
        }
        pub fn corner_radius(mut self, r: CornerRadius) -> Self {
            self.radius = r.nw;
            self
        }
        /// An accent outline (a field being typed into).
        pub fn stroke(mut self, s: Stroke) -> Self {
            if s.color != EDGE {
                self.accent = Some(s.color);
            }
            self
        }
        pub fn show<R>(
            self,
            ui: &mut egui::Ui,
            add: impl FnOnce(&mut egui::Ui) -> R,
        ) -> egui::InnerResponse<R> {
            let shadow_at = ui.painter().add(egui::Shape::Noop);
            let glass_at = ui.painter().add(egui::Shape::Noop);
            let mut f = egui::Frame::new()
                .inner_margin(self.margin)
                .corner_radius(CornerRadius::same(self.radius));
            if let Some(c) = self.accent {
                f = f.stroke(Stroke::new(1.0_f32, c));
            }
            let inner = f.show(ui, add);
            let rect = inner.response.rect;
            let contact = Shadow {
                offset: [0, 1],
                blur: 2,
                spread: 0,
                color: CONTACT,
            };
            let mut shadows = vec![egui::Shape::Rect(
                self.surface
                    .shadow()
                    .as_shape(rect, CornerRadius::same(self.radius)),
            )];
            if self.surface != Surface::Bar {
                shadows.push(egui::Shape::Rect(
                    contact.as_shape(rect, CornerRadius::same(self.radius)),
                ));
            }
            ui.painter().set(shadow_at, egui::Shape::Vec(shadows));
            ui.painter().set(
                glass_at,
                crate::glass::pane(rect, self.radius as f32, self.surface.look()),
            );
            inner
        }
    }

    /// The value field on the geometry (ui/value_field.rs): caption and value
    /// on raised glass. Typing shows an accent edge and a caret; a committed
    /// value reads back with a check until the next action.
    pub fn value_pill(ui: &mut egui::Ui, caption: &str, value: &str, typing: bool, committed: bool) {
        value_pill_tone(ui, caption, value, typing, committed, false);
    }

    /// `value_pill`; `error`: the value is a refusal (a size that does not
    /// fit), edged and written in the error colour.
    pub fn value_pill_tone(ui: &mut egui::Ui, caption: &str, value: &str, typing: bool, committed: bool, error: bool) {
        let edge = if error { ERROR } else if typing { ACCENT } else { EDGE };
        glass(Surface::Raised)
            .stroke(Stroke::new(1.0_f32, edge))
            .corner_radius(CornerRadius::same(R_CONTROL))
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = vec2(SPACE_S, 0.0);
                    if !caption.is_empty() {
                        ui.label(egui::RichText::new(caption).font(meta()).color(FAINT));
                    }
                    let v = ui.label(egui::RichText::new(value).font(title_font())
                        .color(if error { ERROR } else if typing { BRIGHT } else { INK }));
                    if typing {
                        // A drawn caret: the "▏" glyph read as an "l" after a unit.
                        let x = v.rect.max.x + 2.0;
                        ui.painter().vline(x, v.rect.y_range().shrink(2.0), Stroke::new(1.5_f32, ACCENT));
                        ui.add_space(2.0);
                    }
                    if committed {
                        ui.label(egui::RichText::new("✓").font(meta()).color(OK));
                    }
                });
            });
    }

    /// The keystroke overlay for recordings (keycast.rs): each key or chord
    /// lit like the active tool, the tool it armed after it, a typed value
    /// as a field. On the pill glass while held; plain and fading after.
    pub fn keystroke_pill(ui: &mut egui::Ui, chips: &[crate::keycast::Chip], opacity: f32) {
        let content = |ui: &mut egui::Ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(SPACE_XS, 0.0);
                for chip in chips {
                    let font = if chip.typed { title_font() } else { strong(TYPE_TITLE) };
                    let g = ui.painter().layout_no_wrap(chip.keys.clone(), font, BRIGHT);
                    let w = (g.size().x + 2.0 * SPACE_S).max(CONTROL_H + 4.0);
                    let (r, _) = ui.allocate_exact_size(vec2(w, BUTTON_H), Sense::hover());
                    if chip.typed {
                        ui.painter().rect_filled(r, R_CONTROL, FIELD);
                        ui.painter().rect_stroke(r, R_CONTROL, Stroke::new(1.0_f32, ACCENT), egui::StrokeKind::Inside);
                    } else {
                        paint_lit(ui, r, R_CONTROL);
                    }
                    ui.painter().galley(r.center() - g.size() / 2.0, g, BRIGHT);
                    if !chip.tool.is_empty() {
                        ui.add_space(SPACE_XS);
                        ui.label(egui::RichText::new(&chip.tool).font(body()).color(INK));
                        ui.add_space(SPACE_XS);
                    }
                }
            });
        };
        if opacity >= 1.0 {
            glass(Surface::Pill).inner_margin(Margin::same(4)).show(ui, content);
        } else {
            ui.set_opacity(opacity.max(0.0));
            egui::Frame::new().fill(POPOVER).corner_radius(CornerRadius::same(Surface::Pill.radius()))
                .inner_margin(Margin::same(4)).show(ui, content);
        }
    }

    /// Regions of a large glass sheet. Callers supply each region's content
    /// and keep ownership of their focus, scrolling and commands.
    pub struct SheetFrame {
        pub header: Rect,
        pub side: Option<Rect>,
        pub content: Rect,
        pub detail: Option<Rect>,
        pub footer: Option<Rect>,
    }

    pub fn sheet_frame(ui: &mut egui::Ui, rect: Rect, side_width: f32, detail_width: f32, footer: bool) -> SheetFrame {
        let glass = Surface::Panel;
        let radius = glass.radius();
        let p = ui.painter();
        p.add(glass.shadow().as_shape(rect, CornerRadius::same(radius)));
        p.add(crate::glass::pane(rect, radius as f32, sheet_glass()));
        let rule = Stroke::new(1.0_f32, DIVIDER);
        let header = Rect::from_min_size(rect.min, vec2(rect.width(), BUTTON_H + 2.0 * SPACE_M));
        p.hline(rect.x_range(), header.bottom() - 0.5, rule);
        let footer = footer.then(|| {
            // Room for a primary button with the same 8 pt above and below.
            let top = rect.bottom() - BUTTON_H - 2.0 * SPACE_S;
            p.hline(rect.x_range(), top + 0.5, rule);
            Rect::from_min_max(pos2(rect.left(), top), rect.max)
        });
        let bottom = footer.map_or(rect.bottom(), |r| r.top());
        let mut content = Rect::from_min_max(pos2(rect.left(), header.bottom()), pos2(rect.right(), bottom));
        let side = (side_width > 0.0).then(|| {
            let side = Rect::from_min_size(content.min, vec2(side_width.min(content.width()), content.height()));
            content.min.x = side.right();
            p.vline(side.right() - 0.5, side.y_range(), rule);
            side
        });
        let detail = (detail_width > 0.0).then(|| {
            let x = content.right() - detail_width.min(content.width() * 0.5);
            let detail = Rect::from_min_max(pos2(x, content.top()), content.max);
            content.max.x = x;
            p.vline(x + 0.5, detail.y_range(), rule);
            detail
        });
        ui.interact(rect, ui.id().with("sheet_body"), Sense::click());
        SheetFrame { header, side, content, detail, footer }
    }
    pub fn tree(ui: &mut egui::Ui, id: impl std::hash::Hash, rows: impl FnOnce(&mut egui::Ui)) {
        egui::ScrollArea::vertical().id_salt(id).show(ui, rows);
    }
    pub fn activity_capsule() -> Glass {
        glass(Surface::Pill).inner_margin(Margin::symmetric(8, 3))
    }
    pub fn popover() -> Glass {
        glass(Surface::Raised)
    }
    /// A menu: the raised glass padded 4, rows edge to edge inside it (their
    /// text at 12, the caption lined up with it).
    pub fn menu<R>(ui: &mut egui::Ui, width: f32, rows: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
        popover().inner_margin(Margin::same(4)).show(ui, |ui| {
            ui.set_width(width - 8.0);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            rows(ui)
        })
    }
    /// A notice's tone as a drawn icon, 14 pt: a check (success), an
    /// exclamation in a triangle (warning), a cross in a ring (error), an
    /// "i" in a ring (information). A text glyph read as a stray letter.
    pub fn tone_icon(ui: &mut egui::Ui, tone: &str) -> egui::Response {
        let (r, resp) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
        paint_tone_icon(ui.painter(), r, tone);
        resp
    }
    /// [`tone_icon`] drawn in `r` (square; it scales with the side).
    pub(crate) fn paint_tone_icon(painter: &egui::Painter, r: Rect, tone: &str) {
        let (_, ink) = notice_mark(tone);
        let c = r.center();
        let k = r.width().min(r.height()) / 14.0;
        let at = |x: f32, y: f32| c + vec2(x, y) * k;
        let pen = Stroke::new(1.4 * k.max(0.8), ink);
        match tone {
            "success" => {
                painter.add(egui::Shape::line(vec![at(-4.6, 0.3), at(-1.4, 3.5), at(4.8, -3.6)], pen));
            }
            "warning" => {
                painter.add(egui::Shape::closed_line(vec![at(0.0, -5.8), at(6.2, 5.0), at(-6.2, 5.0)], pen));
                painter.line_segment([at(0.0, -2.0), at(0.0, 1.4)], pen);
                painter.circle_filled(at(0.0, 3.2), 0.9 * k, ink);
            }
            "error" => {
                painter.circle_stroke(c, 6.2 * k, pen);
                painter.line_segment([at(-2.6, -2.6), at(2.6, 2.6)], pen);
                painter.line_segment([at(2.6, -2.6), at(-2.6, 2.6)], pen);
            }
            _ => {
                painter.circle_stroke(c, 6.2 * k, pen);
                painter.line_segment([at(0.0, -0.6), at(0.0, 3.3)], pen);
                painter.circle_filled(at(0.0, -3.0), 0.95 * k, ink);
            }
        }
    }
    pub fn notice_mark(tone: &str) -> (&'static str, Color32) {
        match tone {
            "warning" => ("!", WARN),
            "error" => ("×", ERROR),
            "success" => ("✓", OK),
            _ => ("i", ACCENT),
        }
    }
    /// Where a menu or popover of `size` opens under `anchor` (its trailing
    /// edges lined up when `trailing`), moved to stay inside `screen` less
    /// a gutter: over the anchor when there is no room under it.
    pub fn popover_pos(anchor: Rect, size: egui::Vec2, screen: Rect, trailing: bool) -> Pos2 {
        let bounds = screen.shrink(GUT);
        let x = if trailing { anchor.max.x - size.x } else { anchor.min.x };
        let x = x.min(bounds.max.x - size.x).max(bounds.min.x);
        let under = anchor.max.y + SPACE_XS;
        let y = if under + size.y <= bounds.max.y {
            under
        } else if anchor.min.y - SPACE_XS - size.y >= bounds.min.y {
            anchor.min.y - SPACE_XS - size.y
        } else {
            (bounds.max.y - size.y).max(bounds.min.y)
        };
        pos2(x, y)
    }
    pub fn toast(ui: &mut egui::Ui, opacity: f32, content: impl FnOnce(&mut egui::Ui)) {
        ui.scope(|ui| {
            ui.set_opacity(opacity);
            popover()
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, content);
        });
    }
    pub fn toast_stack<'a, T: 'a>(
        ui: &mut egui::Ui,
        rows: impl Iterator<Item = (&'a T, f32)>,
        mut render: impl FnMut(&mut egui::Ui, &T),
    ) {
        for (row, opacity) in rows.filter(|(_, a)| *a > 0.).take(3) {
            toast(ui, opacity, |ui| render(ui, row));
        }
    }
}
pub use organisms::*;

/// Shared picker input. Sizes are in the caller's display unit.
#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub struct FontChoice {
    pub text: String,
    pub font: String,
    pub bold: bool,
    pub italic: bool,
    pub height: f64,
    pub thickness: Option<f64>,
    #[serde(default)]
    pub lengths: Option<crate::font_lengths::FontLengths>,
    pub unit: String,
    pub minimum: f64,
    pub maximum: f64,
    pub title: String,
    pub editable: bool,
    pub recent: Vec<String>,
    pub favourites: Vec<String>,
}

pub struct FontPicker {
    pub choice: FontChoice,
    families: Vec<String>,
    filter: String,
    focus: bool,
    previews: std::collections::HashMap<String, egui::TextureHandle>,
    sample_key: Option<(String, bool, bool, u32, u32)>,
}

impl FontPicker {
    pub fn new(mut choice: FontChoice) -> Self {
        let families = super::system_fonts::families();
        if choice.font.is_empty() {
            choice.font = families
                .iter()
                .find(|s| s.as_str() == "Helvetica")
                .or(families.first())
                .cloned()
                .unwrap_or_default();
        }
        Self {
            choice,
            families,
            filter: String::new(),
            focus: true,
            previews: Default::default(),
            sample_key: None,
        }
    }

    fn matches(&self) -> Vec<String> {
        let query = self.filter.trim().to_lowercase();
        let mut rows: Vec<_> = self
            .families
            .iter()
            .filter(|s| s.to_lowercase().contains(&query))
            .cloned()
            .collect();
        rows.sort_by_key(|s| {
            (
                self.choice
                    .recent
                    .iter()
                    .position(|r| r == s)
                    .unwrap_or(usize::MAX),
                !self.choice.favourites.contains(s),
            )
        });
        rows
    }

    pub fn type_filter(&mut self, text: &str) {
        self.filter.push_str(text);
        let rows = self.matches();
        if !rows.contains(&self.choice.font) {
            self.choice.font = rows.first().cloned().unwrap_or_default();
        }
        self.focus = true;
    }

    fn toggle_star(&mut self, name: &str) {
        if self.choice.favourites.iter().any(|s| s == name) {
            self.choice.favourites.retain(|s| s != name);
        } else {
            self.choice.favourites.push(name.into());
        }
    }

    fn remember(&mut self) {
        self.choice.recent.retain(|s| s != &self.choice.font);
        self.choice.recent.insert(0, self.choice.font.clone());
        self.choice.recent.truncate(10);
    }

    fn step(&mut self, rows: &[String], down: bool) -> Option<usize> {
        if rows.is_empty() {
            return None;
        }
        let at = rows.iter().position(|r| r == &self.choice.font);
        let next = at.map_or(0, |i| {
            if down {
                (i + 1).min(rows.len() - 1)
            } else {
                i.saturating_sub(1)
            }
        });
        self.choice.font = rows[next].clone();
        Some(next)
    }

    pub fn popup(&mut self, ctx: &egui::Context, anchor: Pos2) -> Option<bool> {
        let id = egui::Id::new("font_picker");
        let area = egui::Modal::default_area(id).anchor(egui::Align2::CENTER_TOP, anchor - ctx.screen_rect().center_top());
        let modal = egui::Modal::new(id)
            .area(area)
            .frame(egui::Frame::NONE)
            .backdrop_color(CLEAR)
            .show(ctx, |ui| {
                let mut answer = None;
                glass(Surface::Raised)
                    .inner_margin(egui::Margin::same(SPACE_S as i8))
                    .show(ui, |ui| {
                        ui.set_width(320.);
                        answer = self.show(ui);
                    });
                answer
            });
        modal
            .inner
            .or_else(|| modal.backdrop_response.clicked().then_some(false))
    }

    /// Some(true) applies and Some(false) cancels the draft.
    pub fn show(&mut self, ui: &mut egui::Ui) -> Option<bool> {
        use egui::{Key, Modifiers};
        ui.label(egui::RichText::new(&self.choice.title).font(title_font()));
        if self.choice.editable {
            ui.horizontal(|ui| {
                ui.label(&super::tr("Text"));
                ui.add(field(&mut self.choice.text).desired_width(ui.available_width()));
            });
        }
        let search =
            ui.add(search(&mut self.filter, &super::tr("Search fonts")).desired_width(ui.available_width()));
        if self.focus {
            search.request_focus();
            self.focus = false;
        }
        let rows = self.matches();
        if search.changed() && !rows.contains(&self.choice.font) {
            self.choice.font = rows.first().cloned().unwrap_or_default();
        }
        let mut offset = None;
        let row_height = CONTROL_H + ui.spacing().item_spacing.y;
        for (key, down) in [(Key::ArrowUp, false), (Key::ArrowDown, true)] {
            if ui.input_mut(|i| i.consume_key(Modifiers::NONE, key)) {
                offset = self.step(&rows, down).map(|idx| row_height * idx as f32);
            }
        }
        let mut list = egui::ScrollArea::vertical().max_height(row_height * 5.);
        if let Some(y) = offset {
            list = list.vertical_scroll_offset(y);
        }
        if rows.is_empty() {
            ui.label(&super::tr("No matching families"));
        }
        let scale = ui.ctx().pixels_per_point();
        let key = (
            self.choice.text.clone(),
            self.choice.bold,
            self.choice.italic,
            scale.to_bits(),
            ui.available_width().to_bits(),
        );
        if self.sample_key.as_ref() != Some(&key) {
            self.previews.clear();
            self.sample_key = Some(key);
        }
        list.show_rows(ui, CONTROL_H, rows.len(), |ui, range| {
            self.previews
                .retain(|name, _| rows[range.clone()].contains(name));
            for name in &rows[range] {
                ui.horizontal(|ui| {
                    let star = if self.choice.favourites.contains(name) {
                        "★"
                    } else {
                        "☆"
                    };
                    if quiet(ui, star).on_hover_text(&super::tr("Favourite font")).clicked() {
                        self.toggle_star(name);
                    }
                    let selected = name == &self.choice.font;
                    let (rect, response) = list_row(ui, CONTROL_H, selected);
                    let left = rect.left_center() + vec2(SPACE_S, 0.);
                    let mid = left + vec2(rect.width() * 0.48, 0.);
                    ui.painter()
                        .with_clip_rect(rect.with_max_x(mid.x - SPACE_XS))
                        .text(left, egui::Align2::LEFT_CENTER, name, body(), INK);
                    let sample = if self.choice.text.is_empty() {
                        name
                    } else {
                        &self.choice.text
                    };
                    let bounds = Rect::from_min_max(pos2(mid.x, rect.top()), rect.max);
                    if !self.previews.contains_key(name) {
                        if let Some(image) = super::system_fonts::sample(
                            name,
                            sample,
                            self.choice.bold,
                            self.choice.italic,
                            TYPE_BODY,
                            scale,
                            bounds.size(),
                        ) {
                            let texture =
                                ui.ctx()
                                    .load_texture(name, image, egui::TextureOptions::LINEAR);
                            self.previews.insert(name.clone(), texture);
                        }
                    }
                    if let Some(texture) = self.previews.get(name) {
                        ui.painter().image(
                            texture.id(),
                            bounds,
                            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                            INK_2,
                        );
                    }
                    if response.clicked() {
                        self.choice.font = name.clone();
                    }
                });
            }
        });
        ui.columns(2, |cols| {
            if switch_row(&mut cols[0], &super::tr("Bold"), self.choice.bold, true).clicked() { self.choice.bold = !self.choice.bold; }
            if switch_row(&mut cols[1], &super::tr("Italic"), self.choice.italic, true).clicked() { self.choice.italic = !self.choice.italic; }
        });
        ui.horizontal(|ui| {
            ui.label(&super::tr("Size"));
            if let Some(lengths) = &mut self.choice.lengths {
                lengths.edit(0, ui, &mut self.choice.height, self.choice.minimum, self.choice.maximum);
            } else {
                ui.add(number(&mut self.choice.height, &self.choice.unit).range(self.choice.minimum..=self.choice.maximum));
            }
        });
        if let Some(depth) = &mut self.choice.thickness {
            ui.horizontal(|ui| {
                ui.label(&super::tr("Extrusion"));
                if let Some(lengths) = &mut self.choice.lengths {
                    lengths.edit(1, ui, depth, 0., self.choice.maximum);
                } else {
                    ui.add(number(depth, &self.choice.unit).range(0.0..=self.choice.maximum));
                }
            });
        }
        let length_error = self.choice.lengths.as_ref().and_then(|draft| draft.error());
        if let Some(message) = length_error {
            caption_plain(ui, message);
        }
        let lengths_valid = length_error.is_none();
        let mut answer = None;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let valid = lengths_valid && rows.contains(&self.choice.font)
                && (!self.choice.editable || !self.choice.text.trim().is_empty());
            ui.add_enabled_ui(valid, |ui| {
                if sheet_button(ui, &super::tr("Apply"), "↩", 1) || valid && ui.input(|i| i.key_pressed(Key::Enter)) {
                    self.remember();
                    answer = Some(true);
                }
            });
            if sheet_button(ui, &super::tr("Cancel"), "esc", 0) || ui.input(|i| i.key_pressed(Key::Escape)) {
                answer = Some(false);
            }
        });
        answer
    }
}

/// One run of formatted prose. Link ids are verbs owned by the sheet.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ProseSpan {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub heading: bool,
    pub code: bool,
    pub link: String,
}

pub fn prose(ui: &mut egui::Ui, spans: &[ProseSpan]) -> Option<String> {
    let mut clicked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.;
        for span in spans {
            let font = if span.heading { heading() } else if span.bold { strong(TYPE_BODY) }
                else if span.code { egui::FontId::monospace(TYPE_BODY) } else { body() };
            let mut text = egui::RichText::new(&span.text).font(font).color(INK_2);
            if span.italic { text = text.italics(); }
            if span.link.is_empty() {
                ui.add(egui::Label::new(text).wrap());
            } else if ui.add(egui::Label::new(text.underline().color(ACCENT)).wrap()
                .sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                clicked = Some(span.link.clone());
            }
        }
    });
    clicked
}


#[derive(serde::Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct CreditRow {
    pub name: String,
    pub role: String,
    pub verb: String,
    pub starred: bool,
}

#[derive(Clone, Default)]
struct CreditsRoll {
    offset: f32,
}

impl CreditsRoll {
    fn advance(&mut self, seconds: f32, hovered: bool, wheel: f32, span: f32) {
        if span > 0. {
            let movement = if hovered { -wheel } else { seconds / 0.045 };
            self.offset = (self.offset + movement).rem_euclid(span);
        }
    }
}

/// Loop the credits in a clipped band. Hovering pauses the roll and gives
/// the wheel to the band until the pointer leaves it.
pub fn credits_roll(ui: &mut egui::Ui, id: &str, rows: &[CreditRow], height: f32) -> Option<String> {
    let (band, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::hover());
    if rows.is_empty() || !ui.is_rect_visible(band) { return None; }
    let painter = ui.painter().with_clip_rect(band.intersect(ui.clip_rect()));
    let mut span = 0.;
    let layouts: Vec<_> = rows.iter().map(|row| {
        let offset = span;
        let name = if row.starred { format!("★ {}", row.name) } else { row.name.clone() };
        let name = painter.layout(name, strong(TYPE_BODY), if row.verb.is_empty() { INK } else { ACCENT }, band.width());
        let role = painter.layout(row.role.clone(), body(), INK_2, band.width());
        span += name.size().y + role.size().y + SPACE_M;
        (row, offset, name, role)
    }).collect();
    let key = ui.make_persistent_id(("credits", id));
    let hovered = ui.rect_contains_pointer(band);
    let (dt,wheel) = ui.input_mut(|i| (i.stable_dt.min(0.1), if hovered { std::mem::take(&mut i.smooth_scroll_delta.y) } else { 0. }));
    let offset = ui.data_mut(|data| {
        let roll = data.get_temp_mut_or_default::<CreditsRoll>(key);
        if span > height { roll.advance(dt,hovered,wheel,span); }
        roll.offset
    });
    let mut clicked = None;
    if span > height {
        let thumb = (height * height / span).max(8.);
        let y = band.top() + offset / span * (height - thumb);
        painter.line_segment([pos2(band.right() - 2., y), pos2(band.right() - 2., y + thumb)], Stroke::new(2_f32, DIM));
    }
    let copies = if span > height { 2 } else { 1 };
    for copy in 0..copies {
        for (row, y, name, role) in &layouts {
            let pos = band.left_top() + egui::vec2(0., y - offset + copy as f32 * span);
            let name_box = egui::Rect::from_min_size(pos, name.size());
            let role_box = egui::Rect::from_min_size(name_box.left_bottom(), role.size());
            if !band.intersects(name_box.union(role_box)) {continue;}
            painter.galley(pos,name.clone(),INK);
            painter.galley(role_box.min,role.clone(),INK_2);
            if !row.verb.is_empty() && band.intersects(name_box) {
                let hit = ui.interact(name_box.intersect(band), key.with((&row.verb,copy)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                hit.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Link,true,&row.name));
                if hit.hovered() || hit.has_focus() { painter.line_segment([name_box.left_bottom(), name_box.right_bottom()],egui::Stroke::new(1_f32,ACCENT)); }
                if hit.clicked() {clicked=Some(row.verb.clone());}
            }
        }
    }
    if !hovered && span > height {ui.ctx().request_repaint_after(std::time::Duration::from_millis(45));}
    clicked
}

#[cfg(test)]
mod glass_tests {
    use super::*;

    #[test]
    fn control_rim_fades_over_one_physical_pixel_at_both_densities() {
        for density in [1.0, 2.0] {
            let ctx = egui::Context::default();
            let mut input = egui::RawInput::default();
            input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(density);
            let rect = Rect::from_min_size(pos2(18.25, 21.75), vec2(80.0, BUTTON_H));
            let frame = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| atoms::glass_sheen(ui, rect, R_CONTROL));
            });
            let rim = frame.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Path(path) if path.closed => Some(&path.stroke),
                _ => None,
            }).expect("a closed rim");
            assert_eq!(rim.width * density, 1.0);
            let egui::epaint::ColorMode::UV(color) = &rim.color else { panic!("expected a gradient rim") };
            let top = color(rect, rect.center_top());
            let bottom = color(rect, rect.center_bottom());
            assert_eq!((top, bottom), (BUTTON_RIM_TOP, BUTTON_RIM_BOTTOM));
            assert!((bottom.a() + 1..top.a()).contains(&color(rect, rect.center()).a()));
        }
    }
}

#[cfg(test)]
mod credits_tests {
    use super::CreditsRoll;

    #[test]
    fn automatic_credits_move_and_wrap_in_the_band() {
        let mut roll = CreditsRoll::default();
        roll.advance(0.045,false,0.,5.);
        assert_eq!(roll.offset,1.);
        for _ in 0..5 {roll.advance(0.045,false,0.,5.);}
        assert_eq!(roll.offset,1.);
    }
    #[test]
    fn hover_pauses_and_allows_scrolling_in_both_directions() {
        let mut roll = CreditsRoll::default();
        roll.advance(1.,true,0.,100.);
        assert_eq!(roll.offset,0.);
        roll.advance(1.,true,-24.,100.);
        assert_eq!(roll.offset,24.);
        roll.advance(1.,true,24.,100.);
        assert_eq!(roll.offset,0.);
        roll.advance(0.045,false,0.,100.);
        assert_eq!(roll.offset,1.);
    }
}

#[cfg(test)]
mod font_picker_tests {
    use super::*;
    #[test]
    fn filter_navigation_favourites_and_recent_order() {
        let mut picker = FontPicker::new(FontChoice {
            title: "Font".into(),
            text: "A".into(),
            font: "C".into(),
            bold: false,
            italic: false,
            height: 9.,
            minimum: 6.,
            maximum: 28.,
            thickness: None,
            lengths: None,
            unit: " pt".into(),
            editable: false,
            recent: vec!["C".into()],
            favourites: vec!["B".into()],
        });
        picker.families = ["A", "B", "C"].map(str::to_owned).into();
        assert_eq!(picker.matches(), ["C", "B", "A"]);
        picker.step(&picker.matches(), true);
        assert_eq!(picker.choice.font, "B");
        picker.remember();
        assert_eq!(picker.matches(), ["B", "C", "A"]);
        picker.step(&picker.matches(), false);
        assert_eq!(picker.choice.font, "B");
        picker.toggle_star("B");
        assert!(picker.choice.favourites.is_empty());
        picker.filter = " a ".into();
        assert_eq!(picker.matches(), ["A"]);
        picker.filter = "unknown".into();
        assert_eq!(picker.step(&picker.matches(), true), None);
    }
}

/// A responsive strip of 16:10 catalogue pictures. The last incomplete row
/// keeps the same card width as the full rows above it.
pub fn catalogue_grid(width: f32, ideal: f32) -> (usize, egui::Vec2) {
    let columns = (((width + SPACE_M) / (ideal + SPACE_M)).floor() as usize).max(1);
    let card = ((width - (columns - 1) as f32 * SPACE_M) / columns as f32).max(1.);
    (columns, vec2(card, card * 10. / 16.))
}

fn svg_guide_divisions(guide: &str) -> &'static [f32] {
    match guide {
        "Thirds" => &[1. / 3., 2. / 3.],
        "Golden section" => &[0.382, 0.618],
        "Grid" => &[0.25, 0.5, 0.75],
        _ => &[],
    }
}

#[cfg(test)]
mod svg_guides {
    use super::svg_guide_divisions;

    #[test]
    fn thirds() { assert_eq!(svg_guide_divisions("Thirds"), &[1./3., 2./3.]); }
    #[test]
    fn golden() { assert_eq!(svg_guide_divisions("Golden section"), &[0.382, 0.618]); }
    #[test]
    fn grid() { assert_eq!(svg_guide_divisions("Grid"), &[0.25, 0.5, 0.75]); }
}

/// Fit the entire exported page in its well. Guides are chrome overlays.
pub fn svg_preview(ui: &mut egui::Ui, texture: Option<&egui::TextureHandle>, guide: &str,
                   size: egui::Vec2) -> Option<(f32, f32, f32)> {
    let (well, response) = ui.allocate_exact_size(size, Sense::drag());
    ui.painter().rect_filled(well, R_CONTROL, WELL);
    let available = well.shrink(SPACE_S).size().max(vec2(1., 1.));
    let pixels = texture.map_or(vec2(297., 210.), |tex| tex.size_vec2());
    let page = Rect::from_center_size(well.center(), pixels * (available / pixels).min_elem());
    ui.painter().rect_filled(page, 0, BRIGHT);
    if let Some(tex) = texture {
        egui::Image::new(tex).paint_at(ui, page);
    }
    let painter = ui.painter_at(page);
    let line = |a, b| {
        let points = [page.lerp_inside(a), page.lerp_inside(b)];
        painter.line_segment(points, Stroke::new(2_f32, WELL.gamma_multiply(0.55)));
        painter.line_segment(points, Stroke::new(1_f32, BRIGHT.gamma_multiply(0.8)));
    };
    for &p in svg_guide_divisions(guide) {
        line(vec2(0., p), vec2(1., p));
        line(vec2(p, 0.), vec2(p, 1.));
    }
    if guide == "Diagonals" {
        line(vec2(0., 0.), vec2(1., 1.));
        line(vec2(1., 0.), vec2(0., 1.));
    }
    if guide == "Centre" {
        let side = page.size().min_elem();
        let arm = vec2(0.12 * side, 0.12 * side) / page.size();
        let center = vec2(0.5, 0.5);
        line(center - vec2(arm.x, 0.), center + vec2(arm.x, 0.));
        line(center - vec2(0., arm.y), center + vec2(0., arm.y));
        for pen in [Stroke::new(2_f32, WELL.gamma_multiply(0.55)), Stroke::new(1_f32, BRIGHT.gamma_multiply(0.8))] {
            painter.circle_stroke(page.center(), side * 0.04, pen);
        }
    }
    let drag = response.drag_delta() / page.size();
    let wheel = if response.hovered() {
        ui.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta.y))
    } else { 0. };
    (drag != egui::Vec2::ZERO || wheel != 0.).then(|| (drag.x, drag.y, (wheel / 300.).exp()))
}

/// Fit, inspect at native resolution, or zoom around the pointer in a render.
pub fn render_preview(ui: &mut egui::Ui, texture: Option<&egui::TextureHandle>, size: egui::Vec2) {
    let pixels = texture.map_or(vec2(64., 40.), |t| t.size_vec2());
    let id = ui.make_persistent_id(("render zoom", pixels.x.to_bits(), pixels.y.to_bits()));
    let (mut zoom, mut pan): (Option<f32>, egui::Vec2) = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    ui.horizontal(|ui| {
        if quiet(ui, "Fit to window").clicked() {
            zoom = None;
            pan = egui::Vec2::ZERO;
        }
        if quiet(ui, "100 %").clicked() {
            zoom = Some(1. / ui.ctx().pixels_per_point());
            pan = egui::Vec2::ZERO;
        }
    });
    let (well, response) = ui.allocate_exact_size(size, Sense::drag());
    let fit = (size / pixels).min_elem();
    let scale = zoom.unwrap_or(fit);
    if response.hovered() {
        let scroll = ui.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta.y));
        if let Some(pointer) = response.hover_pos().filter(|_| scroll != 0.) {
            let next = (scale * (scroll / 240.).exp()).clamp(0.02, 16.);
            let offset = pointer - well.center();
            pan = offset - (offset - pan) * (next / scale);
            zoom = Some(next);
        }
    }
    pan += response.drag_delta();
    let page = Rect::from_center_size(well.center() + pan, pixels * zoom.unwrap_or(fit));
    let painter = ui.painter_at(well);
    painter.rect_filled(well, R_CONTROL, WELL);
    if let Some(tex) = texture {
        painter.image(tex.id(), page, Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)), BRIGHT);
    } else {
        painter.rect_filled(page.shrink(SPACE_XS), R_INSET, SWATCH_FALLBACK);
    }
    ui.data_mut(|d| d.insert_temp(id, (zoom, pan)));
}

/// A catalogue fact may contain an entire licence or a long local path.
pub fn catalogue_fact(ui: &mut egui::Ui, label: &str, value: &str) -> Rect {
    let w = ui.available_width();
    let key_width = (w * 0.34).max(1.);
    let key = ui.painter().layout(label.to_owned(), meta(), DIM, key_width);
    let val = ui.painter().layout(value.to_owned(), body(), INK, (w - key_width - SPACE_S).max(1.));
    let height = key.size().y.max(val.size().y).max(PROP_H);
    let (r, _) = ui.allocate_exact_size(vec2(w, height), Sense::hover());
    ui.painter().galley(r.min, key, DIM);
    ui.painter().galley(r.min + vec2(key_width + SPACE_S, 0.), val, INK);
    r
}

/// Lay out a tag against the full pane before putting it into a wrapping row.
/// A short tag therefore moves intact to the next line.
pub fn catalogue_tag(ui: &mut egui::Ui, label: &str, pane_width: f32) -> Rect {
    let galley = ui.painter().layout(label.to_owned(), meta(), INK_2, (pane_width - 2. * SPACE_S).max(1.));
    let (r, _) = ui.allocate_exact_size(galley.size() + vec2(2. * SPACE_S, SPACE_XS), Sense::hover());
    ui.painter().rect_filled(r, R_ROW, CONTROL);
    ui.painter().galley(r.min + vec2(SPACE_S, SPACE_XS / 2.), galley, INK_2);
    r
}

#[cfg(test)]
mod catalogue_tests {
    use super::*;
    fn draw(f: impl Fn(&mut egui::Ui)) {
        let ctx = egui::Context::default();
        let mut fonts = egui::FontDefinitions::default();
        let data = include_bytes!("../../../../resources/fonts/inter/Inter-Regular.ttf");
        fonts.font_data.insert("inter".into(), std::sync::Arc::new(egui::FontData::from_static(data)));
        fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0,"inter".into());
        ctx.set_fonts(fonts);
        ctx.style_mut(install_style);
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let area=Rect::from_min_size(ui.cursor().min,vec2(200.,600.));
                ui.scope_builder(egui::UiBuilder::new().max_rect(area).layout(egui::Layout::top_down(egui::Align::Min)),|ui| f(ui));
            });
        });
    }

    #[test]
    fn catalogue_grid_tracks_pane_width() {
        for (w, n) in [(160.,1),(380.,2),(580.,3)] {
            let (cols, tile)=catalogue_grid(w,176.);
            assert_eq!(cols,n);
            assert!((tile.x*n as f32 + SPACE_M*(n-1) as f32 - w).abs()<0.001);
        }
    }
    #[test]
    fn two_catalogue_columns_have_sixteen_by_ten_previews() {
        let (cols,tile)=catalogue_grid(480.,176.);
        assert_eq!(cols,2);
        assert_eq!(tile.x*10.,tile.y*16.);
    }
    #[test]
    fn long_authors_and_licences_wrap_inside_the_detail_pane() {
        draw(|ui| {
            let short = catalogue_fact(ui,"Licence","MIT");
            for label in ["Author","License"] {
                let rect = catalogue_fact(ui,label,&"Long catalogue metadata ".repeat(8));
                assert!(rect.height()>short.height() && rect.width()<=201., "{short:?} {rect:?}");
            }
        });
    }
    #[test]
    fn only_tags_wider_than_the_pane_wrap() {
        draw(|ui| {
            let short=catalogue_tag(ui,"data import export",200.);
            let long=catalogue_tag(ui,&"very long tag ".repeat(10),200.);
            assert!(short.height()<CONTROL_H && long.height()>short.height()*2.);
            assert!(long.width()<=201.);
        });
    }
    #[test]
    fn catalogue_cards_follow_the_dark_chrome_palette() {
        draw(|ui| {
            assert!(ui.visuals().dark_mode);
            assert_eq!(ui.visuals().panel_fill,PANEL);
            let rect=catalogue_tag(ui,"Drawing",200.);
            let shapes=ui.ctx().graphics(|g|g.get(ui.layer_id()).unwrap().all_entries().cloned().collect::<Vec<_>>());
            assert!(shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.rect==rect && r.fill==CONTROL)));
        });
    }
}

pub fn site_pin(painter:&egui::Painter, center:Pos2, label:&str) {
    for (width,ink) in [(4.,FIELD),(MARKER_W,ACCENT)] {
        painter.line_segment([center-vec2(SPACE_M,0.),center+vec2(SPACE_M,0.)],Stroke::new(width,ink));
        painter.line_segment([center-vec2(0.,SPACE_M),center+vec2(0.,SPACE_M)],Stroke::new(width,ink));
    }
    let text=painter.layout_no_wrap(label.to_owned(),meta(),INK);
    let pos=center+vec2(SPACE_M,SPACE_XS);
    painter.rect_filled(Rect::from_min_size(pos,text.size()).expand(SPACE_XS),R_INSET,PANEL);
    painter.galley(pos,text,INK);
}

/// Text to copy as it stands (a terminal command): monospace, in a well,
/// selectable.
pub fn code_block(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new().fill(WELL).corner_radius(CornerRadius::same(R_ROW)).inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add(egui::Label::new(egui::RichText::new(text).font(egui::FontId::monospace(TYPE_META)).color(INK)).wrap().selectable(true));
    });
}

/// The ink of an agent task's state: `warn` (needs the user), `ok`
/// (done), `faint` (reverted), anything else dim (working).
pub fn task_tone(tone: &str) -> Color32 {
    match tone {
        "warn" => QUESTION,
        "ok" => DONE,
        "faint" => FAINT,
        _ => WORKING,
    }
}

/// An agent task in the Tasks list: the request on the first line (12
/// medium, cut to fit), the agent and what it changed on the second (11
/// DIM), and the state at the trailing edge, a dot in its tone before it.
pub fn task_row(ui: &mut egui::Ui, title: &str, meta_text: &str, state: &str, tone: &str, selected: bool) -> egui::Response {
    let (rect, resp) = list_row(ui, 40.0, selected);
    if selected {
        ui.painter().rect_filled(Rect::from_min_size(rect.min, vec2(MARKER_W, rect.height())), CornerRadius::same(1), ACCENT);
    }
    let ink = task_tone(tone);
    let s = ui.painter().layout_no_wrap(state.to_owned(), meta(), ink);
    let right = rect.max.x - SPACE_S;
    let state_x = right - s.size().x;
    let line2 = Rect::from_min_max(pos2(rect.min.x, rect.center().y), rect.max);
    let line1 = Rect::from_min_max(rect.min, pos2(rect.max.x, rect.center().y));
    let t = fit(ui, title, strong(TYPE_BODY), INK, rect.width() - 2.0 * SPACE_S, 1);
    leading(ui.painter(), line1.translate(vec2(0.0, 2.0)), rect.min.x + SPACE_S, t, INK);
    let m = fit(ui, meta_text, meta(), DIM, (state_x - rect.min.x - 3.0 * SPACE_S).max(20.0), 1);
    leading(ui.painter(), line2.translate(vec2(0.0, -2.0)), rect.min.x + SPACE_S, m, DIM);
    dot(ui.painter(), pos2(state_x - 7.0, line2.center().y - 2.0), ink);
    leading(ui.painter(), line2.translate(vec2(0.0, -2.0)), state_x, s, ink);
    resp.on_hover_text(title)
}

/// A task's 3D pin where the model shows it: a marker on a short stem,
/// the accent when its task is selected, amber when it needs the user.
pub fn task_pin(ui: &mut egui::Ui, foot: Pos2, selected: bool, attention: bool, changed: usize, right: f32) -> egui::Response {
    let head = Rect::from_center_size(foot - vec2(0.0, 18.0), vec2(22.0, 22.0));
    let resp = ui.interact(head.union(Rect::from_center_size(foot, vec2(4.0, 4.0))), ui.id().with(("task pin", foot.x as i32, foot.y as i32)), Sense::click());
    let edge = if selected { ACCENT } else if attention { WARN } else { INK_2 };
    let painter = ui.painter();
    painter.line_segment([foot, head.center_bottom()], Stroke::new(MARKER_W, edge));
    painter.circle_filled(foot, 2.5, edge);
    painter.rect_filled(head, CornerRadius::same(R_ROW), if resp.hovered() { CARD_HOVER } else { WELL });
    painter.rect_stroke(head, CornerRadius::same(R_ROW), Stroke::new(if selected { MARKER_W } else { 1.0 }, edge), egui::StrokeKind::Inside);
    if selected && changed > 0 {
        let label = painter.layout_no_wrap(format!("{changed} changed"), meta(), INK);
        let size = vec2(label.size().x + 2.0 * SPACE_S, head.height());
        let left = if head.right() + SPACE_XS + size.x <= right {
            head.right() + SPACE_XS
        } else {
            head.left() - SPACE_XS - size.x
        };
        let chip = Rect::from_min_size(pos2(left, head.top()), size);
        painter.rect_filled(chip, CornerRadius::same(R_ROW), WELL);
        painter.rect_stroke(chip, CornerRadius::same(R_ROW), Stroke::new(1.0_f32, ACCENT), egui::StrokeKind::Inside);
        centered(painter, chip, label, INK);
    }
    // A push pin: head, body, needle.
    let c = head.center();
    painter.line_segment([c + vec2(-4.0, -5.0), c + vec2(4.0, -5.0)], Stroke::new(1.4_f32, INK));
    painter.add(egui::Shape::convex_polygon(vec![c + vec2(-2.5, -5.0), c + vec2(2.5, -5.0), c + vec2(4.0, 1.0), c + vec2(-4.0, 1.0)], INK, Stroke::NONE));
    painter.line_segment([c + vec2(0.0, 1.0), c + vec2(0.0, 6.0)], Stroke::new(1.4_f32, INK));
    resp
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    use egui::{Event, PointerButton};

    #[test]
    fn material_base_and_surface_switches_receive_independent_clicks() {
        let ctx = egui::Context::default();
        let mut fonts = egui::FontDefinitions::empty();
        fonts.font_data.insert(
            "Inter".into(),
            egui::FontData::from_static(include_bytes!(
                "../../../../resources/fonts/inter/Inter-Regular.ttf"
            ))
            .into(),
        );
        for family in [
            egui::FontFamily::Proportional,
            egui::FontFamily::Name("medium".into()),
        ] {
            fonts.families.insert(family, vec!["Inter".into()]);
        }
        ctx.set_fonts(fonts);
        let frame = |events| {
            let mut hit = [None, None];
            let input = egui::RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(320., 180.))),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    hit[0] = segmented(ui, &["Colour", "Image"], 0, 180.);
                    hit[1] = segmented(ui, &["Off", "On"], 1, 180.);
                });
            });
            hit
        };
        frame(vec![]);
        for (pos, expected) in [
            (pos2(145., 18.), [Some(1), None]),
            (pos2(36., 18. + super::CONTROL_H + 3.), [None, Some(0)]),
        ] {
            for pressed in [true, false] {
                let hit = frame(vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        pressed,
                        button: PointerButton::Primary,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
                if !pressed {
                    assert_eq!(hit, expected);
                }
            }
        }
    }

    #[test]
    fn dragging_a_material_slider_commits_once_on_release() {
        let ctx = egui::Context::default();
        let id = egui::Id::new("opacity-test");
        let mut time = 0.0;
        let mut frame = |events| {
            time += 0.1;
            let mut edit = None;
            let input = egui::RawInput {
                time: Some(time),
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300.0, 100.0))),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.spacing_mut().slider_width = 140.0;
                    edit = percent_slider(ui, id, 10.0, 100.0);
                });
            });
            edit
        };
        let button = |x, pressed| Event::PointerButton {
            pos: pos2(x, 17.0),
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        assert_eq!(frame(vec![]), None);
        assert_eq!(
            frame(vec![
                Event::PointerMoved(pos2(30.0, 17.0)),
                button(30.0, true)
            ]),
            None
        );
        for x in [65.0, 90.0, 110.0] {
            assert_eq!(frame(vec![Event::PointerMoved(pos2(x, 17.0))]), None);
        }
        let draft = ctx.data(|d| d.get_temp::<f64>(id)).unwrap();
        assert!(draft > 60.0);
        assert_eq!(frame(vec![button(110.0, false)]), Some(draft));
        assert_eq!(ctx.data(|d| d.get_temp::<f64>(id)), None);
        assert_eq!(frame(vec![]), None);
    }
}

/// One line (or `rows` lines) of text cut to `width`.
pub(super) fn fit(ui: &egui::Ui, text: &str, font: egui::FontId, color: Color32, width: f32, rows: usize) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), egui::TextFormat { font_id: font, color, ..Default::default() });
    job.wrap.max_width = width.max(10.0);
    job.wrap.max_rows = rows;
    job.wrap.break_anywhere = rows == 1;
    ui.painter().layout_job(job)
}

/// Native samples of the standard cut patterns. The geometry is an 8 × 3 mm
/// window of built_core.hatches.hatch_marks, clipped and rounded to 0.01 paper mm.
pub const HATCH_KEYS: &str = include_str!("assets/hatches.txt");

mod hatch;
pub(super) use hatch::{hatch_override, imported_hatch, PaperMarks};

pub fn hatch_sample(ui: &egui::Ui, rect: Rect, key: &str, custom: Option<&PaperMarks>) {
    hatch_swatch(ui,rect,key,custom,WELL,INK_2);
}

pub fn hatch_swatch(ui: &egui::Ui, rect: Rect, key: &str, custom: Option<&PaperMarks>, ground:Color32, ink:Color32) {
    let painter = ui.painter();
    painter.rect_filled(rect, R_INSET, ground);
    let paper = rect.shrink(1.);
    if key == "solid" {
        painter.rect_filled(paper, R_INSET, ink);
        return;
    }
    let Some(marks) = custom.or_else(|| hatch::standard(key)) else { return };
    let scale = (paper.width() / 8.).max(paper.height() / 3.);
    let origin = paper.center() - vec2(4., 1.5) * scale;
    let pos = |x, y| origin + vec2(x, y) * scale;
    let painter = painter.with_clip_rect(painter.clip_rect().intersect(paper));
    let stroke = Stroke::new((0.16 * scale).max(1. / ui.ctx().pixels_per_point()), ink);
    for &[x, y, u, v] in &marks.lines {
        painter.line_segment([pos(x, y), pos(u, v)], stroke);
    }
    for &[x, y] in &marks.dots {
        painter.circle_filled(pos(x, y), stroke.width * 0.9, ink);
    }
    for &[x, y, r] in &marks.circles {
        painter.circle_stroke(pos(x, y), r * scale, stroke);
    }
}

/// A paper-mm line type, with a label centered in the last gap of each repeat.
pub fn line_type_preview(ui:&egui::Ui,rect:Rect,pieces:&[f64],text:&str,size:f64,color:Color32){
    if pieces.is_empty(){return;}
    let painter=ui.painter_at(rect);
    let mut pattern=pieces.to_vec();
    let gap=(0.68*size*text.chars().count() as f64+2.*(0.4*size).max(0.6))*4.;
    let text_at=if !text.is_empty(){
        if pattern.last().is_some_and(|n|*n<0.) {let last=pattern.len()-1;pattern[last]-=gap/4.;}
        else {pattern.push(-gap/4.);}
        Some(pattern.len()-1)
    } else {None};
    let mut x=rect.left();
    let y=rect.center().y;
    for (i,n) in pattern.iter().enumerate().cycle().take(4096){
        let end=x+(n.abs()*4.) as f32;
        if *n>0.{painter.line_segment([pos2(x,y),pos2(end,y)],Stroke::new(1_f32,color));}
        else if *n==0.{painter.circle_filled(pos2(x,y),1.,color);}
        else if text_at==Some(i){painter.text(pos2((x+end)/2.,y),egui::Align2::CENTER_CENTER,text,meta(),color);}
        x=end;
        if x>=rect.right(){break;}
    }
}

pub fn piece_sample(ui:&mut egui::Ui,kind:&str,dimensions:&[f64]){
    super::drawing_cuts::piece_view(ui,kind,dimensions);
}

/// A saved camera view, with space reserved while its picture renders.
pub fn scene_preview_row(ui:&mut egui::Ui,name:&str,current:bool,image:Option<&egui::TextureHandle>)->egui::Response {
    let (r,hit)=list_row(ui,38.,current);
    let thumb=Rect::from_center_size(r.left_center()+vec2(29.,0.),vec2(48.,32.));
    ui.painter().rect_filled(thumb,R_INSET,WELL);
    if let Some(image)=image{egui::Image::new(image).corner_radius(R_INSET).paint_at(ui,thumb);}
    let text=fit(ui,name,body(),INK,r.width()-64.,1);
    ui.painter().galley(pos2(thumb.right()+SPACE_S,r.center().y-text.size().y/2.),text,INK);
    hit.on_hover_text(name)
}

/// Paired names in a scrollable preview. Unchanged values use the secondary ink.
pub fn rename_preview(ui: &mut egui::Ui, before: &str, after: &str, pairs: &[String]) {
    let row = |ui: &mut egui::Ui, left: &str, right: &str, header: bool| {
        ui.columns(2, |cells| {
            for (i, value) in [left, right].into_iter().enumerate() {
                let changed = !header && i == 1 && left != right;
                let font = if changed { strong(TYPE_BODY) } else { meta() };
                let color = if changed { INK } else { DIM };
                cells[i].add(egui::Label::new(egui::RichText::new(value).font(font).color(color)).truncate()).on_hover_text(value);
            }
        });
    };
    row(ui, before, after, true);
    egui::ScrollArea::vertical().id_salt("rename preview").max_height(ROW_H * 8.)
        .show_rows(ui, ROW_H, pairs.len() / 2, |ui, indices| {
            for i in indices { row(ui, &pairs[2*i], &pairs[2*i + 1], false); }
        });
}

pub fn line_sample(ui: &egui::Ui, rect: Rect, mm: &str, pattern: &str, color: Color32) {
    let width = (mm.parse::<f32>().unwrap_or(0.18)*3.8).clamp(0.7, 5.);
    let dash: &[f32] = match pattern {
        "dotted" => &[1.,3.], "dashed_short" => &[3.,2.], "dashed_long" => &[12.,4.],
        "dashed" => &[7.,3.], "dashdot" | "center" => &[9.,3.,1.,3.],
        "dashdotdot" | "phantom" | "border" => &[8.,2.,1.,2.,1.,2.], _ => &[],
    };
    let y=rect.center().y;
    let stroke=Stroke::new(width,color);
    if dash.is_empty() { ui.painter().hline(rect.x_range(),y,stroke); return; }
    let mut x=rect.left();
    for run in dash.chunks_exact(2).cycle() {
        ui.painter().hline(x..=(x+run[0]).min(rect.right()),y,stroke);
        x+=run[0]+run[1];
        if x>=rect.right() { break; }
    }
}

/// Host tag overrides belong to the host tab, including while its source is edited.
pub fn host_visibility(ui: &mut egui::Ui, host: &str, tags: &[(String, String, bool)], actions: &mut Vec<String>) {
    if host.is_empty() { return; }
    let popup_id = ui.make_persistent_id(("host visibility", host));
    let button = quiet(ui, "Host visibility ▾");
    if button.clicked() { ui.memory_mut(|m| m.toggle_popup(popup_id)); }
    if !ui.memory(|m| m.is_popup_open(popup_id)) { return; }
    // The dock is itself foreground. Keep its rows below the popup on every frame.
    if ui.layer_id().order == egui::Order::Foreground {
        ui.ctx().set_sublayer(ui.layer_id(), egui::LayerId::new(egui::Order::Foreground, popup_id));
    }
    let content_width = ui.available_width() - ui.spacing().menu_margin.sum().x;
    egui::popup_below_widget(ui, popup_id, &button, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        ui.set_width(content_width);
        caption(ui, host);
        let id = ui.make_persistent_id(("host tag search", host));
        let mut filter = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_default();
        ui.add(search(&mut filter, "Filter host tags"));
        ui.data_mut(|d| d.insert_temp(id, filter.clone()));
        let word = filter.to_lowercase();
        egui::ScrollArea::vertical().max_height(280.).show(ui, |ui| {
            for (key,label,visible) in tags {
                if !label.to_lowercase().contains(&word) { continue; }
                let (rect,resp) = ui.allocate_exact_size(vec2(ui.available_width(),ROW_H), Sense::click());
                paint_state(ui,rect,state_of(&resp,false,true),R_ROW);
                paint_eye(ui,Rect::from_center_size(pos2(rect.left()+12.,rect.center().y),vec2(16.,16.)),*visible);
                ui.painter().text(rect.left_center()+vec2(26.,0.),egui::Align2::LEFT_CENTER,label,body(),INK);
                if resp.clicked() { actions.push(format!("hosteye\u{1f}{key}\u{1f}{}",u8::from(!visible))); }
            }
        });
        if quiet(ui,"Done").clicked() { ui.memory_mut(|m| m.close_popup()); }
    });
}

/// A tag's verbs under the inspector title. Returns where the kind menu
/// opens when "Give it a kind…" is clicked (`kind`: the tag can take one).
pub fn tag_inspector(ui: &mut egui::Ui, key: &str, kind: bool, actions: &mut Vec<String>) -> Option<Pos2> {
    let mut menu = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = SPACE_XS;
        for (verb, label) in [("tagselect", "Select items"), ("tagisolate", "Isolate")] {
            if quiet(ui, label).clicked() {
                actions.push(format!("{verb}\x1f{key}"));
            }
        }
        if kind && key != "preview-tag:Layer 0" {
            let button = quiet(ui, "Give it a kind…");
            if button.clicked() {
                menu = Some(button.rect.left_bottom());
            }
        }
    });
    menu
}

#[cfg(test)]
mod tag_swatch_tests {
    use super::*;

    #[test]
    fn only_an_uncoloured_tag_has_a_downward_slash() {
        let ctx = egui::Context::default();
        for colour in [None, Some(ACCENT)] {
            let mut rect = Rect::NOTHING;
            let frame = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    rect = ui.allocate_exact_size(vec2(16.,16.), Sense::hover()).0;
                    tag_swatch(ui, rect, colour);
                });
            });
            let slash = frame.shapes.iter().any(|s| matches!(&s.shape,
                egui::Shape::LineSegment { points, stroke }
                if *points == [rect.left_top(), rect.right_bottom()] && stroke.color == ERROR));
            assert_eq!(slash, colour.is_none());
        }
    }
}

#[cfg(test)]
mod switch_row_tests {
    use super::*;

    /// The fills a switch row paints, and whether a click flipped it.
    fn row(on: bool, enabled: bool, click: bool) -> (Vec<Color32>, bool) {
        let ctx = egui::Context::default();
        let mut clicked = false;
        let mut fills = Vec::new();
        let at = pos2(20., 20.);
        let events = |pressed| vec![egui::Event::PointerMoved(at), egui::Event::PointerButton {
            pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }];
        for step in 0..3 {
            let raw = egui::RawInput { events: if click && step > 0 { events(step == 1) } else { vec![] }, ..Default::default() };
            let frame = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
                    clicked |= switch_row(ui, "Show at startup", on, enabled).clicked();
                });
            });
            fills = frame.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) => Some(r.fill),
                egui::Shape::Circle(c) => Some(c.fill),
                _ => None,
            }).collect();
        }
        (fills, clicked)
    }

    #[test]
    fn off_shows_an_empty_track_and_on_fills_it() {
        let (off, _) = row(false, true, false);
        assert!(off.contains(&TRACK), "the off value draws its track: {off:?}");
        assert!(!off.contains(&ACCENT));
        let (on, _) = row(true, true, false);
        assert!(on.contains(&ACCENT) && on.contains(&BRIGHT), "{on:?}");
    }

    #[test]
    fn the_whole_row_is_the_hit_target_unless_disabled() {
        assert!(row(false, true, true).1);
        assert!(!row(false, false, true).1);
    }
}

/// Window-side destination rail, inside the glass and outside its content padding.
pub use super::tokens::DESTINATION_STRIP_W;

pub fn destination_strip(ui: &mut egui::Ui, rect: Rect, draw: impl FnOnce(&mut egui::Ui)) {
    ui.painter().vline(rect.left(), rect.y_range(), Stroke::new(1_f32, DIVIDER));
    let inner = rect.shrink2(vec2(2., SPACE_S));
    let mut strip = ui.new_child(egui::UiBuilder::new().id_salt("destinations").max_rect(inner));
    strip.spacing_mut().item_spacing.y = SPACE_XS;
    draw(&mut strip);
}

/// Each destination has the same hit target, including when a badge is present.
pub fn destination_button(ui: &mut egui::Ui, name: &str, glyph: &str, shortcut: &str, badge: &str, active: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(22., 22.), Sense::click());
    // Glyphs drawn at 3/4 of their 30 pt design so they sit in the 22 pt button.
    const K: f32 = 0.75;
    if active {
        paint_selected_row(ui, rect);
    } else {
        paint_state(ui, rect, state_of(&response, false, true), R_CONTROL);
    }
    let ink = if active { BRIGHT } else { INK_2 };
    let center = rect.center();
    if glyph == "folder" {
        let points = [(-8., -6.), (-2., -6.), (0., -3.), (8., -3.), (8., 6.), (-8., 6.)];
        ui.painter().add(egui::Shape::closed_line(points.map(|(x, y)| center + vec2(x, y) * K).to_vec(), Stroke::new(1.4_f32, ink)));
    } else if glyph == "component" {
        let points = [(0., -8.), (7., -4.), (7., 4.), (0., 8.), (-7., 4.), (-7., -4.)];
        let stroke = Stroke::new(1.4_f32, ink);
        ui.painter().add(egui::Shape::closed_line(points.map(|(x, y)| center + vec2(x, y) * K).to_vec(), stroke));
        for (x, y) in [(-7., -4.), (7., -4.), (0., 8.)] {
            ui.painter().line_segment([center, center + vec2(x, y) * K], stroke);
        }
    } else if glyph == "tasks" {
        for dy in [-5., 0., 5.] {
            ui.painter().circle_filled(center + vec2(-6., dy) * K, 1., ink);
            ui.painter().line_segment([center + vec2(-2., dy) * K, center + vec2(7., dy) * K], Stroke::new(1.3_f32, ink));
        }
    } else {
        row_glyph(ui.painter(), center, glyph, ink);
    }
    if !badge.is_empty() {
        let at = rect.right_top() + vec2(-3., 3.);
        ui.painter().circle_filled(at, 5., WARN);
        ui.painter().text(at, egui::Align2::CENTER_CENTER, badge, meta(), PANEL);
    }
    let mut label = format!("{name}  {shortcut}");
    if !badge.is_empty() { label.push_str(" · Needs attention"); }
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, active, &label));
    if response.has_focus() || response.hovered() {
        let text = ui.painter().layout_no_wrap(label.clone(), body(), INK);
        let pos = response.rect.left_center() - vec2(text.size().x + SPACE_M * 2., CONTROL_H / 2.);
        egui::show_tooltip_at(ui.ctx(), response.layer_id, response.id, pos, |ui| { ui.label(label); });
    }
    response.clicked()
}
