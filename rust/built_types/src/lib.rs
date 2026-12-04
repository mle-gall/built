// SPDX-License-Identifier: GPL-3.0-or-later
//! Types: a key/value table on a parametric Library item.
//!
//! Any item that has parameters (a profile series such as HEA, a door
//! component, a preset, a junction detail) may carry a **type table**:
//!
//! - **columns** are its parameters: a `key` (used in expressions and CSV),
//!   a shown `label`, a `kind` (length, count, number, text, choice,
//!   material), a `unit`, a `pick` order when the column is one of the keys
//!   a type is picked by, what it `drives` (the item parameter it sets; a
//!   column that drives nothing is data for records and schedules), and the
//!   values it allows;
//! - **rows** are the named types: a stable `id` that never changes for the
//!   life of the type, the `values`, searchable `aliases`, a `source` and a
//!   `provisional` flag.
//!
//! A placed object keeps a [`TypeRef`]: the item, the type id and a copy of
//! the type's values, so it reads, schedules and re-sizes junctions without
//! the Library, and knows when one of its values was edited (Custom).
//!
//! The item row stores the table as `"types": {"v": 1, "label", "name",
//! "columns": [...], "rows": [...]}` (docs/general-base.md, Types).
pub mod hosting;
pub mod kinds;
pub mod problems;
pub mod words;

pub mod completion;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};

fn is_zero(n: &u32) -> bool {
    *n == 0
}
fn is_false(b: &bool) -> bool {
    !*b
}

/// What a column holds: it decides the editor and the validation.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A distance in the column's unit (mm by default).
    Length,
    /// A whole number (bolt rows, leaves).
    Count,
    /// Any other quantity in the column's unit (kg/m, cm², cm⁴).
    Number,
    #[default]
    Text,
    /// One of the column's `choices` (a grade, a schedule).
    Choice,
    /// A Library material by name.
    Material,
}
impl Kind {
    pub fn all() -> [Kind; 6] {
        [Kind::Length, Kind::Count, Kind::Number, Kind::Text, Kind::Choice, Kind::Material]
    }
    pub fn word(self) -> &'static str {
        match self {
            Kind::Length => "length",
            Kind::Count => "count",
            Kind::Number => "number",
            Kind::Text => "text",
            Kind::Choice => "choice",
            Kind::Material => "material",
        }
    }
    pub fn parse(word: &str) -> Option<Kind> {
        Kind::all().into_iter().find(|k| k.word().eq_ignore_ascii_case(word.trim()))
    }
    pub fn numeric(self) -> bool {
        matches!(self, Kind::Length | Kind::Count | Kind::Number)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Column {
    pub key: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    pub kind: Kind,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub unit: String,
    /// 0: not a pick key; otherwise its order among the pick keys (1 first).
    #[serde(skip_serializing_if = "is_zero")]
    pub pick: u32,
    /// The item parameter this column sets (`height`, `width`, `flange`…);
    /// empty for data columns.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub drives: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    /// Derived from the others (mass from the drawn section): shown grey,
    /// never typed, ignored when a CSV brings it.
    #[serde(skip_serializing_if = "is_false")]
    pub computed: bool,
    /// Shown only with "Show all columns" (second moments, moduli).
    #[serde(skip_serializing_if = "is_false")]
    pub more: bool,
}
impl Column {
    pub fn shown(&self) -> &str {
        if self.label.is_empty() {
            &self.key
        } else {
            &self.label
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Draft {
    pub reason: String,
    pub rev: u64,
    pub was_hidden: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct TypeRow {
    /// Stable for the type's whole life: placed objects and junction rules
    /// store it, so a corrected value never changes what they point at.
    pub id: String,
    pub values: BTreeMap<String, Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// Where the value came from (a source id of the pack's sources.json).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
    #[serde(skip_serializing_if = "is_false")]
    pub provisional: bool,
    /// Kept out of pickers (a soft delete): placed objects stay valid.
    #[serde(skip_serializing_if = "is_false")]
    pub hidden: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft: Option<Draft>,
    /// An addition kept beside the item's own rows, by its destination
    /// (`model`, `project`, `mine`, `shared:<name>`); empty for the item's
    /// own rows.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub origin: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Table {
    pub v: u32,
    /// The key column's header: Size, NPS × Sch, W × H, b × h. Empty: the
    /// pick columns' own labels joined with ×.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// How a type is named: `{item}` and column keys in braces; empty:
    /// `{item} ` followed by the key label ("HEA 200").
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub columns: Vec<Column>,
    pub rows: Vec<TypeRow>,
}
impl Default for Table {
    fn default() -> Self {
        Self { v: 1, label: String::new(), name: String::new(), columns: Vec::new(), rows: Vec::new() }
    }
}

// ------------------------------------------------------------------ text

/// The form searches compare: case, spaces, dots, × and * ignored, so
/// "hea200", "HEA 200" and "H E A 2 0 0" are one text; "w12x26" reads
/// "W12 × 26". Decimal points inside numbers are kept ("2.5" ≠ "25").
pub fn norm(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '×' | 'X' | 'x' => out.push('x'),
            '.' | ',' => {
                let digit = |j: Option<&char>| j.is_some_and(|c| c.is_ascii_digit());
                if i > 0 && digit(chars.get(i - 1)) && digit(chars.get(i + 1)) {
                    out.push('.');
                }
            }
            // A fraction keeps its stroke ("1/2" ≠ "12"), as a mixed number
            // keeps its dash ("1-1/2" ≠ "11/2").
            '/' | '-' if i > 0 && chars[i - 1].is_ascii_digit() && chars.get(i + 1).is_some_and(|c| c.is_ascii_digit())
                && (c == '/' || chars[i + 1..].iter().take_while(|c| c.is_ascii_digit()).count() < chars.len() - i - 1 && chars[i + 1..].iter().skip_while(|c| c.is_ascii_digit()).next() == Some(&'/')) => out.push(c),
            c if c.is_whitespace() || matches!(c, '*' | '-' | '_' | '/' | '·') => {}
            c => out.extend(c.to_lowercase()),
        }
    }
    out
}

/// A value as shown: whole numbers without a decimal point, others with up
/// to three decimals, text as is.
pub fn show(v: &Value) -> String {
    match v {
        Value::Number(n) => n.as_f64().map(show_number).unwrap_or_default(),
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    }
}
pub fn show_number(n: f64) -> String {
    if (n - n.round()).abs() < 1e-9 {
        format!("{:.0}", n)
    } else {
        let s = format!("{:.3}", n);
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

/// The number a value reads as: itself, a numeric string, or the first
/// number in a text key ("W12" → 12, "NPS 2½" → 2).
pub fn number_of(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let t = s.trim();
            t.parse().ok().or_else(|| {
                let start = t.find(|c: char| c.is_ascii_digit())?;
                let rest = &t[start..];
                let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(rest.len());
                rest[..end].parse().ok()
            })
        }
        _ => None,
    }
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Num(u64, u64),
    Text(String),
}
/// "1-1/2" → "1.5", "3/4" → "0.75": fractions sort by their value.
fn decimal_fractions(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let digits = |from: usize| chars[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    while i < chars.len() {
        let starts = chars[i].is_ascii_digit() && (i == 0 || !chars[i - 1].is_ascii_digit() && chars[i - 1] != '.');
        if starts {
            let a = digits(i);
            let whole: f64 = chars[i..i + a].iter().collect::<String>().parse().unwrap_or(0.);
            let mut j = i + a;
            let mut value = None;
            let frac = |at: usize| -> Option<(f64, usize)> {
                let n = digits(at);
                if n == 0 || chars.get(at + n) != Some(&'/') {
                    return None;
                }
                let d = digits(at + n + 1);
                if d == 0 {
                    return None;
                }
                let num: f64 = chars[at..at + n].iter().collect::<String>().parse().ok()?;
                let den: f64 = chars[at + n + 1..at + n + 1 + d].iter().collect::<String>().parse().ok()?;
                (den > 0.).then_some((num / den, n + 1 + d))
            };
            if chars.get(j) == Some(&'-') {
                if let Some((f, len)) = frac(j + 1) {
                    value = Some(whole + f);
                    j += 1 + len;
                }
            } else if chars.get(j) == Some(&'/') {
                if let Some((f, len)) = frac(i) {
                    value = Some(f);
                    j = i + len;
                }
            }
            if let Some(v) = value {
                out.push_str(&format!("{v:.6}"));
                i = j;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}
fn natural(text: &str) -> Vec<Part> {
    let text = &decimal_fractions(text);
    let mut out = Vec::new();
    let mut digits = String::new();
    let mut letters = String::new();
    let flush_num = |digits: &mut String, out: &mut Vec<Part>| {
        if !digits.is_empty() {
            let (whole, frac) = digits.split_once('.').unwrap_or((digits.as_str(), ""));
            let frac = format!("{frac:0<6}");
            out.push(Part::Num(whole.parse().unwrap_or(u64::MAX), frac[..6].parse().unwrap_or(0)));
            digits.clear();
        }
    };
    for c in text.chars() {
        if c.is_ascii_digit() || (c == '.' && !digits.is_empty() && !digits.contains('.')) {
            if !letters.is_empty() {
                out.push(Part::Text(std::mem::take(&mut letters).to_lowercase()));
            }
            digits.push(c);
        } else {
            flush_num(&mut digits, &mut out);
            if !c.is_whitespace() {
                letters.push(c);
            }
        }
    }
    flush_num(&mut digits, &mut out);
    if !letters.is_empty() {
        out.push(Part::Text(letters.to_lowercase()));
    }
    out
}
/// Numbers in order of size ("IPE 80" before "IPE 100").
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    natural(a).cmp(&natural(b)).then_with(|| a.cmp(b))
}

/// Where a search hit ranks in any searched list (presets, profiles,
/// details, components, the Library): a hit in the name above a hit only
/// in the rest (pack, material, class, description). Lower is better; None
/// when neither holds every typed word.
///
/// 0 the name is what was typed, 1 the name starts with it, 2 every word
/// starts a word of the name, 3 the name holds every word, 4 the words are
/// found only with the rest's help. An empty query ranks every row 4.
pub fn search_rank(name: &str, rest: &str, query: &str) -> Option<u8> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some(4);
    }
    let n = name.trim().to_lowercase();
    let words: Vec<&str> = q.split_whitespace().collect();
    let name_words: Vec<&str> = n.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    if n == q {
        Some(0)
    } else if n.starts_with(&q) {
        Some(1)
    } else if words.iter().all(|w| name_words.iter().any(|nw| nw.starts_with(w))) {
        Some(2)
    } else if words.iter().all(|w| n.contains(w)) {
        Some(3)
    } else {
        let all = format!("{n} {}", rest.to_lowercase());
        words.iter().all(|w| all.contains(w)).then_some(4)
    }
}

// ---------------------------------------------------------------- filters

/// What a filter field takes: a value, a range (200–300), or a bound.
#[derive(Clone, Debug, PartialEq)]
pub enum Filter {
    Any,
    Equals(String),
    Range(f64, f64),
    AtLeast(f64),
    AtMost(f64),
}
impl Filter {
    pub fn parse(text: &str) -> Filter {
        let t = text.trim();
        if t.is_empty() || t.eq_ignore_ascii_case("any") {
            return Filter::Any;
        }
        let num = |s: &str| s.trim().replace(',', ".").parse::<f64>().ok();
        for (prefix, at_least) in [("≥", true), (">=", true), (">", true), ("≤", false), ("<=", false), ("<", false)] {
            if let Some(rest) = t.strip_prefix(prefix) {
                if let Some(n) = num(rest) {
                    return if at_least { Filter::AtLeast(n) } else { Filter::AtMost(n) };
                }
            }
        }
        for sep in ['–', '—', '-', '…'] {
            if let Some((a, b)) = t.split_once(sep) {
                if let (Some(a), Some(b)) = (num(a), num(b)) {
                    return Filter::Range(a.min(b), a.max(b));
                }
            }
        }
        if let Some((a, b)) = t.split_once("..") {
            if let (Some(a), Some(b)) = (num(a), num(b)) {
                return Filter::Range(a.min(b), a.max(b));
            }
        }
        Filter::Equals(t.to_owned())
    }
    pub fn words(&self) -> String {
        match self {
            Filter::Any => String::new(),
            Filter::Equals(s) => s.clone(),
            Filter::Range(a, b) => format!("{}–{}", show_number(*a), show_number(*b)),
            Filter::AtLeast(n) => format!("≥ {}", show_number(*n)),
            Filter::AtMost(n) => format!("≤ {}", show_number(*n)),
        }
    }
    pub fn matches(&self, v: &Value) -> bool {
        let n = number_of(v);
        match self {
            Filter::Any => true,
            Filter::Equals(s) => {
                let want = norm(s);
                let have = norm(&show(v));
                have == want
                    || (have.starts_with(&want) && !want.is_empty() && !want.chars().all(|c| c.is_ascii_digit()))
                    || (s.trim().parse::<f64>().ok().zip(n).is_some_and(|(a, b)| (a - b).abs() < 1e-9))
            }
            Filter::Range(a, b) => n.is_some_and(|n| n >= a - 1e-9 && n <= b + 1e-9),
            Filter::AtLeast(a) => n.is_some_and(|n| n >= a - 1e-9),
            Filter::AtMost(b) => n.is_some_and(|n| n <= b + 1e-9),
        }
    }
}

/// A quick filter shown above the list, made from the column's own values.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Chip {
    pub label: String,
    /// The filter text the chip sets (the field's grammar).
    pub filter: String,
}

// ---------------------------------------------------------------- search

/// How a type matched a search, best first.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum How {
    /// The type's name ("HEA 200" for "hea200").
    Exact,
    /// One of its aliases ("HE 200 A").
    Alias,
    /// Its key alone ("200"): listed after the exact hits.
    Key,
    /// Starts with the search.
    Prefix,
    /// Contains it.
    Contains,
}
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Hit {
    pub row: usize,
    pub how: How,
    /// The alias that matched, for "also HE 200 A".
    #[serde(skip_serializing_if = "String::is_empty")]
    pub alias: String,
}

// ------------------------------------------------------------ validation

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Problem {
    /// The row's index (0-based) in the table or the CSV's data rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row: Option<usize>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub column: String,
    pub message: String,
}

// -------------------------------------------------------------- placed

/// What a placed object keeps of its type: enough to show it, schedule it,
/// size junctions from it and tell an edited value (Custom) apart.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct TypeRef {
    /// The item's uid (16 hex for presets and pack rows).
    pub item: String,
    /// The type's id in the item's table.
    pub id: String,
    /// The type's full name ("HEA 200", "W12 × 26").
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The item's name ("HEA").
    #[serde(skip_serializing_if = "String::is_empty")]
    pub item_name: String,
    /// The key alone ("200", "W12 × 26").
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// The type's values when it was picked, by column key.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, Value>,
    /// Column key → the item parameter it drives.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub drives: BTreeMap<String, String>,
}

/// A value of a placed object that differs from its type's.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Edit {
    pub key: String,
    pub param: String,
    pub listed: f64,
    pub now: f64,
}

impl TypeRef {
    /// The driven values that differ from the type's (the object is Custom).
    pub fn edits(&self, params: &BTreeMap<String, f64>) -> Vec<Edit> {
        let mut out = Vec::new();
        for (key, param) in &self.drives {
            let (Some(listed), Some(&now)) = (self.values.get(key).and_then(number_of), params.get(param)) else {
                continue;
            };
            if (listed - now).abs() > 1e-6 {
                out.push(Edit { key: key.clone(), param: param.clone(), listed, now });
            }
        }
        out
    }
    pub fn custom(&self, params: &BTreeMap<String, f64>) -> bool {
        !self.edits(params).is_empty()
    }
    /// The type's driven values written over `params` (Revert, a swap
    /// that takes the new type as listed).
    pub fn apply(&self, params: &mut BTreeMap<String, f64>) {
        for (key, param) in &self.drives {
            if let Some(v) = self.values.get(key).and_then(number_of) {
                params.insert(param.clone(), v);
            }
        }
    }
    /// The values as they are on the object: the driven ones read from its
    /// parameters (an edited tf is the plate's tf), the rest as listed.
    pub fn effective(&self, params: &BTreeMap<String, f64>) -> BTreeMap<String, Value> {
        let mut out = self.values.clone();
        for (key, param) in &self.drives {
            if let Some(v) = params.get(param) {
                out.insert(key.clone(), json!(v));
            }
        }
        out
    }
    /// "from 200" when edited, the key otherwise.
    pub fn shown(&self, params: &BTreeMap<String, f64>) -> String {
        if self.custom(params) {
            format!("from {}", self.label)
        } else {
            self.label.clone()
        }
    }
    /// A key for Save as type… suggested from what changed ("200 tf12").
    pub fn suggested_key(&self, params: &BTreeMap<String, f64>) -> String {
        let mut out = self.label.clone();
        for e in self.edits(params) {
            out.push_str(&format!(" {}{}", e.key, show_number(e.now)));
        }
        out
    }
}

// ------------------------------------------------------------------ table

impl Table {
    pub fn from_value(v: &Value) -> Result<Table, String> {
        let t: Table = serde_json::from_value(v.clone()).map_err(|e| format!("Invalid type table: {e}"))?;
        if t.v != 1 {
            return Err(format!("Unsupported type table version {}", t.v));
        }
        Ok(t)
    }
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
    pub fn column(&self, key: &str) -> Option<&Column> {
        self.columns.iter().find(|c| c.key == key)
    }
    /// The pick columns in their order.
    pub fn picks(&self) -> Vec<&Column> {
        let mut out: Vec<&Column> = self.columns.iter().filter(|c| c.pick > 0).collect();
        out.sort_by_key(|c| c.pick);
        if out.is_empty() {
            out.extend(self.columns.first());
        }
        out
    }
    /// The key column's header.
    pub fn key_header(&self) -> String {
        if !self.label.is_empty() {
            return self.label.clone();
        }
        self.picks().iter().map(|c| c.shown()).collect::<Vec<_>>().join(" × ")
    }
    /// The key of a row as shown: its pick values joined with ×.
    pub fn key_label(&self, row: &TypeRow) -> String {
        self.picks()
            .iter()
            .map(|c| row.values.get(&c.key).map(show).unwrap_or_default())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" × ")
    }
    pub fn type_name(&self, item: &str, row: &TypeRow) -> String {
        if self.name.is_empty() {
            let key = self.key_label(row);
            return if item.is_empty() { key } else { format!("{item} {key}") };
        }
        let mut out = self.name.replace("{item}", item);
        for c in &self.columns {
            let needle = format!("{{{}}}", c.key);
            if out.contains(&needle) {
                out = out.replace(&needle, &row.values.get(&c.key).map(show).unwrap_or_default());
            }
        }
        out
    }
    pub fn find(&self, id: &str) -> Option<(usize, &TypeRow)> {
        self.rows.iter().enumerate().find(|(_, r)| r.id == id)
    }
    /// The row an older file names by its catalogue key (`en/he200a`), or
    /// by its name ("HE 200 A") through the aliases.
    pub fn find_legacy(&self, item: &str, key: &str, name: &str) -> Option<(usize, &TypeRow)> {
        if let Some(hit) = self.find(key).filter(|_| !key.is_empty()) {
            return Some(hit);
        }
        let n = norm(name);
        if n.is_empty() {
            return None;
        }
        self.rows.iter().enumerate().find(|(_, r)| norm(&self.type_name(item, r)) == n || r.aliases.iter().any(|a| norm(a) == n))
    }
    /// Rows in pick-key order (natural: 80 before 100), additions with them.
    pub fn sorted(&self) -> Vec<usize> {
        let mut idx: Vec<usize> = (0..self.rows.len()).collect();
        let keys: Vec<String> = self.rows.iter().map(|r| self.key_label(r)).collect();
        idx.sort_by(|&a, &b| natural_cmp(&keys[a], &keys[b]));
        idx
    }
    /// The parameters a row sets (column `drives`).
    pub fn params(&self, row: &TypeRow) -> BTreeMap<String, f64> {
        self.columns
            .iter()
            .filter(|c| !c.drives.is_empty())
            .filter_map(|c| Some((c.drives.clone(), row.values.get(&c.key).and_then(number_of)?)))
            .collect()
    }
    pub fn type_ref(&self, item_uid: &str, item_name: &str, row: &TypeRow) -> TypeRef {
        TypeRef {
            item: item_uid.to_owned(),
            id: row.id.clone(),
            name: self.type_name(item_name, row),
            item_name: item_name.to_owned(),
            label: self.key_label(row),
            values: row.values.clone(),
            drives: self.columns.iter().filter(|c| !c.drives.is_empty()).map(|c| (c.key.clone(), c.drives.clone())).collect(),
        }
    }
    /// The range of a numeric column over the rows ("h 96 – 990 mm").
    pub fn span(&self, key: &str) -> Option<(f64, f64)> {
        let mut it = self.rows.iter().filter_map(|r| r.values.get(key).and_then(number_of));
        let first = it.next()?;
        Some(it.fold((first, first), |(lo, hi), v| (lo.min(v), hi.max(v))))
    }
    pub fn provisional(&self) -> usize {
        self.rows.iter().filter(|r| r.provisional).count()
    }

    /// Rows that pass every filter (column key → filter), hidden rows out
    /// unless asked for.
    pub fn filtered(&self, filters: &[(String, Filter)], with_hidden: bool) -> Vec<usize> {
        self.sorted()
            .into_iter()
            .filter(|&i| {
                let r = &self.rows[i];
                (with_hidden || !r.hidden)
                    && filters.iter().all(|(key, f)| match f {
                        Filter::Any => true,
                        _ => r.values.get(key).is_some_and(|v| f.matches(v)),
                    })
            })
            .collect()
    }

    /// Quick filters for a column: each value when there are few (W8, W10…
    /// a Schedule), otherwise about four ranges cut at the table's own
    /// values (100–180, 200–300…).
    pub fn chips(&self, key: &str) -> Vec<Chip> {
        let mut seen = BTreeSet::new();
        let mut values: Vec<&Value> = Vec::new();
        for i in self.sorted() {
            if let Some(v) = self.rows[i].values.get(key) {
                if !self.rows[i].hidden && seen.insert(show(v)) {
                    values.push(v);
                }
            }
        }
        if values.len() <= 1 {
            return Vec::new();
        }
        // Many values: ranges of their first number ("200 × 100 × 5" reads 200).
        let numeric: Vec<f64> = values.iter().filter_map(|v| number_of(v)).collect();
        if values.len() <= 12 || numeric.len() < values.len() {
            values.sort_by(|a, b| natural_cmp(&show(a), &show(b)));
            return values
                .iter()
                .take(12)
                .map(|v| Chip { label: show(v), filter: show(v) })
                .collect();
        }
        let mut sorted = numeric;
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
        sorted.dedup();
        let n = sorted.len();
        let parts = 4.min(n);
        let mut out = Vec::new();
        for p in 0..parts {
            let (a, b) = (p * n / parts, ((p + 1) * n / parts).max(p * n / parts + 1) - 1);
            let (lo, hi) = (sorted[a], sorted[b]);
            let label = if (lo - hi).abs() < 1e-9 { show_number(lo) } else { format!("{}–{}", show_number(lo), show_number(hi)) };
            out.push(Chip { label: label.clone(), filter: label });
        }
        out
    }

    /// The types a search finds, best first: the type's name or an alias
    /// exactly, then its key alone, then names that start with or contain
    /// the search.
    pub fn search(&self, item: &str, query: &str) -> Vec<Hit> {
        let q = norm(query);
        if q.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for i in self.sorted() {
            let r = &self.rows[i];
            if r.hidden {
                continue;
            }
            let name = norm(&self.type_name(item, r));
            let key = norm(&self.key_label(r));
            let alias = r.aliases.iter().find(|a| norm(a) == q);
            let how = if name == q {
                How::Exact
            } else if let Some(a) = alias {
                out.push(Hit { row: i, how: How::Alias, alias: a.clone() });
                continue;
            } else if key == q {
                How::Key
            } else if name.starts_with(&q) || r.aliases.iter().any(|a| norm(a).starts_with(&q)) {
                How::Prefix
            } else if name.contains(&q) || r.aliases.iter().any(|a| norm(a).contains(&q)) {
                How::Contains
            } else {
                continue;
            };
            out.push(Hit { row: i, how, alias: String::new() });
        }
        out.sort_by_key(|h| h.how);
        out
    }

    /// Every problem of the table, in words, by row.
    pub fn validate(&self) -> Vec<Problem> {
        validate_rows(&self.columns, &self.rows, &[])
    }

    // ------------------------------------------------------------- CSV

    /// The table as CSV with typed headers (`key##kind##unit`, Revit's type
    /// catalogue style), the pick keys first, then an id and aliases.
    pub fn to_csv(&self) -> String {
        let mut cols: Vec<&Column> = self.picks();
        for c in &self.columns {
            if !cols.iter().any(|p| p.key == c.key) {
                cols.push(c);
            }
        }
        let mut header: Vec<String> = cols.iter().map(|c| header_cell(c)).collect();
        header.push("aliases##text".into());
        header.push("id##text".into());
        let mut lines = vec![csv_line(&header)];
        for i in self.sorted() {
            let r = &self.rows[i];
            let mut cells: Vec<String> = cols.iter().map(|c| r.values.get(&c.key).map(show).unwrap_or_default()).collect();
            cells.push(r.aliases.join("; "));
            cells.push(r.id.clone());
            lines.push(csv_line(&cells));
        }
        lines.join("\n") + "\n"
    }

    /// Read a CSV into rows for this table's columns: headers are mapped by
    /// key or label (case ignored), computed columns ignored with a word,
    /// unknown columns offered as new columns, never dropped. Every problem
    /// is named by its row; rows with problems are listed in `bad`.
    pub fn import_csv(&self, text: &str, replace: bool) -> CsvImport {
        let delimiter = detect_delimiter(text);
        let records = parse_csv(text, delimiter);
        let mut out = CsvImport { delimiter, ..Default::default() };
        let Some((header, data)) = records.split_first() else {
            out.problems.push(Problem { row: None, column: String::new(), message: "The file is empty".into() });
            return out;
        };
        let mut columns = self.columns.clone();
        #[derive(Clone)]
        enum Target {
            Col(usize),
            Aliases,
            Id,
            Skip,
        }
        let mut targets = Vec::new();
        for cell in header {
            let mut parts = cell.split("##");
            let key = parts.next().unwrap_or("").trim().to_owned();
            let kind = parts.next().and_then(Kind::parse);
            let unit = parts.next().unwrap_or("").trim().to_owned();
            let lower = key.to_lowercase();
            if lower == "aliases" || lower == "alias" {
                out.mapping.push(Mapping { header: cell.clone(), to: "Aliases".into(), note: String::new() });
                targets.push(Target::Aliases);
                continue;
            }
            if lower == "id" {
                out.mapping.push(Mapping { header: cell.clone(), to: "id".into(), note: String::new() });
                targets.push(Target::Id);
                continue;
            }
            if key.is_empty() {
                targets.push(Target::Skip);
                continue;
            }
            let found = columns.iter().position(|c| c.key.eq_ignore_ascii_case(&key) || (!c.label.is_empty() && c.label.eq_ignore_ascii_case(&key)));
            match found {
                Some(i) if columns[i].computed => {
                    out.mapping.push(Mapping { header: cell.clone(), to: columns[i].shown().into(), note: "ignored (computed)".into() });
                    targets.push(Target::Skip);
                }
                Some(i) => {
                    out.mapping.push(Mapping { header: cell.clone(), to: columns[i].shown().into(), note: String::new() });
                    targets.push(Target::Col(i));
                }
                None => {
                    let col = Column { key: key.clone(), kind: kind.unwrap_or(Kind::Text), unit, ..Default::default() };
                    out.mapping.push(Mapping { header: cell.clone(), to: key.clone(), note: "new column".into() });
                    out.new_columns.push(col.clone());
                    columns.push(col);
                    targets.push(Target::Col(columns.len() - 1));
                }
            }
        }
        // A new column with no kind written takes the kind its values read as.
        for nc in &mut out.new_columns {
            let i = columns.iter().position(|c| c.key == nc.key).unwrap();
            let t = targets.iter().position(|t| matches!(t, Target::Col(c) if *c == i)).unwrap();
            let header_has_kind = header[t].split("##").nth(1).and_then(Kind::parse).is_some();
            if !header_has_kind && data.iter().all(|r| r.get(t).is_none_or(|v| v.trim().is_empty() || v.trim().parse::<f64>().is_ok())) {
                nc.kind = Kind::Number;
                columns[i].kind = Kind::Number;
            }
        }
        let table = Table { columns: columns.clone(), ..self.clone() };
        for (n, record) in data.iter().enumerate() {
            if record.iter().all(|c| c.trim().is_empty()) {
                continue;
            }
            let mut row = TypeRow::default();
            for (cell, target) in record.iter().zip(&targets) {
                let cell = cell.trim();
                match target {
                    Target::Aliases => row.aliases = cell.split([';', '|']).map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect(),
                    Target::Id => row.id = cell.to_owned(),
                    Target::Skip => {}
                    Target::Col(i) => {
                        if cell.is_empty() {
                            continue;
                        }
                        let c = &columns[*i];
                        let v = if c.kind.numeric() {
                            cell.replace(',', ".").parse::<f64>().map(|f| json!(f)).unwrap_or_else(|_| json!(cell))
                        } else {
                            json!(cell)
                        };
                        row.values.insert(c.key.clone(), v);
                    }
                }
            }
            if row.id.is_empty() {
                row.id = table.make_id(&row);
            }
            out.rows.push((n, row));
        }
        let existing: Vec<TypeRow> = if replace { Vec::new() } else { self.rows.clone() };
        let rows: Vec<TypeRow> = out.rows.iter().map(|(_, r)| r.clone()).collect();
        let lines: Vec<usize> = out.rows.iter().map(|(n, _)| *n).collect();
        for mut p in validate_rows(&columns, &rows, &existing) {
            if let Some(r) = p.row {
                let line = lines[r];
                p.row = Some(line);
                p.message = p.message.replacen(&format!("row {}", r + 1), &format!("row {}", line + 1), 1);
                out.bad.insert(line);
            }
            out.problems.push(p);
        }
        out.ready = out.rows.iter().filter(|(n, _)| !out.bad.contains(n)).count();
        out
    }

    /// A stable id for a new row: the item-independent form of its key.
    pub fn make_id(&self, row: &TypeRow) -> String {
        let base: String = norm(&self.key_label(row)).chars().filter(|c| c.is_ascii_alphanumeric() || *c == '.' ).collect();
        let base = if base.is_empty() { "type".to_owned() } else { base };
        let mut id = base.clone();
        let mut n = 2;
        while self.rows.iter().any(|r| r.id == id) {
            id = format!("{base}-{n}");
            n += 1;
        }
        id
    }

    /// The rows of a CSV import written into the table (ready rows only),
    /// with the new columns it brought.
    pub fn merge(&mut self, import: &CsvImport, replace: bool) {
        for c in &import.new_columns {
            if self.column(&c.key).is_none() {
                self.columns.push(c.clone());
            }
        }
        if replace {
            self.rows.clear();
        }
        for (n, row) in &import.rows {
            if !import.bad.contains(n) {
                let mut row = row.clone();
                if self.rows.iter().any(|r| r.id == row.id) {
                    row.id = self.make_id(&row);
                }
                self.rows.push(row);
            }
        }
    }
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Mapping {
    pub header: String,
    pub to: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
}
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct CsvImport {
    pub delimiter: char,
    pub mapping: Vec<Mapping>,
    pub new_columns: Vec<Column>,
    /// (data line, row): the line is 0 for the first row below the header.
    pub rows: Vec<(usize, TypeRow)>,
    pub problems: Vec<Problem>,
    pub bad: BTreeSet<usize>,
    pub ready: usize,
}
impl CsvImport {
    /// "8 rows · 5 ready · 3 to fix".
    pub fn summary(&self) -> String {
        let bad = self.rows.iter().filter(|(n, _)| self.bad.contains(n)).count();
        let mut s = format!("{} · {} ready", words::counted(self.rows.len(), "row"), self.ready);
        if bad > 0 {
            s.push_str(&format!(" · {bad} to fix"));
        }
        s
    }
}

fn header_cell(c: &Column) -> String {
    if c.unit.is_empty() {
        format!("{}##{}", c.key, c.kind.word())
    } else {
        format!("{}##{}##{}", c.key, c.kind.word(), c.unit)
    }
}
fn csv_line(cells: &[String]) -> String {
    cells
        .iter()
        .map(|c| {
            if c.contains([',', '"', '\n', ';']) {
                format!("\"{}\"", c.replace('"', "\"\""))
            } else {
                c.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}
fn detect_delimiter(text: &str) -> char {
    let first = text.lines().next().unwrap_or("");
    [',', ';', '\t']
        .into_iter()
        .max_by_key(|d| first.matches(*d).count())
        .filter(|d| first.contains(*d))
        .unwrap_or(',')
}
fn parse_csv(text: &str, d: char) -> Vec<Vec<String>> {
    let text = text.trim_start_matches('\u{feff}');
    let mut out = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    cell.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                cell.push(c);
            }
        } else if c == '"' && cell.trim().is_empty() {
            cell.clear();
            quoted = true;
        } else if c == d {
            row.push(std::mem::take(&mut cell));
        } else if c == '\n' || c == '\r' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(std::mem::take(&mut cell));
            out.push(std::mem::take(&mut row));
        } else {
            cell.push(c);
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        out.push(row);
    }
    out.retain(|r| !(r.len() == 1 && r[0].trim().is_empty()));
    out
}

fn kind_word(k: Kind) -> &'static str {
    match k {
        Kind::Length => "a length",
        Kind::Count => "a count",
        Kind::Number => "a number",
        _ => "a value",
    }
}
/// Problems of `rows` against `columns`; `existing` rows are only checked
/// for key clashes (rows already in the table when importing).
fn validate_rows(columns: &[Column], rows: &[TypeRow], existing: &[TypeRow]) -> Vec<Problem> {
    let mut out = Vec::new();
    let table = Table { columns: columns.to_vec(), ..Default::default() };
    let picks: Vec<&Column> = table.picks();
    let mut keys: HashMap<String, String> = HashMap::new();
    for r in existing {
        let k = norm(&table.key_label(r));
        keys.entry(k).or_insert_with(|| "the table".to_owned());
    }
    let mut ids: HashMap<&str, usize> = HashMap::new();
    for (i, r) in rows.iter().enumerate() {
        let at = format!("row {}", i + 1);
        let mut problem = |column: &str, message: String| out.push(Problem { row: Some(i), column: column.to_owned(), message: format!("{at}: {message}") });
        if r.id.is_empty() {
            problem("", "has no id".into());
        } else if let Some(j) = ids.insert(&r.id, i) {
            problem("", format!("id {} already used (row {})", r.id, j + 1));
        }
        for c in columns {
            let Some(v) = r.values.get(&c.key) else {
                if c.pick > 0 {
                    problem(&c.key, format!("{} is empty", c.shown()));
                }
                continue;
            };
            if c.computed {
                continue;
            }
            match c.kind {
                Kind::Length | Kind::Count | Kind::Number => {
                    let Some(n) = v.as_f64() else {
                        problem(&c.key, format!("{} “{}” is not {}", c.shown(), show(v), kind_word(c.kind)));
                        continue;
                    };
                    if c.kind == Kind::Count && (n.fract() != 0. || n < 0.) {
                        problem(&c.key, format!("{} “{}” is not a count", c.shown(), show(v)));
                    } else if c.kind == Kind::Length && n <= 0. {
                        problem(&c.key, format!("{} {} is not a length above 0", c.shown(), show(v)));
                    } else if c.min.is_some_and(|m| n < m - 1e-9) || c.max.is_some_and(|m| n > m + 1e-9) {
                        problem(&c.key, format!("{} {} is outside {}–{}", c.shown(), show(v), c.min.map(show_number).unwrap_or_default(), c.max.map(show_number).unwrap_or_default()));
                    } else if let Some(step) = c.step.filter(|s| *s > 0.) {
                        let base = c.min.unwrap_or(0.);
                        let k = (n - base) / step;
                        if (k - k.round()).abs() > 1e-6 {
                            problem(&c.key, format!("{} {} is not in steps of {}", c.shown(), show(v), show_number(step)));
                        }
                    }
                }
                Kind::Choice => {
                    let s = show(v);
                    if !c.choices.is_empty() && !c.choices.iter().any(|x| x == &s) {
                        problem(&c.key, format!("“{s}” is not a {} ({})", c.shown(), c.choices.join(", ")));
                    }
                }
                Kind::Material => {
                    if show(v).trim().is_empty() {
                        problem(&c.key, format!("{} names no material", c.shown()));
                    }
                }
                Kind::Text => {}
            }
        }
        if !picks.is_empty() {
            let label = table.key_label(r);
            let k = norm(&label);
            if !k.is_empty() {
                if let Some(other) = keys.get(&k) {
                    problem("", format!("{label} already exists ({other})"));
                } else {
                    keys.insert(k, format!("row {}", i + 1));
                }
            }
        }
    }
    out
}

// --------------------------------------------------------- many items

/// One item's best hit for a search across items (the Library's search).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ItemHit {
    pub how: How,
    /// The type it lands on; None when the item's name matched.
    pub row: Option<usize>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub alias: String,
    /// A near miss: same key in a series spelled close to the search
    /// ("HEAA 200", "HEB 200" for "hea200").
    pub near: bool,
}
/// The search split into its letters and its key ("hea200" → "hea", "200").
pub fn split_query(q: &str) -> (String, String) {
    let n = norm(q);
    let at = n.find(|c: char| c.is_ascii_digit()).unwrap_or(n.len());
    (n[..at].to_owned(), n[at..].to_owned())
}
/// How an item answers a search: a type exactly (or by alias), the item by
/// name, a near series with the same key, or a looser match.
pub fn item_hit(item: &str, aliases: &[String], table: Option<&Table>, query: &str) -> Option<ItemHit> {
    let q = norm(query);
    if q.is_empty() {
        return None;
    }
    let name = norm(item);
    if let Some(t) = table {
        let hits = t.search(item, query);
        if let Some(h) = hits.first().filter(|h| matches!(h.how, How::Exact | How::Alias)) {
            return Some(ItemHit { how: h.how, row: Some(h.row), alias: h.alias.clone(), near: false });
        }
        let (letters, key) = split_query(query);
        if !letters.is_empty() && !key.is_empty() && (name.starts_with(&letters) || letters.starts_with(&name)) {
            if let Some(i) = t.sorted().into_iter().find(|&i| !t.rows[i].hidden && norm(&t.key_label(&t.rows[i])) == key) {
                return Some(ItemHit { how: How::Prefix, row: Some(i), alias: String::new(), near: true });
            }
        }
        if name == q || aliases.iter().any(|a| norm(a) == q) {
            return Some(ItemHit { how: How::Exact, row: None, alias: String::new(), near: false });
        }
        if let Some(h) = hits.first() {
            return Some(ItemHit { how: h.how, row: Some(h.row), alias: h.alias.clone(), near: false });
        }
    } else if name == q || aliases.iter().any(|a| norm(a) == q) {
        return Some(ItemHit { how: How::Exact, row: None, alias: String::new(), near: false });
    }
    if name.starts_with(&q) {
        return Some(ItemHit { how: How::Prefix, row: None, alias: String::new(), near: false });
    }
    if name.contains(&q) || aliases.iter().any(|a| norm(a).contains(&q)) {
        return Some(ItemHit { how: How::Contains, row: None, alias: String::new(), near: false });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_hit_ranks_above_a_description_hit() {
        // `timb` armed a moulding whose material is Timber (council FL10).
        let moulding = search_rank("Rebated trim 30 × 20", "Moulding · Timber", "timb");
        let stud = search_rank("Timber stud", "Timber", "timb");
        assert_eq!(moulding, Some(4));
        assert_eq!(stud, Some(1));
        assert_eq!(search_rank("Timber stud", "", "timber stud"), Some(0));
        assert_eq!(search_rank("Glulam timber beam", "", "timb"), Some(2));
        assert_eq!(search_rank("Stud, timber", "", "tim st"), Some(2));
        assert_eq!(search_rank("Substructure", "", "struct"), Some(3));
        assert_eq!(search_rank("Joist", "Timber", "steel"), None);
        assert_eq!(search_rank("Joist", "", " "), Some(4));
    }

    fn hea() -> Table {
        let mut rows = Vec::new();
        for (size, h, b, tf) in [(160, 152., 160., 9.), (180, 171., 180., 9.5), (200, 190., 200., 10.), (220, 210., 220., 11.), (240, 230., 240., 12.), (1000, 990., 300., 31.)] {
            rows.push(TypeRow {
                id: format!("en/he{size}a"),
                values: BTreeMap::from([("size".into(), json!(size.to_string())), ("h".into(), json!(h)), ("b".into(), json!(b)), ("tf".into(), json!(tf)), ("mass".into(), json!(h * 0.2))]),
                aliases: vec![format!("HE {size} A"), format!("IPBl {size}")],
                provisional: true,
                ..Default::default()
            });
        }
        Table {
            label: "Size".into(),
            columns: vec![
                Column { key: "size".into(), label: "Size".into(), kind: Kind::Text, pick: 1, ..Default::default() },
                Column { key: "h".into(), kind: Kind::Length, unit: "mm".into(), drives: "height".into(), ..Default::default() },
                Column { key: "b".into(), kind: Kind::Length, unit: "mm".into(), drives: "width".into(), ..Default::default() },
                Column { key: "tf".into(), kind: Kind::Length, unit: "mm".into(), drives: "flange".into(), ..Default::default() },
                Column { key: "mass".into(), label: "kg/m".into(), kind: Kind::Number, unit: "kg/m".into(), computed: true, ..Default::default() },
            ],
            rows,
            ..Default::default()
        }
    }

    #[test]
    fn search_ignores_spaces_case_and_times_and_reads_aliases() {
        let t = hea();
        for q in ["hea200", "HEA 200", "Hea200"] {
            let hits = t.search("HEA", q);
            assert_eq!(t.rows[hits[0].row].id, "en/he200a", "{q}");
            assert_eq!(hits[0].how, How::Exact);
        }
        let hits = t.search("HEA", "HE 200 A");
        assert_eq!((t.rows[hits[0].row].id.as_str(), hits[0].how), ("en/he200a", How::Alias));
        let hits = t.search("HEA", "ipbl200");
        assert_eq!(t.rows[hits[0].row].id, "en/he200a");
        assert_eq!(norm("W12 × 26"), norm("w12x26"));
        assert_eq!(norm("2.5"), "2.5");
        assert_ne!(norm("2.5"), norm("25"));
        // The key alone lands on the row after the exact hits.
        let hits = t.search("HEA", "200");
        assert_eq!(hits[0].how, How::Key);
    }

    #[test]
    fn item_hits_rank_exact_then_near_series() {
        let t = hea();
        let hit = item_hit("HEA", &[], Some(&t), "hea200").unwrap();
        assert_eq!((hit.how, hit.near), (How::Exact, false));
        let mut heb = hea();
        heb.rows.iter_mut().for_each(|r| r.aliases.clear());
        let near = item_hit("HEB", &[], Some(&heb), "hea200");
        // HEB is not spelled from "hea": no near hit, only the looser key match.
        assert!(near.is_none_or(|h| !h.near));
        let near = item_hit("HEAA", &[], Some(&heb), "hea200").unwrap();
        assert!(near.near);
        assert!(item_hit("IPE", &[], None, "hea200").is_none());
        assert_eq!(item_hit("HEA", &[], Some(&t), "hea").unwrap().row, None);
    }

    #[test]
    fn filters_take_values_ranges_and_bounds() {
        let t = hea();
        let ids = |f: &str| -> Vec<String> { t.filtered(&[("size".into(), Filter::parse(f))], false).into_iter().map(|i| t.rows[i].id.clone()).collect() };
        assert_eq!(ids("200").len(), 1);
        assert_eq!(ids("200–300").len(), 3);
        assert_eq!(ids("200-300").len(), 3);
        assert_eq!(ids("≥ 240").len(), 2);
        assert_eq!(ids(">=240").len(), 2);
        assert_eq!(ids("≤180").len(), 2);
        assert_eq!(ids("").len(), 6);
        assert_eq!(Filter::parse("200–300").words(), "200–300");
        // Natural order: 1000 after 240.
        assert_eq!(t.sorted().last().map(|&i| t.rows[i].id.as_str()), Some("en/he1000a"));
        let w = Value::from("W12");
        assert!(Filter::parse("W12").matches(&w));
        assert!(Filter::parse("≤ 30").matches(&json!(26)));
    }

    #[test]
    fn chips_are_values_when_few_and_ranges_when_many() {
        let t = hea();
        let chips = t.chips("size");
        assert_eq!(chips.len(), 6);
        let mut big = hea();
        big.rows = (1..=24)
            .map(|i| TypeRow { id: format!("t{i}"), values: BTreeMap::from([("size".into(), json!((i * 20 + 80).to_string()))]), ..Default::default() })
            .collect();
        let chips = big.chips("size");
        assert_eq!(chips.len(), 4);
        assert_eq!(chips[0].label, "100–200");
        let mut tubes = hea();
        tubes.rows = (1..=30).map(|i| TypeRow { id: format!("t{i}"), values: BTreeMap::from([("size".into(), json!(format!("{} × 3", i * 10)))]), ..Default::default() }).collect();
        let tube_chips = tubes.chips("size");
        assert_eq!(tube_chips.len(), 4);
        assert_eq!(tubes.filtered(&[("size".into(), Filter::parse(&tube_chips[0].filter))], false).len(), 7);
        assert!(big.filtered(&[("size".into(), Filter::parse(&chips[1].filter))], false).len() >= 5);
    }

    #[test]
    fn a_placed_type_knows_its_edits_and_reverts() {
        let t = hea();
        let (_, row) = t.find("en/he200a").unwrap();
        let r = t.type_ref("0123456789abcdef", "HEA", row);
        assert_eq!((r.name.as_str(), r.label.as_str()), ("HEA 200", "200"));
        let mut params = t.params(row);
        assert_eq!(params["height"], 190.);
        assert!(!r.custom(&params));
        params.insert("flange".into(), 12.);
        assert_eq!(r.edits(&params)[0].key, "tf");
        assert_eq!(r.shown(&params), "from 200");
        assert_eq!(r.suggested_key(&params), "200 tf12");
        assert_eq!(r.effective(&params)["tf"], json!(12.));
        r.apply(&mut params);
        assert!(!r.custom(&params));
    }

    #[test]
    fn validation_names_every_bad_row() {
        let mut t = Table {
            columns: vec![
                Column { key: "b".into(), kind: Kind::Length, pick: 1, ..Default::default() },
                Column { key: "h".into(), kind: Kind::Length, pick: 2, min: Some(90.), max: Some(2000.), step: Some(45.), ..Default::default() },
                Column { key: "grade".into(), label: "Grade".into(), kind: Kind::Choice, choices: vec!["GL24h".into(), "GL28h".into(), "GL32h".into()], ..Default::default() },
            ],
            ..Default::default()
        };
        let csv = "b##length##mm,h##length##mm,grade,kg/m,supplier\n90,180,GL24h,7.3,Acme\n90,225,GL24h,9.1,Acme\n90,270,GL24h,10.9,\n140,360,GL24h,22.7,\n115,36O,GL24h,13.9,\n115,315,GL30x,16.3,\n140,360,GL28h,26.5,\n160,450,GL28h,33.1,\n";
        let imp = t.import_csv(csv, true);
        assert_eq!(imp.rows.len(), 8);
        assert_eq!(imp.ready, 5, "{:?}", imp.problems);
        assert_eq!(imp.summary(), "8 rows · 5 ready · 3 to fix");
        let words: Vec<&str> = imp.problems.iter().map(|p| p.message.as_str()).collect();
        assert!(words.iter().any(|w| w.contains("row 5") && w.contains("“36O” is not a length")), "{words:?}");
        assert!(words.iter().any(|w| w.contains("row 6") && w.contains("“GL30x” is not a Grade (GL24h, GL28h, GL32h)")), "{words:?}");
        assert!(words.iter().any(|w| w.contains("row 7") && w.contains("140 × 360 already exists (row 4)")), "{words:?}");
        assert!(imp.mapping.iter().any(|m| m.header == "supplier" && m.note == "new column"));
        assert!(imp.new_columns.iter().any(|c| c.key == "kg/m" && c.kind == Kind::Number));
        t.merge(&imp, true);
        assert_eq!(t.rows.len(), 5);
        assert!(t.column("supplier").is_some());
        assert!(t.validate().is_empty(), "{:?}", t.validate());
        // Round trip through CSV keeps every row and id.
        let csv = t.to_csv();
        assert!(csv.starts_with("b##length,h##length,grade##choice"), "{csv}");
        let again = t.import_csv(&csv, true);
        assert_eq!(again.ready, 5, "{:?}", again.problems);
        let ids: Vec<_> = again.rows.iter().map(|(_, r)| r.id.clone()).collect();
        let mut t_ids: Vec<_> = t.sorted().into_iter().map(|i| t.rows[i].id.clone()).collect();
        t_ids.sort();
        let mut sorted = ids.clone();
        sorted.sort();
        assert_eq!(sorted, t_ids);
        // A step that is not kept, a duplicate against existing rows when adding.
        let add = t.import_csv("b,h,grade\n90,200,GL24h\n90,180,GL24h\n", false);
        assert_eq!(add.ready, 0, "{:?}", add.problems);
        assert!(add.problems[0].message.contains("steps of 45"));
        assert!(add.problems[1].message.contains("already exists (the table)"));
    }

    #[test]
    fn fractions_stay_apart_and_sort_by_value() {
        assert_ne!(norm("1/2 × STD"), norm("12 × STD"));
        assert_ne!(norm("1-1/2"), norm("11/2"));
        assert_eq!(norm("HSS3-1/2X3-1/2"), norm("hss 3-1/2 x 3-1/2"));
        let mut v = vec!["12", "1-1/2", "1/2", "2", "3/4", "1"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["1/2", "3/4", "1", "1-1/2", "2", "12"]);
    }

    #[test]
    fn csv_detects_semicolons_and_quotes() {
        let t = hea();
        let imp = t.import_csv("Size;h;b;tf;aliases\n\"300\";290;300;14;\"HE 300 A; HEA300\"\n", false);
        assert_eq!(imp.delimiter, ';');
        assert_eq!(imp.ready, 1, "{:?}", imp.problems);
        assert_eq!(imp.rows[0].1.aliases, vec!["HE 300 A", "HEA300"]);
        assert_eq!(imp.rows[0].1.id, "300");
    }

    #[test]
    fn two_pick_keys_name_and_find_types() {
        let t = Table {
            name: "{depth} × {weight}".into(),
            columns: vec![
                Column { key: "depth".into(), label: "Depth".into(), pick: 1, ..Default::default() },
                Column { key: "weight".into(), label: "Weight".into(), kind: Kind::Number, unit: "lb/ft".into(), pick: 2, ..Default::default() },
            ],
            rows: vec![
                TypeRow { id: "aisc/w12x26".into(), values: BTreeMap::from([("depth".into(), json!("W12")), ("weight".into(), json!(26))]), ..Default::default() },
                TypeRow { id: "aisc/w12x30".into(), values: BTreeMap::from([("depth".into(), json!("W12")), ("weight".into(), json!(30))]), ..Default::default() },
                TypeRow { id: "aisc/w8x18".into(), values: BTreeMap::from([("depth".into(), json!("W8")), ("weight".into(), json!(18))]), aliases: vec!["W8X18".into()], ..Default::default() },
            ],
            ..Default::default()
        };
        assert_eq!(t.key_header(), "Depth × Weight");
        let (_, r) = t.find("aisc/w12x26").unwrap();
        assert_eq!(t.type_name("W", r), "W12 × 26");
        assert_eq!(t.rows[t.search("W", "w12x26")[0].row].id, "aisc/w12x26");
        assert_eq!(t.rows[t.search("W", "W8X18")[0].row].id, "aisc/w8x18");
        // Natural order: W8 before W12.
        assert_eq!(t.rows[t.sorted()[0]].id, "aisc/w8x18");
        let both = t.filtered(&[("depth".into(), Filter::parse("W12")), ("weight".into(), Filter::parse("≤ 26"))], false);
        assert_eq!(both.len(), 1);
        assert_eq!(t.find_legacy("W", "", "W12 × 30").map(|(_, r)| r.id.as_str()), Some("aisc/w12x30"));
    }
}
