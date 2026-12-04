// SPDX-License-Identifier: GPL-3.0-or-later
//! A schedule's rows (docs/documentation.md §4.2): the candidates (every
//! placed element: template copies and groups with a record, linked ones
//! included and marked), the condition, each cell with where an edit of it
//! would go (§4.3), rows per copy or per type, groups, natural sort and
//! totals. Reading the scene is `collect`; everything after it is plain
//! data, so the table logic is tested without a model.
use super::{Column, Field, Schedule, Sort, Total};
use crate::live::component::{CopyFacts, CopyReader};
use crate::live::expr::{Condition, Facts, Verdict, ZoneTest};
use pyo3::prelude::*;
use serde_json::{json, Map, Value};
use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};

type Obj<'p> = Bound<'p, PyAny>;

/// Where an edit of a cell would go (§4.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// The copy: an Each-copy parameter, its name, a record value.
    Copy,
    /// The type row: a parameter its type table sets.
    Type,
    /// A formula of other parameters: not editable here.
    Formula,
    /// Worked out (quantities, host, storey, count): not editable.
    Computed,
    /// An element of a linked file: edited in its source.
    Linked,
    /// An each-type row whose copies differ.
    Varies,
}

impl Source {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Source::Copy => "copy_value",
            Source::Type => "type_value",
            Source::Formula => "formula",
            Source::Computed => "computed",
            Source::Linked => "linked",
            Source::Varies => "varies",
        }
    }
    pub(crate) fn editable(self) -> bool {
        matches!(self, Source::Copy | Source::Type)
    }
}

/// One placed element as a schedule reads it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Element {
    /// Its occurrence path, joined by `/` (the row's stable key).
    pub key: String,
    pub uid: String,
    pub name: String,
    /// Its record with its type's defaults under its own values.
    pub record: Value,
    pub class: String,
    pub tags: Vec<String>,
    /// A record type's name (an element that is not a template copy).
    pub type_name: String,
    pub copy: Option<CopyFacts>,
    /// The linked file it comes from.
    pub linked: Option<String>,
    pub host: Option<Box<Element>>,
    pub quantities: BTreeMap<String, Value>,
    /// Why it cannot be edited at all (locked, read-only document).
    pub locked: Option<String>,
}

impl Element {
    pub(crate) fn type_name(&self) -> String {
        match &self.copy {
            Some(c) if !c.missing => c.type_name.clone(),
            _ => self.type_name.clone(),
        }
    }
    fn template_name(&self) -> String {
        self.copy.as_ref().map(|c| c.template_name.clone()).unwrap_or_default()
    }
    fn storey(&self) -> String {
        text_of(&self.record["storey"])
    }
    /// Rows per type: the template and type, else the class and type name.
    fn type_key(&self) -> String {
        match &self.copy {
            Some(c) => format!("type:{}:{}", c.template, c.type_id.as_deref().unwrap_or("")),
            None => format!("type:{}:{}", self.class, self.type_name),
        }
    }
}

/// One cell: what it shows and where an edit would go.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cell {
    pub text: String,
    pub value: Value,
    pub unit: String,
    pub source: Source,
    /// Why it is not editable, or what an edit changes.
    pub reason: String,
}

impl Cell {
    fn computed(text: impl Into<String>, reason: impl Into<String>) -> Self {
        let text = text.into();
        Cell { value: json!(text), text, unit: String::new(), source: Source::Computed, reason: reason.into() }
    }
    fn number(&self) -> Option<f64> {
        self.value.as_f64().or_else(|| self.text.trim().parse().ok())
    }
}

pub(crate) fn text_of(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.as_f64().map(built_types::show_number).unwrap_or_default(),
        Value::Bool(b) => if *b { "Yes" } else { "No" }.into(),
        Value::Object(o) if o.contains_key("value") => text_of(&o["value"]),
        other => other.to_string(),
    }
}

fn scalar(v: &Value) -> Value {
    match v {
        Value::Object(o) if o.contains_key("value") => o["value"].clone(),
        other => other.clone(),
    }
}

fn at<'a>(v: &'a Value, path: &[String]) -> &'a Value {
    path.iter().fold(v, |v, k| &v[k.as_str()])
}

/// What a column shows for one element, and where an edit of it goes.
pub(crate) fn cell(el: &Element, col: &Column) -> Cell {
    let mut c = read(el, &col.field);
    if !col.unit.is_empty() {
        c.unit = col.unit.clone();
    }
    if c.source.editable() {
        if let Some(file) = &el.linked {
            c.source = Source::Linked;
            c.reason = format!("From the linked file {file}: open its source to edit it");
        } else if let Some(why) = &el.locked {
            c.source = Source::Computed;
            c.reason = why.clone();
        }
    }
    c
}

fn read(el: &Element, field: &Field) -> Cell {
    match field {
        Field::CopyName => Cell { text: el.name.clone(), value: json!(el.name), unit: String::new(), source: Source::Copy, reason: String::new() },
        Field::TypeName => Cell::computed(el.type_name(), "Its type is chosen in the inspector"),
        Field::TemplateName => Cell::computed(el.template_name(), "The component it was placed from"),
        Field::Param(key) => param(el, key),
        Field::Role(role, inner) => match (role.as_str(), &el.host) {
            ("host", Some(host)) => {
                let mut c = read(host, inner);
                c.source = Source::Computed;
                c.reason = format!("Read from its host {}: edit it there", host.name);
                c
            }
            ("host", None) => Cell::computed("", "Not hosted"),
            _ => Cell::computed("", format!("No role {role} on this element")),
        },
        Field::Storey => Cell::computed(el.storey(), "Set by the storey it is filed under"),
        Field::Tag => Cell::computed(el.tags.join(", "), "Its tag is set in the inspector"),
        Field::Class => Cell::computed(el.class.clone(), "Its class is set in the inspector's record"),
        Field::Pset(set, prop) => {
            let v = &el.record["psets"][set.as_str()][prop.as_str()];
            Cell { text: text_of(v), value: scalar(v), unit: String::new(), source: Source::Copy, reason: String::new() }
        }
        Field::Ifc(attr) => {
            let v = &el.record[attr.as_str()];
            let editable = super::fields::IFC_EDITABLE.contains(&attr.as_str());
            Cell {
                text: text_of(v),
                value: scalar(v),
                unit: String::new(),
                source: if editable { Source::Copy } else { Source::Computed },
                reason: if editable { String::new() } else { format!("{attr} is set in the inspector's record") },
            }
        }
        Field::Qty(q) => {
            let v = el.quantities.get(q).cloned().unwrap_or(Value::Null);
            let unit = match q.as_str() {
                "area_m2" => "m²",
                "volume_m3" => "m³",
                _ => "",
            };
            let text = match &v {
                Value::Number(n) => n.as_f64().map(|x| format!("{x:.2}")).unwrap_or_default(),
                other => text_of(other),
            };
            Cell { text, value: v, unit: unit.into(), source: Source::Computed, reason: "Measured from the geometry".into() }
        }
        Field::Record(path) => {
            let v = at(&el.record, path);
            Cell { text: text_of(v), value: scalar(v), unit: String::new(), source: Source::Copy, reason: String::new() }
        }
        Field::SymbolName => Cell::computed(el.copy.as_ref().map(|c| c.symbol.clone()).unwrap_or_default(), "The template's plan symbol"),
        Field::Count => Cell { text: "1".into(), value: json!(1), unit: String::new(), source: Source::Computed, reason: "How many copies the row is".into() },
        Field::Source => Cell::computed(el.linked.clone().unwrap_or_else(|| "This model".into()), "The file the element is in"),
    }
}

fn param(el: &Element, key: &str) -> Cell {
    let Some(copy) = el.copy.as_ref().filter(|c| !c.missing) else {
        return Cell::computed("", format!("Not placed from a template with a parameter {key}"));
    };
    let Some(p) = copy.params.iter().find(|p| p.key == key) else {
        return Cell::computed("", format!("{} has no parameter {key}", copy.template_name));
    };
    let (text, value) = match (p.number, &p.text) {
        (Some(n), _) => (built_types::show_number(n), json!(n)),
        (None, Some(t)) => (t.clone(), json!(t)),
        _ => (String::new(), Value::Null),
    };
    let unit = if p.unit == "count" { String::new() } else { p.unit.clone() };
    let (source, reason) = if let Some(f) = &p.formula {
        (Source::Formula, format!("{} follows the formula {f} in {}: edit the template", p.label, copy.template_name))
    } else if p.column.is_some() && !p.custom {
        (Source::Type, format!("{} is set by the type {}", p.label, if copy.type_label.is_empty() { &copy.type_name } else { &copy.type_label }))
    } else if p.custom {
        (Source::Copy, format!("{} is edited on this copy, away from its type", p.label))
    } else {
        (Source::Copy, String::new())
    };
    Cell { text, value, unit, source, reason }
}

// ---- the condition ---------------------------------------------------------------------------

struct ElementFacts<'a> {
    el: &'a Element,
    texts: BTreeMap<&'static str, String>,
}

impl<'a> ElementFacts<'a> {
    fn new(el: &'a Element) -> Self {
        let texts = BTreeMap::from([
            ("class", el.class.clone()),
            ("name", el.name.clone()),
            ("type", el.type_name()),
            ("template", el.template_name()),
            ("storey", el.storey()),
            ("source", el.linked.clone().unwrap_or_default()),
        ]);
        ElementFacts { el, texts }
    }
}

impl Facts for ElementFacts<'_> {
    fn number(&self, name: &str) -> Option<f64> {
        self.el.copy.as_ref()?.params.iter().find(|p| p.key == name)?.number
    }
    fn text(&self, name: &str) -> Option<Cow<'_, str>> {
        if let Some(t) = self.texts.get(name) {
            return Some(Cow::Borrowed(t.as_str()));
        }
        let p = self.el.copy.as_ref()?.params.iter().find(|p| p.key == name)?;
        p.text.as_deref().map(Cow::Borrowed)
    }
    fn set(&self, name: &str) -> Option<&[String]> {
        matches!(name, "tag" | "tags").then_some(self.el.tags.as_slice())
    }
    fn zone(&self, _: ZoneTest, _: &str, _: f64) -> Option<bool> {
        None
    }
}

/// Whether an element is listed: the condition passes (a condition that
/// cannot be read on it, such as a parameter it lacks, does not).
pub(crate) fn listed(condition: Option<&Condition>, el: &Element) -> bool {
    condition.is_none_or(|c| c.eval(&ElementFacts::new(el)) == Verdict::Pass)
}

// ---- the table -------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub key: String,
    pub elements: Vec<String>,
    pub count: usize,
    pub linked: Option<String>,
    pub cells: Vec<Cell>,
}

#[derive(Clone, Debug)]
pub(crate) struct Group {
    pub label: String,
    pub rows: Vec<Row>,
    pub totals: Vec<String>,
    pub count: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct Table {
    pub name: String,
    pub columns: Vec<Column>,
    pub groups: Vec<Group>,
    pub totals: Vec<String>,
    pub count: usize,
    pub per_type: bool,
    pub footer_count: bool,
    pub footer_totals: bool,
    pub uids: Vec<String>,
    pub tags_read: bool,
}

/// A cell's place in a sort: empty last, numbers by value, texts in
/// natural order ("D9" before "D10", case ignored).
#[derive(Clone, Debug, PartialEq, PartialOrd)]
enum SortKey {
    Number(f64),
    Text(Vec<Part>),
    Empty,
}

#[derive(Clone, Debug, PartialEq, PartialOrd)]
enum Part {
    Digits(u128, usize),
    Text(String),
}

fn sort_key(c: &Cell) -> SortKey {
    if c.text.is_empty() {
        return SortKey::Empty;
    }
    if let Some(x) = c.value.as_f64() {
        return SortKey::Number(x);
    }
    let mut parts = Vec::new();
    let mut digits = String::new();
    let mut text = String::new();
    for ch in c.text.chars() {
        if ch.is_ascii_digit() {
            if !text.is_empty() {
                parts.push(Part::Text(std::mem::take(&mut text)));
            }
            digits.push(ch);
        } else {
            if !digits.is_empty() {
                parts.push(Part::Digits(digits.parse().unwrap_or(u128::MAX), digits.len()));
                digits.clear();
            }
            text.extend(ch.to_lowercase());
        }
    }
    if !digits.is_empty() {
        parts.push(Part::Digits(digits.parse().unwrap_or(u128::MAX), digits.len()));
    }
    if !text.is_empty() {
        parts.push(Part::Text(text));
    }
    SortKey::Text(parts)
}

fn order(a: &SortKey, b: &SortKey) -> Ordering {
    match (a, b) {
        (SortKey::Text(x), SortKey::Text(y)) => {
            for (p, q) in x.iter().zip(y) {
                let o = match (p, q) {
                    (Part::Digits(m, _), Part::Digits(n, _)) => m.cmp(n),
                    (Part::Text(m), Part::Text(n)) => m.cmp(n),
                    (Part::Digits(..), Part::Text(_)) => Ordering::Less,
                    (Part::Text(_), Part::Digits(..)) => Ordering::Greater,
                };
                if o != Ordering::Equal {
                    return o;
                }
            }
            x.len().cmp(&y.len())
        }
        (SortKey::Number(x), SortKey::Number(y)) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
        (SortKey::Empty, SortKey::Empty) => Ordering::Equal,
        (SortKey::Empty, _) => Ordering::Greater,
        (_, SortKey::Empty) => Ordering::Less,
        (SortKey::Number(_), _) => Ordering::Less,
        (_, SortKey::Number(_)) => Ordering::Greater,
    }
}

/// The columns shown: the schedule's, then Source when linked rows are
/// listed, the schedule shows it and none of its columns is one already.
fn shown_columns(s: &Schedule, elements: &[Element]) -> Vec<Column> {
    let mut cols = s.columns.clone();
    // A column the schedule does not title is titled by what it shows:
    // a parameter by its name in the template ("Width" for param.W).
    for c in cols.iter_mut().filter(|c| c.title.is_empty()) {
        c.title = match &c.field {
            Field::Param(key) => elements
                .iter()
                .find_map(|e| e.copy.as_ref()?.params.iter().find(|p| &p.key == key).map(|p| p.label.clone()))
                .unwrap_or_else(|| c.field.title()),
            f => f.title(),
        };
    }
    let any_linked = elements.iter().any(|e| e.linked.is_some());
    if s.linked && s.source && any_linked && !cols.iter().any(|c| c.field == Field::Source) {
        cols.push(Column { key: "source".into(), title: "Source".into(), field: Field::Source, unit: String::new(), sort: None, total: None });
    }
    cols
}

/// A column's total over each copy's own cell.
fn total_text(col: &Column, cells: &[&Cell]) -> String {
    match col.total {
        Some(Total::Count) => cells.len().to_string(),
        Some(Total::Sum) => {
            let sum: f64 = cells.iter().filter_map(|c| c.number()).sum();
            if col.field.needs_quantities() { format!("{sum:.2}") } else { built_types::show_number(sum) }
        }
        None => String::new(),
    }
}

/// The table for listed elements.
pub(crate) fn table(s: &Schedule, elements: &[Element]) -> Table {
    let columns = shown_columns(s, elements);
    // Rows: one per element, or one per type with its count; a column
    // whose copies differ in a type row says so.
    let mut rows: Vec<(Row, Vec<&Element>)> = Vec::new();
    if s.per_type {
        let mut by: BTreeMap<String, usize> = BTreeMap::new();
        for el in elements {
            let k = el.type_key();
            match by.get(&k) {
                Some(&i) => rows[i].1.push(el),
                None => {
                    by.insert(k.clone(), rows.len());
                    rows.push((Row { key: k, elements: Vec::new(), count: 0, linked: None, cells: Vec::new() }, vec![el]));
                }
            }
        }
    } else {
        rows = elements.iter().map(|el| (Row { key: el.key.clone(), elements: Vec::new(), count: 0, linked: None, cells: Vec::new() }, vec![el])).collect();
    }
    // Each row with, per column, its copies' own cells (for totals).
    type Built = (Row, Vec<Vec<Cell>>);
    let mut built: Vec<Built> = Vec::new();
    for (mut row, members) in rows {
        row.count = members.len();
        row.elements = members.iter().map(|e| e.key.clone()).collect();
        let first_linked = members[0].linked.clone();
        row.linked = members.iter().all(|e| e.linked == first_linked).then_some(first_linked).flatten();
        let mut own: Vec<Vec<Cell>> = Vec::new();
        for col in &columns {
            let each: Vec<Cell> = members.iter().map(|e| cell(e, col)).collect();
            let mut c = each[0].clone();
            if col.field == Field::Count {
                c.text = row.count.to_string();
                c.value = json!(row.count);
            } else if each.iter().any(|x| x.text != c.text) {
                c = Cell { text: "varies".into(), value: Value::Null, unit: c.unit, source: Source::Varies, reason: format!("The {} copies of this row differ: list rows per copy to see each", row.count) };
            } else if s.per_type && c.source == Source::Copy && row.count > 1 {
                c.source = Source::Computed;
                c.reason = "Each copy keeps its own value: list rows per copy to edit it".into();
            }
            own.push(if col.total.is_some() { each } else { Vec::new() });
            row.cells.push(c);
        }
        built.push((row, own));
    }
    // Sort: stable, by the sorted columns in their order.
    let sorted: Vec<(usize, Sort)> = columns.iter().enumerate().filter_map(|(i, c)| c.sort.map(|s| (i, s))).collect();
    if !sorted.is_empty() {
        let mut keyed: Vec<(Vec<SortKey>, Built)> = built.into_iter().map(|b| (sorted.iter().map(|(i, _)| sort_key(&b.0.cells[*i])).collect(), b)).collect();
        keyed.sort_by(|a, b| {
            for (k, (_, dir)) in sorted.iter().enumerate() {
                let o = order(&a.0[k], &b.0[k]);
                let o = if *dir == Sort::Desc { o.reverse() } else { o };
                if o != Ordering::Equal {
                    return o;
                }
            }
            Ordering::Equal
        });
        built = keyed.into_iter().map(|k| k.1).collect();
    }
    // Groups by the grouping columns' texts, in natural order.
    let at: Vec<usize> = s.group.iter().filter_map(|k| columns.iter().position(|c| &c.key == k)).collect();
    let mut groups: Vec<(String, Vec<Built>)> = Vec::new();
    for item in built {
        let label = at.iter().map(|i| item.0.cells[*i].text.clone()).collect::<Vec<_>>().join(" · ");
        match groups.iter_mut().find(|g| g.0 == label) {
            Some(g) => g.1.push(item),
            None => groups.push((label, vec![item])),
        }
    }
    if !at.is_empty() {
        groups.sort_by(|a, b| built_types::natural_cmp(&a.0, &b.0));
    }
    let totals_of = |members: &[&Built]| -> Vec<String> {
        columns
            .iter()
            .enumerate()
            .map(|(i, col)| total_text(col, &members.iter().flat_map(|b| b.1[i].iter()).collect::<Vec<_>>()))
            .collect()
    };
    let all: Vec<&Built> = groups.iter().flat_map(|g| g.1.iter()).collect();
    let totals = totals_of(&all);
    let count = elements.len();
    let out_groups = groups
        .iter()
        .map(|(label, items)| {
            let refs: Vec<&Built> = items.iter().collect();
            Group {
                label: label.clone(),
                totals: if at.is_empty() { Vec::new() } else { totals_of(&refs) },
                count: items.iter().map(|i| i.0.count).sum(),
                rows: items.iter().map(|i| i.0.clone()).collect(),
            }
        })
        .collect();
    let mut uids: Vec<String> = elements.iter().flat_map(|e| std::iter::once(e.uid.clone()).chain(e.host.as_ref().map(|h| h.uid.clone()))).collect();
    uids.sort();
    uids.dedup();
    let tags_read = columns.iter().any(|c| matches!(&c.field, Field::Tag) || matches!(&c.field, Field::Role(_, f) if **f == Field::Tag))
        || s.lists.contains("tag");
    Table { name: s.name.clone(), columns, groups: out_groups, totals, count, per_type: s.per_type, footer_count: s.footer_count, footer_totals: s.footer_totals, uids, tags_read }
}

/// A row's stamp (feeds a sheet's content stamp): stable across runs.
fn short_hash(text: &str) -> String {
    // FNV-1a, 64 bits: cheap for thousands of rows, stable everywhere.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

impl Table {
    pub(crate) fn to_json(&self) -> Value {
        // A reason every cell of a column shares is said once, on the column.
        let shared: Vec<Option<&str>> = (0..self.columns.len())
            .map(|i| {
                let mut cells = self.groups.iter().flat_map(|g| g.rows.iter()).map(|r| r.cells[i].reason.as_str());
                let first = cells.next().filter(|r| !r.is_empty())?;
                cells.all(|r| r == first).then_some(first)
            })
            .collect();
        let cell = |i: usize, c: &Cell| {
            let mut o = Map::new();
            o.insert("text".into(), json!(c.text));
            // A text value is its text: only numbers and empties say more.
            if c.value.as_str() != Some(c.text.as_str()) {
                o.insert("value".into(), c.value.clone());
            }
            o.insert("source".into(), json!(c.source.word()));
            if !c.unit.is_empty() {
                o.insert("unit".into(), json!(c.unit));
            }
            if !c.reason.is_empty() && shared[i] != Some(c.reason.as_str()) {
                o.insert("reason".into(), json!(c.reason));
            }
            Value::Object(o)
        };
        let groups: Vec<Value> = self
            .groups
            .iter()
            .map(|g| {
                let rows: Vec<Value> = g
                    .rows
                    .iter()
                    .map(|r| {
                        let cells: Vec<Value> = r.cells.iter().enumerate().map(|(i, c)| cell(i, c)).collect();
                        let texts: Vec<&str> = r.cells.iter().map(|c| c.text.as_str()).collect();
                        json!({"key": r.key, "elements": r.elements, "count": r.count, "linked": r.linked, "cells": cells,
                               "hash": short_hash(&format!("{}\u{1f}{}", r.key, texts.join("\u{1f}")))})
                    })
                    .collect();
                json!({"label": g.label, "rows": rows, "totals": g.totals, "count": g.count})
            })
            .collect();
        let hashes: Vec<&str> = groups.iter().flat_map(|g| g["rows"].as_array().into_iter().flatten()).filter_map(|r| r["hash"].as_str()).collect();
        let columns: Vec<Value> = self
            .columns
            .iter()
            .enumerate()
            .map(|(i, c)| {
                // A column's unit: its own, else its first row's (a parameter's mm).
                let unit = if c.unit.is_empty() {
                    self.groups.iter().flat_map(|g| g.rows.iter()).map(|r| &r.cells[i].unit).find(|u| !u.is_empty()).cloned().unwrap_or_default()
                } else {
                    c.unit.clone()
                };
                json!({"key": c.key, "title": c.title, "field": c.field.text(), "unit": unit, "reason": shared[i],
                       "sort": c.sort.map(|s| if s == Sort::Asc { "asc" } else { "desc" }),
                       "total": c.total.map(|t| if t == Total::Count { "count" } else { "sum" })})
            })
            .collect();
        json!({"name": self.name, "columns": columns, "groups": groups, "totals": self.totals, "count": self.count,
               "rows": self.groups.iter().map(|g| g.rows.len()).sum::<usize>(), "per_type": self.per_type,
               "footer": {"count": self.footer_count, "totals": self.footer_totals},
               "uids": self.uids, "tags_read": self.tags_read, "hash": short_hash(&hashes.join(""))})
    }
}

/// Whether a feed step can change a table (`Table::to_json` form).
pub(crate) fn stale(table: &Value, step: &Value) -> bool {
    if step["complete"] == false {
        return true;
    }
    let p = &step["placements"];
    let some = |v: &Value| v.as_array().is_some_and(|a| !a.is_empty());
    if some(&p["created"]) || some(&p["removed"]) {
        return true;
    }
    let listed: HashSet<&str> = table["uids"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if p["modified"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|u| listed.contains(u)) {
        return true;
    }
    let t = &step["tags"];
    table["tags_read"] == true && (some(&t["created"]) || some(&t["removed"]) || some(&t["modified"]))
}

// ---- the scene -------------------------------------------------------------------------------

/// A record with its registry type's defaults under its own values
/// (`core/record.py` `apply_type`: scalars from the type, properties
/// merged per property, the record's own winning).
pub(crate) fn effective(record: &Value, types: &Value) -> Value {
    let Some(own) = record.as_object() else { return Value::Object(Map::new()) };
    let mut out = match own.get("type").and_then(Value::as_str).map(|k| &types[k]) {
        Some(Value::Object(t)) => t.clone(),
        _ => Map::new(),
    };
    if let Some(c) = out.remove("ifc_class") {
        out.insert("class".into(), c);
    }
    let mut psets = match out.remove("psets") {
        Some(Value::Object(p)) => p,
        _ => Map::new(),
    };
    for (k, v) in own {
        out.insert(k.clone(), v.clone());
    }
    if let Some(Value::Object(mine)) = own.get("psets") {
        for (set, props) in mine {
            if let Value::Object(props) = props {
                let entry = psets.entry(set.clone()).or_insert_with(|| json!({}));
                for (k, v) in props {
                    entry[k] = v.clone();
                }
            }
        }
    }
    if !psets.is_empty() {
        out.insert("psets".into(), Value::Object(psets));
    }
    Value::Object(out)
}

/// A Python value (a record: dicts, lists, texts, numbers) as JSON,
/// without a round trip through text; anything else by its `json` form.
pub(crate) fn json_of(v: &Obj<'_>) -> PyResult<Value> {
    use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple};
    if v.is_none() {
        return Ok(Value::Null);
    }
    if let Ok(b) = v.cast::<PyBool>() {
        return Ok(Value::Bool(b.is_true()));
    }
    if let Ok(s) = v.cast::<PyString>() {
        return Ok(Value::String(s.to_str()?.to_owned()));
    }
    if v.cast::<PyInt>().is_ok() {
        return Ok(match v.extract::<i64>() {
            Ok(i) => json!(i),
            Err(_) => json!(v.extract::<f64>()?),
        });
    }
    if let Ok(f) = v.cast::<PyFloat>() {
        return Ok(serde_json::Number::from_f64(f.value()).map_or(Value::Null, Value::Number));
    }
    if let Ok(d) = v.cast::<PyDict>() {
        let mut m = Map::new();
        for (k, x) in d.iter() {
            m.insert(k.str()?.to_str()?.to_owned(), json_of(&x)?);
        }
        return Ok(Value::Object(m));
    }
    if let Ok(l) = v.cast::<PyList>() {
        return l.iter().map(|x| json_of(&x)).collect::<PyResult<Vec<_>>>().map(Value::Array);
    }
    if let Ok(t) = v.cast::<PyTuple>() {
        return t.iter().map(|x| json_of(&x)).collect::<PyResult<Vec<_>>>().map(Value::Array);
    }
    let text: String = v.py().import("json")?.call_method1("dumps", (v,))?.extract()?;
    serde_json::from_str(&text).map_err(super::err)
}

/// What reading the scene needs once: the registry's types, tag labels,
/// the template copies' reader.
pub(crate) struct Reader<'p> {
    scene: Obj<'p>,
    copies: CopyReader,
    types: Value,
    tag_names: BTreeMap<String, String>,
    read_only: bool,
}

impl<'p> Reader<'p> {
    pub(crate) fn new(scene: &Obj<'p>) -> PyResult<Self> {
        let py = scene.py();
        let registry = json_of(&py.import("core.bim_registry")?.call_method1("get", (scene,))?)?;
        let mut tag_names = BTreeMap::new();
        if let Ok(layers) = scene.getattr("layers") {
            if let Ok(items) = layers.call_method0("items") {
                for kv in items.try_iter()? {
                    let kv = kv?;
                    let key: String = kv.get_item(0)?.str()?.to_string();
                    let layer = kv.get_item(1)?;
                    let name = layer.getattr_opt("name")?.and_then(|n| n.extract::<String>().ok()).unwrap_or_else(|| key.clone());
                    tag_names.insert(key, name);
                }
            }
        }
        let read_only = scene.getattr_opt("worksession_read_only")?.is_some_and(|v| v.is_truthy().unwrap_or(false));
        Ok(Self { scene: scene.clone(), copies: CopyReader::new(scene)?, types: registry["types"].clone(), tag_names, read_only })
    }

    /// One group as an element (without its host and quantities), or
    /// `None` when it is not one (no record, no template).
    /// `inherited`: the walk's linked file, when it already knows it
    /// (`Some(None)`: not linked); else it is looked up.
    pub(crate) fn element(&self, g: &Obj<'p>, path: &[String], inherited: Option<Option<String>>) -> PyResult<Option<Element>> {
        let own = json_of(&g.getattr("ifc")?)?;
        let copy = self.copies.read(g)?;
        let has_record = own.as_object().is_some_and(|o| !o.is_empty());
        if !has_record && copy.is_none() {
            return Ok(None);
        }
        let record = effective(&own, &self.types);
        let uid = path.last().map(String::as_str).unwrap_or("");
        let type_name = match own["type"].as_str() {
            Some(k) => self.types[k]["name"].as_str().unwrap_or(k).to_owned(),
            // A live member: its section.
            None => self.copies.member_type(uid).unwrap_or_default(),
        };
        let tag = g.getattr_opt("layer")?.filter(|l| !l.is_none()).map(|l| l.str().map(|s| s.to_string())).transpose()?;
        let tags: Vec<String> = tag.into_iter().filter(|t| !t.is_empty()).map(|t| self.tag_names.get(&t).cloned().unwrap_or(t)).collect();
        let linked = match inherited {
            Some(l) => l,
            None => linked_name(g)?,
        };
        let locked = if self.read_only {
            Some("This document is read-only".to_owned())
        } else if self.scene.call_method1("entity_locked", (g,))?.is_truthy()? {
            Some("It is locked: unlock it to edit".to_owned())
        } else {
            None
        };
        Ok(Some(Element {
            key: path.join("/"),
            uid: path.last().cloned().unwrap_or_default(),
            name: g.getattr("name")?.extract::<Option<String>>()?.unwrap_or_default(),
            class: record["class"].as_str().unwrap_or("").to_owned(),
            record,
            tags,
            type_name,
            copy,
            linked,
            host: None,
            quantities: BTreeMap::new(),
            locked,
        }))
    }

    /// The element a hosted copy sits in.
    fn host(&self, g: &Obj<'p>) -> PyResult<Option<Box<Element>>> {
        let ext = g.getattr("ext")?;
        if ext.is_none() {
            return Ok(None);
        }
        let host = ext.call_method1("get", ("wall_host",))?;
        if host.is_none() {
            return Ok(None);
        }
        let wall = crate::hosted_openings::resolve_host(&self.scene, &host)?;
        if wall.is_none() {
            return Ok(None);
        }
        let path: Vec<String> = self.scene.call_method1("occurrence_path", (&wall,))?.extract().unwrap_or_default();
        Ok(self.element(&wall, &path, None)?.map(Box::new))
    }
}

/// The linked file `g` comes from: its own or an ancestor's link.
pub(crate) fn linked_name(g: &Obj<'_>) -> PyResult<Option<String>> {
    Ok(match crate::model::links::linked_ancestor(g)? {
        Some(wrapper) => Some(link_label(&wrapper)?),
        None => None,
    })
}

fn link_label(wrapper: &Obj<'_>) -> PyResult<String> {
    Ok(match crate::model::links::link_of(wrapper)? {
        Some(rec) => crate::model::links::stem(&rec.get_item("path")?)?,
        None => wrapper.getattr("name")?.extract::<Option<String>>()?.unwrap_or_else(|| "a linked file".into()),
    })
}

/// Every listed element of the scene, in tree order.
pub(crate) fn collect(scene: &Obj<'_>, s: &Schedule) -> PyResult<Vec<Element>> {
    let reader = Reader::new(scene)?;
    let condition = if s.lists.is_empty() { None } else { Some(Condition::parse(&s.lists).map_err(|e| super::err(e.expected))?) };
    let needs_host = s.columns.iter().any(|c| matches!(c.field, Field::Role(..)));
    let mut out = Vec::new();
    // Each entry carries the linked file of the links above it.
    let mut stack: Vec<(Obj<'_>, Vec<String>, Option<String>)> = Vec::new();
    let top: Vec<Obj<'_>> = scene.getattr("groups")?.try_iter()?.collect::<PyResult<_>>()?;
    for g in top.into_iter().rev() {
        let uid: String = g.getattr("uid")?.extract().unwrap_or_default();
        stack.push((g, vec![uid], None));
    }
    let mut groups_of = Vec::new();
    while let Some((g, path, above)) = stack.pop() {
        let linked = match above {
            Some(l) => Some(l),
            None if crate::model::links::is_linked(&g)? => Some(link_label(&g)?),
            None => None,
        };
        if let Some(mut el) = reader.element(&g, &path, Some(linked.clone()))? {
            if (s.linked || el.linked.is_none()) && listed(condition.as_ref(), &el) {
                if needs_host {
                    el.host = reader.host(&g)?;
                }
                out.push(el);
                groups_of.push(g.clone());
            }
        }
        let kids = g.getattr_opt("children")?;
        if let Some(kids) = kids.filter(|k| !k.is_none()) {
            let kids: Vec<Obj<'_>> = kids.try_iter()?.collect::<PyResult<_>>()?;
            for k in kids.into_iter().rev() {
                let uid: String = k.getattr("uid")?.extract().unwrap_or_default();
                let mut p = path.clone();
                p.push(uid);
                stack.push((k, p, linked.clone()));
            }
        }
    }
    if s.needs_quantities() && !out.is_empty() {
        quantities(scene, &mut out, &groups_of)?;
    }
    Ok(out)
}

/// The takeoff's values for the listed elements (`core/bim.py`
/// `collect_objects` with a memo kept on the scene, so an edit re-measures
/// only what it touched).
fn quantities(scene: &Obj<'_>, elements: &mut [Element], groups: &[Obj<'_>]) -> PyResult<()> {
    let py = scene.py();
    let bim = py.import("core.bim")?;
    let memo = match scene.getattr_opt("_schedule_qty_memo")? {
        Some(m) if !m.is_none() => m,
        _ => {
            let m = pyo3::types::PyDict::new(py).into_any();
            scene.setattr("_schedule_qty_memo", &m)?;
            m
        }
    };
    let objects = bim.call_method1("collect_objects", (scene, &memo))?;
    let mut by_group: BTreeMap<usize, Obj<'_>> = BTreeMap::new();
    for o in objects.try_iter()? {
        let o = o?;
        if let Some(g) = o.call_method1("get", ("group",)).ok().filter(|g| !g.is_none()) {
            by_group.insert(g.as_ptr() as usize, o);
        }
    }
    for (el, g) in elements.iter_mut().zip(groups) {
        let Some(o) = by_group.get(&(g.as_ptr() as usize)) else { continue };
        let measured = bim.call_method1("object_quantities", (o,))?;
        let metrado = measured.get_item(2)?;
        el.quantities.insert("area_m2".into(), json_of(&o.get_item("area")?)?);
        el.quantities.insert("volume_m3".into(), json_of(&o.get_item("volume")?)?);
        el.quantities.insert("metrado".into(), json_of(&metrado.get_item(0)?)?);
        el.quantities.insert("unit".into(), json_of(&metrado.get_item(1)?)?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::component::ParamFact;

    fn door(key: &str, mark: &str, ty: &str, w: f64, linked: Option<&str>) -> Element {
        let width = ParamFact { key: "W".into(), label: "Width".into(), kind: "length".into(), unit: "mm".into(), number: Some(w),
                                column: Some("W".into()), range: Some((600.0, 1200.0)), ..Default::default() };
        let leaf = ParamFact { key: "leaf".into(), label: "Leaf".into(), kind: "length".into(), unit: "mm".into(), number: Some(w - 80.0),
                               formula: Some("W - 2 * frame".into()), ..Default::default() };
        let fire = ParamFact { key: "rating".into(), label: "Rating".into(), kind: "text".into(), text: Some("EI30".into()), ..Default::default() };
        Element {
            key: key.into(), uid: key.rsplit('/').next().unwrap().into(), name: mark.into(), class: "IfcDoor".into(),
            record: json!({"class": "IfcDoor", "storey": "Ground", "psets": {"Pset_DoorCommon": {"FireRating": {"kind": "text", "value": "EI30"}}}}),
            tags: vec!["Doors".into()],
            copy: Some(CopyFacts { template: "t1".into(), template_name: "Door".into(), type_id: Some(ty.into()), type_name: format!("Door {ty}"),
                                   type_label: ty.into(), params: vec![width, leaf, fire], ..Default::default() }),
            linked: linked.map(String::from),
            ..Default::default()
        }
    }

    fn schedule(v: Value) -> Schedule {
        let mut base = json!({"format": "built.schedule", "v": 1, "name": "Doors", "lists": "class == 'IfcDoor'",
            "columns": [{"key": "mark", "title": "Mark", "field": "copy.name", "sort": "asc", "total": "count"},
                        {"key": "type", "title": "Type", "field": "type.name"},
                        {"key": "w", "title": "Width", "field": "param.W", "total": "sum"},
                        {"key": "leaf", "title": "Leaf", "field": "param.leaf"},
                        {"key": "fire", "title": "Fire", "field": "pset.Pset_DoorCommon.FireRating"},
                        {"key": "storey", "title": "Storey", "field": "storey"}]});
        for (k, x) in v.as_object().unwrap() {
            base[k] = x.clone();
        }
        Schedule::parse(&base).unwrap()
    }

    fn doors() -> Vec<Element> {
        vec![door("a/d10", "D10", "900", 900.0, None), door("a/d9", "D9", "900", 900.0, None), door("b/d2", "D2", "1000", 1000.0, None),
             door("l/x/d1", "D1", "900", 900.0, Some("Annex"))]
    }

    #[test]
    fn rows_sort_naturally_with_sources_and_totals() {
        let t = table(&schedule(json!({})), &doors());
        let marks: Vec<&str> = t.groups[0].rows.iter().map(|r| r.cells[0].text.as_str()).collect();
        assert_eq!(marks, ["D1", "D2", "D9", "D10"]);
        let d9 = &t.groups[0].rows[2];
        assert_eq!(d9.key, "a/d9");
        let sources: Vec<Source> = d9.cells.iter().map(|c| c.source).collect();
        // The six columns, then Source (one door is linked).
        assert_eq!(sources, [Source::Copy, Source::Computed, Source::Type, Source::Formula, Source::Copy, Source::Computed, Source::Computed]);
        assert_eq!(d9.cells[2].reason, "Width is set by the type 900");
        assert!(d9.cells[3].reason.contains("W - 2 * frame"));
        assert_eq!(d9.cells[4].text, "EI30");
        // A linked row is read-only and names its file; Source is added.
        let d1 = &t.groups[0].rows[0];
        assert_eq!(d1.linked.as_deref(), Some("Annex"));
        assert!(d1.cells[..6].iter().all(|c| !c.source.editable()));
        assert!(d1.cells[0].reason.contains("Annex"));
        assert_eq!(t.columns.last().unwrap().key, "source");
        let untitled = schedule(json!({"columns": [{"field": "param.W"}, {"field": "copy.name"}]}));
        assert_eq!(table(&untitled, &doors()).columns.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["Width", "Name", "Source"]);
        assert_eq!(d1.cells[6].text, "Annex");
        assert_eq!(t.totals[0], "4");
        assert_eq!(t.totals[2], "3700");
        assert_eq!(t.count, 4);
        // Leaving linked files out, or hiding the Source column.
        assert_eq!(table(&schedule(json!({"scope": {"linked": true, "source": false}})), &doors()).columns.len(), 6);
    }

    #[test]
    fn rows_per_type_group_count_and_say_varies() {
        let mut els = doors();
        els[1].name = "D9".into();
        els[1].copy.as_mut().unwrap().params[2].text = Some("EI60".into());
        let s = schedule(json!({"rows": "type", "group": ["storey"],
            "columns": [{"key": "type", "field": "type.name", "sort": "asc"}, {"key": "n", "field": "count", "total": "count"},
                        {"key": "w", "field": "param.W", "total": "sum"}, {"key": "rating", "field": "param.rating"},
                        {"key": "storey", "field": "storey"}]}));
        let t = table(&s, &els[..3]);
        assert_eq!(t.groups.len(), 1);
        assert_eq!(t.groups[0].label, "Ground");
        let rows = &t.groups[0].rows;
        assert_eq!(rows.iter().map(|r| (r.cells[0].text.as_str(), r.count)).collect::<Vec<_>>(), [("Door 900", 2), ("Door 1000", 1)]);
        assert_eq!(rows[0].cells[1].text, "2");
        assert_eq!(rows[0].cells[2].source, Source::Type);
        assert_eq!((rows[0].cells[3].text.as_str(), rows[0].cells[3].source), ("varies", Source::Varies));
        assert_eq!(rows[0].elements, ["a/d10", "a/d9"]);
        assert_eq!(rows[1].cells[3].source, Source::Copy);
        assert_eq!(t.totals[1], "3");
        assert_eq!(t.totals[2], "2800");
        assert_eq!(t.groups[0].totals[2], "2800");
    }

    #[test]
    fn the_condition_reads_classes_tags_and_parameters() {
        let s = schedule(json!({"lists": "class == 'IfcDoor' and W > 950 and not tag has 'Demolition'"}));
        let c = Condition::parse(&s.lists).unwrap();
        let els = doors();
        assert_eq!(els.iter().filter(|e| listed(Some(&c), e)).count(), 1);
        let mut gone = els[2].clone();
        gone.tags.push("Demolition".into());
        assert!(!listed(Some(&c), &gone));
        let mut wall = els[0].clone();
        wall.copy = None;
        wall.class = "IfcWall".into();
        assert!(!listed(Some(&c), &wall));
        assert!(listed(None, &wall));
    }

    #[test]
    fn a_record_takes_its_type_defaults_under_its_own() {
        let types = json!({"T1": {"name": "Door type", "ifc_class": "IfcDoor", "psets": {"P": {"a": 1, "b": 2}}}});
        let r = effective(&json!({"type": "T1", "psets": {"P": {"b": 3}}}), &types);
        assert_eq!(r["class"], "IfcDoor");
        assert_eq!(r["psets"]["P"], json!({"a": 1, "b": 3}));
    }

    #[test]
    fn a_step_stales_a_table_only_when_it_can_change_it() {
        let t = table(&schedule(json!({})), &doors()).to_json();
        let step = |p: Value| json!({"complete": true, "placements": p, "tags": {}});
        assert!(!stale(&t, &step(json!({"modified": ["other"]}))));
        assert!(stale(&t, &step(json!({"modified": ["d9"]}))));
        assert!(stale(&t, &step(json!({"created": ["n"]}))));
        assert!(stale(&t, &json!({"complete": false})));
        assert!(!stale(&t, &json!({"complete": true, "placements": {}, "tags": {"modified": ["k"]}})));
    }
}
