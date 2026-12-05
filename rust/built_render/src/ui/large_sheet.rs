//! The large sheet: one surface for every "browse, pick, set" place of the
//! app (docs/ui-patterns.md): the Library, the start page, Settings, and
//! later the one-off Export, the Extension Manager, About.
//!
//! A sheet is centred below the project tabs over a full-window blur.
//! The model rail, dock and bottom bar retract while it is open. Its parts never change from one sheet to the next:
//!
//! ```text
//! ┌ header: title · tabs · verbs ……………… menus · [search] · × ┐
//! │ side list │ content (blocks, scrolls)     │ detail (blocks)  │
//! └ footer: links ……………………………………………………………… key hints ┘
//! ```
//!
//! Python (sheet_runtime.rs) owns everything shown: it sends the whole
//! sheet as JSON (`set_large_sheet`) when anything changed, and answers the
//! actions, `lsheet:<sheet id>\u{1f}<verb>[\u{1f}<arg>…]`:
//!
//! | verb | args | when |
//! |---|---|---|
//! | `close` | | Esc (nothing left to dismiss), × |
//! | `search` | text | the search text changed (typing anywhere types into it) |
//! | `side` | id | a side row clicked, or Tab |
//! | `fold` | id | a side row's chevron |
//! | `tab` | id | a header tab |
//! | `verb` | id | a header verb, a footer link, a buttons block |
//! | `focus` | item | an item clicked or reached with the arrows |
//! | `open` | item | an item double-clicked, or Enter on it |
//! | `menu` | item, entry | an entry of an item's right-click menu |
//! | `pick` | item | a row of the detail pane clicked |
//! | `headmenu` | menu, option | an option of a header menu (sort…) |
//! | `v` / `b` | field, value | a fields block (the forms' widgets, ui/dialog.rs) |
//!
//! Input: while it is up the sheet owns the pointer under the top bar and
//! every key (Python keeps ⌘/⌃ shortcuts for the window). Esc closes the
//! innermost thing: a menu, a field being typed in, the search text, then
//! the sheet (when `closable`).

use std::collections::HashMap;

use serde::Deserialize;

use super::*;

const SEP: char = '\u{1f}';
/// How long opening and closing take (seconds).
pub const ANIM_S: f32 = 0.16;

// ---- Look: the design system's names only (ui/tokens.rs, ui/kit.rs),
// in one block. Blue is only the accent: the focused tile, the selected
// row, the primary button, links. No colour is made here.
/// The side list and the panes are set apart by dividers only.
const RULE: Color32 = DIVIDER;
/// A picture's well (no picture yet).
const PICTURE_WELL: Color32 = WELL;
// Secondary text on glass needs the brighter graphite text token.
use super::tokens::DIM as FAINT;

// ---- What Python sends ------------------------------------------------------

#[derive(Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Spec {
    pub id: String,
    pub title: String,
    pub tabs: Vec<Tab>,
    pub default_verb: String,
    /// Enter in one of these fields (by field id) runs this verb, as a
    /// search field's Search button.
    pub enter_verbs: HashMap<String, String>,
    pub backdrop_icon: String,
    pub verbs: Vec<Verb>,
    pub search: Option<Search>,
    pub menus: Vec<HeadMenu>,
    #[serde(default = "yes")]
    pub closable: bool,
    pub side: Vec<Item>,
    pub side_width: f32,
    pub content: Pane,
    pub detail: Option<Pane>,
    pub footer: Option<Footer>,
    /// The focused item: taken when the sheet opens, or when `force_focus`.
    pub focus: Option<String>,
    pub force_focus: bool,
    /// The widest the sheet grows (points); 0 = the default.
    pub width: f32,
}
fn yes() -> bool { true }

#[derive(Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Tab { pub id: String, pub label: String, pub count: String, pub on: bool,
                 #[serde(default = "yes")] pub enabled: bool }

/// A button: header verb, footer link, a buttons block's entry. role: 0
/// plain, 1 default (accent), 3 quiet text.
#[derive(Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Verb { pub id: String, pub label: String, pub key: String, pub role: u8,
                  #[serde(default = "yes")] pub enabled: bool, pub tip: String }

#[derive(Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Search { pub placeholder: String, pub text: String, pub force: bool, pub key: String }

#[derive(Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct HeadMenu { pub id: String, pub label: String, pub options: Vec<Verb>, pub on: String,
                      /// Among the verbs (From template ▾) rather than beside the search (Sort ▾).
                      pub left: bool }

#[derive(Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Footer { pub links: Vec<Verb>, pub hint: String, pub action: Option<Verb> }

#[derive(Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Pane {
    pub title: String,
    pub sub: String,
    pub blocks: Vec<Block>,
    pub width: f32,
    /// Shown when there are no blocks.
    pub empty: String,
}

/// One block of a pane. kind: caption, text, tiles, rows, fields, picture,
/// heading, kv, buttons, separator.
#[derive(Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Block {
    pub expanded: bool,
    pub kind: String,
    pub id: String,
    pub text: String,
    pub sub: String,
    pub right: String,
    /// "", dim, faint, ok, warn, error, accent.
    pub tone: String,
    pub items: std::sync::Arc<[Item]>,
    #[serde(skip)]
    row_height: f32,
    /// kv rows: (label, value, tone).
    pub rows: Vec<(String, String, String)>,
    pub cells: Vec<Vec<String>>,
    pub fields: Vec<dialog::Field>,
    pub spans: Vec<kit::ProseSpan>,
    pub credits: Vec<kit::CreditRow>,
    pub map: Option<super::site_map::MapSpec>,
    pub buttons: Vec<Verb>,
    /// tiles: the picture's side; picture: its height.
    pub size: f32,
    pub icon: String,
    pub hex: String,
    /// buttons: "right" (default), "left" or "fill" (one per line, full width).
    pub align: String,
    /// types: an item's type list (ui/kit/type_list.rs).
    pub types: Option<kit::TypeList>,
    /// type_grid: a writable item's table editor.
    pub grid: Option<kit::TypeGrid>,
    /// schedule_table: a schedule's rows for this model.
    pub schedule: Option<kit::ScheduleTable>,
}

/// A tile, a row, a side entry.
#[derive(Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Item {
    pub component_source: String,
    /// Where a library item lives ("My library", a shared library): a chip
    /// on its tile, a word on its row.
    pub place: String,
    pub toggle: Option<bool>,
    pub id: String,
    pub label: String,
    pub sub: String,
    pub right: String,
    /// A texture uploaded with set_icons, drawn as the picture.
    pub icon: String,
    /// A colour when there is no picture.
    pub hex: String,
    /// A count or word on the tile's corner.
    pub badge: String,
    /// A status dot (ok, warn, error, accent) and its words.
    pub dot: String,
    pub dot_text: String,
    pub depth: u8,
    /// Selected (side rows), current (tiles: the material painting).
    pub on: bool,
    pub dim: bool,
    /// Side rows: "caption" (a heading), "file" (a document glyph), "" plain.
    pub kind: String,
    /// Side rows: -1 no chevron, 0 folded, 1 open.
    #[serde(default = "minus_one")]
    pub fold: i8,
    /// Not focusable (a note, a heading row in a list).
    pub fixed: bool,
    pub tip: String,
    /// Right-click menu: (entry id, label); "-" draws a rule.
    pub menu: Vec<(String, String)>,
}
fn minus_one() -> i8 { -1 }

// ---- What the sheet keeps ---------------------------------------------------

#[derive(Clone, Copy)]
struct ItemGrid {
    origin: Pos2,
    columns: usize,
    stride: egui::Vec2,
    size: egui::Vec2,
}

impl ItemGrid {
    fn rect(self, index: usize) -> Rect {
        Rect::from_min_size(self.origin + vec2((index % self.columns) as f32 * self.stride.x,
            (index / self.columns) as f32 * self.stride.y), self.size)
    }

    fn visible(self, clip: Rect, count: usize) -> std::ops::Range<usize> {
        let row = |y: f32| ((y - self.origin.y) / self.stride.y).floor().max(0.) as usize;
        let first = row(clip.top()).saturating_mul(self.columns).min(count);
        let end = row(clip.bottom()).saturating_add(1).saturating_mul(self.columns).min(count);
        first..end
    }
}

#[derive(Default)]
pub struct LargeSheet {
    pub spec: Option<Spec>,
    pub(crate) component_checks: std::collections::HashSet<String>,
    /// Shown (false while it animates out).
    pub open: bool,
    pub search: String,
    visible_previews: Vec<String>,
    map: super::site_map::MapState,
    search_reported: String,
    class_search: String,
    collapsed_facets: std::collections::HashSet<String>,
    pub focused: Option<String>,
    /// Focusable items as last laid out (content pane, reading order).
    pub focus_rects: Vec<(String, Rect)>,
    previews: super::library_previews::Previews,
    grids: Vec<(usize, ItemGrid)>,
    scroll_to: bool,
    /// An item's menu: (item, entries, where).
    pub menu: Option<(String, Vec<(String, String)>, Pos2)>,
    /// A header menu: (menu id, under this rect).
    head_menu: Option<(String, Rect)>,
    /// The tabs a narrow header folds into More: (id, label, enabled).
    more_tabs: Vec<(String, String, bool)>,
    /// One form per fields block (keyed pane:block), Python's values.
    forms: HashMap<String, dialog::Dialog>,
    focus_search: bool,
    /// Bring the sheet over the rest of the chrome at the next frame.
    raise: bool,
    /// The sheet's rect as last drawn (tests, captures).
    pub rect: Option<Rect>,
    /// How far the header compacted to keep its tabs (0: as designed; 1
    /// glyph menus, 2 and a magnifier for the search, 3 and short verbs).
    pub compact: u8,
}

fn search_id() -> egui::Id { egui::Id::new("lsheet_search") }
/// Room a tabbed header keeps for the widest verbs, menus, search and close
/// button any of its tabs shows, before its title is drawn.
const TITLE_RESERVE: f32 = 520.0;
/// The narrowest the header's search field gets.
const SEARCH_LEAST: f32 = 80.0;
/// The header menu of the tabs that did not fit.
const MORE_TABS: &str = "tabs-more";
/// A header menu shown as a glyph and its chevron (a compact header).
const MENU_GLYPH_W: f32 = 44.0;

/// A verb's compact label: its first word ("Import pack…" → "Import…").
fn short_verb(label: &str) -> String {
    match label.split_once(' ') {
        Some((first, _)) if label.ends_with('…') => format!("{first}…"),
        Some((first, _)) => first.to_owned(),
        None => label.to_owned(),
    }
}

fn paint_magnifier(ui: &egui::Ui, c: Pos2, ink: Color32) {
    let mc = c + vec2(-1.5, -1.5);
    ui.painter().circle_stroke(mc, 4.5, Stroke::new(1.3_f32, ink));
    ui.painter().line_segment([mc + vec2(3.3, 3.3), mc + vec2(6.8, 6.8)], Stroke::new(1.3_f32, ink));
}

/// A header menu in a compact header: a glyph for what it does (sort lines
/// for a Sort menu, a funnel for the others) and its chevron; the label is
/// its tooltip. Returns its rect when clicked.
fn menu_glyph_button(ui: &mut egui::Ui, label: &str, open: bool) -> Option<Rect> {
    let (rect, resp) = ui.allocate_exact_size(vec2(MENU_GLYPH_W, CONTROL_H), Sense::click());
    paint_state(ui, rect, if open { State::Press } else { state_of(&resp, false, true) }, R_CONTROL);
    let c = pos2(rect.min.x + 15.0, rect.center().y);
    let pen = Stroke::new(1.3_f32, INK);
    if label.starts_with(super::tr("Sort").as_str()) || label.starts_with("Sort") {
        for (i, w) in [10.0_f32, 7.0, 4.0].into_iter().enumerate() {
            let y = c.y - 4.0 + 4.0 * i as f32;
            ui.painter().line_segment([pos2(c.x - 5.0, y), pos2(c.x - 5.0 + w, y)], pen);
        }
    } else {
        let pts = vec![pos2(c.x - 6.0, c.y - 4.5), pos2(c.x + 6.0, c.y - 4.5), pos2(c.x + 1.2, c.y + 0.8), pos2(c.x + 1.2, c.y + 4.5), pos2(c.x - 1.2, c.y + 4.5), pos2(c.x - 1.2, c.y + 0.8)];
        ui.painter().add(egui::Shape::closed_line(pts, pen));
    }
    ui.painter().text(pos2(rect.max.x - 12.0, rect.center().y), egui::Align2::CENTER_CENTER, "▾", meta(), FAINT);
    resp.on_hover_text(label).clicked().then_some(rect)
}

impl LargeSheet {
    pub(super) fn choice_open(&self) -> bool {
        self.open && self.forms.values().any(|form| form.choice_open.is_some())
    }

    /// A new spec from Python; `None` closes. Returns whether it opened now.
    pub fn set(&mut self, spec: Option<Spec>) -> bool {
        let Some(mut spec) = spec else {
            self.open = false;
            self.menu = None;
            self.head_menu = None;
            return false;
        };
        for block in spec.content.blocks.iter_mut().chain(spec.detail.iter_mut().flat_map(|p| &mut p.blocks)) {
            if block.kind == "rows" {
                block.row_height = if block.id == "keyboard" { ROW_H } else if block.tone=="components" {28.} else if block.tone == "thumbs" || block.items.iter().any(|i| !i.icon.is_empty() || !i.hex.is_empty()) { 40. }
                    else if block.items.iter().any(|i| !i.sub.is_empty()) { 36. } else { ROW_H };
            }
        }
        if !spec.content.blocks.iter().any(|block| block.map.is_some()) {
            self.map = Default::default();
        }
        if !spec.content.blocks.iter().any(|b| matches!(b.tone.as_str(), "catalog" | "components")) {
            self.visible_previews.clear();
        }
        let opening = !self.open || self.spec.as_ref().is_none_or(|s| s.id != spec.id);
        if opening {
            self.visible_previews.clear();
            self.map = Default::default();
            self.search.clear();
            self.focused = None;
            self.menu = None;
            self.head_menu = None;
            self.forms.clear();
            self.raise = true;
            self.focus_search = false;
        }
        if let Some(s) = &spec.search {
            if opening || s.force {
                self.search = s.text.clone();
            }
            if opening || s.force { self.search_reported = self.search.clone(); }
        }
        if opening || spec.force_focus {
            self.focused = None;
            if let Some(f) = &spec.focus {
                self.focused = Some(f.clone()).filter(|f| !f.is_empty());
                self.scroll_to = true;
            }
        }
        // The fields blocks' forms: values from Python, typing kept.
        let mut keep = std::collections::HashSet::new();
        let panes = [("c", Some(&spec.content)), ("d", spec.detail.as_ref())];
        for (pane, p) in panes {
            let Some(p) = p else { continue };
            for (i, b) in p.blocks.iter().enumerate().filter(|(_, b)| b.kind == "fields") {
                let key = form_key(pane, i, b);
                let d = self.forms.entry(key.clone()).or_insert_with(|| {
                    let mut d = dialog::Dialog::new(format!("ls.{}.{key}", spec.id));
                    d.prefix = format!("lsheet:{}", spec.id);
                    d
                });
                d.update(String::new(), String::new(), 900.0, b.fields.clone(), Vec::new());
                keep.insert(key);
            }
        }
        self.forms.retain(|k, _| keep.contains(k));
        self.grids.clear();
        self.spec = Some(spec);
        self.open = true;
        opening
    }

    fn id(&self) -> String { self.spec.as_ref().map(|s| s.id.clone()).unwrap_or_default() }

    fn act(&self, verb: &str, args: &[&str]) -> String {
        let mut s = format!("lsheet:{}{SEP}{verb}", self.id());
        for a in args {
            s.push(SEP);
            s.push_str(a);
        }
        s
    }

    fn closable(&self) -> bool { self.spec.as_ref().is_some_and(|s| s.closable) }

    /// Escape: the innermost thing goes. Returns an action (close).
    pub fn escape(&mut self, in_field: bool, in_search: bool) -> (bool, Option<String>) {
        if self.menu.take().is_some() || self.head_menu.take().is_some() {
            return (true, None);
        }
        if in_field {
            return (true, Some(String::new()));     // the caller ends typing
        }
        if !self.search.is_empty() {
            self.search.clear();
            return (true, None);
        }
        if in_search {
            return (true, Some(String::new()));
        }
        (true, self.closable().then(|| self.act("close", &[])))
    }

    /// Move the focus to the nearest item that way (by last frame's layout).
    pub fn step(&mut self, dir: &str) -> bool {
        let Some(spec) = &self.spec else { return false };
        let cells = || self.grids.iter().flat_map(|&(block, grid)| {
            spec.content.blocks[block].items.iter().enumerate()
                .filter(|(_, it)| !it.fixed && !it.id.is_empty())
                .map(move |(i, it)| (&it.id, grid.rect(i)))
        });
        let current = cells().position(|(key, _)| Some(key) == self.focused.as_ref());
        let target = match current {
            None => cells().next(),
            Some(i) if dir == "ArrowRight" => cells().nth(i + 1),
            Some(i) if dir == "ArrowLeft" => i.checked_sub(1).and_then(|j| cells().nth(j)),
            Some(i) => {
                let (_, here) = cells().nth(i).unwrap();
                cells().filter(|(_, r)| if dir == "ArrowDown" { r.min.y >= here.max.y - 1. }
                    else { r.max.y <= here.min.y + 1. })
                    .min_by_key(|(_, r)| {
                        let cost = (r.center().y - here.center().y).abs() + (r.min.x - here.min.x).abs() * 2.;
                        cost.to_bits()
                    })
            }
        };
        if let Some((key, _)) = target {
            self.focused = Some(key.clone());
            self.scroll_to = true;
            true
        } else { false }
    }

    /// Tab: the next (or previous) side entry that is not a heading.
    pub fn next_side(&self, back: bool) -> Option<String> {
        let spec = self.spec.as_ref()?;
        let rows: Vec<&Item> = spec.side.iter().filter(|i| i.kind != "caption" && !i.id.is_empty()).collect();
        if rows.is_empty() { return None; }
        let at = rows.iter().position(|i| i.on);
        let n = rows.len();
        let j = match (at, back) {
            (None, _) => 0,
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
        };
        Some(rows[j].id.clone())
    }

    /// Typing with no field focused: into the search.
    pub fn type_text(&mut self, text: &str) -> bool {
        if self.spec.as_ref().is_none_or(|s| s.search.is_none()) { return false; }
        let typed: String = text.chars().filter(|c| !c.is_control()).collect();
        if typed.is_empty() { return false; }
        if self.search.is_empty() && typed.trim().is_empty() { return true; }
        self.search.push_str(&typed);
        true
    }
}

fn form_key(pane: &str, i: usize, b: &Block) -> String {
    if b.id.is_empty() { format!("{pane}{i}") } else { format!("{pane}:{}", b.id) }
}

fn tone(t: &str) -> Color32 {
    match t {
        "dim" => DIM,
        "faint" => FAINT,
        "ok" => FOUND,
        "warn" => CHANGED,
        "error" => MISSING,
        "accent" => ACCENT,
        "off" => OFF,
        _ => INK,
    }
}

/// Cover photo tiles and fit section drawings so thin flanges stay visible.
fn picture(ui: &egui::Ui, r: Rect, icon: &str, tex: Option<&egui::TextureHandle>, hex: &str, radius: u8) {
    let cr = CornerRadius::same(radius);
    if let Some(tex) = tex {
        let [w, h] = tex.size();
        let (tw, th) = (w.max(1) as f32, h.max(1) as f32);
        let (rw, rh) = (r.width().max(1.0), r.height().max(1.0));
        if icon.starts_with("lib:profile:") {
            let size = vec2(tw, th) * (rw / tw).min(rh / th);
            egui::Image::new(tex).paint_at(ui, Rect::from_center_size(r.center(), size));
            return;
        }
        // Cover: crop the texture's longer side.
        let uv = if tw / th > rw / rh {
            let u = (rh / th * tw - rw) / (rh / th * tw) / 2.0;
            Rect::from_min_max(pos2(u, 0.0), pos2(1.0 - u, 1.0))
        } else {
            let v = (rw / tw * th - rh) / (rw / tw * th) / 2.0;
            Rect::from_min_max(pos2(0.0, v), pos2(1.0, 1.0 - v))
        };
        egui::Image::new(tex).uv(uv).corner_radius(cr).paint_at(ui, r);
    } else if let Some(c) = parse_hex(hex) {
        ui.painter().rect_filled(r, cr, c);
    } else {
        ui.painter().rect_filled(r, cr, PICTURE_WELL);
        // A box drawing: the document has no picture (yet).
        let c = r.center();
        let k = (r.width().min(r.height()) * 0.16).clamp(5.0, 22.0);
        let pen = Stroke::new(1.2_f32, OFF);
        let top = [c + vec2(0.0, -k), c + vec2(k, -k * 0.5), c + vec2(0.0, 0.0), c + vec2(-k, -k * 0.5)];
        ui.painter().add(egui::Shape::closed_line(top.to_vec(), pen));
        ui.painter().line_segment([c + vec2(-k, -k * 0.5), c + vec2(-k, k * 0.5)], pen);
        ui.painter().line_segment([c + vec2(k, -k * 0.5), c + vec2(k, k * 0.5)], pen);
        ui.painter().line_segment([c, c + vec2(0.0, k)], pen);
        ui.painter().line_segment([c + vec2(-k, k * 0.5), c + vec2(0.0, k)], pen);
        ui.painter().line_segment([c + vec2(k, k * 0.5), c + vec2(0.0, k)], pen);
    }
    ui.painter().rect_stroke(r, cr, Stroke::new(1.0_f32, RULE), egui::StrokeKind::Inside);
}

fn paint_dot(ui: &egui::Ui, c: Pos2, t: &str) {
    dot(ui.painter(), c, tone(t));
}

/// A small document glyph (a linked file, a file row in the side list).
fn file_glyph(ui: &egui::Ui, c: Pos2, ink: Color32) {
    let r = Rect::from_center_size(c, vec2(8.0, 10.0));
    let pen = Stroke::new(1.0_f32, ink);
    let fold = 3.0;
    let pts = vec![r.left_top(), pos2(r.max.x - fold, r.min.y), pos2(r.max.x, r.min.y + fold), r.right_bottom(), r.left_bottom()];
    ui.painter().add(egui::Shape::closed_line(pts, pen));
}

/// Header and block verbs share the same resting states as panel actions.
fn button(ui: &mut egui::Ui, v: &Verb, width: Option<f32>) -> bool {
    let resp = ui.add_enabled_ui(v.enabled, |ui| {
        kit::panel_button(ui, &v.label, &v.key, v.role, width)
    }).inner;
    let resp = if v.tip.is_empty() { resp } else { resp.on_hover_text(&v.tip) };
    resp.clicked()
}

/// Everything a pane's blocks need, borrowed apart from the Ui.
struct Draw<'a> {
    st: &'a mut LargeSheet,
    icons: &'a HashMap<String, egui::TextureHandle>,
    out: &'a mut Vec<String>,
    /// The content pane: its items take the focus; the detail's are picked.
    focusable: bool,
    pane: &'static str,
    rects: Vec<(String, Rect)>,
}

impl Draw<'_> {
    fn blocks(&mut self, ui: &mut egui::Ui, blocks: &[Block]) {
        self.blocks_from(ui,blocks,0);
    }

    fn blocks_from(&mut self,ui:&mut egui::Ui,blocks:&[Block],offset:usize){
        for (index, b) in blocks.iter().enumerate() {
            let i=offset+index;
            match b.kind.as_str() {
                "delivery-outputs" => {
                    let column_width = (ui.available_width() - 100.) * 0.45;
                    egui::Grid::new(ui.id().with("output options"))
                        .striped(true)
                        .min_col_width(column_width)
                        .show(ui, |ui| {
                            for item in b.items.iter() {
                                let mut enabled = item.on;
                                if kit::toggle(ui, &mut enabled, &item.label).clicked() {
                                    self.out.push(format!("delivery-toggle{SEP}{}", item.id));
                                }
                                kit::caption_plain(ui, &item.sub);
                                if kit::quiet(ui, "Options…").clicked() {
                                    self.out.push(format!("delivery-options{SEP}{}", item.id));
                                }
                                ui.end_row();
                            }
                        });
                }
                "disclosure" => {
                    if kit::disclosure_toggle(ui, &b.text, b.expanded) {
                        self.out.push(format!("verb{SEP}{}", b.id));
                    }
                }
                "caption" => {
                    ui.add_space(if i == 0 { SPACE_XS } else { SPACE_M });
                    ui.horizontal(|ui| {
                        caption_plain(ui, &b.text);
                        if !b.right.is_empty() {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(egui::RichText::new(&b.right).font(meta()).color(FAINT));
                            });
                        }
                    });
                    ui.add_space(SPACE_XS);
                }
                "text" => {
                    let color = if b.tone.is_empty() { DIM } else { tone(&b.tone) };
                    ui.add(egui::Label::new(egui::RichText::new(&b.text).font(body()).color(color)).wrap());
                    ui.add_space(SPACE_XS);
                }
                "code" => {
                    kit::code_block(ui, &b.text);
                    ui.add_space(SPACE_XS);
                }
                "credits" => {
                    if let Some(id) = kit::credits_roll(ui, &b.id, &b.credits, ROW_H * 8.) { self.out.push(format!("verb{SEP}{id}")); }
                }
                "prose" => {
                    if let Some(id) = kit::prose(ui, &b.spans) { self.out.push(format!("verb{SEP}{id}")); }
                    ui.add_space(SPACE_XS);
                }
                "separator" => {
                    ui.add_space(SPACE_S);
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                    ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0_f32, RULE));
                    ui.add_space(SPACE_S);
                }
                "heading" => self.heading(ui, b),
                "picture" => {
                    let w = ui.available_width();
                    let h = if b.size > 0.0 { b.size } else { (w * 0.45).clamp(80.0, 260.0) };
                    if b.icon.starts_with("component:") && self.st.previews.needed(&b.icon) && !self.icons.contains_key(&b.icon) {
                        self.out.push(format!("component-previews{SEP}{}", b.icon));
                    }
                    let tex = self.icons.get(&b.icon).or_else(|| self.st.previews.texture(ui.ctx(), &b.icon));
                    let width = if b.tone == "fit" {
                        tex.map_or(w, |t| w.min(h * t.aspect_ratio()))
                    } else { w };
                    let (r, _) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
                    picture(ui, r, &b.icon, tex, &b.hex, 10);
                    ui.add_space(SPACE_M);
                }
                "svg_preview" => {
                    let w = ui.available_width().max(1.);
                    if let Some((dx, dy, zoom)) = kit::svg_preview(ui, self.icons.get(&b.icon),
                            &b.text, vec2(w, w)) {
                        self.out.push(format!("svg_frame{SEP}{dx}{SEP}{dy}{SEP}{zoom}"));
                    }
                }
                "table" => {
                    let columns = b.cells.first().map_or(1, |r| r.len().max(1));
                    let column_width = (ui.available_width() / columns as f32 - SPACE_L).max(55.0);
                    egui::ScrollArea::horizontal().show(ui, |ui| {
                        egui::Grid::new((self.pane, i)).min_col_width(column_width)
                            .spacing(vec2(SPACE_L, SPACE_S)).show(ui, |ui| {
                            for (n, row) in b.cells.iter().enumerate() {
                                let mut bounds = Rect::NOTHING;
                                let id = n.to_string();
                                for cell in row {
                                    let color = if n == 0 { DIM } else if id == b.right { ACCENT } else { INK };
                                    bounds = bounds.union(ui.label(egui::RichText::new(cell).font(body()).color(color)).rect);
                                }
                                if n > 0 && ui.interact(bounds, ui.id().with(n), Sense::click()).clicked() {
                                    self.out.push(format!("pick{SEP}{n}"));
                                }
                                ui.end_row();
                            }
                        });
                    });
                }
                "site_layers" => self.st.map.layers(ui, &b.text, &b.sub, &b.right),
                "map" => { if let Some(spec) = &b.map { self.st.map.show(ui,spec,self.out); } }
                "facts" => {
                    for (label, value, _) in &b.rows { kit::catalogue_fact(ui, label, value); }
                }
                "tags" => {
                    let width = ui.available_width();
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(SPACE_XS, SPACE_XS);
                        for tag in b.items.iter() { kit::catalogue_tag(ui, &tag.label, width); }
                    });
                    ui.add_space(SPACE_S);
                }
                "kv" => {
                    for (label, value, t) in &b.rows {
                        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), PROP_H), Sense::hover());
                        let v = fit(ui, value, body(), tone(t), r.width() * 0.62, 1);
                        let value_x = if b.tone == "properties" { r.min.x + (r.width() * 0.38).min(160.) } else { r.max.x - v.size().x };
                        leading(ui.painter(), r, value_x, v, tone(t));
                        let l = fit(ui, label, meta(), DIM, r.width() * 0.36, 1);
                        leading(ui.painter(), r, r.min.x, l, DIM);
                        if t == "warn" || t == "error" || t == "ok" {
                            let vw = ui.painter().layout_no_wrap(value.clone(), body(), INK).size().x.min(r.width() * 0.62);
                            paint_dot(ui, pos2(r.max.x - vw - 9.0, r.center().y), t);
                        }
                    }
                    ui.add_space(SPACE_XS);
                }
                "buttons" => self.buttons(ui, b),
                "types" => {
                    if let Some(list) = &b.types {
                        let mut events = Vec::new();
                        kit::type_list(ui, &format!("{}{i}", self.pane), list, false, &mut events);
                        for e in events {
                            self.out.push(match e {
                                kit::TypeEvent::Select(id) => format!("typepick{SEP}{id}"),
                                kit::TypeEvent::Activate(id) => format!("typeplace{SEP}{id}"),
                                kit::TypeEvent::Filter(key, text) => format!("typefilter{SEP}{key}{SEP}{text}"),
                                kit::TypeEvent::Field(text) => format!("typefilter{SEP}{SEP}{text}"),
                                kit::TypeEvent::Action(id) => format!("verb{SEP}{id}"),
                                kit::TypeEvent::More => format!("typemore{SEP}"),
                                kit::TypeEvent::Hover(_) => continue,
                            });
                        }
                    }
                }
                "chips" => {
                    // Quick toggles (a junction rule's items and types).
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(SPACE_XS, SPACE_XS);
                        for it in b.items.iter() {
                            if kit::filter_chip(ui, &it.label, it.on) {
                                self.out.push(format!("verb{SEP}{}", it.id));
                            }
                        }
                    });
                    ui.add_space(SPACE_XS);
                }
                "type_grid" => {
                    if let Some(grid) = &b.grid {
                        let mut events = Vec::new();
                        kit::type_grid(ui, &format!("{}{i}", self.pane), grid, &mut events);
                        for e in events {
                            self.out.push(match e {
                                kit::GridEvent::Cell(row, col, v) => format!("typecell{SEP}{row}{SEP}{col}{SEP}{v}"),
                                kit::GridEvent::Row(op, id) => format!("typerow{SEP}{op}{SEP}{id}"),
                                kit::GridEvent::Column(op) => format!("typerow{SEP}{op}{SEP}"),
                                kit::GridEvent::Setting(key, field, v) => format!("typecolset{SEP}{key}{SEP}{field}{SEP}{v}"),
                            });
                        }
                    }
                }
                "schedule_table" => {
                    if let Some(table) = &b.schedule {
                        let mut events = Vec::new();
                        kit::schedule_table(ui, &format!("{}{i}", self.pane), table, &mut events);
                        for e in events {
                            self.out.push(match e {
                                kit::ScheduleEvent::Select(el) => format!("schedsel{SEP}{el}"),
                                kit::ScheduleEvent::Edit(el, col, v) => format!("schedcell{SEP}{el}{SEP}{col}{SEP}{v}"),
                                kit::ScheduleEvent::Refused(why) => format!("schedwhy{SEP}{why}"),
                            });
                        }
                    }
                }
                "tiles" => self.tiles(ui, b, i),
                "rows" => self.rows(ui, b, i),
                "fields" => {
                    let key = form_key(self.pane, i, b);
                    if let Some(d) = self.st.forms.get_mut(&key) {
                        let out = &mut *self.out;
                        ui.scope(|ui| {
                            ui.spacing_mut().item_spacing = vec2(0.0, SPACE_XS);
                            // Label and control stay together on a wide sheet.
                            ui.set_max_width(ui.available_width().min(680.0));
                            dialog::fields(ui, d, out);
                        });
                    }
                    ui.add_space(SPACE_S);
                }
                _ => {}
            }
        }
    }

    fn heading(&mut self, ui: &mut egui::Ui, b: &Block) {
        let w = ui.available_width();
        let (r, _) = ui.allocate_exact_size(vec2(w, ROW_H), Sense::hover());
        let right = (!b.right.is_empty()).then(|| fit(ui, &b.right, meta(), FAINT, w * 0.45, 1));
        let rw = right.as_ref().map_or(0.0, |g| g.size().x + 10.0);
        let mut x = r.min.x;
        if !b.hex.is_empty() || !b.icon.is_empty() {
            let sw = Rect::from_min_size(pos2(x, r.center().y - 10.0), vec2(20.0, 20.0));
            picture(ui, sw, &b.icon, self.icons.get(&b.icon).or_else(|| self.st.previews.texture(ui.ctx(), &b.icon)), &b.hex, 4);
            x += 28.0;
        }
        let t = fit(ui, &b.text, heading(), INK, r.max.x - x - rw, 1);
        let tw = t.size().x;
        leading(ui.painter(), r, x, t, INK);
        if b.tone == "accent" {
            ui.painter().text(pos2(x + tw + 8.0, r.center().y), egui::Align2::LEFT_CENTER, "★", meta(), ACCENT);
        }
        if let Some(g) = right {
            ui.painter().galley(pos2(r.max.x - g.size().x, r.center().y - g.size().y / 2.0), g, FAINT);
        }
        if !b.sub.is_empty() {
            let g = fit(ui, &b.sub, meta(), FAINT, w, 2);
            let (r, _) = ui.allocate_exact_size(vec2(w, g.size().y + 2.0), Sense::hover());
            ui.painter().galley(r.min, g, FAINT);
        }
        ui.add_space(SPACE_S);
    }

    fn buttons(&mut self, ui: &mut egui::Ui, b: &Block) {
        let w = ui.available_width();
        ui.add_space(SPACE_XS);
        if b.align == "fill" {
            for v in &b.buttons {
                if button(ui, v, Some(w)) { self.out.push(format!("verb{SEP}{}", v.id)); }
                ui.add_space(SPACE_S);
            }
            return;
        }
        let layout = if b.align == "left" { egui::Layout::left_to_right(egui::Align::Center) }
                     else { egui::Layout::right_to_left(egui::Align::Center) };
        ui.allocate_ui_with_layout(vec2(w, BUTTON_H), layout, |ui| {
            ui.spacing_mut().item_spacing = vec2(SPACE_S, 0.0);
            let order: Vec<&Verb> = if b.align == "left" { b.buttons.iter().collect() } else { b.buttons.iter().rev().collect() };
            for v in order {
                if button(ui, v, None) { self.out.push(format!("verb{SEP}{}", v.id)); }
            }
        });
        ui.add_space(SPACE_S);
    }

    /// Report a click / double-click / right-click on an item.
    fn item_input(&mut self, ui: &mut egui::Ui, resp: &egui::Response, it: &Item) {
        if it.id.is_empty() { return; }
        let library = matches!(it.kind.as_str(), "library" | "placeable");
        let more = if library && !it.menu.is_empty() {
            let rect = Rect::from_min_size(resp.rect.right_top() - vec2(BUTTON_H, 0.), vec2(BUTTON_H, BUTTON_H));
            let mut cell = ui.new_child(egui::UiBuilder::new().id_salt(("item actions", &it.id)).max_rect(rect));
            Some(kit::panel_button(&mut cell, "…", "", 0, Some(BUTTON_H)))
        } else { None };
        if let Some(at) = more.as_ref().filter(|r| r.clicked() || r.secondary_clicked()).map(|r| r.rect.left_bottom())
            .or_else(|| (resp.secondary_clicked() && !it.menu.is_empty()).then(|| resp.interact_pointer_pos().unwrap_or(resp.rect.left_bottom()))) {
            self.st.menu = Some((it.id.clone(), it.menu.clone(), at));
            if self.focusable && !it.fixed {
                self.st.focused = Some(it.id.clone());
                self.out.push(format!("focus{SEP}{}", it.id));
            }
            return;
        }
        if !self.focusable || it.fixed {
            if resp.clicked() { self.out.push(format!("pick{SEP}{}", it.id)); }
            return;
        }
        if (library && resp.clicked() && it.menu.iter().any(|(id,_)| id == "apply")) || resp.double_clicked() {
            self.out.push(format!("open{SEP}{}", it.id));
        } else if resp.clicked() {
            if self.st.focused.as_deref() != Some(it.id.as_str()) {
                self.st.focused = Some(it.id.clone());
                self.out.push(format!("focus{SEP}{}", it.id));
            }
            // Clicking an item ends typing in the search (arrows walk again).
            ui_stop_search(resp);
        }
    }

    fn visible_items(&mut self, ui: &egui::Ui, block: &Block, index: usize, grid: ItemGrid) -> std::ops::Range<usize> {
        if self.focusable {
            self.st.grids.push((index, grid));
            if self.st.scroll_to {
                if let Some(i) = block.items.iter().position(|it| Some(&it.id) == self.st.focused.as_ref()) {
                    ui.scroll_to_rect(grid.rect(i).expand(4.), None);
                    self.st.scroll_to = false;
                }
            }
        }
        let clip = ui.clip_rect();
        let count = block.items.len();
        if count == 0 || grid.origin.y > clip.bottom() || grid.rect(count - 1).bottom() < clip.top() { return 0..0; }
        grid.visible(clip.expand2(vec2(0., grid.stride.y)), count)
    }

    fn tiles(&mut self, ui: &mut egui::Ui, b: &Block, block_index: usize) {
        let side = if b.size > 0.0 { b.size } else { 96.0 };
        let gap = SPACE_M;
        let w = ui.available_width();
        let catalogue = b.tone == "catalog";
        let report_visible = catalogue || b.tone == "components";
        let (cols, picture_size) = if catalogue { kit::catalogue_grid(w, side) }
            else { ((((w + gap) / (side + gap)).floor() as usize).max(1), vec2(side, side)) };
        let side = picture_size.x;
        let cell = vec2(side, picture_size.y + 36.0);
        let mut visible = Vec::new();
        let mut components = vec![];
        let rows = b.items.len().div_ceil(cols);
        let h = rows as f32 * (cell.y + gap) - if rows > 0 { gap } else { 0.0 };
        let (block, _) = ui.allocate_exact_size(vec2(w, h.max(0.0)), Sense::hover());
        ui.painter().rect_filled(block, R_ROW, FIELD);
        let clip = ui.clip_rect();
        let grid = ItemGrid { origin: block.min, columns: cols, stride: cell + vec2(gap, gap), size: cell };
        for i in self.visible_items(ui, b, block_index, grid) {
            let it = &b.items[i];
            let r = grid.rect(i);
            let focused = self.st.focused.as_deref() == Some(it.id.as_str()) && !it.id.is_empty();
            if self.focusable && !it.fixed && !it.id.is_empty() {
                self.rects.push((it.id.clone(), r));
            }
            if it.icon.starts_with("component:") && !self.icons.contains_key(&it.icon) && self.st.previews.needed(&it.icon) { components.push(it.icon.as_str()); }
            if !clip.intersects(r) {
                self.st.previews.prefetch_file(&it.icon);
                continue;
            }
            let resp = ui.interact(r, ui.id().with(("lstile", &it.id, i)), Sense::click());
            if report_visible && !it.icon.is_empty() { visible.push(it.icon.clone()); }
            let pic = Rect::from_min_size(r.min, picture_size);
            picture(ui, pic, &it.icon, self.icons.get(&it.icon).or_else(|| self.st.previews.texture(ui.ctx(), &it.icon)), &it.hex, 8);
            if resp.hovered() && !focused {
                ui.painter().rect_stroke(pic, CornerRadius::same(8), Stroke::new(1.0_f32, INK_2), egui::StrokeKind::Outside);
            }
            if focused {
                ui.painter().rect_stroke(pic.expand(1.0), CornerRadius::same(9), Stroke::new(2.0_f32, FOCUS_RING), egui::StrokeKind::Outside);
            }
            if it.on {
                // The current one (the material painting): a check on the corner.
                let c = pic.left_top() + vec2(12.0, 12.0);
                ui.painter().circle_filled(c, 8.0, ACCENT);
                ui.painter().text(c, egui::Align2::CENTER_CENTER, "✓", meta(), BRIGHT);
            }
            if !it.place.is_empty() {
                kit::source_chip(ui.painter(), pic, &it.place);
            }
            if !it.badge.is_empty() {
                let g = ui.painter().layout_no_wrap(it.badge.clone(), meta(), INK);
                let br = Rect::from_min_size(pic.right_top() + vec2(-g.size().x - 14.0, 6.0), vec2(g.size().x + 8.0, 16.0));
                ui.painter().rect_filled(br, CornerRadius::same(8), IMAGE_BACK);
                ui.painter().galley(br.center() - g.size() / 2.0, g, INK);
            }
            let ink = if it.dim { FAINT } else { INK };
            let l = fit(ui, &it.label, body(), ink, side, 1);
            ui.painter().galley(pos2(r.min.x, pic.max.y + 5.0), l, ink);
            if !it.sub.is_empty() {
                let s = fit(ui, &it.sub, meta(), FAINT, side, 1);
                ui.painter().galley(pos2(r.min.x, pic.max.y + 20.0), s, FAINT);
            }
            let resp = if it.tip.is_empty() { resp } else { resp.on_hover_text(&it.tip) };
            self.item_input(ui, &resp, it);
        }
        if !components.is_empty() {
            self.out.push(std::iter::once("component-previews").chain(components).collect::<Vec<_>>().join(&SEP.to_string()));
        }
        if report_visible && self.st.visible_previews != visible {
            self.out.push(std::iter::once("visible").chain(visible.iter().map(String::as_str)).collect::<Vec<_>>().join(&SEP.to_string()));
            self.st.visible_previews = visible;
        }
        ui.add_space(SPACE_S);
    }

    fn rows(&mut self, ui: &mut egui::Ui, b: &Block, block_index: usize) {
        let rh = b.row_height.max(ROW_H);
        let thumbs = rh == 40. || b.tone=="components";
        let w = ui.available_width();
        let h = b.items.len() as f32 * rh;
        let (block, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        ui.painter().rect_filled(block, R_ROW, FIELD);
        let clip = ui.clip_rect();
        let mut components = Vec::new();

        let grid = ItemGrid { origin: block.min, columns: 1, stride: vec2(w, rh), size: vec2(w, rh) };
        for i in self.visible_items(ui, b, block_index, grid) {
            let it = &b.items[i];
            let r = grid.rect(i);
            let focused = self.st.focused.as_deref() == Some(it.id.as_str()) && !it.id.is_empty();
            if self.focusable && !it.fixed && !it.id.is_empty() {
                self.rects.push((it.id.clone(), r));
            }
            if it.icon.starts_with("component:") && !self.icons.contains_key(&it.icon) && self.st.previews.needed(&it.icon) { components.push(it.icon.as_str()); }
            if !clip.intersects(r) {
                self.st.previews.prefetch_file(&it.icon);
                continue;
            }
            let placeable = it.kind == "placeable";
            let sense = if placeable { Sense::click_and_drag() } else if it.id.is_empty() { Sense::hover() } else { Sense::click() };
            let resp = ui.interact(r, ui.id().with(("lsrow", &it.id, i)), sense);
            if placeable && resp.drag_stopped() && resp.interact_pointer_pos().is_some_and(|pos| {
                self.st.rect.is_some_and(|sheet| !sheet.contains(pos))
            }) {
                self.out.push(format!("open{SEP}{}", it.id));
            }
            let st = if focused || (it.on && !self.focusable) { State::On }
                     else if it.id.is_empty() || (it.fixed && self.focusable) { State::Idle }
                     else { state_of(&resp, false, true) };
            paint_state(ui, r.shrink2(vec2(0.0, 1.0)), st, R_ROW);
            let mut x = r.min.x + 8.0 + it.depth as f32 * 16.0;
            if !it.component_source.is_empty() {
                let check=Rect::from_min_size(pos2(x,r.top()),vec2(20.,rh));
                let hit=ui.interact(check,ui.id().with(("tick",&it.id)),Sense::click());
                let selected=self.st.component_checks.contains(&it.id);
                ui.painter().text(check.center(),egui::Align2::CENTER_CENTER,if selected {"☑"}else{"☐"},body(),if selected {ACCENT}else{DIM});
                if hit.clicked() {
                    self.out.push(format!("{}{SEP}{}",if ui.input(|i|i.modifiers.shift) {"bulk-range"}else{"bulk-check"},it.id));
                }
                x+=22.;
            }
            if thumbs && (b.tone != "start-list" || !it.icon.is_empty()) {
                let size=if b.tone=="components" {vec2(28.,20.)} else {vec2(44.,30.)};
                let t = Rect::from_min_size(pos2(x, r.center().y-size.y/2.),size);
                picture(ui, t, &it.icon, self.icons.get(&it.icon).or_else(|| self.st.previews.texture(ui.ctx(), &it.icon)), &it.hex, 4);
                x += size.x+8.;
            } else if it.kind == "file" {
                file_glyph(ui, pos2(x + 5.0, r.center().y), if it.dim { OFF } else { DIM });
                x += 18.0;
            }
            // Right: the dot and its words, then the right text.
            let mut right_x = r.max.x - SPACE_S;
            if matches!(it.kind.as_str(), "library" | "placeable") && !it.menu.is_empty() { right_x -= BUTTON_H; }
            if let Some(mut enabled) = it.toggle {
                let track = Rect::from_center_size(pos2(right_x - 21., r.center().y), vec2(42., CONTROL_H));
                let mut cell = ui.new_child(egui::UiBuilder::new().id_salt(("row toggle", &it.id)).max_rect(track));
                if kit::toggle(&mut cell, &mut enabled, "").changed() {
                    self.out.push(format!("toggle{SEP}{}", it.id));
                }
                right_x = track.left() - SPACE_XS;
            }
            if !it.right.is_empty() {
                let g = fit(ui, &it.right, meta(), FAINT, w * 0.3, 1);
                right_x -= g.size().x;
                ui.painter().galley(pos2(right_x, r.center().y - g.size().y / 2.0), g, FAINT);
                right_x -= 12.0;
            }
            if !it.place.is_empty() && it.component_source.is_empty() {
                let g = fit(ui, &it.place, meta(), DIM, w * 0.25, 1);
                right_x -= g.size().x;
                ui.painter().galley(pos2(right_x, r.center().y - g.size().y / 2.0), g, DIM);
                right_x -= 12.0;
            }
            let ink = if it.dim { FAINT } else { INK };
            let keyboard = b.id == "keyboard";
            let table = !it.component_source.is_empty();
            let lw = if table { (w * 0.46 - (x-r.left())).max(20.) } else if keyboard { (w * 0.52).min(right_x - x).max(20.) } else { (right_x - x).max(20.0) };
            if table {
                for (at, width, text) in [(0.47,0.24,&it.sub),(0.72,0.18,&it.component_source)] {
                    let cell = fit(ui,text,meta(),DIM,w*width,1);
                    ui.painter().galley(pos2(r.left()+w*at,r.center().y-cell.size().y/2.),cell,DIM);
                }
            }
            let l = fit(ui, &it.label, body(), ink, lw, 1);
            let lsize = l.size();
            if keyboard {
                let path_x = x + lw + SPACE_S;
                let path = fit(ui, &it.sub, meta(), DIM, (right_x - path_x).max(0.), 1);
                leading(ui.painter(), r, path_x, path, DIM);
            }
            if table || keyboard || it.sub.is_empty() {
                ui.painter().galley(pos2(x, r.center().y - lsize.y / 2.0), l, ink);
            } else {
                ui.painter().galley(pos2(x, r.center().y - lsize.y + 1.0), l, ink);
                let s = fit(ui, &it.sub, meta(), FAINT, lw, 1);
                ui.painter().galley(pos2(x, r.center().y + 1.0), s, FAINT);
            }
            if !it.dot.is_empty() {
                // After the name, as the mockups show a link's state.
                let dx = x + lsize.x + 9.0;
                let cy = if it.sub.is_empty() { r.center().y } else { r.center().y - lsize.y / 2.0 + 1.0 };
                paint_dot(ui, pos2(dx, cy), &it.dot);
                if !it.dot_text.is_empty() {
                    let g = fit(ui, &it.dot_text, meta(), FAINT, (right_x - dx - 10.0).max(10.0), 1);
                    ui.painter().galley(pos2(dx + 8.0, cy - g.size().y / 2.0), g, tone(&it.dot));
                }
            }
            if !it.badge.is_empty() {
                // A count with a dot (problems): amber, before the right text.
                let g = ui.painter().layout_no_wrap(it.badge.clone(), meta(), WARN);
                let bx = right_x - g.size().x;
                ui.painter().galley(pos2(bx, r.center().y - g.size().y / 2.0), g, WARN);
                paint_dot(ui, pos2(bx - 8.0, r.center().y), "warn");
            }
            let resp = if it.tip.is_empty() { resp } else { resp.on_hover_text(&it.tip) };
            self.item_input(ui, &resp, it);
        }

        if !components.is_empty() {
            self.out.push(std::iter::once("component-previews").chain(components).collect::<Vec<_>>().join(&SEP.to_string()));
        }
        ui.add_space(SPACE_S);
    }
}

/// A click on an item: the search field stops taking keys.
fn ui_stop_search(resp: &egui::Response) {
    if resp.ctx.memory(|m| m.has_focus(search_id())) {
        resp.ctx.memory_mut(|m| m.surrender_focus(search_id()));
    }
}

fn sheet_bounds(available: Rect, max_width: f32, ease: f32) -> Rect {
    let inset = (available.width() * 0.06).clamp(SPACE_XL, 80.0);
    let width = (available.width() - inset * 2.0).min(max_width);
    let height = (available.height() * 0.84).min(760.0);
    let center = available.center() + vec2(0.0, (1.0 - ease) * 14.0);
    Rect::from_center_size(center, vec2(width, height))
}

fn content_scroll(id: &str) -> egui::ScrollArea {
    egui::ScrollArea::vertical().id_salt(("lsheet_content", id)).auto_shrink([false, false])
}

impl Ui {
    /// Show, update or (empty `json`) close the large sheet. Err: the JSON
    /// did not parse (the sheet stays as it was).
    pub fn set_large_sheet(&mut self, json: &str) -> Result<(), String> {
        if json.trim().is_empty() {
            if self.lsheet.open { self.ctx.memory_mut(|m| m.stop_text_input()); }
            self.lsheet.set(None);
            return Ok(());
        }
        let spec: Spec = serde_json::from_str(json).map_err(|e| e.to_string())?;
        self.set_sheet_spec(spec);
        Ok(())
    }

    pub(crate) fn needs_component_preview(&self, key: &str) -> bool {
        self.lsheet.previews.needed(key)
    }

    pub(crate) fn request_component_preview(&mut self, key: &str, job: impl FnOnce() -> Option<egui::ColorImage> + Send + 'static) {
        self.lsheet.previews.request(key, job);
        self.ctx.request_repaint();
    }

    pub(crate) fn update_library_detail(&mut self, pane: Pane) {
        if let Some(detail) = self.lsheet.spec.as_mut().and_then(|s| s.detail.as_mut()) {
            *detail = pane;
        }
    }

    pub(crate) fn set_component_checks(&mut self, checked: std::collections::HashSet<String>) { self.lsheet.component_checks=checked; }

    pub(crate) fn set_sheet_spec(&mut self, spec: Spec) {
        if self.lsheet.set(Some(spec)) {
            // One float at a time: the sheet closes the menus under it.
            self.view_open = false;
            self.menu = None;
            self.cmd_open = false;
            if self.form.take().is_some() { self.actions.push("form:close".into()); }
            if let Some(col) = self.column.as_mut() {
                col.row_menu = None; col.kind_menu = None; col.head_menu = None;
            }
            self.ctx.memory_mut(|m| m.stop_text_input());
        }
    }

    pub(crate) fn empty_start_shown(&self) -> bool {
        self.lsheet.open && self.lsheet.spec.as_ref().is_some_and(|s| s.id == "start" && !s.closable)
    }

    pub fn large_sheet_shown(&self) -> bool { self.lsheet.open }
    pub fn large_sheet_rect(&self) -> Option<(f32, f32, f32, f32)> {
        self.lsheet.rect.filter(|_| self.lsheet.open).map(|r| (r.min.x, r.min.y, r.width(), r.height()))
    }

    /// The active sheet only. The retained spec paints the closing animation.
    pub fn large_sheet_state(&self) -> (String, String, String) {
        if !self.lsheet.open { return Default::default(); }
        (self.lsheet.id(), self.lsheet.focused.clone().unwrap_or_default(), self.lsheet.search.clone())
    }

    /// Over the sheet: the question sheet, a form, the command palette.
    fn lsheet_covered(&self) -> bool { self.sheet.is_some() || self.dialog.is_some() || self.cmd_open }

    /// The verb Enter runs in the focused field, when its sheet names one.
    fn lsheet_enter_verb(&self, focused: Option<egui::Id>) -> Option<String> {
        let spec = self.lsheet.spec.as_ref()?;
        self.lsheet.forms.values().find_map(|d| d.focused_field(focused))
            .and_then(|field| spec.enter_verbs.get(field)).cloned()
    }

    /// Keys while the sheet is up (the caller checked it is, and nothing over it).
    pub(super) fn lsheet_key(&mut self, name: &str, pressed: bool, mods: u8) -> bool {
        let focused = self.ctx.memory(|m| m.focused());
        let in_search = focused == Some(search_id());
        let in_field = focused.is_some() && !in_search;
        let forward = |ui: &mut Self| {
            if let Some(key) = egui::Key::from_name(name) {
                ui.events.push(egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: mods_from(mods) });
            }
            true
        };
        if !pressed {
            return if in_field || in_search { forward(self) } else { true };
        }
        let command = mods & 8 != 0;
        match name {
            "Escape" => {
                // Export and Delivery stage their fields until the primary action.
                // Escape discards the draft even when its name still has focus.
                let editing = in_field && !matches!(self.lsheet.id().as_str(), "export" | "delivery");
                if (editing || self.lsheet.choice_open()) && self.lsheet.menu.is_none() && self.lsheet.head_menu.is_none()
                    && self.lsheet.forms.values_mut().any(|d| d.escape_control(&self.ctx, &mut self.actions)) {
                    return true;
                }
                let (_, act) = self.lsheet.escape(editing, in_search);
                match act {
                    Some(_) if !in_field && self.lsheet.id() == "scene-organiser" => { self.lsheet.set(None); }
                    Some(a) if a.is_empty() => self.ctx.memory_mut(|m| m.stop_text_input()),
                    Some(a) => { self.ctx.memory_mut(|m| m.stop_text_input()); self.actions.push(a); }
                    None => {}
                }
                true
            }
            // ⌘Z in a sheet: its own undo (the table editor's; a schedule's cells, which edit the model).
            "Z" if command && !in_field && !in_search => {
                let a = self.lsheet.act("undo", &[]);
                self.actions.push(a);
                true
            }
            "F" if command => {
                if self.lsheet.spec.as_ref().is_some_and(|s| s.search.is_some()) { self.lsheet.focus_search = true; }
                true
            }
            "Enter" if self.lsheet.id() == "start" && (in_search || self.lsheet.choice_open() || self.lsheet.menu.is_some() || self.lsheet.head_menu.is_some()) => forward(self),
            "Enter" if in_field && mods & (2 | 8) == 0 && self.lsheet_enter_verb(focused).is_some() => {
                if let Some(verb) = self.lsheet_enter_verb(focused) {
                    self.actions.push(self.lsheet.act("verb", &[&verb]));
                }
                true
            }
            "Enter" if in_field && self.lsheet.spec.as_ref().is_some_and(|spec| !spec.default_verb.is_empty()) => {
                if mods & (2 | 8) == 0 && self.lsheet.forms.values().any(|d| d.multiline_focused(focused)) {
                    return forward(self);
                }
                if let Some(spec) = &self.lsheet.spec {
                    if let Some(verb) = spec.verbs.iter().chain(spec.footer.iter().filter_map(|f| f.action.as_ref())).find(|v| v.enabled && v.id == spec.default_verb) {
                        self.actions.push(self.lsheet.act("verb", &[&verb.id]));
                    }
                }
                true
            }
            "Enter" if !in_field => {
                let id = self.lsheet.focused.clone().or_else(|| self.lsheet.focus_rects.first().map(|f| f.0.clone()));
                if let Some(id) = id {
                    let a = self.lsheet.act("open", &[&id]);
                    self.actions.push(a);
                } else if let Some(spec) = &self.lsheet.spec {
                    if let Some(verb) = spec.verbs.iter().chain(spec.footer.iter().filter_map(|f| f.action.as_ref())).find(|v| v.enabled && v.id == spec.default_verb) {
                        self.actions.push(self.lsheet.act("verb", &[&verb.id]));
                    }
                }
                true
            }
            "ArrowUp" | "ArrowDown" if !in_field => {
                if self.lsheet.step(name) { self.lsheet_report_focus(); }
                true
            }
            "ArrowLeft" | "ArrowRight" if !in_field && !(in_search && !self.lsheet.search.is_empty()) => {
                if self.lsheet.step(name) { self.lsheet_report_focus(); }
                true
            }
            "Tab" if !in_field => {
                if let Some(id) = self.lsheet.next_side(mods & 4 != 0) {
                    let a = self.lsheet.act("side", &[&id]);
                    self.actions.push(a);
                }
                true
            }
            "Backspace" if !in_field && !in_search => {
                self.lsheet.search.pop();
                true
            }
            _ if in_field || in_search => forward(self),
            _ => true,
        }
    }

    fn lsheet_report_focus(&mut self) {
        if let Some(id) = self.lsheet.focused.clone() {
            let a = self.lsheet.act("focus", &[&id]);
            self.actions.push(a);
        }
    }

    /// The sheet's own areas, for the pointer test.
    pub(super) fn lsheet_areas(&self) -> [(&'static str, bool); 3] {
        let on = self.lsheet.open;
        [("lsheet", on), ("lsheet_menu", on && self.lsheet.menu.is_some()),
         ("lsheet_head_menu", on && self.lsheet.head_menu.is_some())]
    }

    /// Draw it (and animate it in or out). Called after the rest of the
    /// chrome, before the command palette, forms and sheet go over it.
    pub(super) fn large_sheet(&mut self, ctx: &egui::Context, screen: Rect) {
        let t = ctx.animate_bool_with_time(egui::Id::new("lsheet_anim"), self.lsheet.open, ANIM_S);
        if t <= 0.0 {
            if !self.lsheet.open && self.lsheet.spec.is_some() {
                self.lsheet.spec = None;
                self.lsheet.forms.clear();
                self.lsheet.focus_rects.clear();
            }
            return;
        }
        self.lsheet.previews.poll(ctx);
        let Some(spec) = self.lsheet.spec.take() else { return };
        let ease = 1.0 - (1.0 - t) * (1.0 - t);
        let live = self.lsheet.open && !self.lsheet_covered();
        let mut out: Vec<String> = Vec::new();

        let back = Rect::from_min_max(pos2(screen.left(), TOP_H), screen.max);
        let max_w = if spec.width > 0.0 { spec.width } else { 1240.0 };
        let sheet = sheet_bounds(back, max_w, ease);
        let backdrop = ctx.layer_painter(egui::LayerId::background());
        backdrop.add(crate::glass::pane(screen, 0.0, SHEET_BACKDROP));
        backdrop.rect_filled(screen, CornerRadius::ZERO, SHEET_SCRIM.gamma_multiply(ease));
        self.lsheet.rect = Some(sheet);
        let icons = &self.icons;
        let st = &mut self.lsheet;
        let previous_menu = st.menu.as_ref().map(|(id, _, anchor)| (id.clone(), *anchor));
        st.grids.clear();
        let mut rects: Vec<(String, Rect)> = Vec::new();
        let area = egui::Area::new(egui::Id::new("lsheet"))
            .fixed_pos(back.min)
            .order(egui::Order::Foreground)
            .fade_in(false)
            .interactable(live)
            .show(ctx, |ui| {
                ui.multiply_opacity(ease);
                let (_, scrim) = ui.allocate_exact_size(back.size(), Sense::click_and_drag());
                if scrim.clicked() { st.menu = None; st.head_menu = None; }
                let side_width = if spec.side.is_empty() { 0.0 } else if spec.side_width > 0.0 { spec.side_width } else { 216.0 };
                let detail_width = spec.detail.as_ref().map_or(0.0, |d| if d.width > 0.0 { d.width } else { 340.0 });
                let frame = if spec.id == "start" {
                    let mut frame = sheet_frame(ui, sheet, sheet.width() * 0.36, 0., spec.footer.is_some());
                    frame.detail = Some(frame.content);
                    frame.content = frame.side.take().unwrap();
                    frame
                } else {
                    sheet_frame(ui, sheet, side_width, detail_width, spec.footer.is_some())
                };
                Self::lsheet_header(ui, &spec, st, frame.header, &mut out);
                if let (Some(f), Some(rect)) = (&spec.footer, frame.footer) {
                    Self::lsheet_footer(ui, f, rect, &mut out);
                }
                if let Some(side) = frame.side {
                    Self::lsheet_side(ui, &spec.side, side, st, &mut out);
                }
                // Content.
                {
                    let mut d = Draw { st: &mut *st, icons, out: &mut out, focusable: true, pane: "c", rects: Vec::new() };
                    let inner = frame.content.shrink(SPACE_M);
                    ui.scope_builder(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)), |ui| {
                        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                        if let Some(search) = spec.search.as_ref().filter(|_| spec.id == "start") {
                            Self::lsheet_search(ui, d.st, search, inner.width());
                            ui.add_space(SPACE_S);
                        }
                        if !spec.content.title.is_empty() {
                            let (r, _) = ui.allocate_exact_size(vec2(inner.width(), ROW_H), Sense::hover());
                            let t = ui.painter().layout_no_wrap(spec.content.title.clone(), title_font(), INK);
                            let tw = t.size().x;
                            leading(ui.painter(), r, r.min.x, t, INK);
                            if !spec.content.sub.is_empty() {
                                ui.painter().text(pos2(r.min.x + tw + 8.0, r.center().y), egui::Align2::LEFT_CENTER,
                                                  &spec.content.sub, meta(), FAINT);
                            }
                            ui.add_space(SPACE_S);
                        }
                        if spec.id == "scene-organiser" {
                            if let (Some(scenes), Some(folders)) = (self.tabs.get(1), self.tabs.get(3)) {
                                let mut clicked = None;
                                self.scene_browser.show(ui, scenes, folders, &mut clicked, &mut self.actions, true);
                                self.actions.extend(clicked);
                            }
                            return;
                        }
                        if spec.id == "site-placement" {
                            d.blocks(ui,&spec.content.blocks);
                            return;
                        }
                        let component_table=spec.tabs.iter().any(|t|t.id=="components" && t.on) && spec.side.iter().any(|s|s.kind=="facet");
                        let sticky=if component_table {spec.content.blocks.iter().take_while(|b|b.kind=="buttons" && b.buttons.iter().any(|v|v.id=="bulk-all" || v.id=="reset-filter")).count()}else{0};
                        d.blocks(ui,&spec.content.blocks[..sticky]);
                        if component_table {
                            let (r,_)=ui.allocate_exact_size(vec2(inner.width(),ROW_H),Sense::hover());
                            for (frac,label) in [(0.0,"Definition"),(0.47,"Class or meeting"),(0.72,"Source"),(0.91,"Copies")] {
                                ui.painter().text(pos2(r.left()+r.width()*frac,r.center().y),egui::Align2::LEFT_CENTER,label,meta(),FAINT);
                            }
                        }
                        content_scroll(&spec.id)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                                if spec.content.blocks.is_empty() && !spec.content.empty.is_empty() {
                                    ui.add_space(SPACE_XL);
                                    ui.add(egui::Label::new(egui::RichText::new(&spec.content.empty).font(body()).color(FAINT)).wrap());
                                }
                                d.blocks_from(ui, &spec.content.blocks[sticky..],sticky);
                            });
                    });
                    rects = std::mem::take(&mut d.rects);
                }
                // Detail.
                if let (Some(detail), Some(rect)) = (&spec.detail, frame.detail) {
                    let mut d = Draw { st: &mut *st, icons, out: &mut out, focusable: false, pane: "d", rects: Vec::new() };
                    let inner = rect.shrink(SPACE_M);
                    ui.scope_builder(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)), |ui| {
                        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                        egui::ScrollArea::vertical().id_salt(("lsheet_detail", &spec.id)).auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                                if !detail.title.is_empty() {
                                    ui.label(egui::RichText::new(&detail.title).font(title_font()).color(INK));
                                    ui.add_space(SPACE_S);
                                }
                                if detail.blocks.is_empty() && !detail.empty.is_empty() {
                                    ui.add_space(SPACE_XL);
                                    ui.add(egui::Label::new(egui::RichText::new(&detail.empty).font(body()).color(FAINT)).wrap());
                                }
                                d.blocks(ui, &detail.blocks);
                            });
                    });
                }
            });
        let layer = area.response.layer_id;
        st.previews.poll(ctx);
        st.focus_rects = rects;
        // An item's menu.
        if let Some((item, entries, at)) = st.menu.clone() {
            let mut close = false;
            let r = egui::Area::new(egui::Id::new("lsheet_menu"))
                .fixed_pos(at)
                .order(egui::Order::Tooltip)
                .constrain_to(screen)
                .show(ctx, |ui| {
                    glass(Surface::Raised).inner_margin(Margin::same(4)).show(ui, |ui| {
                        let width = entries.iter().map(|(_, label)| ui.painter().layout_no_wrap(label.clone(), body(), INK).size().x + 32.).fold(96., f32::max);
                        ui.set_width(width.min(screen.width() - 16.));
                        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                        for (id, label) in &entries {
                            if id == "-" {
                                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 7.0), Sense::hover());
                                ui.painter().hline(r.x_range().shrink(6.0), r.center().y, Stroke::new(1.0_f32, RULE));
                                continue;
                            }
                            let it = (id.clone(), label.clone(), String::new(), String::new(), -1, true);
                            if menu_row(ui, &it) {
                                out.push(format!("menu{SEP}{item}{SEP}{id}"));
                                close = true;
                            }
                        }
                    });
                });
            let already_open = previous_menu.as_ref().is_some_and(|(id, anchor)| *id == item && *anchor == at);
            let pressed_out = already_open && ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !r.response.rect.contains(p)));
            if close || (pressed_out && !ctx.input(|i| i.pointer.secondary_pressed())) { st.menu = None; }
        }
        // A header menu.
        if let Some((mid, anchor)) = st.head_menu.clone() {
            let mut close = false;
            if mid=="classes" {
                let popup=egui::Area::new(egui::Id::new("lsheet_head_menu")).fixed_pos(anchor.right_top()).constrain_to(screen).order(egui::Order::Tooltip).show(ctx,|ui|{
                    glass(Surface::Raised).inner_margin(Margin::same(8)).show(ui,|ui|{
                        ui.set_width(220.);
                        ui.add(kit::search(&mut st.class_search,"Find IFC class"));
                        let query=st.class_search.to_lowercase();
                        let tokens=crate::library_view::facets::words(&st.search);
                        egui::ScrollArea::vertical().max_height(280.).show(ui,|ui|{
                            if let Some(side)=spec.side.iter().find(|it|it.id=="classes"){
                                for (token,label) in &side.menu {
                                    if !label.to_lowercase().contains(&query){continue;}
                                    let on=tokens.iter().any(|v|v.eq_ignore_ascii_case(token));
                                    if menu_row(ui,&(token.clone(),label.clone(),String::new(),"check".into(),i8::from(on),true)){
                                        out.push(format!("side{SEP}toggle:{token}"));
                                    }
                                }
                            }
                        });
                    });
                });
                close=ctx.input(|i|i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p|!popup.response.rect.contains(p) && !anchor.contains(p)));
            } else if mid == MORE_TABS {
                let r = egui::Area::new(egui::Id::new("lsheet_head_menu"))
                    .fixed_pos(anchor.left_bottom() + vec2(0.0, 4.0))
                    .order(egui::Order::Tooltip)
                    .constrain_to(screen)
                    .show(ctx, |ui| {
                        glass(Surface::Raised).inner_margin(Margin::same(4)).show(ui, |ui| {
                            let width = st.more_tabs.iter().map(|t| ui.painter().layout_no_wrap(t.1.clone(), body(), INK).size().x + 48.).fold(anchor.width(), f32::max);
                            ui.set_width(width.min(screen.width() - 16.));
                            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                            for (id, label, enabled) in &st.more_tabs {
                                if menu_row(ui, &(id.clone(), label.clone(), String::new(), String::new(), -1, *enabled)) {
                                    out.push(format!("tab{SEP}{id}"));
                                    close = true;
                                }
                            }
                        });
                    });
                let pressed_out = ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !r.response.rect.contains(p) && !anchor.contains(p)));
                if pressed_out { close = true; }
            } else if let Some(m) = spec.menus.iter().find(|m| m.id == mid) {
                let r = egui::Area::new(egui::Id::new("lsheet_head_menu"))
                    .fixed_pos(anchor.left_bottom() + vec2(0.0, 4.0))
                    .order(egui::Order::Tooltip)
                    .constrain_to(screen)
                    .show(ctx, |ui| {
                        glass(Surface::Raised).inner_margin(Margin::same(4)).show(ui, |ui| {
                            let width = m.options.iter().map(|o| ui.painter().layout_no_wrap(format!("{} {}", o.label, o.key), body(), INK).size().x + 48.).fold(anchor.width(), f32::max);
                            ui.set_width(width.min(screen.width() - 16.));
                            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                            for o in &m.options {
                                if o.id == "-" {
                                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 7.0), Sense::hover());
                                    ui.painter().hline(r.x_range().shrink(6.0), r.center().y, Stroke::new(1.0_f32, RULE));
                                    continue;
                                }
                                let checked = if o.role == 1 || o.id == m.on { 1 } else { 0 };
                                let it = (o.id.clone(), o.label.clone(), o.key.clone(), "check".to_owned(), checked, o.enabled);
                                if menu_row(ui, &it) {
                                    out.push(format!("headmenu{SEP}{}{SEP}{}", m.id, o.id));
                                    close = true;
                                }
                            }
                        });
                    });
                let pressed_out = ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !r.response.rect.contains(p) && !anchor.contains(p)));
                if pressed_out { close = true; }
            } else {
                close = true;
            }
            if close { st.head_menu = None; }
        }
        if st.raise || live {
            // Over the rest of the chrome (the dock, the palette); what may
            // open over the sheet is raised again after it.
            ctx.move_to_top(layer);
            st.raise = false;
            for over in ["menu", "view_menu", "form", "commands", "dialog", "jobs"] {
                ctx.move_to_top(egui::LayerId::new(egui::Order::Foreground, egui::Id::new(over)));
            }
        }
        // The search text, reported once per change.
        if st.search != st.search_reported {
            st.search_reported = st.search.clone();
            out.insert(0, format!("search{SEP}{}", st.search));
        }
        self.lsheet.spec = Some(spec);
        if live {
            let id = self.lsheet.id();
            for a in out {
                if id == "scene-organiser" && a == "close" { self.lsheet.set(None); continue; }
                // Fields (ui/dialog.rs) carry the prefix already.
                if a.starts_with("lsheet:") { self.actions.push(a); } else { self.actions.push(format!("lsheet:{id}{SEP}{a}")); }
            }
        }
    }

    fn lsheet_header(ui: &mut egui::Ui, spec: &Spec, st: &mut LargeSheet, head: Rect, out: &mut Vec<String>) {
        let inner = head.shrink(SPACE_M);
        let tabs: Vec<_> = spec.tabs.iter().map(|t| (t.label.clone(), t.count.clone(), t.enabled)).collect();
        let current = spec.tabs.iter().position(|t| t.on).unwrap_or(tabs.len());
        let menu_width = |ui: &egui::Ui, left: bool| -> f32 {
            spec.menus.iter().filter(|m| m.left == left).map(|m| ui.painter().layout_no_wrap(m.label.clone(), body(), INK).size().x + 36.0 + SPACE_S).sum()
        };
        // What the left group needs at the least: its tabs drawn close
        // together, its verbs and menus whole. The title is the first to go.
        let title = if spec.title.is_empty() { 0.0 } else { ui.painter().layout_no_wrap(spec.title.clone(), heading(), INK).size().x + SPACE_S + SPACE_M };
        let tabs_width = |ui: &egui::Ui, least: bool| if tabs.is_empty() { 0.0 } else { kit::underline_tabs_width(ui, &tabs, current, least) + 2.0 * SPACE_S };
        // A narrow header makes room for its tabs before any folds into
        // More: the menus beside the search show a glyph, the search a
        // magnifier until it is used, the verbs their first word.
        let searching = !st.search.is_empty() || st.focus_search || ui.memory(|m| m.has_focus(search_id()));
        let shown_verbs = |level: u8| -> Vec<Verb> {
            spec.verbs.iter().filter(|_| spec.id != "start").map(|v| {
                let mut v = v.clone();
                if level >= 3 {
                    let short = short_verb(&v.label);
                    if short != v.label && v.tip.is_empty() { v.tip = v.label.clone(); }
                    v.label = short;
                }
                v
            }).collect()
        };
        let verbs_at = |ui: &egui::Ui, level: u8| -> f32 { shown_verbs(level).iter().map(|v| kit::panel_button_width(ui, &v.label, &v.key) + SPACE_S).sum() };
        let right_at = |ui: &egui::Ui, level: u8| -> f32 {
            let close = if spec.closable { CONTROL_H + SPACE_S } else { 0.0 };
            let search = match &spec.search {
                Some(_) if spec.id != "start" => if level >= 2 && !searching { CONTROL_H + SPACE_S } else { SEARCH_LEAST + SPACE_S + SPACE_XS },
                _ => 0.0,
            };
            let menus = if level >= 1 { spec.menus.iter().filter(|m| !m.left).count() as f32 * (MENU_GLYPH_W + SPACE_S) } else { menu_width(ui, false) };
            close + search + menus
        };
        let level = if tabs.len() < 2 { 0 } else {
            (0..=3u8).find(|&l| tabs_width(ui, true) + verbs_at(ui, l) + menu_width(ui, true) + right_at(ui, l) + SPACE_S <= inner.width()).unwrap_or(3)
        };
        st.compact = level;
        let verb_list = shown_verbs(level);
        let verbs: f32 = verbs_at(ui, level);
        let left_least = tabs_width(ui, true) + verbs + menu_width(ui, true);
        // Room goes to the tabs' usual spacing and the title before the
        // search grows past its least.
        let left_easy = tabs_width(ui, false) + verbs + menu_width(ui, true) + title;
        // The right group first: the left one takes what it leaves, so a
        // narrow sheet with many tabs never prints one over the other.
        let mut right_edge = inner.max.x;
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::right_to_left(egui::Align::Center)), |ui| {
            ui.spacing_mut().item_spacing = vec2(SPACE_S, 0.0);
            if spec.closable {
                let (xr, resp) = ui.allocate_exact_size(Vec2::splat(CONTROL_H), Sense::click());
                paint_state(ui, xr, state_of(&resp, false, true), R_CONTROL);
                let c = xr.center();
                let k = 4.5;
                let pen = Stroke::new(1.4_f32, if resp.hovered() { INK } else { DIM });
                ui.painter().line_segment([c + vec2(-k, -k), c + vec2(k, k)], pen);
                ui.painter().line_segment([c + vec2(k, -k), c + vec2(-k, k)], pen);
                if resp.on_hover_text("Close (esc)").clicked() { out.push("close".into()); }
            }
            if spec.id == "start" {
                for v in spec.verbs.iter().rev() {
                    if button(ui, v, None) { out.push(format!("verb{SEP}{}", v.id)); }
                }
            }
            let right_menus = if level >= 1 { spec.menus.iter().filter(|m| !m.left).count() as f32 * (MENU_GLYPH_W + SPACE_S) } else { menu_width(ui, false) };
            if let Some(s) = spec.search.as_ref().filter(|_| spec.id != "start") {
                if level >= 2 && !searching {
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(CONTROL_H), Sense::click());
                    paint_state(ui, r, state_of(&resp, false, true), R_CONTROL);
                    paint_magnifier(ui, r.center(), DIM);
                    let tip = if s.key.is_empty() { s.placeholder.clone() } else { format!("{} ({})", s.placeholder, s.key) };
                    if resp.on_hover_text(tip).clicked() { st.focus_search = true; ui.ctx().request_repaint(); }
                } else {
                    let sw = (inner.width() * 0.30).clamp(200.0, 320.0);
                    // The search yields to the tabs, verbs and menus beside it.
                    let width = sw.min((ui.available_width() - right_menus - SPACE_M - left_easy).max(SEARCH_LEAST));
                    Self::lsheet_search(ui, st, s, width);
                }
            }
            if spec.search.is_some() { ui.add_space(SPACE_XS); }
            for m in spec.menus.iter().rev().filter(|m| !m.left) {
                let open = st.head_menu.as_ref().is_some_and(|h| h.0 == m.id);
                let clicked = if level >= 1 { menu_glyph_button(ui, &m.label, open) } else { menu_button(ui, &m.label, open) };
                if let Some(r) = clicked {
                    st.head_menu = if open { None } else { Some((m.id.clone(), r)) };
                }
            }
            right_edge = ui.min_rect().min.x;
        });
        let left = Rect::from_min_max(inner.min, pos2((right_edge - SPACE_S).max(inner.min.x), inner.max.y));
        ui.scope_builder(egui::UiBuilder::new().max_rect(left).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
            ui.spacing_mut().item_spacing = vec2(SPACE_S, 0.0);
            ui.set_clip_rect(ui.clip_rect().intersect(left));
            let mut room = left.width();
            // Too narrow even with the tabs drawn close together: the tabs
            // that do not fit fold into More.
            let fold = !tabs.is_empty() && left_least > room;
            // With tabs, whether the title shows must not depend on the
            // current tab's verbs and menus: it came and went from one tab
            // to the next, and every tab moved under the pointer.
            let steady = tabs.len() < 2 || tabs_width(ui, true) + title + TITLE_RESERVE <= inner.width();
            if !spec.title.is_empty() && steady && (tabs.len() >= 2 || fold || left_least + title <= room) {
                ui.label(egui::RichText::new(&spec.title).font(heading()).color(INK));
                ui.add_space(SPACE_M);
                room -= title;
            }
            if !tabs.is_empty() {
                let mut width = (room - verbs - menu_width(ui, true) - 2.0 * SPACE_S).max(0.0);
                let mut shown: Vec<usize> = (0..tabs.len()).collect();
                if fold {
                    let more = ui.painter().layout_no_wrap("More".to_owned(), body(), INK).size().x + 36.0 + SPACE_S;
                    let each = |ui: &egui::Ui, i: usize| kit::underline_tabs_width(ui, &tabs[i..=i], usize::from(i != current), false);
                    // The current tab always shows; the others in order while they fit.
                    let mut used = if current < tabs.len() { each(ui, current) } else { 0.0 };
                    let mut full = false;
                    shown.retain(|&i| {
                        if i == current {
                            return true;
                        }
                        let w = each(ui, i);
                        full |= used + w + more > width;
                        if !full {
                            used += w;
                        }
                        !full
                    });
                    width = used;
                }
                let visible: Vec<_> = shown.iter().map(|&i| tabs[i].clone()).collect();
                let at = shown.iter().position(|&i| i == current).unwrap_or(visible.len());
                let hit = ui.allocate_ui_with_layout(vec2(width, CONTROL_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_max_width(width);
                    inline_underline_tabs(ui, &visible, at)
                }).inner;
                if let Some(i) = hit.map(|i| shown[i]) {
                    if i != current { out.push(format!("tab{SEP}{}", spec.tabs[i].id)); }
                }
                st.more_tabs = (0..tabs.len()).filter(|i| !shown.contains(i)).map(|i| (spec.tabs[i].id.clone(), spec.tabs[i].label.clone(), spec.tabs[i].enabled)).collect();
                if !st.more_tabs.is_empty() {
                    let open = st.head_menu.as_ref().is_some_and(|h| h.0 == MORE_TABS);
                    if let Some(r) = menu_button(ui, "More", open) {
                        st.head_menu = if open { None } else { Some((MORE_TABS.into(), r)) };
                    }
                }
                ui.add_space(SPACE_S);
            }
            for v in &verb_list {
                if button(ui, v, None) { out.push(format!("verb{SEP}{}", v.id)); }
            }
            for m in spec.menus.iter().filter(|m| m.left) {
                let open = st.head_menu.as_ref().is_some_and(|h| h.0 == m.id);
                if let Some(r) = menu_button(ui, &m.label, open) {
                    st.head_menu = if open { None } else { Some((m.id.clone(), r)) };
                }
            }
        });
    }

    fn lsheet_search(ui: &mut egui::Ui, st: &mut LargeSheet, s: &Search, sw: f32) {
        let (fr, _) = ui.allocate_exact_size(vec2(sw, CONTROL_H), Sense::hover());
        let focused = ui.memory(|m| m.has_focus(search_id()));
        ui.painter().rect_filled(fr, CornerRadius::same(R_CONTROL), FIELD);
        ui.painter().rect_stroke(fr, CornerRadius::same(R_CONTROL),
                                 Stroke::new(1.0_f32, if focused { ACCENT } else { EDGE }), egui::StrokeKind::Inside);
        // The magnifier.
        let mc = pos2(fr.min.x + 14.0, fr.center().y - 1.0);
        ui.painter().circle_stroke(mc, 4.0, Stroke::new(1.2_f32, FAINT));
        ui.painter().line_segment([mc + vec2(3.0, 3.0), mc + vec2(6.0, 6.0)], Stroke::new(1.2_f32, FAINT));
        let text_r = Rect::from_min_max(pos2(fr.min.x + 24.0, fr.min.y), pos2(fr.max.x - 6.0, fr.max.y));
        // The placeholder whole or not at all: a narrow field says "Search"
        // (the full words stay in its tooltip), never "Search all pr".
        let room = text_r.width() - 8.0;
        let fits = |text: &str| ui.painter().layout_no_wrap(text.to_owned(), body(), FAINT).size().x <= room;
        let short = super::tr("Search");
        let placeholder = if fits(&s.placeholder) { s.placeholder.clone() } else if fits(&short) { short } else { String::new() };
        let edit = egui::TextEdit::singleline(&mut st.search).id(search_id()).frame(false).font(body())
            .hint_text(egui::RichText::new(&placeholder).color(FAINT)).margin(Margin::symmetric(4, 6))
            .desired_width(text_r.width() - 8.0);
        // A child placed in the field: `ui.put` would move a right-to-left
        // header's cursor back over the field, and the menu beside it was
        // drawn over the magnifier.
        let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(text_r).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let mut resp = inside.add_sized(text_r.size(), edit);
        if placeholder != s.placeholder && st.search.is_empty() {
            resp = resp.on_hover_text(&s.placeholder);
        }
        if st.focus_search {
            resp.request_focus();
            st.focus_search = false;
        }
        // The shortcut only where it does not print over the placeholder.
        let hint = ui.painter().layout_no_wrap(placeholder.clone(), body(), FAINT).size().x;
        let key = ui.painter().layout_no_wrap(s.key.clone(), meta(), FAINT).size().x;
        if !s.key.is_empty() && st.search.is_empty() && !focused && 28.0 + hint + 12.0 + key + 8.0 <= sw {
            ui.painter().text(pos2(fr.max.x - 8.0, fr.center().y), egui::Align2::RIGHT_CENTER, &s.key, meta(), FAINT);
        }
    }

    fn lsheet_footer(ui: &mut egui::Ui, f: &Footer, fr: Rect, out: &mut Vec<String>) {
        let inner = fr.shrink2(vec2(SPACE_M, SPACE_S));
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            for (i, l) in f.links.iter().enumerate() {
                if i > 0 { ui.add_space(SPACE_XS); }
                if kit::row_link(ui, &l.label).clicked() { out.push(format!("verb{SEP}{}", l.id)); }
            }
            if let Some(action) = &f.action {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if button(ui, action, None) { out.push(format!("verb{SEP}{}", action.id)); }
                    if !f.hint.is_empty() {
                        ui.add_space(SPACE_M);
                        ui.label(egui::RichText::new(&f.hint).font(meta()).color(FAINT));
                    }
                });
            } else if !f.hint.is_empty() {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new(&f.hint).font(meta()).color(FAINT));
                });
            }
        });
    }

    fn lsheet_side(ui: &mut egui::Ui, side: &[Item], side_r: Rect, st: &mut LargeSheet, out: &mut Vec<String>) {
        let inner = side_r.shrink2(vec2(SPACE_S, SPACE_M));
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)), |ui| {
            egui::ScrollArea::vertical().id_salt("lsheet_side").auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 1.0);
                let facets=side.first().is_some_and(|it|it.label=="Source" && it.kind=="caption");
                let mut hidden=false;
                for (i, it) in side.iter().enumerate() {
                    if it.kind == "caption" {
                        ui.add_space(if i == 0 { SPACE_XS } else { SPACE_M });
                        if facets {
                            hidden=st.collapsed_facets.contains(&it.label);
                            if kit::disclosure_toggle(ui, &it.label, !hidden) {
                                if hidden {st.collapsed_facets.remove(&it.label);} else {st.collapsed_facets.insert(it.label.clone());}
                            }
                        }else{ui.horizontal(|ui| { ui.add_space(SPACE_S); caption_plain(ui, &it.label); });}
                        ui.add_space(SPACE_XS);
                        continue;
                    }
                    if hidden && it.id!="s:online" {continue;}
                    let (r, resp) = list_row(ui, ROW_H, it.on && !it.kind.ends_with("facet"));
                    let mut x = r.min.x + 8.0 + it.depth as f32 * 14.0;
                    let chev = Rect::from_min_size(pos2(x - 2.0, r.min.y), vec2(14.0, r.height()));
                    if it.fold >= 0 {
                        ui.painter().text(chev.center(), egui::Align2::CENTER_CENTER, if it.fold == 1 { "▾" } else { "▸" }, meta(), FAINT);
                        x += 14.0;
                    }
                    if it.kind == "file" {
                        file_glyph(ui, pos2(x + 4.0, r.center().y), if it.dim { OFF } else { DIM });
                        x += 16.0;
                    } else if !it.hex.is_empty() {
                        let sw = Rect::from_center_size(pos2(x + 6.0, r.center().y), vec2(12.0, 12.0));
                        ui.painter().rect_filled(sw, CornerRadius::same(3), parse_hex(&it.hex).unwrap_or(SWATCH_FALLBACK));
                        x += 18.0;
                    }
                    if it.kind.ends_with("facet") {
                        ui.painter().text(pos2(x,r.center().y),egui::Align2::LEFT_CENTER,if it.kind=="partial-facet" {"⊟"} else if it.on {"☑"}else{"☐"},body(),if it.on {ACCENT}else{DIM});
                        x+=18.;
                    }
                    let count_w = if it.right.is_empty() { 0.0 } else { 30.0 };
                    let ink = if it.on { BRIGHT } else if it.dim { FAINT } else { INK };
                    let g = fit(ui, &it.label, if it.on { strong(TYPE_BODY) } else { body() }, ink, r.max.x - x - 8.0 - count_w, 1);
                    ui.painter().galley(pos2(x, r.center().y - g.size().y / 2.0), g, ink);
                    if !it.right.is_empty() {
                        ui.painter().text(pos2(r.max.x - 8.0, r.center().y), egui::Align2::RIGHT_CENTER, &it.right, meta(), FAINT);
                    }
                    if !it.dot.is_empty() { paint_dot(ui, pos2(r.max.x - 8.0 - count_w - 2.0, r.center().y), &it.dot); }
                    let resp = if it.tip.is_empty() { resp } else { resp.on_hover_text(&it.tip) };
                    if resp.clicked() && !it.id.is_empty() {
                        if it.id=="classes" {
                            st.class_search.clear();
                            st.head_menu=Some(("classes".into(),r));
                            continue;
                        }
                        let on_chev = it.fold >= 0 && resp.interact_pointer_pos().is_some_and(|p| p.x < chev.max.x + 2.0);
                        out.push(format!("{}{SEP}{}", if on_chev { "fold" } else { "side" }, it.id));
                    }
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec_json() -> String {
        r#"{"id":"t","title":"Test","search":{"placeholder":"Search"},
            "side":[{"id":"a","label":"A","on":true},{"kind":"caption","label":"More"},{"id":"b","label":"B"}],
            "content":{"blocks":[{"kind":"tiles","items":[{"id":"x","label":"X"},{"id":"y","label":"Y"},{"id":"z","label":"Z"}]},
                                 {"kind":"fields","fields":[["f1","check","Snap","",1,0,1,[],0,""]]}]},
            "detail":{"blocks":[{"kind":"kv","rows":[["Base","Image",""]]}]},
            "focus":"y"}"#.to_owned()
    }

    fn laid_out(s: &mut LargeSheet) {
        s.grids = vec![(0, ItemGrid { origin: Pos2::ZERO, columns: 3, stride: vec2(110., 140.), size: vec2(96.,130.) })];
    }

    #[test]
    fn preferences_shrinks_below_its_tallest_page() {
        let screen = Rect::from_min_size(pos2(0., 0.), vec2(1280., 480.));
        let available = Rect::from_min_max(pos2(0., TOP_H), screen.max);
        let sheet = sheet_bounds(available, 1100., 1.);
        assert!(screen.contains_rect(sheet));
        assert!(sheet.height() <= 400.);
    }

    #[test]
    fn preferences_scrolls_while_its_actions_fit_a_short_screen() {
        let screen = Rect::from_min_size(pos2(0., 0.), vec2(1280., 480.));
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let available = Rect::from_min_max(pos2(0., TOP_H), screen.max);
                let sheet = sheet_bounds(available, 1100., 1.);
                let frame = sheet_frame(ui, sheet, 216., 0., true);
                let footer = frame.footer.unwrap();
                assert!(sheet.contains_rect(footer) && sheet.contains_rect(frame.header));
                assert!(frame.content.bottom() <= footer.top());
                ui.scope_builder(egui::UiBuilder::new().max_rect(frame.content), |ui| {
                    let scroll = content_scroll("settings").show(ui, |ui| {
                        ui.allocate_space(vec2(200., 1400.));
                    });
                    assert!(scroll.content_size.y > scroll.inner_rect.height());
                    assert!(frame.content.contains_rect(scroll.inner_rect));
                });
            });
        });
    }

    #[test]
    fn preferences_stops_growing_at_its_natural_size() {
        let screen = Rect::from_min_size(pos2(0., 0.), vec2(4000., 3000.));
        let available = Rect::from_min_max(pos2(0., TOP_H), screen.max);
        let sheet = sheet_bounds(available, 1100., 1.);
        assert_eq!(sheet.size(), vec2(1100., 760.));
    }

    #[test]
    fn a_spec_parses_with_defaults_and_opening_takes_its_focus() {
        let spec: Spec = serde_json::from_str(&spec_json()).unwrap();
        assert!(spec.closable, "closable unless told");
        assert_eq!(spec.side[0].fold, -1);
        assert_eq!(spec.content.blocks[1].fields[0].1, "check");
        let mut s = LargeSheet::default();
        assert!(s.set(Some(spec.clone())), "the first spec opens it");
        assert_eq!(s.focused.as_deref(), Some("y"));
        assert_eq!(s.forms.len(), 1, "one form per fields block");
        s.focused = Some("z".into());
        assert!(!s.set(Some(spec.clone())), "the same sheet again only updates");
        assert_eq!(s.focused.as_deref(), Some("z"), "an update keeps the user's focus");
        let mut forced = spec;
        forced.force_focus = true;
        s.set(Some(forced));
        assert_eq!(s.focused.as_deref(), Some("y"), "unless Python forces it");
        s.set(None);
        assert!(!s.open);
        assert!(s.spec.is_some(), "kept while it animates out");
    }

    #[test]
    fn closed_sheet_state_is_empty_before_its_exit_animation_finishes() {
        let Some(mut ui) = super::super::test_chrome() else { return };
        ui.set_large_sheet(&spec_json()).unwrap();
        assert_eq!(ui.large_sheet_state().0, "t");
        ui.set_large_sheet("").unwrap();
        assert!(ui.lsheet.spec.is_some());
        assert!(!ui.large_sheet_shown());
        assert_eq!(ui.large_sheet_state(), Default::default());
    }

    /// A toast (a refusal) posted while a large sheet is open is drawn over
    /// it, also after a click raised the sheet: never hidden behind it.
    #[test]
    fn toasts_draw_above_an_open_sheet() {
        let Some(mut ui) = super::super::test_chrome() else { return };
        ui.ctx = crate::ui::test_context();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1280., 800.));
        ui.screen = screen;
        ui.set_large_sheet(&spec_json()).unwrap();
        ui.history.push(("1".into(), "Nothing to place here".into(), "".into(), "warning".into(), "".into(), 1.));
        let ctx = ui.ctx.clone();
        let mut frame = |ui: &mut super::super::Ui, events: Vec<egui::Event>| {
            let raw = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
            let _ = ctx.run(raw, |c| {
                ui.large_sheet(c, screen);
                ui.notices(c, screen);
            });
        };
        for _ in 0..30 { frame(&mut ui, vec![]); }
        let sheet = ui.lsheet.rect.expect("the sheet is laid out");
        // A click on the sheet raises its area to the top of its order.
        let at = sheet.center();
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(&mut ui, vec![egui::Event::PointerMoved(at), press(true)]);
        frame(&mut ui, vec![press(false)]);
        frame(&mut ui, vec![]);
        let toast = ui.ctx.memory(|m| m.area_rect(egui::Id::new("notices"))).expect("the toast is shown");
        assert!(sheet.intersects(toast), "the toast sits over the sheet: {toast:?} {sheet:?}");
        let top = ui.ctx.layer_id_at(toast.center()).expect("a layer under the toast");
        assert_eq!(top.id, egui::Id::new("notices"), "the toast is the topmost layer, not {top:?}");
    }

    #[test]
    fn escape_dismisses_the_innermost_thing_then_closes() {
        let mut s = LargeSheet::default();
        s.set(Some(serde_json::from_str(&spec_json()).unwrap()));
        s.menu = Some(("x".into(), vec![("a".into(), "A".into())], Pos2::ZERO));
        assert_eq!(s.escape(false, false), (true, None));
        assert!(s.menu.is_none());
        assert_eq!(s.escape(true, false), (true, Some(String::new())), "a field being typed in stops first");
        s.search = "oak".into();
        assert_eq!(s.escape(false, false), (true, None));
        assert!(s.search.is_empty(), "then the search text goes");
        assert_eq!(s.escape(false, false), (true, Some("lsheet:t\u{1f}close".into())));
        s.spec.as_mut().unwrap().closable = false;
        assert_eq!(s.escape(false, false), (true, None), "a sheet with nothing behind it stays");
    }

    #[test]
    fn arrows_walk_the_items_and_tab_walks_the_side() {
        let mut s = LargeSheet::default();
        s.set(Some(serde_json::from_str(&spec_json()).unwrap()));
        laid_out(&mut s);
        assert!(s.step("ArrowRight"));
        assert_eq!(s.focused.as_deref(), Some("z"));
        assert!(!s.step("ArrowRight"), "the end of the row");
        s.step("ArrowLeft");
        s.step("ArrowLeft");
        assert_eq!(s.focused.as_deref(), Some("x"));
        assert_eq!(s.next_side(false).as_deref(), Some("b"), "headings are skipped");
        assert_eq!(s.next_side(true).as_deref(), Some("b"));
    }

    #[test]
    fn typing_goes_to_the_search_and_a_preset_search_is_taken_on_open() {
        let mut s = LargeSheet::default();
        let mut spec: Spec = serde_json::from_str(&spec_json()).unwrap();
        spec.search.as_mut().unwrap().text = "beech".into();
        s.set(Some(spec.clone()));
        assert_eq!(s.search, "beech");
        assert!(s.type_text("y"));
        assert_eq!(s.search, "beechy");
        spec.search.as_mut().unwrap().text = "b".into();
        s.set(Some(spec.clone()));
        assert_eq!(s.search, "beechy", "Python's echo never undoes typing");
        assert!(s.type_text(" "));
        assert_eq!(s.search, "beechy ");
        s.search.clear();
        assert!(s.type_text(" "));
        assert!(s.search.is_empty(), "a leading space is not a search");
    }

    fn fonts(ctx: &egui::Context) {
        let mut fonts = egui::FontDefinitions::default();
        let base = fonts.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default();
        for name in ["medium", "semibold"] {
            fonts.families.insert(egui::FontFamily::Name(name.into()), base.clone());
        }
        ctx.set_fonts(fonts);
    }

    #[test]
    fn deep_scroll_bounds_layout_and_arrows_reach_unbuilt_items() {
        for (kind, columns) in [("tiles", 4), ("rows", 1)] {
            let items = (0..3000).map(|i| Item { id: format!("part-{i}"), ..Default::default() }).collect();
            let block = Block { kind: kind.into(), items, ..Default::default() };
            let mut state = LargeSheet::default();
            let content = Pane { blocks: vec![block], ..Default::default() };
            state.set(Some(Spec { content, focus: Some("part-2000".into()), ..Default::default() }));
            let grid = ItemGrid { origin: pos2(0., -20_000.), columns, stride: vec2(100.,40.), size: vec2(96.,38.) };
            let clip = Rect::from_min_size(Pos2::ZERO, vec2(400.,200.));
            assert_eq!(grid.visible(clip, 3000), 500*columns..506*columns);
            state.grids.push((0, grid));
            assert!(state.step("ArrowDown"));
            assert_eq!(state.focused, Some(format!("part-{}", 2000+columns)));
            assert!(state.scroll_to);
        }
    }

    #[test]
    fn component_pictures_are_requested_only_inside_the_clip() {
        let ctx = egui::Context::default();
        fonts(&ctx);
        let items: Vec<_> = (0..120).map(|i| serde_json::json!({
            "id":format!("cm:{i}"), "icon":format!("component:1:0:{i}"), "label":format!("Part {i}")
        })).collect();
        let block: Block = serde_json::from_value(serde_json::json!({"kind":"tiles","items":items})).unwrap();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(400., 250.));
        let mut state = LargeSheet::default();
        let icons = HashMap::new();
        let requests = |offset:f32, state:&mut LargeSheet| {
            let mut out=Vec::new();
            let _ = ctx.run(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let area = Rect::from_min_size(pos2(0.,offset),vec2(400.,8000.));
                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(area), |ui| {
                        ui.set_clip_rect(screen);
                        Draw { st: state, icons: &icons, out:&mut out, focusable:true, pane:"c", rects:vec![] }.tiles(ui,&block,0);
                    });
                });
            });
            out
        };
        assert!(requests(400., &mut state).is_empty());
        let first=requests(0., &mut state);
        assert!(first[0].contains("component:1:0:0") && !first[0].contains("component:1:0:119"));
        let later=requests(-1200., &mut state);
        assert_ne!(later,first);
        assert!(!later.is_empty() && !later[0].contains("component:1:0:0"));
    }

    #[test]
    fn library_row_and_menu_dispatch_distinct_actions() {
        let ctx = egui::Context::default();
        fonts(&ctx);
        let mut state = LargeSheet::default();
        let item = Item {
            id: "oak".into(), kind: "library".into(), label: "Oak".into(),
            menu: vec![("apply".into(), "Use".into()), ("edit".into(), "Edit".into())],
            ..Default::default()
        };
        let block = Block { items: vec![item].into(), ..Default::default() };
        let icons = HashMap::new();
        let mut out = vec![];
        let mut bounds = Rect::NOTHING;
        let mut frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(320.,240.))),
                events, ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let mut d = Draw { st: &mut state, icons: &icons, out: &mut out, focusable: true, pane: "c", rects: vec![] };
                    d.rows(ui,&block,0);
                    bounds = d.rects[0].1;
                });
            });
            (bounds, state.menu.take().map(|m|m.0), std::mem::take(&mut out))
        };
        let (r,_,_) = frame(vec![]);
        let mut click = |at, button| {
            let event = |pressed| egui::Event::PointerButton { pos:at, button, pressed, modifiers: Default::default() };
            frame(vec![egui::Event::PointerMoved(at),event(true)]);
            frame(vec![event(false)])
        };
        let (_,menu,actions) = click(r.center(),egui::PointerButton::Primary);
        assert!(menu.is_none());
        assert_eq!(actions, [format!("open{SEP}oak")]);
        for (at,button) in [(r.right_top()+vec2(-BUTTON_H/2.,BUTTON_H/2.),egui::PointerButton::Primary),(r.center(),egui::PointerButton::Secondary)] {
            let (_,menu,actions) = click(at,button);
            assert_eq!(menu.as_deref(), Some("oak"));
            assert!(!actions.iter().any(|a| a.starts_with("open")));
        }
    }

    /// The Library's header at a sheet width: the texts it paints and the
    /// search field's text box.
    fn library_header(width: f32, on: usize, verb: &str, menus: &[&str], placeholder: &str) -> (Vec<(String, Rect)>, Rect) {
        let ctx = super::super::test_context();
        let names = ["Materials", "Components", "Families", "Profiles", "Presets", "Styles", "View templates", "Title blocks"];
        let tabs: Vec<_> = names.iter().enumerate().map(|(i, n)| serde_json::json!({"id": n, "label": n, "on": i == on})).collect();
        let menus: Vec<_> = menus.iter().map(|m| serde_json::json!({"id": m, "label": m})).collect();
        let spec: Spec = serde_json::from_value(serde_json::json!({"id": "library", "title": "Library", "tabs": tabs,
            "verbs": [{"id": "import", "label": verb}], "menus": menus,
            "search": {"placeholder": placeholder, "key": "⌘F"}})).unwrap();
        let mut st = LargeSheet::default();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(width + 40.0, 200.0));
        let head = Rect::from_min_size(pos2(20.0, 20.0), vec2(width, 56.0));
        let mut out = Vec::new();
        let mut texts = Vec::new();
        let mut field = Rect::NOTHING;
        for _ in 0..2 {
            let frame = ctx.run(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| Ui::lsheet_header(ui, &spec, &mut st, head, &mut out));
            });
            field = ctx.read_response(search_id()).map_or(Rect::NOTHING, |r| r.rect);
            LAST_COMPACT.with(|c| c.set(st.compact));
            texts = frame.shapes.into_iter().filter_map(|s| match s.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_owned(), Rect::from_min_size(t.pos, t.galley.size()))),
                _ => None,
            }).collect();
        }
        (texts, field)
    }

    /// How many of the Library's eight tabs show before More in a window
    /// `window` wide, on the tab `on` with its verb and menus.
    fn library_tabs_shown(window: f32, on: usize, verb: &str, menus: &[&str]) -> (usize, u8) {
        let available = Rect::from_min_max(pos2(0., TOP_H), pos2(window, 800.));
        let width = sheet_bounds(available, 1240., 1.).width();
        let (texts, _) = library_header(width, on, verb, menus, "Search all materials");
        let names = ["Materials", "Components", "Families", "Profiles", "Presets", "Styles", "View templates", "Title blocks"];
        let shown = names.iter().filter(|n| texts.iter().any(|(t, _)| t == *n)).count();
        LAST_COMPACT.with(|c| (shown, c.get()))
    }
    thread_local! { static LAST_COMPACT: std::cell::Cell<u8> = const { std::cell::Cell::new(0) }; }

    #[test]
    fn a_narrow_library_header_compacts_before_its_tabs_fold() {
        // At 1000 pt wide only three tabs showed before More on Materials
        // (fix/presets-1129): the menus, the search and the verb now give
        // way first. Measured: tabs shown of nine per tab.
        let tabs: [(usize, &str, &[&str]); 5] = [
            (0, "Import collection…", &["Sort: Name", "Show: Every base"]),
            (1, "Import collection…", &["Sort: Name", "Group: None"]),
            (3, "Import pack…", &["Sort: Name"]),
            (4, "Import pack…", &["Sort: Name"]),
            (7, "Save title block…", &["Sort: Name"]),
        ];
        let mut report = Vec::new();
        for window in [1000.0_f32, 1280.0] {
            for (on, verb, menus) in tabs {
                let (shown, level) = library_tabs_shown(window, on, verb, menus);
                report.push(format!("{window}: tab {on} shows {shown}/8 (compact {level})"));
                let least = if window >= 1280.0 { 8 } else { 7 };
                assert!(shown >= least, "{window} pt, tab {on}: {shown} of 8 tabs before More");
            }
        }
        eprintln!("{}", report.join("\n"));
    }

    #[test]
    fn a_compact_verb_keeps_its_first_word() {
        assert_eq!(short_verb("Import pack…"), "Import…");
        assert_eq!(short_verb("Save title block…"), "Save…");
        assert_eq!(short_verb("Import"), "Import");
    }

    #[test]
    fn the_library_search_keeps_clear_of_its_menus_and_never_cuts_its_placeholder() {
        // At 1280 wide the Profiles tab printed "Search all pr" against the
        // Sort menu's chevron (fix batch 2026-11-28).
        for width in [1060.0, 1150.0, 1300.0, 1500.0] {
            let placeholder = "Search all profiles and sizes";
            let (texts, field) = library_header(width, 3, "Import pack…", &["Sort: Name"], placeholder);
            assert!(field.is_positive(), "the field at {width}");
            let chevrons: Vec<_> = texts.iter().filter(|(t, _)| t == "▾").collect();
            assert!(!chevrons.is_empty());
            for (_, r) in &chevrons {
                // The field's frame starts 24 pt before its text box.
                assert!(r.max.x + SPACE_XS <= field.min.x - 24.0, "chevron {r:?} on the field {field:?} at {width}");
            }
            let shown: Vec<_> = texts.iter().filter(|(t, _)| t.starts_with("Search")).map(|(t, _)| t.as_str()).collect();
            assert!(shown == [placeholder] || shown == ["Search"] || shown.is_empty(), "{shown:?} at {width}");
        }
    }

    #[test]
    fn the_library_title_does_not_come_and_go_between_tabs() {
        // Switching tab showed or hid "Library" and every tab moved under
        // the pointer (fix batch 2026-11-28, hands-on).
        for width in (900..=1700).step_by(20).map(|w| w as f32) {
            let tabs_at = |on, verb, menus: &[&str]| {
                let (texts, _) = library_header(width, on, verb, menus, "Search");
                let title = texts.iter().any(|(t, _)| t == "Library");
                let at = texts.iter().find(|(t, _)| t == "Materials").map(|(_, r)| r.min.x);
                (title, at)
            };
            let materials = tabs_at(0, "Import collection…", &["Sort: Name", "Show: Every base"]);
            let profiles = tabs_at(3, "Import pack…", &["Sort: Name"]);
            let blocks = tabs_at(8, "Save title block…", &["Sort: Name"]);
            assert_eq!(materials.0, profiles.0, "title at {width}");
            assert_eq!(materials.0, blocks.0, "title at {width}");
            // The room between tabs may close up by a few points; the
            // title's ~100 pt never comes and goes.
            let (a, b) = (materials.1.unwrap(), profiles.1.unwrap());
            assert!((a - b).abs() <= 8.0, "the tabs moved from {a} to {b} at {width}");
        }
    }

    #[test]
    fn it_lays_out_at_1280_by_800_and_reports_clicks() {
        // The Ui needs a device; draw the sheet with a bare context instead.
        let ctx = egui::Context::default();
        fonts(&ctx);
        let mut s = LargeSheet::default();
        s.set(Some(serde_json::from_str(&spec_json()).unwrap()));
        let icons = HashMap::new();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0));
        let mut out = Vec::new();
        for _ in 0..2 {
            let spec = s.spec.clone().unwrap();
            let _ = ctx.run(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let mut d = Draw { st: &mut s, icons: &icons, out: &mut out, focusable: true, pane: "c", rects: Vec::new() };
                    d.blocks(ui, &spec.content.blocks);
                    let rects = std::mem::take(&mut d.rects);
                    s.focus_rects = rects;
                });
            });
        }
        assert_eq!(s.focus_rects.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["x", "y", "z"]);
        assert!(out.is_empty(), "laying out reports nothing: {out:?}");
        let x = s.focus_rects[0].1.center();
        for pressed in [true, false] {
            let ev = egui::Event::PointerButton { pos: x, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            let spec = s.spec.clone().unwrap();
            let _ = ctx.run(egui::RawInput { screen_rect: Some(screen), events: vec![egui::Event::PointerMoved(x), ev], ..Default::default() }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let mut d = Draw { st: &mut s, icons: &icons, out: &mut out, focusable: true, pane: "c", rects: Vec::new() };
                    d.blocks(ui, &spec.content.blocks);
                });
            });
        }
        assert_eq!(out, vec!["focus\u{1f}x".to_owned()]);
        assert_eq!(s.focused.as_deref(), Some("x"));
    }
}
