// SPDX-License-Identifier: GPL-3.0-or-later
//! A schedule on a sheet (docs/documentation.md §4.4, slice K2).
//!
//! A `TablaItem` (sheet list `schedules`) shows a schedule of the model's
//! Library (`schedule`: the model's item id) or a fixed table (`rows`,
//! header first). A schedule longer than its frame continues in other
//! frames: the frames of one placed schedule share a `chain` and are
//! numbered by `part`; each shows the rows the earlier parts leave, the
//! title on the first, the header on each, the totals where the rows end.
//!
//! The table is made from the model here, on the model thread (no
//! geometry unless a column asks for quantities), and kept per chain. A
//! window calls `sync` every frame (sheet_redraw `tick`): a feed step that
//! touches what a table lists makes it stale, and it is made again 300 ms
//! after the last such step, as views redraw (§3.2). A sheet whose last
//! revision is issued shows the parts as that issue kept them (its receipt
//! holds each part's slice, `schedule:<uid>`) until the next revision
//! starts; what the current model would show is still known, so the sheet
//! says when it changed.
//!
//! What a part draws is a display list (`schedule_ops`, text and rules
//! through `paint::Painter`), so the page, PDF, SVG and DXF draw it alike.
use super::metrics::text_width_mm;
use super::model::{read_fields, Fields};
use super::paint::{align, Cap, Painter, Pen, Rgba};
use crate::doc::value::Value as DV;
use crate::doc::Key;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

type Obj<'p> = Bound<'p, PyAny>;

pub const CLASS: &str = "TablaItem";
pub const LIST: &str = "schedules";
/// A change touching a table makes it again this long after the last one
/// (a Move drag never rebuilds it at every step), as views settle.
const SETTLE: Duration = Duration::from_millis(300);
/// A window that synced this recently keeps the tables current: a page
/// read between its syncs never makes one on its own.
const MANAGED: Duration = Duration::from_secs(2);

// ---- The table as a sheet shows it -----------------------------------------------------------

/// One line of a table under its header.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    /// A group's label, across every column.
    Group(String),
    /// An element (or a type): its cells and its element key (empty for a
    /// fixed table's rows).
    Row { cells: Vec<String>, key: String },
    /// A group's totals.
    Sub(Vec<String>),
    /// The table's totals.
    Total(Vec<String>),
    /// How many it lists, across every column.
    Count(String),
}

impl Line {
    fn cells(&self) -> Option<&[String]> {
        match self {
            Line::Row { cells, .. } | Line::Sub(cells) | Line::Total(cells) => Some(cells),
            _ => None,
        }
    }
    fn bold(&self) -> bool {
        matches!(self, Line::Group(_) | Line::Sub(_) | Line::Total(_))
    }
    fn to_json(&self) -> Value {
        match self {
            Line::Group(t) => json!({"group": t}),
            Line::Row { cells, key } => json!({"row": cells, "key": key}),
            Line::Sub(c) => json!({"sub": c}),
            Line::Total(c) => json!({"total": c}),
            Line::Count(t) => json!({"count": t}),
        }
    }
    fn from_json(v: &Value) -> Option<Line> {
        let texts = |v: &Value| -> Option<Vec<String>> { Some(v.as_array()?.iter().map(|c| c.as_str().unwrap_or("").to_owned()).collect()) };
        if let Some(t) = v["group"].as_str() {
            return Some(Line::Group(t.to_owned()));
        }
        if let Some(t) = v["count"].as_str() {
            return Some(Line::Count(t.to_owned()));
        }
        if v["row"].is_array() {
            return Some(Line::Row { cells: texts(&v["row"])?, key: v["key"].as_str().unwrap_or("").to_owned() });
        }
        if v["sub"].is_array() {
            return Some(Line::Sub(texts(&v["sub"])?));
        }
        texts(&v["total"]).map(Line::Total)
    }
}

/// A whole table, made from the model (or a fixed table).
#[derive(Clone, Debug, Default)]
pub struct Data {
    pub name: String,
    /// Column titles, a unit after its title.
    pub heads: Vec<String>,
    pub keys: Vec<String>,
    /// Columns of numbers (set right).
    pub numeric: Vec<bool>,
    pub lines: Vec<Line>,
    /// Each column's widest text at 1 mm text height, over every line.
    pub natural: Vec<f64>,
    /// Why there is no table (the schedule is gone, does not read).
    pub problem: Option<String>,
    /// What a feed step must touch to change it.
    pub uids: HashSet<String>,
    pub tags_read: bool,
    /// Rows listed (elements, or types with their copies).
    pub rows: usize,
    /// The schedule's options as read (linked files listed, Source column
    /// shown); None for a fixed table.
    pub scope: Option<(bool, bool)>,
}

fn texts(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().map(|c| c.as_str().map(str::to_owned).unwrap_or_else(|| crate::schedules::rows::text_of(c))).collect()
}

fn is_number(t: &str) -> bool {
    let t = t.trim();
    !t.is_empty() && t.replace(',', ".").parse::<f64>().is_ok()
}

impl Data {
    pub fn problem(name: &str, why: impl Into<String>) -> Data {
        Data { name: name.to_owned(), problem: Some(why.into()), ..Data::default() }
    }

    /// From `schedule_rows`'s table (schedules/rows.rs `Table::to_json`).
    pub fn from_table(t: &Value) -> Data {
        let cols = t["columns"].as_array().cloned().unwrap_or_default();
        let heads: Vec<String> = cols
            .iter()
            .map(|c| {
                let title = c["title"].as_str().unwrap_or("").to_owned();
                match c["unit"].as_str().filter(|u| !u.is_empty()) {
                    Some(u) => format!("{title} ({u})"),
                    None => title,
                }
            })
            .collect();
        let keys: Vec<String> = cols.iter().map(|c| c["key"].as_str().unwrap_or("").to_owned()).collect();
        let n = heads.len();
        let groups = t["groups"].as_array().cloned().unwrap_or_default();
        let grouped = groups.iter().any(|g| !g["label"].as_str().unwrap_or("").is_empty());
        let totals_on = t["footer"]["totals"] != false;
        let mut lines = Vec::new();
        let mut rows = 0;
        for g in &groups {
            if grouped {
                lines.push(Line::Group(g["label"].as_str().unwrap_or("").to_owned()));
            }
            for r in g["rows"].as_array().into_iter().flatten() {
                let cells: Vec<String> = r["cells"].as_array().into_iter().flatten().map(|c| c["text"].as_str().unwrap_or("").to_owned()).collect();
                lines.push(Line::Row { cells, key: r["elements"][0].as_str().unwrap_or("").to_owned() });
                rows += 1;
            }
            let sub = texts(&g["totals"]);
            if grouped && totals_on && sub.iter().any(|s| !s.is_empty()) {
                lines.push(Line::Sub(sub));
            }
        }
        let totals = texts(&t["totals"]);
        let counted = cols.iter().any(|c| c["total"] == "count");
        if totals_on && totals.iter().any(|s| !s.is_empty()) {
            let mut totals = totals;
            if totals.first().is_some_and(String::is_empty) {
                totals[0] = "Total".into();
            }
            lines.push(Line::Total(totals));
        }
        if t["footer"]["count"] != false && !(counted && totals_on) {
            let count = t["count"].as_u64().unwrap_or(0) as usize;
            let text = if t["per_type"] == true {
                format!("{}, {}", built_types::words::count(count, "copy", "copies"), built_types::words::counted(rows, "type"))
            } else {
                built_types::words::counted(count, "element")
            };
            lines.push(Line::Count(text));
        }
        let mut numeric = vec![false; n];
        for (i, c) in cols.iter().enumerate() {
            let unit = !c["unit"].as_str().unwrap_or("").is_empty();
            let mut cells = lines.iter().filter_map(|l| match l {
                Line::Row { cells, .. } => cells.get(i),
                _ => None,
            });
            let mut any = false;
            let all = cells.all(|t| {
                any |= !t.is_empty();
                t.is_empty() || is_number(t) || t == "varies"
            });
            numeric[i] = (unit || all) && any;
        }
        let mut d = Data {
            name: t["name"].as_str().unwrap_or("").to_owned(),
            heads,
            keys,
            numeric,
            lines,
            natural: Vec::new(),
            problem: None,
            uids: t["uids"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect(),
            tags_read: t["tags_read"] == true,
            rows,
            scope: None,
        };
        d.measure();
        d
    }

    /// A fixed table: its first row the header.
    pub fn fixed(name: &str, rows: &[Vec<String>]) -> Data {
        let Some((head, body)) = rows.split_first() else {
            return Data::problem(name, "This table has no rows");
        };
        let n = head.len();
        let lines: Vec<Line> = body
            .iter()
            .map(|r| Line::Row { cells: (0..n).map(|i| r.get(i).cloned().unwrap_or_default()).collect(), key: String::new() })
            .collect();
        let numeric = (0..n)
            .map(|i| {
                let cells: Vec<&String> = body.iter().filter_map(|r| r.get(i)).filter(|t| !t.is_empty()).collect();
                !cells.is_empty() && cells.iter().all(|t| is_number(t))
            })
            .collect();
        let mut d = Data { name: name.to_owned(), heads: head.clone(), keys: (0..n).map(|i| i.to_string()).collect(), numeric, rows: lines.len(), lines, ..Data::default() };
        d.measure();
        d
    }

    fn measure(&mut self) {
        let mut w: Vec<f64> = self.heads.iter().map(|h| text_width_mm(h, 1.0, true)).collect();
        for l in &self.lines {
            if let Some(cells) = l.cells() {
                for (i, t) in cells.iter().enumerate().take(w.len()) {
                    w[i] = w[i].max(text_width_mm(t, 1.0, l.bold()));
                }
            }
        }
        self.natural = w;
    }
}

/// What one part (one frame) of a placed schedule shows.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Slice {
    /// Its title line; empty: none.
    pub title: String,
    pub heads: Vec<String>,
    pub keys: Vec<String>,
    pub numeric: Vec<bool>,
    pub natural: Vec<f64>,
    pub lines: Vec<Line>,
    /// Lines no part shows (on the last part only).
    pub more: usize,
    pub problem: Option<String>,
}

impl Slice {
    pub fn to_json(&self) -> Value {
        json!({"title": self.title, "heads": self.heads, "keys": self.keys, "numeric": self.numeric,
               "natural": self.natural, "lines": self.lines.iter().map(Line::to_json).collect::<Vec<_>>(),
               "more": self.more, "problem": self.problem})
    }
    pub fn from_json(v: &Value) -> Slice {
        let strs = |k: &str| -> Vec<String> { v[k].as_array().into_iter().flatten().map(|c| c.as_str().unwrap_or("").to_owned()).collect() };
        Slice {
            title: v["title"].as_str().unwrap_or("").to_owned(),
            heads: strs("heads"),
            keys: strs("keys"),
            numeric: v["numeric"].as_array().into_iter().flatten().map(|b| b.as_bool().unwrap_or(false)).collect(),
            natural: v["natural"].as_array().into_iter().flatten().map(|b| b.as_f64().unwrap_or(0.0)).collect(),
            lines: v["lines"].as_array().into_iter().flatten().filter_map(Line::from_json).collect(),
            more: v["more"].as_u64().unwrap_or(0) as usize,
            problem: v["problem"].as_str().map(str::to_owned),
        }
    }
    /// What it prints, hashed (a sheet's content stamp reads it).
    pub fn hash(&self) -> String {
        let mut h = Sha256::new();
        let mut v = self.to_json();
        // Widths come from texts already hashed; `more` is chrome, not ink.
        v["natural"] = Value::Null;
        v["more"] = Value::Null;
        h.update(v.to_string().as_bytes());
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }
}

// ---- Look and layout --------------------------------------------------------------------------

/// How a part draws, from its fields.
#[derive(Clone, Debug)]
pub struct Look {
    pub w: f64,
    pub h: f64,
    pub size: f64,
    pub line: f64,
    pub border: f64,
    pub ink: Rgba,
    pub text: Rgba,
    pub title: bool,
    /// Column widths set by hand (0: from the texts).
    pub hand: Vec<f64>,
}

impl Look {
    pub fn of(f: &Fields) -> Look {
        let ink = Rgba::parse(&f.text("color", "#1e242c"));
        let text = f.text("text_color", "");
        Look {
            w: f.num("w_mm", 180.0).max(5.0),
            h: f.num("h_mm", 120.0).max(5.0),
            size: f.num("size_mm", 2.0).clamp(0.8, 12.0),
            line: f.num("line_mm", 0.18).max(0.0),
            border: f.num("border_mm", 0.35).max(0.0),
            ink,
            text: if text.is_empty() { ink } else { Rgba::parse(&text) },
            title: f.flag("show_title", true),
            hand: f
                .list("col_widths")
                .iter()
                .map(|v| match v {
                    DV::Float(x) => *x,
                    DV::Int(i) => *i as f64,
                    _ => 0.0,
                })
                .collect(),
        }
    }
    pub fn row_h(&self) -> f64 {
        self.size * 2.0
    }
    pub fn head_h(&self) -> f64 {
        self.size * 2.4
    }
    pub fn title_h(&self, title: &str) -> f64 {
        if self.title && !title.is_empty() { self.size * 2.8 } else { 0.0 }
    }
    fn pad(&self) -> f64 {
        self.size * 0.6
    }
    /// Lines a part of this look holds under its title and header.
    /// (Every part is titled: the first by the schedule's name, the
    /// others "… (continued)"; `_first` says which, for when they differ.)
    pub fn capacity(&self, _first: bool) -> usize {
        let title = if self.title { self.size * 2.8 } else { 0.0 };
        (((self.h - title - self.head_h()) / self.row_h()) + 1e-6).floor().max(1.0) as usize
    }
    /// The height a part needs for `lines` lines.
    pub fn height_for(&self, _first: bool, lines: usize) -> f64 {
        let title = if self.title { self.size * 2.8 } else { 0.0 };
        title + self.head_h() + lines as f64 * self.row_h()
    }
    /// Each column's width: its widest text, then all scaled to the
    /// frame's width (a width set by hand stays).
    pub fn widths(&self, natural: &[f64]) -> Vec<f64> {
        let n = natural.len();
        if n == 0 {
            return Vec::new();
        }
        let hand = |i: usize| self.hand.get(i).copied().filter(|w| *w > 0.0);
        let auto: Vec<f64> = natural.iter().map(|w| w * self.size + 2.0 * self.pad()).collect();
        let fixed: f64 = (0..n).filter_map(hand).sum();
        let free: f64 = (0..n).filter(|i| hand(*i).is_none()).map(|i| auto[i]).sum();
        let k = if free > 0.0 { ((self.w - fixed).max(0.0)) / free } else { 1.0 };
        (0..n).map(|i| hand(i).unwrap_or(auto[i] * k)).collect()
    }
}

/// Where a part's lines sit (item-local mm): column edges, the header,
/// and each line's top and bottom.
#[derive(Clone, Debug)]
pub struct Geometry {
    pub xs: Vec<f64>,
    pub top: f64,
    pub head: (f64, f64),
    pub rows: Vec<(f64, f64)>,
}

pub fn geometry(look: &Look, s: &Slice) -> Geometry {
    let widths = look.widths(&s.natural);
    let mut xs = vec![0.0];
    for w in &widths {
        xs.push(xs.last().unwrap() + w);
    }
    let top = look.title_h(&s.title);
    let head = (top, top + look.head_h());
    let rows = (0..s.lines.len()).map(|i| (head.1 + i as f64 * look.row_h(), head.1 + (i + 1) as f64 * look.row_h())).collect();
    Geometry { xs, top, head, rows }
}

/// The cell under item-local (x, y): its element key and column key. A
/// group, count or totals line, a fixed table's row and the header have none.
pub fn cell_at(look: &Look, s: &Slice, x: f64, y: f64) -> Option<(String, String)> {
    let g = geometry(look, s);
    let i = g.rows.iter().position(|(a, b)| y >= *a && y < *b)?;
    let Line::Row { key, .. } = &s.lines[i] else { return None };
    if key.is_empty() {
        return None;
    }
    let c = g.xs.windows(2).position(|w| x >= w[0] && x < w[1])?;
    Some((key.clone(), s.keys.get(c)?.clone()))
}

/// The text cut to fit `width` (an ellipsis says it was cut).
fn fit(text: &str, width: f64, size: f64, bold: bool) -> String {
    if width <= 0.0 {
        return String::new();
    }
    if text_width_mm(text, size, bold) <= width {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut n = chars.len();
    while n > 0 {
        n -= 1;
        let t: String = chars[..n].iter().collect::<String>() + "…";
        if text_width_mm(&t, size, bold) <= width {
            return t;
        }
    }
    String::new()
}

/// A part's display list (item-local paper mm): its title, its header
/// ruled heavier, its lines, totals under a heavier rule.
pub fn schedule_ops(p: &mut Painter, look: &Look, s: &Slice) {
    let g = geometry(look, s);
    let size = look.size;
    let pad = look.pad();
    let right = *g.xs.last().unwrap_or(&0.0);
    if look.title_h(&s.title) > 0.0 {
        let t = fit(&s.title, look.w, size * 1.3, true);
        p.text_mm([0.0, 0.0, look.w, g.top - size * 0.4], &t, size * 1.3, true, align::LEFT | align::BOTTOM, look.text);
    }
    if s.heads.is_empty() {
        return;
    }
    let bottom = g.rows.last().map_or(g.head.1, |r| r.1);
    let thin = Pen::new(look.ink, look.line).cap(Cap::Flat);
    let heavy = Pen::new(look.ink, look.border).cap(Cap::Flat);
    p.set_brush(None);
    // Rules under the header and between lines; heavier above the totals.
    for (i, (a, _)) in g.rows.iter().enumerate() {
        let pen = if i == 0 || matches!(s.lines[i], Line::Total(_)) { heavy.clone() } else { thin.clone() };
        p.set_pen(pen);
        p.line(0.0, *a, right, *a);
    }
    // Columns: not across a line that spans them (a group, the count).
    p.set_pen(thin.clone());
    for x in g.xs.iter().skip(1).take(g.xs.len().saturating_sub(2)) {
        let mut from = g.head.0;
        for (i, (a, b)) in g.rows.iter().enumerate() {
            if matches!(s.lines[i], Line::Group(_) | Line::Count(_)) {
                if *a > from {
                    p.line(*x, from, *x, *a);
                }
                from = *b;
            }
        }
        if bottom > from {
            p.line(*x, from, *x, bottom);
        }
    }
    p.set_pen(heavy);
    p.rect([0.0, g.head.0, right, bottom - g.head.0]);
    let cell = |p: &mut Painter, i: usize, top: f64, h: f64, text: &str, bold: bool| {
        let (x0, x1) = (g.xs[i], g.xs[i + 1]);
        let t = fit(text, x1 - x0 - 2.0 * pad, size, bold);
        let flags = if s.numeric.get(i).copied().unwrap_or(false) { align::RIGHT } else { align::LEFT } | align::VCENTER;
        p.text_mm([x0 + pad, top, (x1 - x0 - 2.0 * pad).max(0.0), h], &t, size, bold, flags, look.text);
    };
    for (i, head) in s.heads.iter().enumerate() {
        let (x0, x1) = (g.xs[i], g.xs[i + 1]);
        let t = fit(head, x1 - x0 - 2.0 * pad, size, true);
        let flags = if s.numeric.get(i).copied().unwrap_or(false) { align::RIGHT } else { align::LEFT } | align::VCENTER;
        p.text_mm([x0 + pad, g.head.0, (x1 - x0 - 2.0 * pad).max(0.0), g.head.1 - g.head.0], &t, size, true, flags, look.text);
    }
    for (line, (a, b)) in s.lines.iter().zip(&g.rows) {
        match line {
            Line::Group(t) | Line::Count(t) => {
                let bold = matches!(line, Line::Group(_));
                let t = fit(t, right - 2.0 * pad, size, bold);
                p.text_mm([pad, *a, (right - 2.0 * pad).max(0.0), b - a], &t, size, bold, align::LEFT | align::VCENTER, look.text);
            }
            _ => {
                let bold = line.bold();
                for (i, t) in line.cells().unwrap_or(&[]).iter().enumerate().take(s.heads.len()) {
                    cell(p, i, *a, b - a, t, bold);
                }
            }
        }
    }
}

/// A part's display list, kept by what it is drawn from (the slice and
/// the look): the page asks every frame, the cells are measured once.
pub fn cached_ops(look: &Look, s: &Arc<Slice>) -> Vec<super::paint::Op> {
    type Kept = HashMap<(usize, String), Arc<Vec<super::paint::Op>>>;
    static OPS: LazyLock<Mutex<Kept>> = LazyLock::new(|| Mutex::new(HashMap::new()));
    let key = (Arc::as_ptr(s) as usize, format!("{look:?}"));
    if let Some(hit) = OPS.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return hit.as_ref().clone();
    }
    let mut p = Painter::default();
    schedule_ops(&mut p, look, s);
    let mut kept = OPS.lock().unwrap_or_else(|e| e.into_inner());
    if kept.len() > 256 {
        kept.clear();
    }
    // The slice is held with its ops, so its address is not reused while kept.
    kept.insert(key, Arc::new(p.ops.clone()));
    HOLD.lock().unwrap_or_else(|e| e.into_inner()).push(s.clone());
    let mut held = HOLD.lock().unwrap_or_else(|e| e.into_inner());
    if held.len() > 512 {
        let n = held.len() - 256;
        held.drain(..n);
        kept.clear();
    }
    p.ops
}

static HOLD: LazyLock<Mutex<Vec<Arc<Slice>>>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// The parts of a chain, in order: each part's lines, from one table.
/// `parts`: each part's look and whether it is titled (the first).
/// Parts with the same number show the same lines (a copied sheet).
pub fn distribute(data: &Data, parts: &[(i64, Look)]) -> Vec<Slice> {
    let mut numbers: Vec<i64> = parts.iter().map(|p| p.0).collect();
    numbers.sort_unstable();
    numbers.dedup();
    let mut at = 0usize;
    let mut by_number: HashMap<i64, (usize, usize)> = HashMap::new();
    for (k, n) in numbers.iter().enumerate() {
        let look = &parts.iter().find(|p| p.0 == *n).unwrap().1;
        let cap = look.capacity(k == 0);
        let left = data.lines.len() - at;
        let mut take = cap.min(left);
        // A group's label never ends a part: it goes with its rows.
        if take < left && take > 1 && matches!(data.lines[at + take - 1], Line::Group(_)) {
            take -= 1;
        }
        by_number.insert(*n, (at, at + take));
        at += take;
    }
    let last = numbers.last().copied();
    parts
        .iter()
        .map(|(n, _)| {
            let (a, b) = by_number[n];
            let first = numbers.first() == Some(n);
            Slice {
                title: if first { data.name.clone() } else { format!("{} (continued)", data.name) },
                heads: data.heads.clone(),
                keys: data.keys.clone(),
                numeric: data.numeric.clone(),
                natural: data.natural.clone(),
                lines: data.lines[a..b].to_vec(),
                more: if Some(*n) == last { data.lines.len() - at } else { 0 },
                problem: data.problem.clone(),
            }
        })
        .collect()
}

// ---- The store: tables per chain, issued parts per item --------------------------------------

struct Chain {
    data: Arc<Data>,
    /// What it was made from (the schedule's data, or the fixed rows).
    source: String,
    /// The model's content version it was made at.
    version: i64,
    /// A change touching it arrived then: made again after `SETTLE`.
    stale: Option<Instant>,
    /// The parts' item keys and numbers (from the last sync).
    parts: Vec<(i64, Key)>,
    /// Each part's slice, by the parts' looks it was cut with.
    slices: Option<(String, HashMap<Key, Arc<Slice>>)>,
    /// The model it is in (its root record).
    root: Key,
}

#[derive(Default)]
struct Store {
    chains: HashMap<String, Chain>,
    /// The issued slices installed per sheet: its member and slices by uid.
    plans: HashMap<Key, (String, HashMap<String, Arc<Slice>>)>,
    /// Issued slices by item key (rebuilt from `plans` at each sync).
    frozen: HashMap<Key, Arc<Slice>>,
    /// The feed revision read, per model root.
    revisions: HashMap<Key, u64>,
    /// The last window sync, per model root.
    managed: HashMap<Key, Instant>,
    /// Bumped whenever a table or an issued part changes.
    generation: u64,
    /// The models seen, by root (weak references): a part read outside a
    /// page or a writer finds its model through its record's owners.
    scenes: HashMap<Key, Py<PyAny>>,
}

static STORE: LazyLock<Mutex<Store>> = LazyLock::new(|| Mutex::new(Store::default()));

fn store() -> std::sync::MutexGuard<'static, Store> {
    STORE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Bumped whenever a placed schedule's table or issued part changes (what
/// a cached sheet stamp or status must be made again for).
pub fn generation() -> u64 {
    store().generation
}

/// The chain an item belongs to: its own, else its uid, else its key.
pub fn chain_of(f: &Fields, key: Key) -> String {
    let c = f.text("chain", "");
    if !c.is_empty() {
        return c;
    }
    let u = f.text("uid", "");
    if !u.is_empty() { u } else { format!("key:{key:?}") }
}

fn fixed_rows(f: &Fields) -> Vec<Vec<String>> {
    f.list("rows")
        .iter()
        .filter_map(|r| match r {
            DV::List(c) | DV::Tuple(c) => Some(
                c.iter()
                    .map(|v| match v {
                        DV::Str(s) => s.clone(),
                        DV::Int(i) => i.to_string(),
                        DV::Float(x) => built_types::show_number(*x),
                        DV::None => String::new(),
                        other => format!("{other:?}"),
                    })
                    .collect(),
            ),
            _ => None,
        })
        .collect()
}

/// The model's schedules (`plugin_data["library"]["schedules"]`), by id.
fn library(scene: &Obj<'_>) -> PyResult<Value> {
    let raw = scene.getattr("plugin_data")?.call_method1("get", ("library",))?;
    if raw.is_none() {
        return Ok(json!({}));
    }
    let schedules = raw.call_method1("get", ("schedules",))?;
    if schedules.is_none() {
        return Ok(json!({}));
    }
    crate::schedules::rows::json_of(&schedules)
}

/// What a part's table is made from: the schedule's data, or the fixed rows.
fn source_of(f: &Fields, lib: &Value) -> (String, Option<Value>) {
    let id = f.text("schedule", "");
    if id.is_empty() {
        return (format!("rows:{:?}", fixed_rows(f)), None);
    }
    match lib.get(&id).map(|e| &e["data"]) {
        Some(d) if d.is_object() => (d.to_string(), Some(d.clone())),
        _ => (format!("gone:{id}"), None),
    }
}

/// The table for one chain, read from the model.
fn make(scene: &Obj<'_>, f: &Fields, data: Option<&Value>) -> PyResult<Data> {
    let name = f.text("name", "Schedule");
    let id = f.text("schedule", "");
    if id.is_empty() {
        return Ok(Data::fixed(&name, &fixed_rows(f)));
    }
    let Some(d) = data else {
        return Ok(Data::problem(&name, format!("The schedule {name} is not in this model's Library")));
    };
    let s = match crate::schedules::Schedule::parse(d) {
        Ok(s) => s,
        Err(e) => return Ok(Data::problem(&name, format!("This schedule does not read: {e}"))),
    };
    let elements = crate::schedules::rows::collect(scene, &s)?;
    let mut t = crate::schedules::rows::table(&s, &elements).to_json();
    if t["name"].as_str().is_none_or(str::is_empty) {
        t["name"] = json!(name);
    }
    let mut d = Data::from_table(&t);
    d.scope = Some((s.linked, s.source));
    Ok(d)
}

/// Whether a feed step can change a table (schedules/rows.rs `stale`, on a
/// `Step`), or changes the model in a way it does not say.
fn touches(d: &Data, step: &Obj<'_>) -> PyResult<bool> {
    if !step.getattr("complete")?.is_truthy()? {
        return Ok(true);
    }
    let placements = step.getattr("placements")?;
    for field in ["created", "removed"] {
        if placements.get_item(field).is_ok_and(|v| v.is_truthy().unwrap_or(false)) {
            return Ok(true);
        }
    }
    if let Ok(modified) = placements.get_item("modified") {
        for uid in modified.try_iter()? {
            if d.uids.contains(&uid?.extract::<String>()?) {
                return Ok(true);
            }
        }
    }
    if d.tags_read {
        for v in step.getattr("tags")?.cast::<PyDict>()?.values().iter() {
            if v.is_truthy()? {
                return Ok(true);
            }
        }
    }
    for field in step.getattr("scene_fields")?.try_iter()? {
        let field: String = field?.extract()?;
        if !matches!(field.as_str(), "compositions" | "sheet_issues") {
            return Ok(true);
        }
    }
    for (family, ids) in step.getattr("records")?.cast::<PyDict>()?.iter() {
        if ids.is_truthy()? && !matches!(family.extract::<String>()?.as_str(), "sheets" | "views") {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Every placed schedule part of the model: (sheet key, item key, fields).
fn parts_of(scene: &Obj<'_>) -> PyResult<Vec<(Key, Key, Fields)>> {
    let mut out = Vec::new();
    for sheet in scene.getattr("compositions")?.try_iter()? {
        let sheet = sheet?;
        let sk = crate::doc::py::handle_key(&sheet)?;
        let Some(items) = sheet.getattr_opt(LIST)?.filter(|v| !v.is_none()) else { continue };
        for item in items.try_iter()? {
            let key = crate::doc::py::handle_key(&item?)?;
            out.push((sk, key, read_fields(key)?));
        }
    }
    Ok(out)
}

/// The issued slices of the sheets whose last revision is issued.
fn plan_issued(py: Python<'_>, scene: &Obj<'_>, parts: &[(Key, Key, Fields)]) -> PyResult<bool> {
    let sheets: HashSet<Key> = parts.iter().map(|p| p.0).collect();
    if sheets.is_empty() {
        let mut st = store();
        let changed = !st.frozen.is_empty();
        st.frozen.clear();
        return Ok(changed);
    }
    let want = super::issues::sheet_frozen_members(scene)?;
    let mut changed = false;
    for sk in &sheets {
        let member: Option<String> = want.get_item(sk)?.map(|m| m.extract()).transpose()?;
        let have = store().plans.get(sk).map(|p| p.0.clone());
        if member == have {
            continue;
        }
        changed = true;
        match member {
            Some(m) => {
                let mut slices = HashMap::new();
                if let Some(blob) = super::issues::sheet_issued_blob(scene, &m)? {
                    match super::issues::decode_receipt(py, blob.as_bytes()) {
                        Ok(r) => {
                            if let Ok(d) = r.cast::<PyDict>() {
                                for (k, v) in d.iter() {
                                    let Ok(k) = k.extract::<String>() else { continue };
                                    if let Some(uid) = k.strip_prefix("schedule:") {
                                        let text: String = v.extract()?;
                                        let v: Value = serde_json::from_str(&text).unwrap_or_default();
                                        slices.insert(uid.to_owned(), Arc::new(Slice::from_json(&v)));
                                    }
                                }
                            }
                        }
                        Err(e) => e.print(py),
                    }
                }
                store().plans.insert(*sk, (m, slices));
            }
            None => {
                store().plans.remove(sk);
            }
        }
    }
    let mut st = store();
    st.plans.retain(|k, _| sheets.contains(k));
    let mut frozen = HashMap::new();
    for (sk, key, f) in parts {
        let uid = f.text("uid", "");
        if let Some(s) = st.plans.get(sk).and_then(|p| p.1.get(&uid)) {
            frozen.insert(*key, s.clone());
        }
    }
    if frozen.len() != st.frozen.len() || frozen.iter().any(|(k, v)| st.frozen.get(k).is_none_or(|o| !Arc::ptr_eq(o, v))) {
        changed = true;
    }
    st.frozen = frozen;
    Ok(changed)
}

fn root_of(scene: &Obj<'_>) -> PyResult<Key> {
    let root = crate::doc::py::handle_key(&scene.getattr("_root")?)?;
    let known = store().scenes.get(&root).is_some_and(|w| w.bind(scene.py()).call0().is_ok_and(|s| s.is(scene)));
    if !known {
        let weak = scene.py().import("weakref")?.call_method1("ref", (scene,))?;
        let py = scene.py();
        let mut st = store();
        st.scenes.retain(|_, w| w.bind(py).call0().is_ok_and(|s| !s.is_none()));
        st.scenes.insert(root, weak.unbind());
    }
    Ok(root)
}

/// The model a part is in: the models seen, the one whose sheets hold it.
fn scene_of(py: Python<'_>, key: Key) -> Option<Bound<'_, PyAny>> {
    let weak: Vec<Py<PyAny>> = store().scenes.values().map(|w| w.clone_ref(py)).collect();
    for w in weak {
        let Ok(scene) = w.bind(py).call0() else { continue };
        if scene.is_none() {
            continue;
        }
        let Ok(sheets) = scene.getattr("compositions") else { continue };
        let holds = sheets.try_iter().ok()?.flatten().any(|sheet| {
            sheet.getattr(LIST).ok().and_then(|l| l.try_iter().ok()).is_some_and(|mut l| {
                l.any(|i| i.ok().and_then(|i| crate::doc::py::handle_key(&i).ok()) == Some(key))
            })
        });
        if holds {
            return Some(scene);
        }
    }
    None
}

/// Bring the model's placed schedules up to date: issued parts installed,
/// tables touched by the feed since the last sync made again once they
/// settle (`settle` false: at once; `force`: every table now).
/// `history`: the window's, whose feed says what changed; without it the
/// model's content version does. Answers (changed, pending).
pub fn sync(scene: &Obj<'_>, history: Option<&Obj<'_>>, settle: bool, force: bool) -> PyResult<(bool, bool)> {
    let py = scene.py();
    let parts = parts_of(scene)?;
    let root = root_of(scene)?;
    let now = Instant::now();
    if history.is_some() {
        store().managed.insert(root, now);
    }
    let mut changed = plan_issued(py, scene, &parts)?;
    let version: i64 = scene.getattr("content_version")?.extract().unwrap_or(0);
    // What the feed says since the last read: steps, or not known.
    let mut steps: Option<Vec<Obj<'_>>> = None;
    if let Some(feed) = history.and_then(|h| h.getattr("feed").ok()).filter(|f| !f.is_none()) {
        let revision: u64 = feed.getattr("revision")?.extract().unwrap_or(0);
        let last = store().revisions.get(&root).copied();
        match last {
            Some(r) if r == revision => steps = Some(Vec::new()),
            Some(r) if r < revision => {
                let since = feed.call_method1("since", (r,))?;
                if since.get_item("complete").is_ok_and(|c| c.is_truthy().unwrap_or(false)) {
                    steps = Some(since.get_item("steps")?.try_iter()?.collect::<PyResult<_>>()?);
                }
            }
            _ => {}
        }
        store().revisions.insert(root, revision);
    }
    let lib = library(scene)?;
    let mut chains: HashMap<String, Vec<(i64, Key, &Fields)>> = HashMap::new();
    for (_, key, f) in &parts {
        chains.entry(chain_of(f, *key)).or_default().push((f.num("part", 1.0) as i64, *key, f));
    }
    let mut pending = false;
    for (id, mut members) in chains.iter_mut().map(|(k, v)| (k.clone(), v.clone())) {
        members.sort_by_key(|m| (m.0, m.1));
        let first = members[0].2;
        let (source, data) = source_of(first, &lib);
        let keys: Vec<(i64, Key)> = members.iter().map(|m| (m.0, m.1)).collect();
        let due = {
            let mut st = store();
            match st.chains.get_mut(&id) {
                None => true,
                Some(c) if c.source != source || force => true,
                Some(c) => {
                    match &steps {
                        Some(list) => {
                            for s in list {
                                // A later change settles again from now.
                                if touches(&c.data, s)? {
                                    c.stale = Some(now);
                                }
                            }
                            if c.stale.is_none() {
                                c.version = version;
                            }
                        }
                        None if c.version != version => {
                            c.stale.get_or_insert(now);
                        }
                        None => {}
                    }
                    if c.parts != keys {
                        c.parts = keys.clone();
                        c.slices = None;
                        changed = true;
                    }
                    c.stale.is_some_and(|t| !settle || now >= t + SETTLE)
                }
            }
        };
        if due {
            let made = Arc::new(make(scene, first, data.as_ref())?);
            let mut st = store();
            st.generation += 1;
            st.chains.insert(id.clone(), Chain { data: made, source, version, stale: None, parts: keys, slices: None, root });
            changed = true;
        } else if store().chains.get(&id).is_some_and(|c| c.stale.is_some()) {
            pending = true;
        }
    }
    let mut st = store();
    let before = st.chains.len();
    // Chains of this model no longer on a sheet go (other models' stay).
    st.chains.retain(|id, c| c.root != root || chains.contains_key(id));
    if st.chains.len() != before {
        changed = true;
    }
    if changed {
        st.generation += 1;
    }
    Ok((changed, pending))
}

/// The scene a page or a writer is reading (the field context), if any.
fn context_scene(py: Python<'_>) -> Option<Bound<'_, PyAny>> {
    let ctx = py.import("built_core.composition").ok()?.getattr("_FIELD_CTX").ok()?;
    let scene = ctx.call_method1("get", ("scene",)).ok()?;
    (!scene.is_none()).then_some(scene)
}

/// The slice part `key` shows from the current model, and whether its
/// table waits for a change to settle. Made at once when no window keeps
/// the tables (a script, an export before the first frame).
fn live(py: Python<'_>, key: Key, f: &Fields) -> PyResult<(Arc<Slice>, bool)> {
    live_scoped(py, key, f).map(|(s, p, _, _)| (s, p))
}

/// `live`, with the table's options and how many rows it lists.
fn live_scoped(py: Python<'_>, key: Key, f: &Fields) -> PyResult<(Arc<Slice>, bool, Option<(bool, bool)>, usize)> {
    let id = chain_of(f, key);
    let known = store().chains.get(&id).is_some_and(|c| c.parts.iter().any(|p| p.1 == key));
    // A window keeps the tables (it synced its model just now): the page,
    // read every frame, takes what is kept without asking the model.
    let kept = known && store().managed.values().any(|t| t.elapsed() < MANAGED);
    let scene = if kept { None } else { context_scene(py).or_else(|| scene_of(py, key)) };
    if let Some(scene) = &scene {
        let root = root_of(scene)?;
        let managed = store().managed.get(&root).is_some_and(|t| t.elapsed() < MANAGED);
        let version: i64 = scene.getattr("content_version")?.extract().unwrap_or(0);
        let behind = store().chains.get(&id).is_some_and(|c| c.version != version);
        if !known || (!managed && behind) {
            sync(scene, None, false, false)?;
        }
    }
    let mut st = store();
    let Some(c) = st.chains.get_mut(&id) else {
        return Ok((Arc::new(Slice { title: f.text("name", "Schedule"), problem: Some("Not read yet".into()), ..Slice::default() }), true, None, 0));
    };
    let pending = c.stale.is_some();
    let (scope, rows) = (c.data.scope, c.data.rows);
    // The parts' looks: what the cut depends on.
    let mut parts: Vec<(i64, Key)> = c.parts.clone();
    if !parts.iter().any(|p| p.1 == key) {
        parts.push((f.num("part", 1.0) as i64, key));
    }
    let looks: Vec<(i64, Key, Look)> = parts
        .iter()
        .map(|(n, k)| {
            let fields = if *k == key { f.clone() } else { look_fields(*k) };
            (*n, *k, Look::of(&fields))
        })
        .collect();
    let sig = looks.iter().map(|(n, k, l)| format!("{n}:{k:?}:{}:{}:{}:{}", l.h, l.size, l.title, l.w)).collect::<Vec<_>>().join(";");
    if let Some((s, slices)) = &c.slices {
        if *s == sig {
            if let Some(hit) = slices.get(&key) {
                return Ok((hit.clone(), pending, scope, rows));
            }
        }
    }
    let cut = distribute(&c.data, &looks.iter().map(|(n, _, l)| (*n, l.clone())).collect::<Vec<_>>());
    let slices: HashMap<Key, Arc<Slice>> = looks.iter().zip(cut).map(|((_, k, _), s)| (*k, Arc::new(s))).collect();
    let out = slices.get(&key).cloned().unwrap_or_default();
    c.slices = Some((sig, slices));
    Ok((out, pending, scope, rows))
}

/// The fields a part's look reads (not a fixed table's rows).
fn look_fields(key: Key) -> Fields {
    const LOOK: [&str; 9] = ["w_mm", "h_mm", "size_mm", "line_mm", "border_mm", "color", "text_color", "show_title", "col_widths"];
    let d = crate::doc::lock();
    let Ok(node) = d.need(key) else { return Fields::default() };
    Fields(node.attrs.iter().map(|(a, v)| (crate::doc::attr_name(*a), v)).filter(|(n, _)| LOOK.contains(n)).map(|(n, v)| (n.to_string(), v.clone())).collect())
}

/// What a part shows on the paper, and its state.
#[derive(Clone, Debug)]
pub struct Shown {
    pub slice: Arc<Slice>,
    /// The current model's slice when the paper shows an issued one.
    pub live: Arc<Slice>,
    pub frozen: bool,
    pub pending: bool,
    /// The schedule's options (linked files listed, Source column shown).
    pub scope: Option<(bool, bool)>,
    /// Rows the current model lists.
    pub rows: usize,
}

impl Shown {
    /// `up_to_date`, `pending` (a change waits to settle), `issued` (the
    /// issued slice, the model unchanged), `changed` (the model changed it
    /// since the issue), `problem`.
    pub fn status(&self) -> &'static str {
        if self.slice.problem.is_some() {
            "problem"
        } else if self.frozen {
            if self.slice.hash() == self.live.hash() { "issued" } else { "changed" }
        } else if self.pending {
            "pending"
        } else {
            "up_to_date"
        }
    }
}

pub fn shown(py: Python<'_>, key: Key, f: &Fields) -> PyResult<Shown> {
    let (live, pending, scope, rows) = live_scoped(py, key, f)?;
    let frozen = store().frozen.get(&key).cloned();
    Ok(match frozen {
        Some(s) => Shown { slice: s, live, frozen: true, pending, scope, rows },
        None => Shown { slice: live.clone(), live, frozen: false, pending, scope, rows },
    })
}

/// The page's facts for a part: its status, lines that do not fit, the
/// cells a double-click can edit.
pub fn info(look: &Look, f: &Fields, s: &Shown) -> Value {
    let g = geometry(look, &s.slice);
    let rows: Vec<Value> = s
        .slice
        .lines
        .iter()
        .zip(&g.rows)
        .map(|(l, (a, b))| match l {
            Line::Row { key, .. } if !key.is_empty() => json!([a, b, key]),
            _ => json!([a, b, ""]),
        })
        .collect();
    json!({"status": s.status(), "more": s.slice.more, "problem": s.slice.problem, "name": f.text("name", ""),
           "schedule": f.text("schedule", ""), "part": f.num("part", 1.0) as i64, "chain": f.text("chain", ""),
           "rows": s.rows, "linked": s.scope.map(|v| v.0), "source": s.scope.map(|v| v.1),
           "hit": {"xs": g.xs, "keys": s.slice.keys, "rows": rows}})
}

// ---- Python ----------------------------------------------------------------------------------

fn key_of(item: &Obj<'_>) -> PyResult<Key> {
    crate::doc::py::handle_key(item)
}

/// Bring the placed schedules up to date (see `sync`): `(changed, pending)`.
#[pyfunction]
#[pyo3(signature = (scene, history=None, settle=true, force=false))]
fn sheet_schedules_sync(scene: &Obj<'_>, history: Option<Bound<'_, PyAny>>, settle: bool, force: bool) -> PyResult<(bool, bool)> {
    sync(scene, history.as_ref().filter(|h| !h.is_none()), settle, force)
}

/// Bumped whenever a placed table or issued part changes.
#[pyfunction]
fn sheet_schedules_generation() -> u64 {
    generation()
}

/// What a placed part shows: `{"slice", "live", "status", "hash", "live_hash", "more"}`.
#[pyfunction]
fn sheet_schedule_shown<'p>(item: &Obj<'p>) -> PyResult<Bound<'p, PyAny>> {
    let py = item.py();
    py.import("built_core.doc_model")?.call_method0("flush")?;
    let key = key_of(item)?;
    let f = read_fields(key)?;
    let s = shown(py, key, &f)?;
    let v = json!({"slice": s.slice.to_json(), "live": s.live.to_json(), "status": s.status(),
                   "hash": s.slice.hash(), "live_hash": s.live.hash(), "more": s.slice.more});
    py.import("json")?.call_method1("loads", (v.to_string(),))
}

/// Whether a table on `sheet` waits for a change to settle.
#[pyfunction]
pub fn sheet_schedules_pending(sheet: &Obj<'_>) -> PyResult<bool> {
    let Some(items) = sheet.getattr_opt(LIST)?.filter(|v| !v.is_none()) else { return Ok(false) };
    for item in items.try_iter()? {
        let key = key_of(&item?)?;
        let f = read_fields(key)?;
        if store().chains.get(&chain_of(&f, key)).is_some_and(|c| c.stale.is_some()) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The current hash of each part on `sheet` (what its content stamp
/// adds), by uid (a part without one by its place).
pub fn live_hashes(py: Python<'_>, sheet: &Obj<'_>) -> PyResult<Vec<String>> {
    let mut out = Vec::new();
    let Some(items) = sheet.getattr_opt(LIST)?.filter(|v| !v.is_none()) else { return Ok(out) };
    for item in items.try_iter()? {
        let key = key_of(&item?)?;
        let f = read_fields(key)?;
        out.push(live(py, key, &f)?.0.hash());
    }
    Ok(out)
}

/// The parts of `sheet` as an issue keeps them: `{"schedule:<uid>": slice
/// JSON}` (a part without a uid is given one).
#[pyfunction]
fn sheet_schedule_receipt<'p>(sheet: &Obj<'p>) -> PyResult<Bound<'p, PyDict>> {
    let py = sheet.py();
    let out = PyDict::new(py);
    let Some(items) = sheet.getattr_opt(LIST)?.filter(|v| !v.is_none()) else { return Ok(out) };
    for item in items.try_iter()? {
        let item = item?;
        if item.getattr("uid")?.extract::<String>()?.is_empty() {
            let uid = py.import("uuid")?.call_method0("uuid4")?.getattr("hex")?;
            item.setattr("uid", uid)?;
        }
        py.import("built_core.doc_model")?.call_method0("flush")?;
        let key = key_of(&item)?;
        let f = read_fields(key)?;
        let (s, _) = live(py, key, &f)?;
        out.set_item(format!("schedule:{}", f.text("uid", "")), s.to_json().to_string())?;
    }
    Ok(out)
}

/// The cell of placed part `item` under page point (x, y) mm: `(element
/// key, column key)`, or None.
#[pyfunction]
fn sheet_schedule_cell(item: &Obj<'_>, x: f64, y: f64) -> PyResult<Option<(String, String)>> {
    let py = item.py();
    py.import("built_core.doc_model")?.call_method0("flush")?;
    let key = key_of(item)?;
    let f = read_fields(key)?;
    let s = shown(py, key, &f)?;
    Ok(cell_at(&Look::of(&f), &s.slice, x - f.num("x_mm", 0.0), y - f.num("y_mm", 0.0)))
}

/// New `TablaItem` parts for a schedule placed at (x, y) on `sheet`, `w`
/// wide and at most `h` tall: as many parts as its rows need, side by side
/// on the sheet while they fit inside its margin, then on new sheets made
/// like it. `schedule`: the model's Library id (or empty with `rows`, a
/// fixed table, header first); `data`: its data (JSON) when the model does
/// not hold it yet (it is kept in the same step). `look`: fields every
/// part takes (pens, type). To continue a chain: `first_part`, `chain`,
/// `left` (lines the earlier parts leave) and `start_new` (the first new
/// part on a new sheet). Answers `[(sheet or None for `sheet`, item)]` and
/// the new sheets, nothing added yet: the caller runs one step.
#[pyfunction]
#[pyo3(signature = (scene, sheet, schedule, name, x, y, w, h, rows=None, look=None, first_part=1, chain=None, data=None, left=None, start_new=false))]
#[allow(clippy::too_many_arguments)]
fn sheet_schedule_parts<'p>(
    scene: &Obj<'p>,
    sheet: &Obj<'p>,
    schedule: &str,
    name: &str,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    rows: Option<Bound<'p, PyAny>>,
    look: Option<Bound<'p, PyDict>>,
    first_part: i64,
    chain: Option<String>,
    data: Option<String>,
    left: Option<usize>,
    start_new: bool,
) -> PyResult<(Bound<'p, PyList>, Bound<'p, PyList>)> {
    let py = scene.py();
    // Known from now on: its parts find it through their records.
    root_of(scene)?;
    let comp = py.import("built_core.composition")?;
    let class = comp.getattr(CLASS)?;
    let uid = || -> PyResult<String> { py.import("uuid")?.call_method0("uuid4")?.getattr("hex")?.extract() };
    let make_item = |x: f64, y: f64, w: f64, h: f64, part: i64, chain: &str| -> PyResult<Bound<'p, PyAny>> {
        let kw = PyDict::new(py);
        if let Some(l) = &look {
            kw.update(l.as_mapping())?;
        }
        kw.set_item("x_mm", x)?;
        kw.set_item("y_mm", y)?;
        kw.set_item("w_mm", w)?;
        kw.set_item("h_mm", h)?;
        kw.set_item("schedule", schedule)?;
        kw.set_item("name", name)?;
        if let Some(r) = rows.as_ref().filter(|r| !r.is_none()) {
            kw.set_item("rows", r)?;
        }
        kw.set_item("part", part)?;
        let u = uid()?;
        kw.set_item("chain", if chain.is_empty() { u.clone() } else { chain.to_owned() })?;
        kw.set_item("uid", u)?;
        class.call((), Some(&kw))
    };
    // A sheet made like `sheet`: its frame's room under its margin (above
    // its title block).
    let sheets = PyList::empty(py);
    let gap_of = |size: f64| 6.0f64.max(size * 3.0);
    let new_sheet = |size: f64| -> PyResult<(Bound<'p, PyAny>, f64, f64, f64)> {
        let next = comp.getattr("Composicion")?.call0()?;
        for field in ["paper", "landscape", "margin_mm", "border", "border_mm", "border_color", "border_radius_mm", "border_style"] {
            next.setattr(field, sheet.getattr(field)?)?;
        }
        let block = sheet.getattr("cajetin")?;
        if !block.is_none() {
            next.setattr("cajetin", py.import("copy")?.call_method1("deepcopy", (&block,))?)?;
        }
        let (_, nh): (f64, f64) = next.call_method0("page_size_mm")?.extract()?;
        let nm: f64 = next.getattr("margin_mm")?.extract()?;
        let bottom = if block.is_none() { nh - nm } else { block.getattr("y_mm")?.extract::<f64>()? - gap_of(size) };
        Ok((next, nm, nm, bottom - nm))
    };
    // The table now, to know how many parts it needs.
    let probe = make_item(x, y, w, h, first_part, chain.as_deref().unwrap_or(""))?;
    py.import("built_core.doc_model")?.call_method0("flush")?;
    let pf = read_fields(key_of(&probe)?)?;
    let given: Option<Value> = data.as_deref().and_then(|d| serde_json::from_str(d).ok());
    let held = match given {
        Some(d) => Some(d),
        None => source_of(&pf, &library(scene)?).1,
    };
    let table = make(scene, &pf, held.as_ref())?;
    let chain = pf.text("chain", "");
    let base = Look::of(&pf);
    let (_, ph): (f64, f64) = sheet.call_method0("page_size_mm")?.extract()?;
    let (pw, _): (f64, f64) = sheet.call_method0("page_size_mm")?.extract()?;
    let m: f64 = sheet.getattr("margin_mm")?.extract()?;
    let gap = gap_of(base.size);
    let placed = PyList::empty(py);
    let mut left = left.unwrap_or(table.lines.len()).min(table.lines.len());
    let mut part = first_part;
    let mut on: Option<Bound<'p, PyAny>> = None;
    let (mut px, mut py_, mut ph_) = (x, y, h.min(ph - m - y));
    if start_new {
        let (next, nx, ny, nh) = new_sheet(base.size)?;
        sheets.append(&next)?;
        next.setattr("name", format!("{} · {}", if name.is_empty() { "Schedule" } else { name }, first_part))?;
        on = Some(next);
        (px, py_, ph_) = (nx, ny, nh);
        probe.setattr("x_mm", px)?;
        probe.setattr("y_mm", py_)?;
    }
    let mut first = first_part <= 1;
    ph_ = ph_.max(base.height_for(first, 1));
    loop {
        let item = if part == first_part { probe.clone() } else { make_item(px, py_, w, ph_, part, &chain)? };
        let look = Look { h: ph_, ..base.clone() };
        let take = look.capacity(first).min(left);
        // Not taller than its rows need.
        item.setattr("h_mm", look.height_for(first, take.max(1)).min(ph_))?;
        placed.append((on.clone(), &item))?;
        left -= take;
        if left == 0 || part - first_part > 200 {
            break;
        }
        part += 1;
        first = false;
        let page_w = match &on {
            Some(s) => s.call_method0("page_size_mm")?.extract::<(f64, f64)>()?.0,
            None => pw,
        };
        if px + 2.0 * w + gap <= page_w - m + 1e-6 {
            px += w + gap;
        } else {
            let (next, nx, ny, nh) = new_sheet(base.size)?;
            sheets.append(&next)?;
            next.setattr("name", format!("{} · {}", if name.is_empty() { "Schedule" } else { name }, part))?;
            on = Some(next);
            (px, py_, ph_) = (nx, ny, nh.max(base.height_for(false, 1)));
        }
    }
    Ok((placed, sheets))
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(sheet_schedules_sync, m)?)?;
    m.add_function(wrap_pyfunction!(sheet_schedules_generation, m)?)?;
    m.add_function(wrap_pyfunction!(sheet_schedule_shown, m)?)?;
    m.add_function(wrap_pyfunction!(sheet_schedules_pending, m)?)?;
    m.add_function(wrap_pyfunction!(sheet_schedule_receipt, m)?)?;
    m.add_function(wrap_pyfunction!(sheet_schedule_cell, m)?)?;
    m.add_function(wrap_pyfunction!(sheet_schedule_parts, m)?)?;
    let _ = PyBytes::new(m.py(), b"");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doors(n: usize) -> Data {
        let rows: Vec<Value> = (1..=n)
            .map(|i| json!({"key": format!("p{i}"), "elements": [format!("p{i}")], "count": 1,
                            "cells": [{"text": format!("D-{i:02}")}, {"text": "Door 900 × 2100"}, {"text": "900"}]}))
            .collect();
        Data::from_table(&json!({"name": "Door schedule",
            "columns": [{"key": "mark", "title": "Mark", "total": "count"}, {"key": "type", "title": "Type"}, {"key": "w", "title": "Width", "unit": "mm"}],
            "groups": [{"label": "", "rows": rows, "totals": []}], "totals": [n.to_string(), "", ""], "count": n,
            "footer": {"count": true, "totals": true}, "uids": [], "tags_read": false}))
    }

    fn look(h: f64) -> Look {
        Look { w: 120.0, h, size: 2.0, line: 0.18, border: 0.35, ink: Rgba::INK, text: Rgba::INK, title: true, hand: Vec::new() }
    }

    #[test]
    fn a_table_reads_its_heads_units_totals_and_numbers() {
        let d = doors(3);
        assert_eq!(d.heads, ["Mark", "Type", "Width (mm)"]);
        assert_eq!(d.numeric, [false, false, true]);
        assert_eq!(d.lines.len(), 4, "three rows and the totals (the count is a column's total)");
        assert_eq!(d.lines[3], Line::Total(vec!["3".into(), String::new(), String::new()]));
        assert!(d.natural[1] > d.natural[0]);
    }

    #[test]
    fn a_long_table_continues_on_the_next_part_with_its_header_and_ends_with_its_totals() {
        let d = doors(40);
        // 120 mm: title 5.6, header 4.8, rows of 4 → 27 lines in the first part.
        let parts = vec![(1, look(120.0)), (2, look(120.0))];
        let s = distribute(&d, &parts);
        assert_eq!(s[0].lines.len(), 27);
        assert_eq!(s[1].lines.len(), 14);
        assert_eq!(s[0].title, "Door schedule");
        assert_eq!(s[1].title, "Door schedule (continued)");
        assert_eq!(s[1].heads, d.heads);
        assert!(matches!(s[1].lines.last(), Some(Line::Total(_))));
        assert_eq!((s[0].more, s[1].more), (0, 0));
        // One part too few: the last says how many lines are left.
        let s = distribute(&d, &parts[..1]);
        assert_eq!(s[0].more, 41 - 27);
        // A copied sheet's part shows the same lines.
        let s = distribute(&d, &[(1, look(120.0)), (1, look(120.0))]);
        assert_eq!(s[0].lines, s[1].lines);
    }

    #[test]
    fn the_cell_hit_test_returns_the_element_key_and_column() {
        let d = doors(5);
        let l = look(120.0);
        let s = &distribute(&d, &[(1, l.clone())])[0];
        let g = geometry(&l, s);
        let y = (g.rows[2].0 + g.rows[2].1) / 2.0;
        let x = (g.xs[2] + g.xs[3]) / 2.0;
        assert_eq!(cell_at(&l, s, x, y), Some(("p3".into(), "w".into())));
        assert_eq!(cell_at(&l, s, x, (g.head.0 + g.head.1) / 2.0), None, "the header");
        let total = g.rows[5];
        assert_eq!(cell_at(&l, s, 1.0, (total.0 + total.1) / 2.0), None, "the totals");
        assert!((g.xs.last().unwrap() - 120.0).abs() < 1e-9, "columns fill the frame");
    }

    #[test]
    fn the_paint_ops_draw_every_cell_and_the_slice_round_trips() {
        let d = doors(4);
        let l = look(120.0);
        let s = &distribute(&d, &[(1, l.clone())])[0];
        let mut p = Painter::default();
        schedule_ops(&mut p, &l, s);
        let texts: Vec<String> = super::super::paint::ops_json(&p.ops)
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|o| o["text"].as_str().map(str::to_owned))
            .collect();
        for t in ["Door schedule", "Mark", "Width (mm)", "D-01", "D-04", "900", "4"] {
            assert!(texts.iter().any(|x| x == t), "{t} in {texts:?}");
        }
        let back = Slice::from_json(&s.to_json());
        assert_eq!(&back, s);
        assert_eq!(back.hash(), s.hash());
    }

    #[test]
    fn a_fixed_table_reads_its_header_first() {
        let d = Data::fixed("Junctions", &[vec!["Mark".into(), "Count".into()], vec!["J1".into(), "4".into()]]);
        assert_eq!(d.heads, ["Mark", "Count"]);
        assert_eq!(d.numeric, [false, true]);
        assert_eq!(d.lines, [Line::Row { cells: vec!["J1".into(), "4".into()], key: String::new() }]);
    }
}
