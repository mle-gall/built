//! The type list: one flat, dense list of an item's types (docs/general-base.md,
//! Types), the same everywhere it appears: the Library's detail, the
//! inspector's type part, the tool chip (L) and right-click › Type ▸.
//!
//! ```text
//! HEA · 24 types · Steel profiles · EN                  ↑↓ · Enter · Esc
//! [ Type a size, a range (200–300) or an alias        ]
//! Size  [100–180] [200–300] [320–500] [550–1000]
//! Size     h     b    tw    tf    r   kg/m
//! 180    171   180     6   9.5   15   35.5
//! 200 ✓  190   200   6.5    10   18   42.3    (current; • last used)
//! ```
//!
//! A filter row per pick key: chips made from the key's own values and a
//! field that takes a value, a range or ≥/≤ (one field for every key, keys
//! combine). The caller builds the [`TypeList`] (library_host/types.rs) and
//! answers the [`TypeEvent`]s.
use super::*;
use super::super::tokens::*;
use egui::{pos2, vec2, Color32, CornerRadius, Rect, Sense, Stroke};
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct TypeCol {
    pub key: String,
    pub label: String,
    pub unit: String,
    /// A pick key: shown first, in ink.
    pub pick: bool,
    /// Derived (mass): grey italic.
    pub computed: bool,
}
#[derive(Deserialize, Serialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct TypeLine {
    pub id: String,
    pub cells: Vec<String>,
    /// The object's own type (✓).
    pub current: bool,
    /// The highlighted row (the cursor).
    pub selected: bool,
    /// The last type used from this item (a blue dot).
    pub last: bool,
    /// Where an addition lives ("This project"), shown as a Source cell.
    pub origin: String,
    pub provisional: bool,
    pub hidden: bool,
}
#[derive(Deserialize, Serialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct TypeChip {
    pub label: String,
    pub filter: String,
    pub on: bool,
}
#[derive(Deserialize, Serialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct TypeFilter {
    pub key: String,
    pub label: String,
    pub text: String,
    pub chips: Vec<TypeChip>,
}
#[derive(Deserialize, Serialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct TypeList {
    /// What the events name (the Library item's key, the member's uid).
    pub item: String,
    pub title: String,
    pub sub: String,
    /// The units line over the table ("mm · kg/m · sorted by Size").
    pub header: String,
    pub columns: Vec<TypeCol>,
    pub rows: Vec<TypeLine>,
    pub filters: Vec<TypeFilter>,
    /// The free filter field's text and placeholder.
    pub field: String,
    pub hint: String,
    /// "Show all 14 columns" when some are folded away; empty otherwise.
    pub more: String,
    /// Actions under the list: (id, label, key hint).
    pub actions: Vec<(String, String, String)>,
    /// Rows visible before the list scrolls; 0: the pane decides.
    pub visible: usize,
    pub empty: String,
    /// Scroll the selected row into view (after a search or a step).
    pub reveal: bool,
    /// Key hints on the title line.
    pub keys: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TypeEvent {
    Select(String),
    Activate(String),
    Hover(Option<String>),
    /// A pick key's filter: (column key, filter text).
    Filter(String, String),
    /// The free field.
    Field(String),
    Action(String),
    More,
}

/// Draw the list; events go to `out`. `keys`: the list owns ↑↓ and Enter
/// (a popover), else the host does (the Library sheet).
pub fn type_list(ui: &mut egui::Ui, salt: &str, spec: &TypeList, keys: bool, out: &mut Vec<TypeEvent>) {
    // What is visible, not what the parent would let grow (a dock that
    // scrolls sideways): nothing is drawn past the right edge.
    let w = ui.available_width().min(ui.clip_rect().right() - ui.cursor().left() - 2.0).max(120.0);
    ui.set_max_width(w);
    if !spec.title.is_empty() || !spec.keys.is_empty() {
        let (r, _) = ui.allocate_exact_size(vec2(w, ROW_H), Sense::hover());
        let mut x = r.min.x;
        if !spec.title.is_empty() {
            let g = super::fit(ui, &spec.title, title(), INK, w * 0.4, 1);
            x += g.size().x + SPACE_S;
            leading(ui.painter(), r, r.min.x, g, INK);
        }
        if !spec.sub.is_empty() {
            let room = r.max.x - x - if spec.keys.is_empty() { 0.0 } else { 100.0 };
            let g = super::fit(ui, &spec.sub, meta(), FAINT, room.max(40.), 1);
            leading(ui.painter(), r, x, g, FAINT);
        }
        if !spec.keys.is_empty() {
            let g = ui.painter().layout_no_wrap(spec.keys.clone(), meta(), FAINT);
            let gx = r.max.x - g.size().x;
            // Key hints only where they fit beside the title.
            if gx > x + 60.0 {
                leading(ui.painter(), r, gx, g, FAINT);
            }
        }
    }
    // The free field: sizes, ranges, aliases.
    let field_id = ui.make_persistent_id((salt, "type field"));
    let mut text = ui.data(|d| d.get_temp::<String>(field_id)).unwrap_or_else(|| spec.field.clone());
    let resp = ui.add(egui::TextEdit::singleline(&mut text).id(field_id).hint_text(&spec.hint).desired_width(w).font(body()));
    if resp.changed() {
        ui.data_mut(|d| d.insert_temp(field_id, text.clone()));
        out.push(TypeEvent::Field(text.clone()));
    }
    if keys && !resp.has_focus() && !ui.ctx().wants_keyboard_input() {
        resp.request_focus();
    }
    // A filter row per pick key.
    for f in &spec.filters {
        if f.chips.is_empty() {
            continue;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(SPACE_XS, SPACE_XS);
            ui.label(egui::RichText::new(&f.label).font(meta()).color(DIM));
            for c in &f.chips {
                if filter_chip(ui, &c.label, c.on) {
                    out.push(TypeEvent::Filter(f.key.clone(), if c.on { String::new() } else { c.filter.clone() }));
                }
            }
        });
    }
    if !spec.header.is_empty() || !spec.more.is_empty() {
        ui.horizontal(|ui| {
            // The units line gives way to Show all (cut to fit, never under it).
            let more_w = if spec.more.is_empty() { 0.0 } else { ui.painter().layout_no_wrap(spec.more.clone(), body(), INK).size().x + 24.0 };
            let (r, _) = ui.allocate_exact_size(vec2((w - more_w).max(40.0), ROW_H), Sense::hover());
            let g = super::fit(ui, &spec.header, meta(), FAINT, r.width() - 4.0, 1);
            leading(ui.painter(), r, r.min.x, g, FAINT);
            if !spec.more.is_empty() && quiet(ui, &spec.more).clicked() {
                out.push(TypeEvent::More);
            }
        });
    }
    // Column widths from the widest cell (cells are short numbers).
    let font = body();
    let n = spec.columns.len();
    let mut widths = vec![0f32; n];
    for (i, c) in spec.columns.iter().enumerate() {
        widths[i] = ui.painter().layout_no_wrap(c.label.clone(), meta(), DIM).size().x;
    }
    for r in &spec.rows {
        for (i, cell) in r.cells.iter().enumerate().take(n) {
            widths[i] = widths[i].max(ui.painter().layout_no_wrap(cell.clone(), font.clone(), INK).size().x);
        }
    }
    let marks = 22.0;
    let has_origin = spec.rows.iter().any(|r| !r.origin.is_empty());
    let origin_w = if has_origin { 86.0 } else { 0.0 };
    let gap = SPACE_M;
    // A narrow pane keeps the pick keys and the first values: the rightmost
    // columns go first (Show all and a wider sheet bring them back).
    let mut n = n;
    while n > 1 && widths[..n].iter().sum::<f32>() + gap * (n - 1) as f32 + marks + origin_w > w && !spec.columns[n - 1].pick {
        n -= 1;
    }
    let natural: f32 = widths[..n].iter().sum::<f32>() + gap * n.saturating_sub(1) as f32 + marks + origin_w;
    let spare = (w - natural).max(0.0) / n.max(1) as f32;
    // Header.
    let (hr, _) = ui.allocate_exact_size(vec2(w, PROP_H), Sense::hover());
    let mut x = hr.min.x + marks;
    for (i, c) in spec.columns.iter().enumerate().take(n) {
        let g = ui.painter().layout_no_wrap(c.label.clone(), meta(), if c.pick { INK_2 } else { DIM });
        let cw = widths[i] + spare;
        let gx = if c.pick { x } else { x + cw - g.size().x };
        leading(ui.painter(), hr, gx, g, if c.pick { INK_2 } else { DIM });
        x += cw + gap;
    }
    if has_origin {
        let g = ui.painter().layout_no_wrap("Source".to_owned(), meta(), DIM);
        leading(ui.painter(), hr, hr.max.x - origin_w, g, DIM);
    }
    ui.painter().hline(hr.x_range(), hr.max.y, Stroke::new(1.0_f32, DIVIDER));
    if spec.rows.is_empty() {
        ui.add_space(SPACE_S);
        ui.label(egui::RichText::new(if spec.empty.is_empty() { "No type matches." } else { &spec.empty }).font(body()).color(FAINT));
    }
    let height = if spec.visible > 0 { spec.visible as f32 * PROP_H } else { ui.available_height().max(PROP_H * 6.) };
    let selected = spec.rows.iter().position(|r| r.selected);
    let mut hovered = None;
    egui::ScrollArea::vertical().id_salt((salt, "type rows")).max_height(height).auto_shrink([false, true]).show(ui, |ui| {
        for (k, r) in spec.rows.iter().enumerate() {
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), PROP_H), Sense::click());
            if r.selected {
                ui.painter().rect_filled(rect, CornerRadius::same(R_INSET), ACTIVE);
                ui.painter().rect_filled(Rect::from_min_size(rect.min, vec2(MARKER_W, rect.height())), CornerRadius::ZERO, ACCENT);
                if spec.reveal {
                    resp.scroll_to_me(Some(egui::Align::Center));
                }
            } else if resp.hovered() {
                ui.painter().rect_filled(rect, CornerRadius::same(R_INSET), HOVER);
            }
            if resp.hovered() {
                hovered = Some(r.id.clone());
            }
            let ink = if r.hidden { OFF } else { INK };
            if r.current {
                ui.painter().text(pos2(rect.min.x + 6.0, rect.center().y), egui::Align2::LEFT_CENTER, "✓", meta(), ACCENT);
            } else if r.last {
                ui.painter().circle_filled(pos2(rect.min.x + 9.0, rect.center().y), 2.5, ACCENT);
            }
            let mut x = rect.min.x + marks;
            for (i, c) in spec.columns.iter().enumerate().take(n) {
                let cell = r.cells.get(i).cloned().unwrap_or_default();
                let color = if c.pick { ink } else if c.computed { FAINT } else { DIM };
                let mut job = egui::text::LayoutJob::single_section(cell, egui::TextFormat { font_id: font.clone(), color, italics: c.computed, ..Default::default() });
                job.wrap.max_rows = 1;
                let g = ui.painter().layout_job(job);
                let cw = widths[i] + spare;
                let gx = if c.pick { x } else { x + cw - g.size().x };
                leading(ui.painter(), rect, gx, g, color);
                x += cw + gap;
            }
            if has_origin {
                let (words, color) = if r.origin.is_empty() { (if r.provisional { "pack · prov." } else { "pack" }, FAINT) } else { (r.origin.as_str(), ACCENT) };
                let g = super::fit(ui, words, meta(), color, origin_w - 4.0, 1);
                leading(ui.painter(), rect, rect.max.x - origin_w, g, color);
            }
            if resp.double_clicked() {
                out.push(TypeEvent::Activate(r.id.clone()));
            } else if resp.clicked() {
                out.push(TypeEvent::Select(r.id.clone()));
            }
            let _ = k;
        }
    });
    if hovered.is_some() || ui.ui_contains_pointer() {
        out.push(TypeEvent::Hover(hovered));
    }
    if keys && !spec.rows.is_empty() {
        let (up, down, enter) = ui.input(|i| (i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::ArrowDown), i.key_pressed(egui::Key::Enter)));
        let at = selected.unwrap_or(0);
        if up && at > 0 {
            out.push(TypeEvent::Select(spec.rows[at - 1].id.clone()));
        } else if down && (selected.is_none() || at + 1 < spec.rows.len()) {
            let next = if selected.is_none() { 0 } else { at + 1 };
            out.push(TypeEvent::Select(spec.rows[next].id.clone()));
        } else if enter {
            out.push(TypeEvent::Activate(spec.rows[at].id.clone()));
        }
    }
    if !spec.actions.is_empty() {
        ui.add_space(SPACE_XS);
        ui.painter().hline(ui.available_rect_before_wrap().x_range(), ui.cursor().min.y, Stroke::new(1.0_f32, DIVIDER));
        ui.add_space(SPACE_XS);
        for (id, label, key) in &spec.actions {
            ui.horizontal(|ui| {
                if quiet(ui, label).clicked() {
                    out.push(TypeEvent::Action(id.clone()));
                }
                if !key.is_empty() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(egui::RichText::new(key).font(meta()).color(FAINT));
                    });
                }
            });
        }
    }
}

/// A quick-filter chip: lit when on.
pub fn filter_chip(ui: &mut egui::Ui, label: &str, on: bool) -> bool {
    let g = ui.painter().layout_no_wrap(label.to_owned(), meta(), if on { INK } else { INK_2 });
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 16.0, CONTROL_H - 4.0), Sense::click());
    let fill = if on { LIT } else if resp.hovered() { PRESS } else { CONTROL };
    ui.painter().rect_filled(rect, CornerRadius::same(R_ROW), fill);
    if on {
        ui.painter().rect_stroke(rect, CornerRadius::same(R_ROW), Stroke::new(1.0_f32, ACCENT_LINE), egui::StrokeKind::Inside);
    }
    centered(ui.painter(), rect, g, if on { INK } else { INK_2 });
    resp.clicked()
}

/// The split `item | type` control (inspector, tool chip, bottom bar): the
/// item part and the type part, each a button. Returns which was clicked.
/// `custom` paints the type part amber with its "from 200" words.
pub fn split_type(ui: &mut egui::Ui, item: &str, ty: &str, custom: bool, enabled_type: bool) -> (egui::Response, egui::Response) {
    ui.spacing_mut().item_spacing.x = 1.0;
    // Both parts fit the room left on the row: a long item name gives way
    // first (cut with …), the type keeps its words.
    let room = ui.available_width().min(ui.clip_rect().right() - ui.cursor().left() - 4.0).max(80.0);
    let ty_w = ui.painter().layout_no_wrap(format!("{ty}  ▾"), body(), INK).size().x + 16.0;
    let item_max = (room - ty_w - 1.0).max(48.0);
    let part = |ui: &mut egui::Ui, text: &str, color: Color32, enabled: bool, left: bool| -> egui::Response {
        let label = format!("{text}  ▾");
        let max = if left { item_max - 16.0 } else { room - 16.0 };
        let g = super::fit(ui, &label, body(), if enabled { color } else { OFF }, max, 1);
        let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 16.0, CONTROL_H), if enabled { Sense::click() } else { Sense::hover() });
        let fill = if resp.hovered() && enabled { PRESS } else { CONTROL };
        let r = if left { CornerRadius { nw: R_ROW, sw: R_ROW, ne: 0, se: 0 } } else { CornerRadius { nw: 0, sw: 0, ne: R_ROW, se: R_ROW } };
        ui.painter().rect_filled(rect, r, fill);
        leading(ui.painter(), rect, rect.min.x + 8.0, g, if enabled { color } else { OFF });
        resp
    };
    let a = part(ui, item, INK, true, true);
    let b = part(ui, ty, if custom { WARN } else { INK }, enabled_type, false);
    (a, b)
}

// ---- the table editor (board D) -------------------------------------------------------------

#[derive(Deserialize, Serialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct GridCol {
    pub key: String,
    pub label: String,
    /// "length · mm", "choice", "computed".
    pub sub: String,
    pub kind: String,
    pub unit: String,
    pub pick: u32,
    pub drives: String,
    pub computed: bool,
}
#[derive(Deserialize, Serialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct GridRow {
    pub id: String,
    pub warning: Option<String>,
    /// The row the edited copy is (a quiet accent wash).
    pub active: bool,
    pub cells: Vec<String>,
    /// Cells with a problem (column keys).
    pub bad: Vec<String>,
}
#[derive(Deserialize, Serialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct TypeGrid {
    pub item: String,
    pub columns: Vec<GridCol>,
    pub rows: Vec<GridRow>,
    pub problems: Vec<String>,
    /// The column whose settings are open.
    pub column: String,
    /// What a column may drive (the item's parameters).
    pub drives: Vec<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub enum GridEvent {
    Cell(String, String, String),
    Row(String, String),
    Column(String),
    Setting(String, String, String),
}

/// The type table as an editable grid: a cell commits on Enter or when it
/// loses focus; a header click opens the column's settings below.
pub fn type_grid(ui: &mut egui::Ui, salt: &str, spec: &TypeGrid, out: &mut Vec<GridEvent>) -> Option<String> {
    type_grid_with_formulas(ui,salt,spec,out,None)
}

pub fn type_grid_with_formulas(ui: &mut egui::Ui, salt: &str, spec: &TypeGrid, out: &mut Vec<GridEvent>, vocabulary: Option<&built_types::completion::Vocabulary>) -> Option<String> {
    let mut hovered = None;
    let n = spec.columns.len();
    let w = ui.available_width();
    let id_w = 26.0;
    let cw = ((w - id_w - 4.0 - 2.0 * n as f32) / n.max(1) as f32).clamp(40.0, 120.0);
    // Header: key (and pick mark), kind · unit.
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.add_space(id_w);
        for c in &spec.columns {
            let (r, resp) = ui.allocate_exact_size(vec2(cw, PROP_H * 2.0), Sense::click());
            let on = spec.column == c.key;
            if on || resp.hovered() {
                ui.painter().rect_filled(r, CornerRadius::same(R_INSET), if on { ACTIVE } else { HOVER });
            }
            // Pick keys read in the accent (the key columns a type is picked by).
            let ink = if c.pick > 0 { ACCENT } else { INK };
            let top = Rect::from_min_size(r.min, vec2(cw, PROP_H));
            let g = super::fit(ui, &c.label, body(), ink, cw - 6.0, 1);
            leading(ui.painter(), top, r.min.x + 4.0, g, ink);
            let bottom = Rect::from_min_size(r.min + vec2(0.0, PROP_H), vec2(cw, PROP_H));
            let g = super::fit(ui, &c.sub, meta(), FAINT, cw - 6.0, 1);
            leading(ui.painter(), bottom, r.min.x + 4.0, g, FAINT);
            if resp.clicked() {
                out.push(GridEvent::Setting(c.key.clone(), String::new(), String::new()));
            }
        }
    });
    egui::ScrollArea::vertical().id_salt((salt, "grid")).max_height(PROP_H * 16.0).auto_shrink([false, true]).show(ui, |ui| {
        for (k, r) in spec.rows.iter().enumerate() {
            let wash = ui.painter().add(egui::Shape::Noop);
            let row_rect = ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let (nr, resp) = ui.allocate_exact_size(vec2(id_w, PROP_H + 2.0), Sense::click());
                let (mark, color) = if r.warning.is_some() { ("⚑".into(), WARN) } else { ((k + 1).to_string(), FAINT) };
                let g = ui.painter().layout_no_wrap(mark, meta(), color);
                leading(ui.painter(), nr, nr.min.x + 2.0, g, color);
                if let Some(reason) = &r.warning {resp.clone().on_hover_text(reason);}
                resp.context_menu(|ui| {
                    if ui.button("Duplicate row").clicked() {
                        out.push(GridEvent::Row("dup".into(), r.id.clone()));
                        ui.close_menu();
                    }
                    if ui.button(egui::RichText::new("Delete row").color(ERROR)).clicked() {
                        out.push(GridEvent::Row("del".into(), r.id.clone()));
                        ui.close_menu();
                    }
                });
                for (i, c) in spec.columns.iter().enumerate() {
                    let cell = r.cells.get(i).cloned().unwrap_or_default();
                    if c.computed {
                        let (cr, cresp) = ui.allocate_exact_size(vec2(cw, PROP_H + 2.0), Sense::hover());
                        // A Try verdict reads as one: green fits, red with its term.
                        let (color, italics) = match c.kind.as_str() {
                            "try" if cell.starts_with('✓') => (OK, false),
                            "try" => (ERROR, false),
                            "formula" => (ACCENT, false),
                            _ => (FAINT, true),
                        };
                        if c.kind == "try" && !cell.starts_with('✓') && !cell.is_empty() { cresp.on_hover_text(&cell); }
                        let mut job = egui::text::LayoutJob::single_section(cell, egui::TextFormat { font_id: body(), color, italics, ..Default::default() });
                        job.wrap.max_rows = 1;
                        job.wrap.max_width = cw - 6.;
                        let g = ui.painter().layout_job(job);
                        leading(ui.painter(), cr, cr.min.x + 4.0, g, color);
                        continue;
                    }
                    let id = ui.make_persistent_id((salt, &r.id, &c.key));
                    let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| cell.clone());
                    let bad = r.bad.contains(&c.key);
                    let resp = ui.add_sized([cw, PROP_H + 2.0], egui::TextEdit::singleline(&mut text).id(id).font(body())
                        .margin(egui::Margin::symmetric(4, 1)).text_color(if bad { ERROR } else { INK }));
                    let popup=id.with("completion");
                    let mut picking=false;
                    if let Some(vocab)=vocabulary.filter(|_| text.starts_with('=')) {
                        let under_menu=ui.data(|d|d.get_temp::<egui::Rect>(popup))
                            .is_some_and(|r|ui.input(|i|i.pointer.hover_pos().is_some_and(|p|r.contains(p))));
                        if resp.has_focus() || under_menu {
                            let index=egui::TextEdit::load_state(ui.ctx(),id).and_then(|s|s.cursor.char_range()).map_or(text.chars().count(),|r|r.primary.index);
                            let offset=text.char_indices().nth(index).map_or(text.len(),|(i,_)|i);
                            let matches=built_types::completion::complete(&text,offset,vocab);
                            if !matches.is_empty() {
                                let area=egui::Area::new(popup).order(egui::Order::Foreground).fixed_pos(resp.rect.left_bottom()).show(ui.ctx(),|ui|{
                                    drawer_frame().show(ui,|ui|{
                                        for candidate in matches.iter().take(6) {
                                            if chip_button(ui,&candidate.label) {
                                                text.replace_range(candidate.replace.clone(),&candidate.insert);
                                                ui.memory_mut(|m|m.request_focus(id));
                                                picking=true;
                                            }
                                        }
                                    });
                                });
                                overlay_hit(ui.ctx(),area.response.rect);
                                super::hang(ui.ctx(),ui.layer_id(),area.response.layer_id);
                                ui.data_mut(|d|d.insert_temp(popup,area.response.rect));
                            }
                            picking |= under_menu;
                        }
                    }
                    if resp.changed() || picking {
                        ui.data_mut(|d| d.insert_temp(id, text.clone()));
                    }
                    if resp.lost_focus() && !picking {
                        ui.data_mut(|d| d.remove::<String>(id));
                        if text != cell {
                            out.push(GridEvent::Cell(r.id.clone(), c.key.clone(), text));
                        }
                    }
                }
            }).response.rect.intersect(ui.clip_rect());
            if r.active {
                ui.painter().set(wash, egui::Shape::rect_filled(row_rect, CornerRadius::same(R_INSET), ACTIVE));
            }
            if ui.rect_contains_pointer(row_rect) { hovered = Some(r.id.clone()); }
        }
    });
    if !spec.problems.is_empty() {
        egui::Frame::NONE.fill(WARN_FILL).corner_radius(CornerRadius::same(R_ROW)).inner_margin(egui::Margin::same(SPACE_S as i8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(format!("{} to fix", spec.problems.len())).font(body()).color(WARN));
            for p in spec.problems.iter().take(8) {
                ui.label(egui::RichText::new(p).font(meta()).color(INK_2));
            }
        });
    }
    // The open column's settings (D2).
    if let Some(c) = spec.columns.iter().find(|c| c.key == spec.column) {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.label(egui::RichText::new(format!("Column {}", c.label)).font(title()));
            let mut field = |ui: &mut egui::Ui, name: &str, key: &str, value: &str| {
                property_control(ui, name, |ui| {
                    let id = ui.make_persistent_id((salt, "col", &c.key, key));
                    let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| value.to_owned());
                    let r = ui.add(egui::TextEdit::singleline(&mut text).id(id).desired_width(140.0));
                    if r.changed() {
                        ui.data_mut(|d| d.insert_temp(id, text.clone()));
                    }
                    if r.lost_focus() {
                        ui.data_mut(|d| d.remove::<String>(id));
                        if text != value {
                            out.push(GridEvent::Setting(c.key.clone(), key.to_owned(), text));
                        }
                    }
                });
            };
            field(ui, "Key", "key", &c.key);
            field(ui, "Label", "label", &c.label);
            field(ui, "Unit", "unit", &c.unit);
            property_control(ui, "Kind", |ui| {
                let kinds = ["length", "count", "number", "text", "choice", "material"];
                let at = kinds.iter().position(|k| *k == c.kind).unwrap_or(3);
                let (pick, _) = select(ui, (salt, "kind", &c.key), kinds[at], &kinds);
                if let Some(i) = pick {
                    out.push(GridEvent::Setting(c.key.clone(), "kind".into(), kinds[i].into()));
                }
            });
            property_control(ui, "Pick key", |ui| {
                let mut on = c.pick > 0;
                if toggle(ui, &mut on, if c.pick > 0 { "on" } else { "off" }).clicked() {
                    out.push(GridEvent::Setting(c.key.clone(), "pick".into(), if on { "1".into() } else { "0".into() }));
                }
            });
            property_control(ui, "Drives", |ui| {
                let mut names: Vec<&str> = vec!["nothing (data)"];
                names.extend(spec.drives.iter().map(String::as_str));
                let current = if c.drives.is_empty() { "nothing (data)" } else { c.drives.as_str() };
                let (pick, _) = select(ui, (salt, "drives", &c.key), current, &names);
                if let Some(i) = pick {
                    out.push(GridEvent::Setting(c.key.clone(), "drives".into(), if i == 0 { String::new() } else { names[i].to_owned() }));
                }
            });
            ui.horizontal(|ui| {
                if quiet(ui, "Delete column").clicked() {
                    out.push(GridEvent::Setting(c.key.clone(), "delete".into(), String::new()));
                }
                if quiet(ui, "Done").clicked() {
                    out.push(GridEvent::Setting(String::new(), String::new(), String::new()));
                }
            });
        });
    }
    hovered
}
