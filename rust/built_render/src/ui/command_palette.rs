//! The command palette for the active modelling or Sheets workspace.
use super::*;

pub fn fit_box(cursor: Pos2, size: Vec2, field_height: f32, work: Rect, screen: Rect) -> Rect {
    fn axis(pos: f32, size: f32, lo: f32, hi: f32, outer_lo: f32, outer_hi: f32) -> f32 {
        let (lo, hi) = if size <= hi - lo {
            (lo, hi)
        } else {
            (outer_lo, outer_hi)
        };
        pos.clamp(lo, (hi - size).max(lo))
    }
    let size = size.min(screen.size());
    let x = axis(
        cursor.x - size.x / 2.,
        size.x,
        work.left(),
        work.right(),
        screen.left(),
        screen.right(),
    );
    let y = axis(
        cursor.y - field_height / 2.,
        size.y,
        work.top(),
        work.bottom(),
        screen.top(),
        screen.bottom(),
    );
    Rect::from_min_size(pos2(x, y), size)
}

/// Sweep › L: the type list opens as a popover at the cursor chip (its
/// left edge on the chip's, just below it; above when the screen ends),
/// not as the palette over the model.
pub fn popover_at_chip(chip: Rect, size: Vec2, top: f32, bottom: f32, screen: Rect) -> Rect {
    let size = size.min(screen.size());
    let mut min = pos2(chip.left(), chip.bottom() + 4.);
    if min.y + size.y > bottom {
        min.y = (chip.top() - 4. - size.y).max(top);
    }
    min.x = min.x.clamp(screen.left(), (screen.right() - size.x).max(screen.left()));
    Rect::from_min_size(min, size)
}

impl Ui {
    pub fn start_commands(&mut self, text: String, scope: String) {
        self.cmd_open = true;
        self.cmd_results.clear();
        self.cmd_extra.clear();
        self.cmd_swatches.clear();
        self.cmd_anchor = self.ctx.pointer_latest_pos();
        self.cmd_at = 0;
        self.cmd_focus = true;
        self.actions.push(format!("cmdscope:{scope}"));
        self.actions.push(format!("cmdq:{text}"));
        self.cmd_scope = scope;
        self.cmd_query = text;
    }

    pub fn command_details(&mut self, details: Vec<(String, bool, bool)>) {
        self.cmd_extra = details;
    }

    /// The Sweep picker rows' material colours (the host reads them from
    /// the materials themselves).
    pub fn material_colours(&mut self, colours: Vec<(String, egui::Color32)>) {
        self.cmd_swatches = colours.into_iter().collect();
    }

    /// ⌘K / F3: every command of the window by name, at the top of the model.
    /// (The Sweep picker's own rows below the list carry `OTHER_SOURCES`.)
    pub(super) fn command_palette(&mut self, ctx: &egui::Context, screen: Rect) {
        if !self.cmd_open {
            return;
        }
        let mut run: Option<usize> = None;
        let mut changed = false;
        let mut change_shortcut = None;
        let chip = (self.cmd_scope == "Sweep types")
            .then(|| ctx.memory(|m| m.area_rect(egui::Id::new("cursor_value"))))
            .flatten();
        let bounds = if let Some(chip) = chip {
            popover_at_chip(chip, vec2(380., (CONTROL_H + 1.) * 9. + 85.), TOP_H, screen.bottom() - BOT_H, screen)
        } else {
            let work = Rect::from_min_max(
                pos2(GUT + 2. * CONTROL_H, TOP_H),
                pos2(self.free_right(ctx, screen), screen.bottom() - BOT_H),
            );
            fit_box(
                self.cmd_anchor.unwrap_or(work.center()),
                vec2(560., (CONTROL_H + 1.) * 9. + 85.),
                34.,
                work,
                screen,
            )
        };
        egui::Area::new(egui::Id::new("commands"))
            .fixed_pos(bounds.min)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                glass(Surface::Raised)
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        let width = (bounds.width() - 18.).max(1.);
                        ui.set_width(width);
                        if !self.cmd_scope.is_empty() {
                            ui.label(
                                egui::RichText::new(if self.cmd_scope == "Cut presets" { "Cut profiles and presets" } else if self.cmd_scope == "Junction details" { "Search details" } else { &self.cmd_scope })
                                    .font(meta())
                                    .color(FAINT),
                            );
                        }
                        let r = ui.add(
                            kit::field(&mut self.cmd_query)
                                .hint_text(egui::RichText::new(if matches!(self.cmd_scope.as_str(), "Cut presets" | "Sweep presets") {"Search presets or profiles"}else if self.cmd_scope=="Sweep types" {"Type a size, a range (200–300) or an alias"}else if self.cmd_scope=="Junction details" {"Search details"}else{"Search commands"}).color(FAINT))
                                .font(body())
                                .margin(Margin::symmetric(10, 7))
                                .desired_width((width - 24.).max(1.))
                                .clip_text(true),
                        );
                        if self.cmd_focus {
                            r.request_focus();
                            self.cmd_focus = false;
                        }
                        // A query with no row: the field says so, and Enter runs nothing.
                        if self.cmd_no_match() {
                            ui.painter().text(
                                r.rect.right_center() - vec2(10., 0.),
                                egui::Align2::RIGHT_CENTER,
                                tr("No match"),
                                meta(),
                                FAINT,
                            );
                        }
                        if r.changed() {
                            changed = true;
                            self.cmd_at = 0;
                        }
                        ui.add_space(SPACE_S);
                        ui.spacing_mut().item_spacing = vec2(0.0, 1.0);
                        // The Sweep picker's Other sources stay under the list (pass-5 board).
                        let pinned: Vec<usize> = if self.cmd_scope == "Sweep presets" {
                            self.cmd_results.iter().enumerate().filter(|(_, r)| r.1 == OTHER_SOURCES).map(|(i, _)| i).collect()
                        } else {
                            Vec::new()
                        };
                        let pinned_h = if pinned.is_empty() { 0. } else { (CONTROL_H + 1.) * pinned.len() as f32 + 24. };
                        let rows_height = ((CONTROL_H + 1.) * 9. - pinned_h).min((bounds.height() - 85. - pinned_h).max(CONTROL_H));
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .min_scrolled_height(rows_height)
                            .max_height(rows_height)
                            .show(ui, |ui| {
                                for (i, (label, path, key, enabled)) in
                                    self.cmd_results.iter().enumerate()
                                {
                                    let detail = self.cmd_extra.get(i);
                                    let checked = detail.is_some_and(|d| d.1);
                                    let text = if checked {
                                        format!("✓ {label}")
                                    } else {
                                        label.clone()
                                    };
                                    let preset=self.cmd_scope=="Sweep presets";
                                    if preset && path==OTHER_SOURCES {continue;}
                                    if preset && (i==0 || self.cmd_results[i-1].1!=*path){kit::caption(ui,path);}
                                    let draw=|ui:&mut egui::Ui|command_row(
                                        ui,
                                        &text,
                                        if preset {""}else{path},
                                        key,
                                        *enabled,
                                        self.cmd_at == i,
                                    );
                                    let row=if preset && key.contains(" · "){
                                        ui.horizontal(|ui|{
                                            // The material's own colour (the host sends it), else quiet ink.
                                            let material=key.split(" · ").nth(1).unwrap_or("").trim();
                                            let color=self.cmd_swatches.get(material).copied().unwrap_or(INK_2);
                                            let (rect,_)=ui.allocate_exact_size(vec2(11.,11.),egui::Sense::hover());
                                            kit::tag_swatch(ui,rect,Some(color));
                                            draw(ui)
                                        }).inner
                                    }else{draw(ui)};
                                    let row = row.on_hover_ui(|ui| {
                                        ui.set_max_width(300.);
                                        ui.label(
                                            egui::RichText::new(label)
                                                .font(title_font())
                                                .color(INK),
                                        );
                                        if let Some((tip, _, _)) =
                                            detail.filter(|d| !d.0.is_empty())
                                        {
                                            ui.label(tip);
                                        }
                                        if !key.is_empty() {
                                            ui.label(
                                                egui::RichText::new(key).font(meta()).color(FAINT),
                                            );
                                        }
                                    });
                                    if detail.is_some_and(|d| d.2) {
                                        row.context_menu(|ui| {
                                            if quiet(ui, "Change shortcut…").clicked() {
                                                change_shortcut = Some(i);
                                                ui.close_menu();
                                            }
                                        });
                                    }
                                    if self.cmd_scroll && i == self.cmd_at {
                                        row.scroll_to_me(None);
                                    }
                                    if *enabled && row.clicked() {
                                        run = Some(i);
                                    }
                                    if *enabled
                                        && row.hovered()
                                        && ui.input(|i| i.pointer.delta() != Vec2::ZERO)
                                    {
                                        self.cmd_at = i;
                                    }
                                }
                            });
                        self.cmd_scroll = false;
                        if !pinned.is_empty() {
                            ui.add_space(SPACE_S);
                            kit::caption(ui, OTHER_SOURCES);
                            for i in pinned {
                                let (label, _, key, enabled) = &self.cmd_results[i];
                                let row = command_row(ui, label, "", key, *enabled, self.cmd_at == i);
                                if *enabled && row.clicked() {
                                    run = Some(i);
                                }
                                if *enabled && row.hovered() && ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
                                    self.cmd_at = i;
                                }
                            }
                        }
                    });
            });
        if changed {
            self.actions.push(format!("cmdq:{}", self.cmd_query));
        }
        if let Some(i) = change_shortcut {
            self.cmd_open = false;
            self.actions.push(format!("cmdshortcut:{i}"));
        }
        if let Some(i) = run {
            self.cmd_open = false;
            self.actions.push(format!("cmdrun:{i}"));
        }
    }
}

/// The group of the Sweep picker's pinned rows: draw, import, pick a face.
pub const OTHER_SOURCES: &str = "Other sources";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_tracks_pointer_and_stays_between_the_docks_if_it_fits() {
        let work = Rect::from_min_size(pos2(300., 100.), vec2(1300., 800.));
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1920., 1040.));
        let size = vec2(560., 330.);
        let r = fit_box(pos2(900., 400.), size, 30., work, screen);
        assert_eq!((r.center().x, r.top()), (900., 385.));
        for at in [work.min, work.max, screen.min, screen.max] {
            let r = fit_box(at, size, 30., work, screen);
            assert!(work.contains_rect(r));
            assert_eq!(r.size(), size);
        }
        for work_size in [vec2(400., 250.), vec2(1300., 250.)] {
            let small = Rect::from_min_size(work.min, work_size);
            let r = fit_box(small.center(), size, 30., small, screen);
            assert!(screen.contains_rect(r));
            assert_eq!(r.size(), size);
            if work_size.x >= size.x {
                assert!(r.left() >= small.left() && r.right() <= small.right());
            }
        }
        let tiny = Rect::from_min_size(Pos2::ZERO, vec2(500., 300.));
        assert_eq!(fit_box(tiny.center(), size, 30., tiny, tiny), tiny);
    }

    #[test]
    fn keyboard_skips_disabled_rows_clears_scope_and_cancels_without_running() {
        let Some(mut chrome) = super::super::test_chrome() else { return };
        chrome.start_commands(String::new(), "Edit".into());
        chrome.key("Backspace", true, 0);
        assert!(chrome.cmd_scope.is_empty());
        chrome.set_command_results(vec![
            ("First".into(), "Edit".into(), "".into(), true),
            ("Disabled".into(), "Edit".into(), "".into(), false),
            ("Third".into(), "Edit".into(), "".into(), true),
        ]);
        chrome.actions.clear();
        chrome.key("ArrowDown", true, 0);
        chrome.key("Enter", true, 0);
        assert_eq!(chrome.actions, ["cmdrun:2"]);
        assert!(!chrome.cmd_open);
        chrome.open_commands();
        chrome.actions.clear();
        chrome.key("Escape", true, 0);
        assert!(!chrome.cmd_open && chrome.actions.is_empty());
    }

    /// Sweep › L with a query nothing matches: only the pinned Other
    /// sources are left, and Enter must not run the first of them (Pick a
    /// face). An arrow key still reaches them (polish 2026-12-03 item 4).
    #[test]
    fn enter_with_no_match_runs_nothing_and_the_field_says_so() {
        let Some(mut chrome) = super::super::test_chrome() else { return };
        let pinned = || vec![
            ("Pick a face in the model".into(), OTHER_SOURCES.into(), "Alt-click".into(), true),
            ("Draw a profile…".into(), OTHER_SOURCES.into(), "D".into(), true),
        ];
        chrome.start_commands("zzz".into(), "Sweep presets".into());
        chrome.set_command_results(pinned());
        assert!(chrome.cmd_no_match());
        chrome.actions.clear();
        chrome.key("Enter", true, 0);
        assert!(chrome.actions.is_empty() && chrome.cmd_open, "{:?}", chrome.actions);
        chrome.key("ArrowDown", true, 0);
        chrome.key("Enter", true, 0);
        assert_eq!(chrome.actions, ["cmdrun:0"]);
        // A match keeps Enter on the first row; an empty query is no "no match".
        chrome.start_commands("hea".into(), "Sweep presets".into());
        let mut rows = vec![("HEA 200".into(), "EN".into(), "".into(), true)];
        rows.extend(pinned());
        chrome.set_command_results(rows);
        assert!(!chrome.cmd_no_match());
        chrome.actions.clear();
        chrome.key("Enter", true, 0);
        assert_eq!(chrome.actions, ["cmdrun:0"]);
        chrome.start_commands(String::new(), "Sweep presets".into());
        chrome.set_command_results(pinned());
        assert!(!chrome.cmd_no_match());
        // The other lists: nothing found, Enter runs nothing.
        chrome.start_commands("zzz".into(), "Junction details".into());
        chrome.set_command_results(vec![]);
        chrome.actions.clear();
        chrome.key("Enter", true, 0);
        assert!(chrome.actions.is_empty());
    }
}

#[cfg(test)]
mod popover_tests {
    use super::*;
    #[test]
    fn the_type_list_hangs_from_the_chip() {
        let screen = Rect::from_min_size(pos2(0., 0.), vec2(1440., 900.));
        let chip = Rect::from_min_size(pos2(500., 440.), vec2(190., 30.));
        let r = popover_at_chip(chip, vec2(380., 300.), 40., 860., screen);
        assert_eq!(r.min, pos2(500., 474.));
        // Near the bottom it opens above the chip.
        let low = Rect::from_min_size(pos2(1300., 700.), vec2(190., 30.));
        let r = popover_at_chip(low, vec2(380., 300.), 40., 860., screen);
        assert_eq!(r.max.y, 696.);
        assert_eq!(r.max.x, 1440.);
    }
}
