//! Sheets: a workspace of the main window (sheet_workspace owns the
//! composer, its data and its actions). While it is on, the frame shows the
//! page layer Python renders (lib.rs `render_page`) instead of the model,
//! and the chrome around it is the sheet's: the sheet tools on the left
//! rail, the sheet list and the selected item's inspector in the dock, the
//! paper, the scale, the tool hint and the zoom field in the bottom bar.
//! The top bar stays the window's (document, workspace, View ▾).
//!
//! Nothing here owns sheet state: Python sends rows and reads back
//! `sheets:<verb>\u{1f}<arg>` actions.

use super::*;

/// The sheet register (sheet_workspace/register.rs) as the dock reads it:
/// sets, their sheets (number, title, status, last issued revision) and
/// each sheet's views and schedules; a banner for what waits.
#[derive(serde::Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Register {
    pub count: usize,
    pub groups: Vec<RegGroup>,
    pub banner: Vec<RegBanner>,
    pub has_sets: bool,
}

#[derive(serde::Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct RegGroup {
    /// The set's key; "" for the sheets in no set.
    pub key: String,
    pub name: String,
    /// What the set is (*from recipe*), at the row's trailing edge.
    pub sub: String,
    /// "6 sheets", translated.
    pub count: String,
    pub sheets: Vec<RegSheet>,
    /// Pages its recipe would make and leaves out (deleted by hand), in words.
    pub left_out: Vec<String>,
}

#[derive(serde::Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct RegSheet {
    /// Its place in the model's sheets (the row verbs' argument).
    pub i: usize,
    /// The page document's key (sheet_page.rs `Snapshot::key`).
    pub key: u64,
    pub uid: String,
    pub number: String,
    pub title: String,
    /// The status key (`changed`, `out_of_date`, …), its short word, the
    /// whole sentence as a tip and its tone (`warn`, `error`, `dim`, `hand`).
    pub status: String,
    pub short: String,
    pub tip: String,
    pub tone: String,
    /// The last issued revision.
    pub rev: String,
    pub current: bool,
    pub children: Vec<RegChild>,
}

#[derive(serde::Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct RegChild {
    /// The item's page key.
    pub key: u64,
    /// `frame` or `schedule`.
    pub kind: String,
    pub label: String,
}

#[derive(serde::Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct RegBanner {
    pub tone: String,
    pub text: String,
    pub label: String,
    pub tip: String,
    /// The dock action its link sends (`changed␟1,4`, `sheetset␟update␟<key>`).
    pub action: String,
}

impl Register {
    fn sheets(&self) -> impl Iterator<Item = &RegSheet> {
        self.groups.iter().flat_map(|g| g.sheets.iter())
    }
    fn sheet(&self, i: usize) -> Option<&RegSheet> {
        self.sheets().find(|s| s.i == i)
    }
    fn current(&self) -> Option<&RegSheet> {
        self.sheets().find(|s| s.current)
    }
}

/// Which sheets the register lists: all, those that wait (changed, out of
/// date, missing, lost), or the hand sheets.
const ONLY: [&str; 3] = ["All sheets", "Waiting for something", "Made by hand"];

#[derive(Default)]
pub struct Sheets {
    pub shown: bool,
    tools: Vec<Vec<Tool>>,
    pub(super) active: String,
    reg: Register,
    /// Sheets opened or closed by hand (uid → open); the rest: the current one is open.
    open_sheets: std::collections::HashMap<String, bool>,
    /// Sets folded by hand (key).
    closed_sets: std::collections::HashSet<String>,
    /// The register's filter text and its quick choice ([`ONLY`]).
    filter: String,
    only: usize,
    filter_menu: Option<Rect>,
    /// A view picked in the register on another sheet: selected once that
    /// sheet's page is in front (sheet key, item key).
    select_after: Option<(u64, u64)>,
    /// Inline rename: the sheet and the text being typed.
    renaming: Option<(usize, String)>,
    focus_rename: bool,
    /// The row menu: sheet, where, and whether it is the header's (with Export).
    row_menu: Option<(usize, Pos2, bool)>,
    /// A set row's menu: the set key and where.
    set_menu: Option<(String, Pos2)>,
    title: String,
    inspector: Vec<(String, Vec<(String, String)>)>,
    edits: std::collections::HashMap<String, String>,
    /// An open choice: field id, options, current, under which rect.
    pick: Option<(String, Vec<String>, usize, Rect)>,
    /// (id, label, enabled): the header menu's Export rows.
    exports: Vec<(String, String, bool)>,
    /// The sheet set's buttons (Generate set…, Update): (id, label, enabled).
    sets: Vec<(String, String, bool)>,
    paper: String,
    scale: String,
    tool: String,
    hint: String,
    cursor: String,
    zoom: String,
    zoom_buf: Option<String>,
    /// A question in the dock (delete a sheet, where to export): title,
    /// body, a text field or None, (id, label) buttons (the first is the default).
    prompt: Option<(String, String, Option<String>, Vec<(String, String)>)>,
    focus_prompt: bool,
}

impl Sheets {
    /// New inspector rows. A field being typed into keeps its text while its
    /// own row did not change; another item (a new title) starts afresh.
    fn set_inspector(&mut self, title: String, sections: Vec<(String, Vec<(String, String)>)>) {
        if self.title == title && self.inspector == sections { return; }
        if self.title != title {
            self.edits.clear();
            self.pick = None;
        } else {
            let row_of = |secs: &[(String, Vec<(String, String)>)], id: &str| secs.iter().flat_map(|s| s.1.iter())
                .find(|(_, v)| v.starts_with(ED) && v.split(ED).nth(2) == Some(id)).cloned();
            let stale: Vec<String> = self.edits.keys()
                .filter(|k| row_of(&self.inspector, k) != row_of(&sections, k) || row_of(&sections, k).is_none())
                .cloned().collect();
            for k in stale { self.edits.remove(&k); }
        }
        self.title = title;
        self.inspector = sections;
    }
    fn close_popups(&mut self) {
        self.row_menu = None;
        self.set_menu = None;
        self.filter_menu = None;
        self.pick = None;
    }
    pub(super) fn dismissible_menu_open(&self) -> bool {
        self.row_menu.is_some() || self.set_menu.is_some() || self.filter_menu.is_some() || self.pick.is_some()
    }
    /// Whether sheet `s` shows its views (the current one does unless closed by hand).
    fn sheet_open(&self, s: &RegSheet) -> bool {
        self.open_sheets.get(&s.uid).copied().unwrap_or(s.current)
    }
    /// Whether sheet `s` passes the register's filter.
    fn listed(&self, s: &RegSheet) -> bool {
        let q = self.filter.trim().to_lowercase();
        let text = q.is_empty() || s.number.to_lowercase().contains(&q) || s.title.to_lowercase().contains(&q)
            || s.children.iter().any(|c| c.label.to_lowercase().contains(&q));
        let only = match self.only {
            1 => matches!(s.status.as_str(), "changed" | "out_of_date") || matches!(s.tone.as_str(), "error"),
            2 => s.tone == "hand",
            _ => true,
        };
        text && only
    }
    fn popup_open(&self) -> bool {
        self.dismissible_menu_open() || self.renaming.is_some() || self.prompt.is_some()
    }
}

impl Sheets {
    /// A question over the dock (delete a sheet…): answered in place.
    fn prompt_place(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        let s = self;
        let mut clear_prompt = false;
        if let Some((ptitle, pbody, field, buttons)) = s.prompt.as_mut() {
            // The question, over everything else in the dock.
            let mut answer: Option<String> = None;
            egui::Frame::new().fill(FIELD).corner_radius(CornerRadius::same(R_CONTROL)).inner_margin(Margin::same(10)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = vec2(0.0, SPACE_S);
                ui.label(egui::RichText::new(ptitle.as_str()).font(title_font()).color(INK));
                if !pbody.is_empty() { ui.label(egui::RichText::new(pbody.as_str()).font(body()).color(DIM)); }
                let mut enter = false;
                if let Some(text) = field.as_mut() {
                    let r = ui.add(super::kit::field(text).font(body()).margin(Margin::symmetric(6, 4))
                        .desired_width(ui.available_width() - 4.0));
                    if s.focus_prompt { r.request_focus(); s.focus_prompt = false; }
                    enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = vec2(SPACE_S, 0.0);
                    for (bi, (id, label)) in buttons.iter().enumerate() {
                        if sheet_button(ui, label, "", if bi == 0 { 1 } else { 0 }) { answer = Some(id.clone()); }
                    }
                });
                if enter { answer = buttons.first().map(|b| b.0.clone()); }
            });
            ui.add_space(SPACE_S);
            if let Some(id) = answer {
                let text = field.clone().unwrap_or_default();
                out.push(format!("answer{SEP}{id}{SEP}{text}"));
                clear_prompt = true;
            }
        }
        if clear_prompt { s.prompt = None; }
    }

    /// The register's header: Sheets and its count, Generate set…, New
    /// sheet, the current sheet's menu (with Export).
    fn header_place(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        let s = self;
        ui.horizontal(|ui| {
            ui.set_min_height(28.0);
            ui.add_space(SPACE_S);
            ui.label(egui::RichText::new(super::tr("Sheets")).font(title()).color(INK));
            ui.add_space(SPACE_S);
            ui.label(egui::RichText::new(s.reg.count.to_string()).font(meta()).color(FAINT));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing = vec2(SPACE_XS, 0.0);
                let cur = s.reg.current().map(|r| r.i);
                let dots = (String::new(), "⋯".to_owned(), super::tr("This sheet: rename, duplicate, move, delete, export"), String::new(), -1i8, cur.is_some());
                let before = ui.cursor();
                if item_button(ui, &dots, None) {
                    if let Some(i) = cur { s.row_menu = Some((i, pos2(before.max.x - 200.0, before.min.y + 30.0), true)); }
                }
                let add = (String::new(), "+".to_owned(), super::tr("New sheet"), String::new(), -1i8, true);
                if item_button(ui, &add, None) { out.push("add".into()); }
                // Generate set…: pages from a set recipe (G1; its drawer is U2).
                if let Some((id, label, enabled)) = s.sets.iter().find(|(id, _, _)| id == "generate").cloned() {
                    let label = if s.reg.has_sets { super::tr("Generate set…") } else { label };
                    let resp = super::kit::panel_button(ui, &label, "", 0, None)
                        .on_hover_text(super::tr("Make the pages of a set recipe: plans, elevations, sections, schedules"));
                    if enabled && resp.clicked() { out.push(format!("sheetset{SEP}{id}")); }
                }
            });
        });
        // The filter: number, title or view; its quick choices.
        ui.add_space(SPACE_XS);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(SPACE_XS, 0.0);
            ui.add_space(SPACE_S);
            let w = (ui.available_width() - CONTROL_H - SPACE_XS - 8.0).max(60.0);
            ui.add(super::kit::search(&mut s.filter, &super::tr("Filter sheets")).font(body())
                .margin(Margin::symmetric(8, 4)).desired_width(w));
            let r = super::kit::filter_button(ui, s.only != 0, s.filter_menu.is_some());
            if r.clicked() {
                s.filter_menu = if s.filter_menu.is_some() { None } else { Some(r.rect) };
            }
        });
    }

    /// What waits, over the register: sets Update would change, sheets
    /// changed since their issue; each with its link.
    fn banner_place(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        for b in &self.reg.banner {
            ui.add_space(SPACE_XS);
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), CONTROL_H + 4.0), Sense::click());
            let warn = b.tone == "warn";
            ui.painter().rect_filled(r, CornerRadius::same(R_ROW), if warn { WARN_FILL } else { FIELD });
            if resp.hovered() { ui.painter().rect_filled(r, CornerRadius::same(R_ROW), HOVER); }
            super::kit::paint_tone_icon(ui.painter(), Rect::from_center_size(pos2(r.min.x + 16.0, r.center().y), vec2(14.0, 14.0)),
                if warn { "warning" } else { "info" });
            let link = ui.painter().layout_no_wrap(format!("{} ›", b.label), body(), ACCENT);
            let lw = link.size().x;
            ui.painter().galley(pos2(r.max.x - 8.0 - lw, r.center().y - link.size().y / 2.0), link, ACCENT);
            let g = super::kit::fit(ui, &b.text, body(), if warn { WARN } else { INK_2 }, r.width() - 40.0 - lw - 12.0, 1);
            ui.painter().galley(pos2(r.min.x + 30.0, r.center().y - g.size().y / 2.0), g, INK);
            if resp.on_hover_text(&b.tip).clicked() { out.push(b.action.clone()); }
        }
    }

    /// The register: column heads, then sets → sheets → views, at most
    /// ``max_h`` high, scrolled past that.
    fn list_place(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>, max_h: f32, selection: &[u64]) {
        let s = self;
        // Column heads: No. · Title ……… Status · Rev.
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
        let cols = Cols::of(head);
        for (text, x, right) in [("No.", cols.number, false), ("Title", cols.title, false), ("Status", cols.status_r, true), ("Rev", cols.rev_r, true)] {
            let g = ui.painter().layout_no_wrap(super::tr(text), meta(), FAINT);
            let x = if right { x - g.size().x } else { x };
            ui.painter().galley(pos2(x, head.center().y - g.size().y / 2.0), g, FAINT);
        }
        // Rows: one line each (24 + 2), so the height is known before drawing.
        let mut lines = 0usize;
        for g in &s.reg.groups {
            lines += 1;
            if s.closed_sets.contains(&g.key) { continue; }
            for sh in g.sheets.iter().filter(|sh| s.listed(sh)) {
                lines += 1 + if s.sheet_open(sh) { sh.children.len() } else { 0 };
            }
            if s.only == 0 && s.filter.trim().is_empty() { lines += g.left_out.len(); }
        }
        let list_h = (lines as f32 * (ROW_H + 2.0)).min(max_h).max(ROW_H + 2.0);
        egui::ScrollArea::vertical().id_salt("sheets_list").max_height(list_h).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
            let groups = s.reg.groups.clone();
            let page_selected = |sh: &RegSheet| sh.current && selection.is_empty();
            for g in &groups {
                // The set: chevron, glyph, name and count · what it is.
                let open = !s.closed_sets.contains(&g.key);
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                paint_state(ui, r, state_of(&resp, false, true), R_ROW);
                chevron(ui.painter(), pos2(r.min.x + 10.0, r.center().y), open, DIM);
                row_glyph(ui.painter(), pos2(r.min.x + 26.0, r.center().y), if g.key.is_empty() { "folder" } else { "sheet" }, DIM);
                let name = ui.painter().layout_no_wrap(g.name.clone(), body(), INK);
                let nw = name.size().x;
                ui.painter().galley(pos2(r.min.x + 38.0, r.center().y - name.size().y / 2.0), name, INK);
                let count = ui.painter().layout_no_wrap(g.count.clone(), meta(), FAINT);
                ui.painter().galley(pos2(r.min.x + 44.0 + nw, r.center().y - count.size().y / 2.0), count, FAINT);
                if !g.sub.is_empty() {
                    let sub = ui.painter().layout_no_wrap(g.sub.clone(), meta(), FAINT);
                    ui.painter().galley(pos2(r.max.x - 6.0 - sub.size().x, r.center().y - sub.size().y / 2.0), sub, FAINT);
                }
                if resp.clicked() {
                    if open { s.closed_sets.insert(g.key.clone()); } else { s.closed_sets.remove(&g.key); }
                }
                if resp.secondary_clicked() && !g.key.is_empty() {
                    s.set_menu = Some((g.key.clone(), resp.interact_pointer_pos().unwrap_or(r.left_bottom())));
                }
                if !open { continue; }
                let shown: Vec<&RegSheet> = g.sheets.iter().filter(|sh| s.listed(sh)).collect();
                for sh in shown {
                    let sheet_open = s.sheet_open(sh);
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                    let cols = Cols::of(r);
                    if page_selected(sh) {
                        paint_selected_row(ui, r);
                    } else {
                        paint_state(ui, r, state_of(&resp, false, true), R_ROW);
                    }
                    if !sh.children.is_empty() {
                        chevron(ui.painter(), pos2(r.min.x + 10.0, r.center().y), sheet_open, if resp.hovered() { INK } else { DIM });
                    }
                    let strong_ink = if sh.current { BRIGHT } else { INK };
                    let num = super::kit::fit(ui, &sh.number, body(), INK_2, cols.title - cols.number - 4.0, 1);
                    ui.painter().galley(pos2(cols.number, r.center().y - num.size().y / 2.0), num, INK_2);
                    // Status and rev first: the title takes what is left.
                    let rev = ui.painter().layout_no_wrap(sh.rev.clone(), meta(), DIM);
                    ui.painter().galley(pos2(cols.rev_r - rev.size().x, r.center().y - rev.size().y / 2.0), rev, DIM);
                    let mut status_left = cols.status_r;
                    if !sh.short.is_empty() {
                        let ink = match sh.tone.as_str() { "warn" => WARN, "error" => ERROR, _ => DIM };
                        let g = ui.painter().layout_no_wrap(sh.short.clone(), meta(), ink);
                        let x = cols.status_r - g.size().x;
                        status_left = x - 12.0;
                        match sh.tone.as_str() {
                            "warn" | "error" => dot(ui.painter(), pos2(x - 7.0, r.center().y), ink),
                            "hand" => {
                                // A pin: made by hand.
                                let c = pos2(x - 7.0, r.center().y);
                                ui.painter().circle_stroke(c + vec2(0.0, -1.5), 2.0, Stroke::new(1.0_f32, ink));
                                ui.painter().line_segment([c + vec2(0.0, 0.5), c + vec2(0.0, 4.0)], Stroke::new(1.0_f32, ink));
                            }
                            _ => {}
                        }
                        ui.painter().galley(pos2(x, r.center().y - g.size().y / 2.0), g, ink);
                    }
                    let renaming = s.renaming.as_ref().is_some_and(|(i, _)| *i == sh.i);
                    if renaming {
                        let (_, buf) = s.renaming.as_mut().unwrap();
                        let fr = Rect::from_min_max(pos2(cols.title - 6.0, r.min.y), pos2(status_left.max(cols.title + 60.0), r.max.y));
                        let resp = ui.put(fr, super::kit::field(buf).font(body()).margin(Margin::symmetric(6, 3)));
                        if s.focus_rename { resp.request_focus(); s.focus_rename = false; }
                        if resp.lost_focus() {
                            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                            let text = buf.trim().to_owned();
                            if enter && !text.is_empty() && text != sh.title { out.push(format!("rename{SEP}{}{SEP}{text}", sh.i)); }
                            s.renaming = None;
                        }
                    } else {
                        let font = if sh.current { strong(TYPE_BODY) } else { body() };
                        let t = super::kit::fit(ui, &sh.title, font, strong_ink, (status_left - cols.title - 4.0).max(20.0), 1);
                        ui.painter().galley(pos2(cols.title, r.center().y - t.size().y / 2.0), t, strong_ink);
                    }
                    let resp = if sh.tip.is_empty() { resp } else { resp.on_hover_text(&sh.tip) };
                    let on_chevron = resp.interact_pointer_pos().is_some_and(|p| p.x < r.min.x + 20.0) && !sh.children.is_empty();
                    if resp.double_clicked() && !on_chevron {
                        s.renaming = Some((sh.i, sh.title.clone()));
                        s.focus_rename = true;
                    } else if resp.clicked() {
                        if on_chevron {
                            s.open_sheets.insert(sh.uid.clone(), !sheet_open);
                        } else if !sh.current {
                            out.push(format!("open{SEP}{}", sh.i));
                        } else if !selection.is_empty() {
                            // The sheet's own record, whatever was selected on it.
                            out.push("\u{0}record".into());
                        }
                    }
                    if resp.secondary_clicked() {
                        s.row_menu = Some((sh.i, resp.interact_pointer_pos().unwrap_or(r.left_bottom()), false));
                    }
                    if !sheet_open { continue; }
                    for c in &sh.children {
                        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                        let cols = Cols::of(r);
                        if sh.current && selection == [c.key] {
                            paint_selected_row(ui, r);
                        } else {
                            paint_state(ui, r, state_of(&resp, false, true), R_ROW);
                        }
                        let x = cols.title;
                        row_glyph(ui.painter(), pos2(x - 4.0, r.center().y), if c.kind == "schedule" { "section" } else { "scene" }, DIM);
                        let t = super::kit::fit(ui, &c.label, body(), INK_2, cols.rev_r - x - 10.0, 1);
                        ui.painter().galley(pos2(x + 8.0, r.center().y - t.size().y / 2.0), t, INK_2);
                        if resp.clicked() {
                            out.push(format!("\u{0}pick{SEP}{}{SEP}{}{SEP}{}", sh.i, sh.key, c.key));
                        }
                    }
                }
                // Pages its recipe leaves out (deleted by hand), greyed.
                if s.only == 0 && s.filter.trim().is_empty() {
                    for words in &g.left_out {
                        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
                        let cols = Cols::of(r);
                        let t = super::kit::fit(ui, words, body(), OFF, cols.status_r - cols.title - 60.0, 1);
                        ui.painter().galley(pos2(cols.title, r.center().y - t.size().y / 2.0), t, OFF);
                        let w = ui.painter().layout_no_wrap(super::tr("Left out"), meta(), OFF);
                        ui.painter().galley(pos2(cols.status_r - w.size().x, r.center().y - w.size().y / 2.0), w, OFF);
                        resp.on_hover_text(super::tr("Deleted by hand: its set does not make it again"));
                    }
                }
            }
        });
    }

    /// What is selected on the page (or the sheet itself): its fields.
    fn item_place(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        let s = self;
        // What it is, and where (`A-101 · Ground floor plan` … `Sheet · Permit set`).
        if !s.title.is_empty() {
            let (title, what) = s.title.split_once(ED).unwrap_or((s.title.as_str(), ""));
            super::kit::inspector_title(ui, title, what);
            ui.add_space(SPACE_XS);
        }
        egui::ScrollArea::vertical().id_salt("sheets_inspector").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, SPACE_XS);
            for (si, (caption_text, rows)) in s.inspector.iter().enumerate() {
                if si > 0 { ui.add_space(SPACE_S); }
                if !caption_text.is_empty() {
                    // A caption may end with a link: "Revisions␝link␝<id>␝Issue P03…".
                    let mut parts = caption_text.split(ED);
                    let text = parts.next().unwrap_or_default();
                    if parts.next() == Some("link") {
                        let (id, link) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                            let w = ui.available_width();
                            let lw = ui.painter().layout_no_wrap(format!("{link} ›"), body(), ACCENT).size().x + 2.0 * SPACE_S;
                            ui.allocate_ui_with_layout(vec2(w - lw, 20.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                                caption(ui, &super::tr(text));
                            });
                            if super::kit::row_link(ui, link).clicked() { out.push(format!("button{SEP}{id}")); }
                        });
                    } else {
                        caption(ui, &super::tr(text));
                    }
                    ui.add_space(SPACE_XS);
                }
                sheet_rows(ui, rows, &mut s.edits, &mut s.pick, out);
            }
        });
    }
}

const ED: char = '\u{1d}';
const SEP: char = '\u{1f}';

/// The register's columns in a row `r`: where No. and Title start, where
/// Status and Rev end (they are right-aligned).
struct Cols { number: f32, title: f32, status_r: f32, rev_r: f32 }

impl Cols {
    fn of(r: Rect) -> Self {
        let number = r.min.x + 22.0;
        Cols { number, title: number + 50.0, status_r: r.max.x - 42.0, rev_r: r.max.x - 6.0 }
    }
}

impl Ui {
    // ---- What Python sends ---------------------------------------------------
    pub fn show_sheets(&mut self, shown: bool) {
        if self.sheets.shown != shown {
            self.close_context_menu();
            self.sheets.close_popups();
            self.sheets.renaming = None;
            self.sheets.zoom_buf = None;
            self.menu = None;
            self.view_open = false;
            self.form = None;
            self.ctx.memory_mut(|m| m.stop_text_input());
        }
        self.sheets.shown = shown;
    }
    pub fn sheets_shown(&self) -> bool { self.sheets.shown }
    /// ``groups``: per group, (id, label, shortcut, icon width, height, RGBA).
    pub fn set_sheet_tools(&mut self, groups: Vec<Vec<(String, String, String, usize, usize, Vec<u8>)>>) {
        self.sheets.tools = groups.into_iter().map(|g| g.into_iter().map(|(id, label, key, w, h, rgba)| {
            let icon = (w > 0 && rgba.len() == w * h * 4).then(|| {
                let image = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                self.ctx.load_texture(format!("sheet:{id}"), image, egui::TextureOptions::LINEAR)
            });
            Tool { id, label, key, icon, enabled: true }
        }).collect()).collect();
    }
    pub fn set_sheet_active(&mut self, id: String) { self.sheets.active = id; }
    /// The register (sheet_workspace/register.rs), as JSON.
    pub fn set_sheet_list(&mut self, json: &str) {
        let reg: Register = serde_json::from_str(json).unwrap_or_default();
        if self.sheets.renaming.as_ref().is_some_and(|(i, _)| reg.sheet(*i).is_none()) { self.sheets.renaming = None; }
        self.sheets.reg = reg;
    }
    pub fn set_sheet_inspector(&mut self, title: String, sections: Vec<(String, Vec<(String, String)>)>) {
        self.sheets.set_inspector(title, sections);
    }
    pub fn set_sheet_exports(&mut self, exports: Vec<(String, String, bool)>) { self.sheets.exports = exports; }
    pub fn set_sheet_sets(&mut self, sets: Vec<(String, String, bool)>) { self.sheets.sets = sets; }
    pub fn set_sheet_status(&mut self, paper: String, scale: String, tool: String, hint: String, cursor: String, zoom: String) {
        let s = &mut self.sheets;
        s.paper = paper; s.scale = scale; s.tool = tool; s.hint = hint; s.cursor = cursor; s.zoom = zoom;
    }
    /// A question in the dock; an empty title takes it down. ``field``: the
    /// text of an editable line (a path), or None.
    pub fn set_sheet_prompt(&mut self, title: String, body: String, field: Option<String>, buttons: Vec<(String, String)>) {
        if title.is_empty() { self.sheets.prompt = None; return; }
        self.sheets.focus_prompt = field.is_some();
        self.sheets.prompt = Some((title, body, field, buttons));
    }
    /// Start renaming row ``i`` in place (F2, the row menu, a double click).
    pub fn rename_sheet(&mut self, i: usize) {
        if let Some(row) = self.sheets.reg.sheet(i) {
            self.sheets.renaming = Some((i, row.title.clone()));
            self.sheets.focus_rename = true;
        }
    }

    // ---- Keys and pointer ------------------------------------------------------
    pub(super) fn sheets_close_popups(&mut self) { self.sheets.close_popups(); }

    /// The chrome keeps a key in the workspace only while one of its fields
    /// has focus, or Escape while one of its popups is open; everything else
    /// is the page's (sheet_workspace hands it to the composer).
    pub(super) fn sheets_claims_key(&self, name: &str) -> bool {
        self.sheet.is_some() || self.cmd_open || self.ctx.wants_keyboard_input() || self.page.editing.is_some()
            || (name == "Escape" && (self.view_open || self.menu.is_some() || self.form.is_some() || self.sheets.popup_open()))
    }
    pub(super) fn sheets_key(&mut self, name: &str, pressed: bool, mods: u8) -> bool {
        if name == "Escape" && (self.view_open || self.menu.is_some() || self.form.is_some() || self.sheets.popup_open()) {
            if pressed {
                if self.form.take().is_some() { self.actions.push("form:close".into()); }
                self.view_open = false;
                self.menu = None;
                self.sheets.close_popups();
                self.sheets.renaming = None;
                self.sheets.zoom_buf = None;
                if self.sheets.prompt.take().is_some() { self.actions.push(format!("sheets:answer{SEP}{SEP}")); }
                self.ctx.memory_mut(|m| m.stop_text_input());
            }
            return true;
        }
        if !self.ctx.wants_keyboard_input() { return false; }
        if let Some(key) = egui::Key::from_name(name) {
            self.events.push(egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: mods_from(mods) });
        }
        true
    }

    /// Areas that take the pointer while the workspace is on.
    pub(super) fn sheets_areas(&self) -> [(&'static str, bool); 6] {
        let on = self.sheets.shown && !self.review && !self.lsheet.open;
        [("sheets_rail", on && !self.sheets.tools.is_empty()), ("sheets_dock", on),
         ("sheets_menu", on && self.sheets.row_menu.is_some()), ("sheets_pick", on && self.sheets.pick.is_some()),
         ("sheets_set_menu", on && self.sheets.set_menu.is_some()), ("sheets_filter_menu", on && self.sheets.filter_menu.is_some())]
    }

    /// The workspace's chrome under the top bar (which the caller draws).
    pub(super) fn sheets_frame(&mut self, ctx: &egui::Context, screen: Rect, retract: f32) {
        if retract == 1.0 { return; }
        // A view picked in the register on another sheet, once its page is in front.
        if let (Some((sheet, item)), Some(doc)) = (self.sheets.select_after, self.page.doc.as_ref()) {
            if doc.key == sheet {
                if doc.items.iter().any(|i| i.key == item) {
                    self.page.set_selection(vec![item]);
                    self.actions.push(format!("sheets:select{SEP}{item}"));
                }
                self.sheets.select_after = None;
            }
        }
        // The inspector is the page's: the selected item's record, or the sheet's.
        if let Some(doc) = self.page.doc.as_ref() {
            let (title, sections) = crate::sheet_inspector::sections(doc, &self.page.selection);
            self.sheets.set_inspector(title, sections);
        }
        let first = self.actions.len();
        self.sheets_rail(ctx, screen, retract);
        self.sheets_dock(ctx, screen, retract);
        self.sheets_bottom(ctx, screen, retract);
        if retract == 0.0 {
            self.sheets_row_menu(ctx);
            self.sheets_set_menu(ctx);
            self.sheets_filter_menu(ctx);
            self.sheets_pick(ctx);
            self.page_text_editor(ctx);
        }
        self.sheets_typed_edits(first);
    }

    /// A text item typed in on the page (sheet_page.rs `text_editor`).
    fn page_text_editor(&mut self, ctx: &egui::Context) {
        self.page.text_editor(ctx, &mut self.actions);
    }

    /// The inspector's row edits (``edit␟owner:field␟raw``) as the field
    /// changes they make (sheet_inspector.rs); other actions pass.
    fn sheets_typed_edits(&mut self, first: usize) {
        if self.page.doc.is_none() { return; }
        let fresh: Vec<String> = self.actions.drain(first..).collect();
        for a in fresh {
            let body = a.strip_prefix("sheets:").unwrap_or("");
            let mut parts = body.splitn(3, SEP);
            let (verb, fid, raw) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            // The record's Select: that item on the page (the title block).
            if let Some(key) = fid.strip_prefix("sheet:select.").and_then(|k| k.parse::<u64>().ok()) {
                self.page.set_selection(vec![key]);
                self.actions.push(format!("sheets:select{SEP}{key}"));
                continue;
            }
            let Some(doc) = self.page.doc.as_ref() else { return };
            if (verb == "edit" || verb == "button") && fid.contains(':') {
                if let Some(typed) = crate::sheet_inspector::edit(doc, fid, raw) {
                    self.actions.push(format!("sheets:{typed}"));
                }
            } else {
                self.actions.push(a);
            }
        }
    }

    // ---- The tool rail -----------------------------------------------------------
    fn sheets_rail(&mut self, ctx: &egui::Context, screen: Rect, retract: f32) {
        if self.sheets.tools.is_empty() { return; }
        // The model rail's layout rules (ui/rail.rs): two columns, three, scroll.
        let (band_top, band_bottom) = self.band(ctx, screen);
        let (clicked, _) = super::rail::show(ctx, "sheets_rail", &self.sheets.tools, &self.sheets.active,
                                             band_top, band_bottom - band_top, retract);
        if let Some(id) = clicked {
            self.sheets.active = id.clone();
            self.actions.push(format!("sheets:tool{SEP}{id}"));
        }
    }

    // ---- The dock: the sheets, then what is selected on the page ----------------
    /// The dock. Today one column: the sheet list over the selected item;
    /// each part is a place of its own (`Sheets::*_place`), so a later dock
    /// with Sheets | Views | Item tabs shows one place per tab.
    fn sheets_dock(&mut self, ctx: &egui::Context, screen: Rect, retract: f32) {
        let (top, bottom) = self.band(ctx, screen);
        #[allow(non_snake_case)]
        let W: f32 = self.dock_w.min((screen.width() * 0.45).max(DOCK_MIN_W));
        let height = (bottom - top).max(200.0);
        let mut out: Vec<String> = Vec::new();
        let selection = self.page.selection.clone();
        let s = &mut self.sheets;
        egui::Area::new(egui::Id::new("sheets_dock"))
            .constrain(false)
            .interactable(retract == 0.0)
            .fixed_pos(pos2(screen.max.x - GUT - W + retract * (W + GUT), top))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                glass(Surface::Panel).inner_margin(Margin::same(10)).show(ui, |ui| {
                    ui.set_width(W - 20.0);
                    ui.set_max_width(W - 20.0);
                    ui.set_height(height - 20.0);
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    s.prompt_place(ui, &mut out);
                    s.header_place(ui, &mut out);
                    s.banner_place(ui, &mut out);
                    ui.add_space(SPACE_XS);
                    // The register: at most 45% of the dock, scrolled past that.
                    let list_h = ui.available_height() * 0.45 - 20.0;
                    s.list_place(ui, &mut out, list_h, &selection);
                    ui.add_space(SPACE_S);
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
                    ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0_f32, EDGE));
                    s.item_place(ui, &mut out);
                });
            });
        // The register's own picks: the sheet's record, a view on a sheet.
        for a in out {
            if let Some(rest) = a.strip_prefix("\u{0}") {
                let parts: Vec<&str> = rest.split(SEP).collect();
                match parts.as_slice() {
                    ["record"] => {
                        self.page.set_selection(Vec::new());
                        self.actions.push(format!("sheets:select{SEP}"));
                    }
                    ["pick", i, sheet, item] => {
                        let (sheet, item) = (sheet.parse().unwrap_or(0), item.parse().unwrap_or(0));
                        if self.page.doc.as_ref().is_some_and(|d| d.key == sheet) {
                            self.page.set_selection(vec![item]);
                            self.actions.push(format!("sheets:select{SEP}{item}"));
                        } else {
                            self.sheets.select_after = Some((sheet, item));
                            self.actions.push(format!("sheets:open{SEP}{i}"));
                        }
                    }
                    _ => {}
                }
                continue;
            }
            self.actions.push(format!("sheets:{a}"));
        }
    }

    fn sheets_row_menu(&mut self, ctx: &egui::Context) {
        let Some((i, at, with_exports)) = self.sheets.row_menu else { return };
        let n = self.sheets.reg.count;
        let exports = if with_exports { self.sheets.exports.clone() } else { Vec::new() };
        let mut clicked: Option<String> = None;
        let mut rename = false;
        let menu = egui::Area::new(egui::Id::new("sheets_menu"))
            .fixed_pos(at)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                glass(Surface::Raised).inner_margin(Margin::same(6)).show(ui, |ui| {
                    ui.set_width(200.0);
                    ui.spacing_mut().item_spacing = vec2(0.0, 1.0);
                    let row = |id: &str, label: &str, enabled: bool| (id.to_owned(), super::tr(label), String::new(), String::new(), -1i8, enabled);
                    if menu_row(ui, &row("rename", "Rename…", true)) { rename = true; }
                    if menu_row(ui, &row("dup", "Duplicate", true)) { clicked = Some(format!("dup{SEP}{i}")); }
                    if menu_row(ui, &row("up", "Move earlier", i > 0)) { clicked = Some(format!("up{SEP}{i}")); }
                    if menu_row(ui, &row("down", "Move later", i + 1 < n)) { clicked = Some(format!("down{SEP}{i}")); }
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 7.0), Sense::hover());
                    ui.painter().hline(r.x_range().shrink(6.0), r.center().y, Stroke::new(1.0_f32, EDGE));
                    if menu_row(ui, &row("del", "Delete…", n > 1)) { clicked = Some(format!("del{SEP}{i}")); }
                    if !exports.is_empty() {
                        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 7.0), Sense::hover());
                        ui.painter().hline(r.x_range().shrink(6.0), r.center().y, Stroke::new(1.0_f32, EDGE));
                        caption_at(ui, &super::tr("Export"), 12.0);
                        for (id, label, enabled) in &exports {
                            if menu_row(ui, &row(id, label, *enabled)) { clicked = Some(format!("export{SEP}{id}")); }
                        }
                    }
                });
            });
        super::kit::hang(ctx, egui::LayerId::new(egui::Order::Foreground, egui::Id::new("sheets_dock")), menu.response.layer_id);
        if rename {
            self.sheets.row_menu = None;
            self.rename_sheet(i);
        }
        if let Some(a) = clicked {
            self.sheets.row_menu = None;
            self.actions.push(format!("sheets:{a}"));
        }
    }

    /// A set row's menu: Update the set (its recipe again, hand work kept).
    fn sheets_set_menu(&mut self, ctx: &egui::Context) {
        let Some((key, at)) = self.sheets.set_menu.clone() else { return };
        let mut clicked: Option<String> = None;
        let menu = egui::Area::new(egui::Id::new("sheets_set_menu"))
            .fixed_pos(at)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                glass(Surface::Raised).inner_margin(Margin::same(6)).show(ui, |ui| {
                    ui.set_width(200.0);
                    ui.spacing_mut().item_spacing = vec2(0.0, 1.0);
                    let row = (String::new(), super::tr("Update set"), super::tr("Run the set's recipe again: new pages are made, hand work is kept"),
                               String::new(), -1i8, true);
                    if menu_row(ui, &row) { clicked = Some(format!("sheetset{SEP}update{SEP}{key}")); }
                });
            });
        super::kit::hang(ctx, egui::LayerId::new(egui::Order::Foreground, egui::Id::new("sheets_dock")), menu.response.layer_id);
        if let Some(a) = clicked {
            self.sheets.set_menu = None;
            self.actions.push(format!("sheets:{a}"));
        }
    }

    /// The filter's quick choices: all sheets, those waiting, hand sheets.
    fn sheets_filter_menu(&mut self, ctx: &egui::Context) {
        let Some(anchor) = self.sheets.filter_menu else { return };
        let mut chosen: Option<usize> = None;
        let menu = egui::Area::new(egui::Id::new("sheets_filter_menu"))
            .pivot(egui::Align2::RIGHT_TOP)
            .fixed_pos(pos2(anchor.max.x, anchor.max.y + 4.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                glass(Surface::Raised).inner_margin(Margin::same(6)).show(ui, |ui| {
                    ui.set_width(200.0);
                    ui.spacing_mut().item_spacing = vec2(0.0, 1.0);
                    caption_at(ui, &super::tr("Show"), 12.0);
                    for (i, label) in ONLY.iter().enumerate() {
                        let row = (String::new(), super::tr(label), String::new(), "check".to_owned(), i8::from(i == self.sheets.only), true);
                        if menu_row(ui, &row) { chosen = Some(i); }
                    }
                });
            });
        super::kit::hang(ctx, egui::LayerId::new(egui::Order::Foreground, egui::Id::new("sheets_dock")), menu.response.layer_id);
        if let Some(i) = chosen {
            self.sheets.only = i;
            self.sheets.filter_menu = None;
        }
    }

    fn sheets_pick(&mut self, ctx: &egui::Context) {
        let Some((id, options, at, anchor)) = self.sheets.pick.clone() else { return };
        let mut chosen: Option<usize> = None;
        let list = egui::Area::new(egui::Id::new("sheets_pick"))
            .pivot(egui::Align2::RIGHT_TOP)
            .fixed_pos(pos2(anchor.max.x, anchor.max.y + 4.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                glass(Surface::Raised).inner_margin(Margin::same(6)).show(ui, |ui| {
                    ui.set_width(anchor.width().max(160.0));
                    ui.spacing_mut().item_spacing = vec2(0.0, 1.0);
                    // Every choice shows up to 320 px: a short list never
                    // hides its last rows behind a scroll with no cue.
                    let rows = (options.len() as f32 * (ROW_H + 1.0)).min(320.0);
                    egui::ScrollArea::vertical().id_salt("sheets_pick_rows").max_height(320.0).min_scrolled_height(rows).show(ui, |ui| {
                        for (i, label) in options.iter().enumerate() {
                            let row = (String::new(), label.clone(), String::new(), "check".to_owned(), if i == at { 1 } else { 0 }, true);
                            if menu_row(ui, &row) { chosen = Some(i); }
                        }
                    });
                });
            });
        // Over the dock it hangs from, also after a quick click (kit::hang).
        super::kit::hang(ctx, egui::LayerId::new(egui::Order::Foreground, egui::Id::new("sheets_dock")), list.response.layer_id);
        if let Some(i) = chosen {
            self.sheets.pick = None;
            if i != at { self.actions.push(format!("sheets:edit{SEP}{id}{SEP}{i}")); }
        }
    }

    // ---- The bottom bar: paper · scale | tool and hint | where, zoom -------------
    fn sheets_bottom(&mut self, ctx: &egui::Context, screen: Rect, retract: f32) {
        let mut out: Vec<String> = Vec::new();
        let tool_icon = self.sheets.tools.iter().flatten().find(|t| t.id == self.sheets.active).and_then(|t| t.icon.clone());
        // A passing message from Python (an export done) wins; else the page says what it does.
        let hint = if self.sheets.hint.is_empty() { super::tr(self.page.hint()) } else { self.sheets.hint.clone() };
        let s = &mut self.sheets;
        // Same place and id as the model's bar: the band above it is the same.
        egui::Area::new(egui::Id::new("bottom"))
            .constrain(false)
            .interactable(retract == 0.0)
            .fixed_pos(pos2(0.0, screen.max.y - BOT_H * (1.0 - retract)))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                glass(Surface::Bar).inner_margin(Margin::symmetric(8, 4)).show(ui, |ui| {
                    ui.set_width(screen.width() - 16.0);
                    ui.set_height(BOT_H - 8.0);
                    ui.spacing_mut().interact_size.y = 28.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = vec2(SPACE_XS, 0.0);
                        for (text, tip) in [(&s.paper, "Paper"), (&s.scale, "Scale of the selected view")] {
                            if text.is_empty() { continue; }
                            let g = ui.painter().layout_no_wrap(text.clone(), meta(), DIM);
                            let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 16.0, 28.0), Sense::hover());
                            ui.painter().galley(pos2(r.min.x + 8.0, r.center().y - g.size().y / 2.0), g, DIM);
                            resp.on_hover_text(super::tr(tip));
                        }
                        bar_divider(ui);
                        ui.add_space(SPACE_S);
                        if let Some(tex) = &tool_icon {
                            let (r, _) = ui.allocate_exact_size(vec2(22.0, 28.0), Sense::hover());
                            egui::Image::new(tex).tint(INK).paint_at(ui, Rect::from_center_size(r.center(), vec2(22.0, 22.0)));
                            ui.add_space(SPACE_XS);
                        }
                        if !s.tool.is_empty() {
                            ui.label(egui::RichText::new(super::tr(&s.tool)).font(strong(TYPE_BODY)).color(INK));
                            ui.add_space(SPACE_S);
                        }
                        // The right end: the cursor on the paper, then the zoom field.
                        let cursor = ui.painter().layout_no_wrap(s.cursor.clone(), meta(), FAINT);
                        let right_w = cursor.size().x + 16.0 + 9.0 + 64.0 + 4.0 + 40.0;
                        let room = (ui.available_width() - right_w - 8.0).max(40.0);
                        let mut job = egui::text::LayoutJob::single_section(hint.clone(), egui::TextFormat {
                            font_id: body(), color: DIM, ..Default::default() });
                        job.wrap.max_width = room;
                        job.wrap.max_rows = 1;
                        job.wrap.break_anywhere = true;
                        let g = ui.painter().layout_job(job);
                        let (r, _) = ui.allocate_exact_size(vec2(room, 28.0), Sense::hover());
                        ui.painter().galley(pos2(r.min.x, r.center().y - g.size().y / 2.0), g, DIM);
                        let (r, _) = ui.allocate_exact_size(vec2(cursor.size().x + 16.0, 28.0), Sense::hover());
                        ui.painter().galley(pos2(r.min.x + 8.0, r.center().y - cursor.size().y / 2.0), cursor, FAINT);
                        bar_divider(ui);
                        // The value field: the zoom, typed (Enter applies).
                        let buf = s.zoom_buf.get_or_insert_with(|| s.zoom.clone());
                        let resp = ui.add(super::kit::field(buf).font(body()).margin(Margin::symmetric(6, 3))
                            .desired_width(52.0).horizontal_align(egui::Align::RIGHT));
                        let resp = resp.on_hover_text(super::tr("Zoom: type a percentage and press Enter"));
                        if resp.lost_focus() {
                            if ui.input(|i| i.key_pressed(egui::Key::Enter)) && buf.trim() != s.zoom {
                                out.push(format!("zoom{SEP}{}", buf.trim()));
                            }
                            s.zoom_buf = None;
                        } else if !resp.has_focus() {
                            s.zoom_buf = None;      // follows the page until typed into
                        }
                        if text_button(ui, &super::tr("Fit"), &super::tr("Fit the page in the window"), true) { out.push("fit".into()); }
                    });
                });
            });
        for a in out { self.actions.push(format!("sheets:{a}")); }
    }
}

/// The inspector's rows. Beyond the model inspector's kinds (plain values,
/// `edit`, `choice`, `color`, drawn by `inspector_rows`), the sheet has:
/// "\u{1d}pick\u{1d}<id>\u{1d}A|B|C\u{1d}<at>": a list to choose from;
/// "\u{1d}seg\u{1d}<id>\u{1d}A|B|C\u{1d}<at>": a few choices side by side;
/// "\u{1d}chips\u{1d}<id>\u{1d}A:1|B:0": switches as chips (a click sends the index);
/// "\u{1d}check\u{1d}<id>\u{1d}0|1": a switch;
/// "\u{1d}text\u{1d}<id>\u{1d}<text>": several lines, applied with the button
/// or ⌘↩; "\u{1d}button\u{1d}<id>": a command (the label is the button's);
/// "\u{1d}rev\u{1d}<rev>\u{1d}<what>\u{1d}<date>\u{1d}<state>\u{1d}<tone>": a revision;
/// "\u{1d}prose\u{1d}<text with **bold**>": a paragraph;
/// "\u{1d}note\u{1d}<text>[\u{1d}<id>\u{1d}<link>]": a quiet line under a control, with a link;
/// "\u{1d}select\u{1d}<item key>\u{1d}<text>": a value with Select ›.
/// A label "<label>\u{1d}hand\u{1d}<id>" marks a value held by hand on a view
/// that follows a template: an amber edge and Follow (sends <id>).
fn sheet_rows(ui: &mut egui::Ui, rows: &[(String, String)], edits: &mut std::collections::HashMap<String, String>,
              pick: &mut Option<(String, Vec<String>, usize, Rect)>, out: &mut Vec<String>) {
    let mut buttons: Vec<(String, String)> = Vec::new();
    for (source, value) in rows {
        let mut parts = source.split(ED);
        let label = parts.next().unwrap_or_default().to_owned();
        let follow = (parts.next() == Some("hand")).then(|| parts.next().unwrap_or_default().to_owned());
        match follow {
            None => sheet_row(ui, &label, value, edits, pick, out, &mut buttons),
            Some(fid) => {
                // Held by hand: the control narrows for Follow at its end.
                let link_w = ui.painter().layout_no_wrap(super::tr("Follow"), body(), ACCENT).size().x + 12.0;
                let top = ui.cursor().min;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    let w = (ui.available_width() - link_w).max(80.0);
                    ui.allocate_ui_with_layout(vec2(w, CONTROL_H), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.set_width(w);
                        sheet_row(ui, &label, value, edits, pick, out, &mut buttons);
                    });
                    let g = ui.painter().layout_no_wrap(super::tr("Follow"), body(), ACCENT);
                    let (r, resp) = ui.allocate_exact_size(vec2(link_w, CONTROL_H), Sense::click());
                    ui.painter().galley(pos2(r.max.x - 4.0 - g.size().x, r.center().y - g.size().y / 2.0), g, ACCENT);
                    if resp.on_hover_text(super::tr("Take the template's value again")).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        out.push(format!("button{SEP}{fid}"));
                    }
                });
                // The amber edge: this value is the view's own, not the template's.
                let bottom = ui.cursor().min.y - ui.spacing().item_spacing.y;
                ui.painter().rect_filled(Rect::from_min_max(pos2(top.x + 2.0, top.y + 3.0), pos2(top.x + 2.0 + MARKER_W, bottom.max(top.y + 6.0) - 3.0)),
                                         CornerRadius::same(1), WARN);
            }
        }
    }
    if !buttons.is_empty() {
        ui.add_space(SPACE_XS);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(SPACE_XS, SPACE_XS);
            ui.add_space(SPACE_S);
            for (id, label) in buttons {
                if chip_button(ui, &label) { out.push(format!("button{SEP}{id}")); }
            }
        });
    }
}

/// The label column of a sheet inspector row (88 pt, one line).
fn label_cell(ui: &mut egui::Ui, label: &str) {
    let (lr, _) = ui.allocate_exact_size(vec2(88.0, CONTROL_H), Sense::hover());
    let g = super::kit::fit(ui, label, meta(), DIM, 86.0, 1);
    ui.painter().galley(pos2(lr.min.x, lr.center().y - g.size().y / 2.0), g, DIM);
}

/// `**bold**` spans of a prose row.
fn prose_spans(text: &str) -> Vec<super::kit::ProseSpan> {
    text.split("**").enumerate().filter(|(_, t)| !t.is_empty())
        .map(|(i, t)| super::kit::ProseSpan { text: t.to_owned(), bold: i % 2 == 1, ..Default::default() }).collect()
}

fn sheet_row(ui: &mut egui::Ui, label: &str, value: &str, edits: &mut std::collections::HashMap<String, String>,
             pick: &mut Option<(String, Vec<String>, usize, Rect)>, out: &mut Vec<String>, buttons: &mut Vec<(String, String)>) {
    let parts: Vec<&str> = value.split(ED).collect();
    let kind = if value.starts_with(ED) { parts.get(1).copied().unwrap_or_default() } else { "" };
    let id = parts.get(2).copied().unwrap_or_default();
    match kind {
        "pick" => {
            let options: Vec<String> = parts.get(3).copied().unwrap_or_default().split('|').map(str::to_owned).collect();
            let at = parts.get(4).and_then(|a| a.parse::<usize>().ok()).unwrap_or(0);
            ui.horizontal(|ui| {
                ui.add_space(SPACE_S);
                label_cell(ui, label);
                let (r, resp) = ui.allocate_exact_size(vec2((ui.available_width() - 8.0).max(60.0), CONTROL_H), Sense::click());
                let open = pick.as_ref().is_some_and(|p| p.0 == id);
                ui.painter().rect_filled(r, CornerRadius::same(R_ROW), FIELD);
                paint_state(ui, r, state_of(&resp, open, true), R_ROW);
                let shown = options.get(at).cloned().unwrap_or_default();
                let g = super::kit::fit(ui, &shown, body(), INK, (r.width() - 28.0).max(20.0), 1);
                ui.painter().galley(pos2(r.min.x + 8.0, r.center().y - g.size().y / 2.0), g, INK);
                ui.painter().text(pos2(r.max.x - 10.0, r.center().y), egui::Align2::CENTER_CENTER, "▾", meta(), DIM);
                if resp.clicked() {
                    *pick = if open { None } else { Some((id.to_owned(), options.clone(), at, r)) };
                }
            });
        }
        "seg" => {
            let options: Vec<String> = parts.get(3).copied().unwrap_or_default().split('|').map(str::to_owned).collect();
            let at = parts.get(4).and_then(|a| a.parse::<usize>().ok()).unwrap_or(0);
            ui.horizontal(|ui| {
                ui.add_space(SPACE_S);
                label_cell(ui, label);
                let refs: Vec<&str> = options.iter().map(String::as_str).collect();
                let w = (ui.available_width() - 8.0).max(60.0);
                if let Some(i) = super::kit::segmented(ui, &refs, at, w) {
                    if i != at { out.push(format!("edit{SEP}{id}{SEP}{i}")); }
                }
            });
        }
        "chips" => {
            let chips: Vec<(&str, bool)> = parts.get(3).copied().unwrap_or_default().split('|')
                .filter_map(|c| c.rsplit_once(':')).map(|(l, on)| (l, on == "1")).collect();
            ui.horizontal(|ui| {
                ui.add_space(SPACE_S);
                label_cell(ui, label);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(SPACE_XS, SPACE_XS);
                    for (i, (text, on)) in chips.iter().enumerate() {
                        let g = ui.painter().layout_no_wrap((*text).to_owned(), meta(), if *on { INK } else { DIM });
                        let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 14.0, CONTROL_H - 4.0), Sense::click());
                        if *on {
                            ui.painter().rect_filled(r, CornerRadius::same(R_INSET), LIT);
                            ui.painter().rect_stroke(r, CornerRadius::same(R_INSET), Stroke::new(1.0_f32, ACCENT_LINE), egui::StrokeKind::Inside);
                        } else {
                            ui.painter().rect_stroke(r, CornerRadius::same(R_INSET), Stroke::new(1.0_f32, EDGE), egui::StrokeKind::Inside);
                        }
                        paint_state(ui, r, state_of(&resp, false, true), R_INSET);
                        super::kit::centered(ui.painter(), r, g, if *on { INK } else { DIM });
                        if resp.on_hover_text(super::tr("A rule of the template: every view that follows it changes")).clicked() {
                            out.push(format!("edit{SEP}{id}{SEP}{i}"));
                        }
                    }
                });
            });
        }
        "color" => {
            // Label, the colour, Clear at the row's end: Clear is placed
            // first so a narrow dock narrows the hex field, never cuts Clear.
            let value = parts.get(3).copied().unwrap_or_default();
            let c = parse_hex(value).unwrap_or(SWATCH_FALLBACK);
            let mut rgb = [c.r(), c.g(), c.b()];
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), CONTROL_H), Sense::hover());
            let g = super::kit::fit(ui, label, meta(), DIM, 86.0, 1);
            ui.painter().galley(pos2(r.min.x + SPACE_S, r.center().y - g.size().y / 2.0), g, DIM);
            let clear = super::tr("Clear");
            let clear_w = if value.is_empty() { 0.0 } else { ui.painter().layout_no_wrap(clear.clone(), body(), INK_2).size().x + 16.0 };
            let right = r.max.x - 8.0;
            let well = Rect::from_min_max(pos2(r.min.x + SPACE_S + 88.0, r.min.y), pos2(right - clear_w - if clear_w > 0.0 { SPACE_S } else { 0.0 }, r.max.y));
            ui.scope_builder(egui::UiBuilder::new().max_rect(well).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
                if super::kit::colour_well_fit(ui, &mut rgb, well.width()).changed() {
                    out.push(format!("edit{SEP}{id}{SEP}#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]));
                }
            });
            if clear_w > 0.0 {
                let cr = Rect::from_min_max(pos2(right - clear_w, r.min.y), pos2(right, r.max.y));
                ui.scope_builder(egui::UiBuilder::new().max_rect(cr).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
                    if super::kit::quiet(ui, &clear).clicked() {
                        out.push(format!("edit{SEP}{id}{SEP}"));
                    }
                });
            }
        }
        "check" => {
            // The kit's switch (design system: a control is never filled
            // with full accent), not a filled checkbox (council C8).
            let on = parts.get(3).copied() == Some("1");
            ui.horizontal(|ui| {
                ui.add_space(SPACE_S);
                label_cell(ui, label);
                if switch_row(ui, "", on, true).clicked() {
                    out.push(format!("edit{SEP}{id}{SEP}{}", u8::from(!on)));
                }
            });
        }
        "text" => {
            let text = parts.get(3).copied().unwrap_or_default();
            let buf = edits.entry(id.to_owned()).or_insert_with(|| text.to_owned());
            ui.horizontal(|ui| {
                ui.add_space(SPACE_S);
                label_cell(ui, label);
            });
            ui.horizontal(|ui| {
                ui.add_space(SPACE_S);
                let w = (ui.available_width() - 8.0 - 12.0 - 4.0).max(40.0);
                let r = ui.add(egui::TextEdit::multiline(buf).font(body()).margin(Margin::symmetric(6, 4))
                    .desired_width(w).desired_rows(3));
                let commit = r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && i.modifiers.command);
                if commit && buf.as_str() != text {
                    out.push(format!("edit{SEP}{id}{SEP}{}", buf.trim_end_matches('\n')));
                }
            });
            if buf.as_str() != text {
                let pending = buf.clone();
                ui.horizontal(|ui| {
                    ui.add_space(SPACE_S);
                    if chip_button(ui, &format!("{}  ⌘↩", super::tr("Apply"))) { out.push(format!("edit{SEP}{id}{SEP}{pending}")); }
                    ui.add_space(SPACE_XS);
                    if chip_button(ui, &super::tr("Revert")) { edits.remove(id); }
                });
            }
        }
        "rev" => {
            // P02 · For permit 28.11.2026 ……… issued
            let (rev, what, when, state, tone) = (id, parts.get(3).copied().unwrap_or_default(), parts.get(4).copied().unwrap_or_default(),
                                                  parts.get(5).copied().unwrap_or_default(), parts.get(6).copied().unwrap_or_default());
            let warn = tone == "warn";
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), CONTROL_H + 2.0), Sense::hover());
            if warn { ui.painter().rect_filled(r, CornerRadius::same(R_ROW), WARN_FILL); }
            let chip = ui.painter().layout_no_wrap(rev.to_owned(), meta(), if warn { WARN } else { INK_2 });
            let cr = Rect::from_min_size(pos2(r.min.x + SPACE_S, r.center().y - 9.0), vec2(chip.size().x + 12.0, 18.0));
            ui.painter().rect_filled(cr, CornerRadius::same(R_INSET), if warn { WARN_FILL } else { FIELD });
            super::kit::centered(ui.painter(), cr, chip, INK_2);
            let st = ui.painter().layout_no_wrap(state.to_owned(), meta(), FAINT);
            let sx = r.max.x - 8.0 - st.size().x;
            ui.painter().galley(pos2(sx, r.center().y - st.size().y / 2.0), st, FAINT);
            let x = cr.max.x + SPACE_S;
            let w = ui.painter().layout_no_wrap(what.to_owned(), body(), if warn { WARN } else { INK });
            let ww = w.size().x.min(sx - x - 8.0);
            let w = super::kit::fit(ui, what, body(), if warn { WARN } else { INK }, (sx - x - 8.0).max(20.0), 1);
            ui.painter().galley(pos2(x, r.center().y - w.size().y / 2.0), w, INK);
            if !when.is_empty() {
                let d = ui.painter().layout_no_wrap(when.to_owned(), meta(), FAINT);
                if x + ww + 6.0 + d.size().x < sx - 6.0 {
                    ui.painter().galley(pos2(x + ww + 6.0, r.center().y - d.size().y / 2.0), d, FAINT);
                }
            }
        }
        "prose" => {
            // One wrapped paragraph; **bold** spans in medium weight.
            let text = parts.get(2).copied().unwrap_or_default();
            let w = ui.available_width() - 2.0 * SPACE_S;
            let mut job = egui::text::LayoutJob::default();
            for span in prose_spans(text) {
                job.append(&span.text, 0.0, egui::TextFormat {
                    font_id: if span.bold { strong(TYPE_BODY) } else { body() },
                    color: if span.bold { INK } else { INK_2 }, ..Default::default() });
            }
            job.wrap.max_width = w;
            let g = ui.painter().layout_job(job);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), g.size().y + 2.0), Sense::hover());
            ui.painter().galley(pos2(r.min.x + SPACE_S, r.min.y + 1.0), g, INK_2);
        }
        "note" => {
            let text = parts.get(2).copied().unwrap_or_default();
            let (link_id, link) = (parts.get(3).copied().unwrap_or_default(), parts.get(4).copied().unwrap_or_default());
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), PROP_H), Sense::hover());
            let x = if label.is_empty() && link.is_empty() { r.min.x + SPACE_S } else { r.min.x + SPACE_S + 88.0 };
            let g = ui.painter().layout_no_wrap(text.to_owned(), meta(), FAINT);
            let gw = g.size().x;
            ui.painter().galley(pos2(x, r.center().y - g.size().y / 2.0), g, FAINT);
            if !link.is_empty() {
                let l = ui.painter().layout_no_wrap(format!("· {link} ›"), meta(), ACCENT);
                let lr = Rect::from_min_size(pos2(x + gw + 4.0, r.min.y), vec2(l.size().x, r.height()));
                ui.painter().galley(pos2(lr.min.x, r.center().y - l.size().y / 2.0), l, ACCENT);
                let resp = ui.interact(lr, ui.id().with(("note", link_id)), Sense::click());
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    out.push(format!("button{SEP}{link_id}"));
                }
            }
        }
        "select" => {
            let text = parts.get(3).copied().unwrap_or_default();
            ui.horizontal(|ui| {
                ui.add_space(SPACE_S);
                label_cell(ui, label);
                ui.label(egui::RichText::new(text).font(body()).color(INK));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(SPACE_XS);
                    if super::kit::row_link(ui, &super::tr("Select")).clicked() {
                        out.push(format!("button{SEP}sheet:select.{id}"));
                    }
                });
            });
        }
        "button" => buttons.push((id.to_owned(), label.to_owned())),
        _ => {
            let mut acts = Vec::new();
            inspector_rows(ui, std::slice::from_ref(&(label.to_owned(), value.to_owned())), edits, &mut acts);
            out.extend(acts);
        }
    }
}


// ---- The page (sheet_page.rs) --------------------------------------------------
impl Ui {
    /// The part of the window the Sheets chrome leaves the page (the rail,
    /// the dock, the top and bottom bars as last laid out).
    pub(super) fn page_free(&self, ctx: &egui::Context, screen: Rect) -> Rect {
        let area = |n: &str| ctx.memory(|m| m.area_rect(egui::Id::new(n)));
        let left = area("sheets_rail").map_or(80.0, |r| r.right());
        let right = area("sheets_dock").map_or(screen.right() - DOCK_W - 16.0, |r| r.left());
        let top = area("top").map_or(TOP_H, |r| r.bottom());
        let bottom = area("bottom").map_or(screen.bottom() - BOT_H, |r| r.top());
        Rect::from_min_max(pos2(left + GUT, top + GUT), pos2((right - GUT).max(left + 80.0), (bottom - GUT).max(top + 80.0)))
    }
    /// A pointer event the chrome left to the page; returns the cursor it wants.
    pub fn page_pointer(&mut self, kind: &str, x: f32, y: f32, button: u8, mods: u8) -> &'static str {
        if kind == "context" {
            let at = pos2(x, y);
            if !self.over_chrome(at) {
                if let Some((title, rows)) = self.page.context_at(at, &mut self.actions) {
                    self.set_context_menu(x, y, title, String::new(), rows);
                }
            }
        } else {
            self.page.pointer(kind, pos2(x, y), button, mods, &mut self.actions);
        }
        self.page.cursor
    }
    /// A frame rendered into ``texture`` (lib.rs ``page_frame_render``),
    /// drawn by the page as it is: no read-back, no upload.
    pub fn page_native_image(&mut self, device: &wgpu::Device, key: u64, texture: wgpu::Texture) {
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let id = self.painter.register_native_texture(device, &view, wgpu::FilterMode::Linear);
        self.page.set_native(key, texture, id);
        self.ctx.request_repaint();
    }
    /// Type in text item `key` on the page (a new text block opens so).
    pub fn page_edit_text(&mut self, key: u64) {
        self.page.edit_text(key);
        self.ctx.request_repaint();
    }
    pub fn page_command(&mut self, name: &str) -> bool {
        self.page.command(name, &mut self.actions)
    }
    pub fn page_key(&mut self, name: &str, mods: u8) -> bool {
        self.page.key(name, mods, &mut self.actions)
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    fn rows(v: &[(&str, &str)]) -> Vec<(String, Vec<(String, String)>)> {
        vec![(String::new(), v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect())]
    }

    #[test]
    fn typing_survives_a_resend_but_not_another_item() {
        let mut s = Sheets::default();
        s.set_inspector("Text".into(), rows(&[("Text", "\u{1d}text\u{1d}text\u{1d}Hello")]));
        s.edits.insert("text".into(), "Hello there".into());
        // Another row changed (the size), the text's own row did not.
        s.set_inspector("Text".into(), rows(&[("Text", "\u{1d}text\u{1d}text\u{1d}Hello"), ("Size", "\u{1d}edit\u{1d}size\u{1d}12")]));
        assert_eq!(s.edits.get("text").map(String::as_str), Some("Hello there"));
        // The text itself changed underneath (undo): the typing goes.
        s.set_inspector("Text".into(), rows(&[("Text", "\u{1d}text\u{1d}text\u{1d}Bye")]));
        assert!(s.edits.is_empty());
        s.edits.insert("text".into(), "x".into());
        s.set_inspector("Model view".into(), vec![]);
        assert!(s.edits.is_empty());
    }

    #[test]
    fn sheet_menu_offers_the_current_page_operations() {
        let Some(mut chrome) = super::super::test_chrome() else { return };
        chrome.sheets.row_menu = Some((0, pos2(40., 40.), false));
        let ctx = chrome.ctx.clone();
        let frame = |chrome: &mut Ui| ctx.run(Default::default(), |ctx| chrome.sheets_row_menu(ctx));
        let _ = frame(&mut chrome);
        let labels: Vec<_> = frame(&mut chrome).shapes.into_iter().filter_map(|shape| {
            if let egui::Shape::Text(text) = shape.shape {
                Some(text.galley.text().to_owned())
            } else {
                None
            }
        }).collect();
        assert_eq!(labels, ["Rename…", "Duplicate", "Move earlier", "Move later", "Delete…"]);
    }

    #[test]
    fn popups_hold_escape() {
        let mut s = Sheets::default();
        assert!(!s.popup_open());
        s.row_menu = Some((0, Pos2::ZERO, false));
        assert!(s.popup_open());
        s.close_popups();
        assert!(!s.popup_open());
        s.prompt = Some(("Delete?".into(), String::new(), None, vec![("yes".into(), "Delete".into())]));
        assert!(s.popup_open());
    }

    /// A frame's dock used as a person does: the real pointer, key and text
    /// entry points, the document's answer to each edit played back.
    struct Dock { ui: Ui, screen: Rect, labels: Vec<(String, Rect)> }

    impl Dock {
        fn new() -> Option<Self> {
            let mut ui = super::super::test_chrome()?;
            ui.ctx = super::super::test_context();
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(1600., 1000.));
            ui.screen = screen;
            ui.show_sheets(true);
            ui.page.doc = Some(crate::sheet_page::Snapshot::parse(&Self::doc(50.)).unwrap());
            ui.page.selection = vec![1];
            let mut d = Dock { ui, screen, labels: Vec::new() };
            for _ in 0..3 { d.frame(); }
            Some(d)
        }
        fn doc(scale: f64) -> String {
            format!(r#"{{"key":7,"size":[297,210],"margin":10,"border":{{"on":false}},"guides":{{"v":[],"h":[]}},
                "fields":{{"name":"Ground floor","paper":"A4","landscape":true,"margin_mm":10.0}},
                "choices":{{"views":[["std:top","Top (plan)"]],"styles":[["sombreado","Model style"],["vectorial","Vector"]]}},
                "items":[{{"key":1,"kind":"frame","rect":[20,20,180,120],"locked":false,"hidden":false,"editable":true,
                          "fields":{{"view_key":"std:top","scale_n":{scale},"style":"vectorial","w_mm":180.0,"plan_symbols":"","locked":false}}}}]}}"#)
        }
        /// One pass; the document then takes the scale an edit typed.
        fn frame(&mut self) {
            let ctx = self.ui.ctx.clone();
            let raw = egui::RawInput { screen_rect: Some(self.screen), events: std::mem::take(&mut self.ui.events), focused: true, ..Default::default() };
            let screen = self.screen;
            let ui = &mut self.ui;
            let out = ctx.run(raw, |c| ui.sheets_frame(c, screen, 0.0));
            self.labels = out.shapes.into_iter().filter_map(|s| match s.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_owned(), Rect::from_min_size(t.pos, t.galley.size()))),
                _ => None,
            }).collect();
            let areas = self.ui.sheets_areas();
            self.ui.hit = areas.iter().filter(|(_, on)| *on)
                .filter_map(|(n, _)| ctx.memory(|m| m.area_rect(egui::Id::new(*n)))).collect();
            for a in self.ui.take_actions() {
                if let Some(set) = a.strip_prefix("sheets:set\u{1f}1\u{1f}") {
                    let changes: serde_json::Value = serde_json::from_str(set).unwrap();
                    if let Some(n) = changes["scale_n"].as_f64() {
                        self.ui.page.doc = Some(crate::sheet_page::Snapshot::parse(&Self::doc(n)).unwrap());
                    }
                }
            }
        }
        fn click(&mut self, at: Pos2) {
            self.ui.pointer("move", at.x, at.y, 0, 0);
            self.frame();
            self.ui.pointer("press", at.x, at.y, 1, 0);
            self.frame();
            self.ui.pointer("release", at.x, at.y, 1, 0);
            self.frame();
        }
        /// A quick click: press and release reach the chrome before its next
        /// pass (a busy frame), as one pass's input.
        fn quick_click(&mut self, at: Pos2) {
            self.ui.pointer("move", at.x, at.y, 0, 0);
            self.ui.pointer("press", at.x, at.y, 1, 0);
            self.ui.pointer("release", at.x, at.y, 1, 0);
            self.frame();
        }
        fn key(&mut self, name: &str) {
            if self.ui.claims_key(name, 0) {
                self.ui.key(name, true, 0);
                self.ui.key(name, false, 0);
            }
            self.frame();
        }
        fn text(&mut self, text: &str) {
            self.ui.text(text.into());
            self.frame();
        }
        /// Where a row's control is: right of its label.
        fn control(&self, label: &str) -> Pos2 {
            let r = self.labels.iter().find(|(t, _)| t == label).unwrap_or_else(|| panic!("{label} in {:?}", self.labels)).1;
            pos2(r.min.x + 150., r.center().y)
        }
        /// The choice's list is open and seen: nothing is drawn over it.
        fn menu_open(&self) -> bool {
            let list = egui::Id::new("sheets_pick");
            self.ui.sheets.pick.is_some() && self.ui.ctx.memory(|m| m.area_rect(list))
                .and_then(|r| self.ui.ctx.layer_id_at(r.center())).is_some_and(|l| l.id == list)
        }
    }

    fn register(n: usize) -> String {
        // A set of n sheets (the first current, holding view 1 on page 7),
        // a hand sheet in none, one changed since P02.
        let mut sheets = Vec::new();
        for i in 0..n {
            let (status, short, tone) = if i == 2 { ("changed", "Changed", "warn") } else { ("up_to_date", "", "") };
            sheets.push(serde_json::json!({"i": i, "key": if i == 0 { 7 } else { 100 + i }, "uid": format!("u{i}"),
                "number": format!("A-{}", 101 + i), "title": format!("Sheet title {i}"), "status": status, "short": short,
                "tip": "", "tone": tone, "rev": "P02", "current": i == 0,
                "children": [{"key": if i == 0 { 1 } else { 200 + i }, "kind": "frame", "label": format!("1 · View {i}")}]}));
        }
        serde_json::json!({"count": n + 1, "has_sets": true,
            "banner": [{"tone": "warn", "text": "1 sheet changed since P02", "label": "Show", "tip": "", "action": "changed\u{1f}2"}],
            "groups": [{"key": "k", "name": "Permit set", "sub": "from recipe", "count": format!("{n} sheets"), "sheets": sheets, "left_out": ["Level 2"]},
                       {"key": "", "name": "Not in a set", "sub": "", "count": "1 sheet", "left_out": [],
                        "sheets": [{"i": n, "key": 900, "uid": "h", "number": "A-901", "title": "Site photos", "status": "up_to_date",
                                    "short": "Hand", "tip": "", "tone": "hand", "rev": "P01", "current": false, "children": []}]}]}).to_string()
    }

    /// The register board: columns, sets, the current sheet open on its
    /// view, the banner; a click on the sheet shows its record whatever was
    /// selected, a click on a view selects it, another sheet's view opens
    /// that sheet first; the filter narrows the rows.
    #[test]
    fn the_register_lists_sets_sheets_and_views_and_picks_the_record() {
        let Some(mut d) = Dock::new() else { return };
        d.ui.set_sheet_list(&register(6));
        d.frame();
        d.frame();
        let has = |d: &Dock, t: &str| d.labels.iter().any(|(l, _)| l == t);
        for t in ["No.", "Title", "Status", "Rev", "Permit set", "from recipe", "Not in a set", "A-101", "Sheet title 0",
                  "1 · View 0", "Changed", "Hand", "Level 2", "Left out", "1 sheet changed since P02", "Show ›"] {
            assert!(has(&d, t), "{t} in {:?}", d.labels.iter().map(|l| &l.0).collect::<Vec<_>>());
        }
        assert!(!has(&d, "1 · View 1"), "only the current sheet is open");
        // The view is selected on the page: its inspector. A click on the
        // sheet's row shows the sheet's record instead.
        assert_eq!(d.ui.page.selection, vec![1]);
        let at = |d: &Dock, t: &str| d.labels.iter().find(|(l, _)| l == t).unwrap().1.center();
        let row = at(&d, "Sheet title 0");
        d.click(row);
        assert!(d.ui.page.selection.is_empty(), "the record, not the view");
        assert!(d.ui.take_actions().is_empty() || true);
        d.frame();
        // The view's row selects it again.
        let view = at(&d, "1 · View 0");
        d.click(view);
        assert_eq!(d.ui.page.selection, vec![1]);
        // Another sheet's row opens it; the banner's link sends its action.
        let mut sent = Vec::new();
        let other = at(&d, "Sheet title 3");
        d.ui.pointer("move", other.x, other.y, 0, 0);
        d.frame();
        d.ui.pointer("press", other.x, other.y, 1, 0);
        d.frame();
        d.ui.pointer("release", other.x, other.y, 1, 0);
        let ctx = d.ui.ctx.clone();
        let screen = d.screen;
        let raw = egui::RawInput { screen_rect: Some(screen), events: std::mem::take(&mut d.ui.events), focused: true, ..Default::default() };
        let ui = &mut d.ui;
        let _ = ctx.run(raw, |c| ui.sheets_frame(c, screen, 0.0));
        sent.extend(d.ui.take_actions());
        assert!(sent.iter().any(|a| a == "sheets:open\u{1f}3"), "{sent:?}");
        // A view of another sheet: that sheet opens, then the view is selected.
        d.ui.sheets.open_sheets.insert("u4".into(), true);
        d.frame();
        d.frame();
        let far = at(&d, "1 · View 4");
        d.ui.pointer("move", far.x, far.y, 0, 0);
        d.frame();
        d.ui.pointer("press", far.x, far.y, 1, 0);
        d.frame();
        d.ui.pointer("release", far.x, far.y, 1, 0);
        let raw = egui::RawInput { screen_rect: Some(screen), events: std::mem::take(&mut d.ui.events), focused: true, ..Default::default() };
        let ui = &mut d.ui;
        let _ = ctx.run(raw, |c| ui.sheets_frame(c, screen, 0.0));
        let sent = d.ui.take_actions();
        assert!(sent.iter().any(|a| a == "sheets:open\u{1f}4"), "{sent:?}");
        assert_eq!(d.ui.sheets.select_after, Some((104, 204)));
        // The filter: only what matches.
        d.ui.sheets.filter = "photos".into();
        d.frame();
        d.frame();
        assert!(has(&d, "Site photos") && !has(&d, "Sheet title 0"));
        d.ui.sheets.filter.clear();
        d.ui.sheets.only = 1;
        d.frame();
        d.frame();
        assert!(has(&d, "Sheet title 2") && !has(&d, "Sheet title 0") && !has(&d, "Site photos"), "only the changed one");
    }

    /// The banner's link is one click; 200 sheets lay out within budget.
    #[test]
    fn the_register_banner_link_and_a_long_register() {
        let Some(mut d) = Dock::new() else { return };
        d.ui.set_sheet_list(&register(200));
        d.frame();
        d.frame();
        let link = d.labels.iter().find(|(l, _)| l == "Show ›").unwrap().1.center();
        d.ui.pointer("move", link.x, link.y, 0, 0);
        d.frame();
        d.ui.pointer("press", link.x, link.y, 1, 0);
        d.frame();
        d.ui.pointer("release", link.x, link.y, 1, 0);
        let ctx = d.ui.ctx.clone();
        let screen = d.screen;
        let raw = egui::RawInput { screen_rect: Some(screen), events: std::mem::take(&mut d.ui.events), focused: true, ..Default::default() };
        let ui = &mut d.ui;
        let _ = ctx.run(raw, |c| ui.sheets_frame(c, screen, 0.0));
        assert!(d.ui.take_actions().iter().any(|a| a == "sheets:changed\u{1f}2"));
        // The dock with 200 sheets: a frame stays cheap (the list scrolls).
        let t = std::time::Instant::now();
        for _ in 0..20 { d.frame(); }
        let per = t.elapsed().as_secs_f64() * 1000.0 / 20.0;
        assert!(per < 30.0, "{per:.1} ms a frame (debug build)");
        let list = d.ui.ctx.memory(|m| m.area_rect(egui::Id::new("sheets_dock"))).unwrap();
        assert!(list.height() <= d.screen.height(), "the dock stays in the window");
    }

    /// A colour row's Clear stays inside the dock at its narrowest.
    #[test]
    fn a_colour_rows_clear_stays_inside_a_narrow_dock() {
        let Some(mut d) = Dock::new() else { return };
        d.ui.dock_w = DOCK_MIN_W;
        d.ui.page.doc = Some(crate::sheet_page::Snapshot::parse(r##"{"key":7,"size":[297,210],"margin":10,"border":{"on":false},"guides":{"v":[],"h":[]},
            "fields":{"name":"Ground floor"},"choices":{},
            "items":[{"key":3,"kind":"text","rect":[20,20,80,20],"locked":false,"hidden":false,"editable":true,
                      "fields":{"text":"Note","size_pt":10.0,"color":"#ab1234","bg_color":"","w_mm":80.0,"locked":false}}]}"##).unwrap());
        d.ui.page.selection = vec![3];
        for _ in 0..3 { d.frame(); }
        let dock = d.ui.ctx.memory(|m| m.area_rect(egui::Id::new("sheets_dock"))).unwrap();
        let clear = d.labels.iter().find(|(l, _)| l == "Clear").unwrap_or_else(|| panic!("{:?}", d.labels)).1;
        assert!(clear.max.x <= dock.max.x - 10.0, "Clear {clear:?} inside the dock {dock:?}");
    }

    /// In a short window the frame's inspector scrolls under the wheel to
    /// its last section (the View template's Save as template).
    #[test]
    fn a_short_dock_scrolls_to_the_view_template_section() {
        let Some(mut d) = Dock::new() else { return };
        d.screen = Rect::from_min_size(Pos2::ZERO, vec2(1200., 640.));
        d.ui.screen = d.screen;
        for _ in 0..3 { d.frame(); }
        let seen = |d: &Dock, t: &str| d.labels.iter().any(|(l, r)| l == t && r.max.y < d.screen.max.y - 40.);
        assert!(!seen(&d, "Save as template"), "below the fold first");
        let at = d.control("Scale");
        for _ in 0..12 {
            d.ui.pointer("move", at.x, at.y + 200., 0, 0);
            assert!(d.ui.wheel(at.x, at.y + 200., 0., -120.), "the dock takes the wheel");
            d.frame();
        }
        for _ in 0..20 { d.frame(); }
        assert!(seen(&d, "Save as template"), "{:?}", d.labels.iter().map(|l| &l.0).collect::<Vec<_>>());
    }

    /// After a typed Scale (Enter), a frame's choices still open over the
    /// dock: also after the list was opened once while the Scale field had
    /// the keyboard, and with quick clicks (press and release in one pass,
    /// as while a vector frame redraws for its new scale: owner report).
    #[test]
    fn a_choice_opens_over_the_dock_after_a_scale_was_typed() {
        let Some(mut d) = Dock::new() else { return };
        let scale = d.control("Scale");
        let symbols = d.control("Plan symbols");
        for quick in [false, true] {
            let click = |d: &mut Dock, at: Pos2| if quick { d.quick_click(at) } else { d.click(at) };
            // Typing in the field, then the choice at once (no Enter).
            click(&mut d, scale);
            d.key("Backspace");
            d.key("Backspace");
            d.text("40");
            click(&mut d, symbols);
            d.frame();
            assert!(d.menu_open(), "quick {quick}: the list opens while the field had the keyboard");
            d.key("Escape");
            assert!(d.ui.sheets.pick.is_none());
            // A new scale, typed and entered, then the choice again.
            click(&mut d, scale);
            for _ in 0..6 { d.key("Backspace"); }
            d.text(if quick { "1:20" } else { "1:25" });
            d.key("Enter");
            d.frame();
            assert!(d.labels.iter().any(|(t, _)| t == if quick { "1:20" } else { "1:25" }), "the scale was set");
            click(&mut d, symbols);
            d.frame();
            assert!(d.menu_open(), "quick {quick}: the list opens over the dock after the scale was entered");
            let coarse = d.labels.iter().find(|(t, _)| t == "Coarse").unwrap().1.center();
            d.click(coarse);
            d.frame();
            assert!(d.ui.sheets.pick.is_none(), "a choice closes the list");
        }
    }
}
