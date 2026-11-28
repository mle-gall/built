//! A typed item's detail in the Library (docs/general-base.md, Types; board
//! A): the item, where it comes from, one primary Place <type>, and its type
//! list with a filter per pick key. The list itself is ui/kit/type_list.rs;
//! this builds it from the item's table and the sheet's state.
use super::{block, verb, Input, Item, PRIMARY};
use crate::ui::kit::type_list::{TypeChip, TypeCol, TypeFilter, TypeLine, TypeList};
use built_types::{show, show_number, Filter, Table};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;

/// What the sheet keeps for the type lists, per item key.
#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub struct State {
    /// The highlighted type of each item.
    pub cursor: HashMap<String, String>,
    /// Pick-key filters: item key → (column key → filter text).
    pub filters: HashMap<String, HashMap<String, String>>,
    /// The free field's text per item.
    pub field: HashMap<String, String>,
    /// The last type placed from each item (by item uid, kept in settings).
    pub last: HashMap<String, String>,
    /// Every column, not only the main ones.
    pub all: bool,
    /// Scroll the highlighted row into view on the next draw.
    pub reveal: bool,
    /// The item whose table is being edited (board D), and its open column.
    pub editing: String,
    pub column: String,
}

pub(crate) fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push('\u{2009}');
        }
        out.push(c);
    }
    out
}

/// The type list's rows: the filters, then the free field (a value, a range,
/// a bound or a name/alias search).
pub(crate) fn visible(t: &Table, item: &str, filters: &HashMap<String, String>, field: &str) -> Vec<usize> {
    let mut rows = t.filtered(&filters.iter().map(|(k, v)| (k.clone(), Filter::parse(v))).collect::<Vec<_>>(), false);
    let f = field.trim();
    if !f.is_empty() {
        let parsed = Filter::parse(f);
        let numeric = !matches!(parsed, Filter::Equals(_));
        let picks: Vec<String> = t.picks().iter().map(|c| c.key.clone()).collect();
        if numeric {
            rows.retain(|&i| picks.iter().any(|k| t.rows[i].values.get(k).is_some_and(|v| parsed.matches(v))));
        } else {
            let hits: Vec<usize> = t.search(item, f).into_iter().map(|h| h.row).collect();
            rows.retain(|i| hits.contains(i));
            rows.sort_by_key(|i| hits.iter().position(|h| h == i));
        }
    }
    rows
}

/// The type a sheet highlights: the one asked for, else the search's hit,
/// else the last used, else the middle of the list.
pub(crate) fn highlighted(t: &Table, e: &Item, st: &State, query: &str, rows: &[usize]) -> Option<String> {
    if !query.trim().is_empty() {
        if let Some(h) = built_types::item_hit(e.shown(), &e.aliases, Some(t), query).and_then(|h| h.row) {
            return Some(t.rows[h].id.clone());
        }
    }
    let wanted = st.cursor.get(&e.key).or_else(|| st.last.get(&e.collection_uid()));
    if let Some(id) = wanted.filter(|id| rows.iter().any(|&i| &t.rows[i].id == *id)) {
        return Some(id.clone());
    }
    rows.get(rows.len() / 2).map(|&i| t.rows[i].id.clone())
}

impl Item {
    /// The item's own uid (the preset row's), carried in `collection`.
    pub(crate) fn collection_uid(&self) -> String {
        self.collection.clone()
    }
}

/// Build a type list for an item's table. `main_only`: only the pick keys
/// and the columns not marked `more` (the popovers and the narrow detail).
#[allow(clippy::too_many_arguments)]
pub(crate) fn list(t: &Table, item_name: &str, key: &str, rows: &[usize], cursor: Option<&str>, current: Option<&str>, last: Option<&str>,
                   filters: &HashMap<String, String>, field: &str, all: bool, limit: usize) -> TypeList {
    let mut cols: Vec<&built_types::Column> = t.picks();
    for c in &t.columns {
        if !cols.iter().any(|p| p.key == c.key) && (all || !c.more) {
            cols.push(c);
        }
    }
    let mut cols: Vec<&built_types::Column> = cols.into_iter().take(if limit > 0 { limit } else { usize::MAX }).collect();
    if limit > 0 && t.picks().len() > cols.len() {
        cols = t.picks();
    }
    let hidden_more = t.columns.iter().filter(|c| c.more).count();
    let mut units: Vec<String> = Vec::new();
    for c in &cols {
        if !c.unit.is_empty() && !units.contains(&c.unit) {
            units.push(c.unit.clone());
        }
    }
    let header_key = t.key_header();
    let columns = cols
        .iter()
        .map(|c| TypeCol { key: c.key.clone(), label: if c.pick > 0 && t.picks().len() == 1 { header_key.clone() } else { c.shown().to_owned() }, unit: c.unit.clone(), pick: c.pick > 0, computed: c.computed })
        .collect();
    let lines = rows
        .iter()
        .map(|&i| {
            let r = &t.rows[i];
            TypeLine {
                id: r.id.clone(),
                cells: cols.iter().map(|c| r.values.get(&c.key).map(cell).unwrap_or_default()).collect(),
                current: current == Some(r.id.as_str()),
                selected: cursor == Some(r.id.as_str()),
                last: last == Some(r.id.as_str()),
                origin: origin_words(&r.origin),
                provisional: r.provisional,
                hidden: r.hidden,
            }
        })
        .collect();
    let picks = t.picks();
    let filters = picks
        .iter()
        .map(|c| {
            let on = filters.get(&c.key).cloned().unwrap_or_default();
            TypeFilter {
                key: c.key.clone(),
                label: if picks.len() == 1 { header_key.clone() } else { c.shown().to_owned() },
                text: on.clone(),
                chips: t.chips(&c.key).into_iter().map(|ch| TypeChip { on: ch.filter == on, label: ch.label, filter: ch.filter }).collect(),
            }
        })
        .collect();
    TypeList {
        item: key.to_owned(),
        header: format!("{}{}sorted by {header_key}", units.join(" · "), if units.is_empty() { "" } else { " · " }),
        columns,
        rows: lines,
        filters,
        field: field.to_owned(),
        hint: format!("Type a {}, a range (200–300) or an alias", header_key.to_lowercase()),
        more: if !all && hidden_more > 0 && limit == 0 { format!("Show all {} columns", t.columns.len()) } else { String::new() },
        empty: if t.rows.is_empty() { "No catalogue sizes here yet".into() } else { "No type matches the filters.".into() },
        title: String::new(),
        sub: String::new(),
        ..Default::default()
    }
    .named(item_name)
}

impl TypeList {
    fn named(mut self, _item: &str) -> Self {
        self.keys = String::new();
        self
    }
}

fn cell(v: &Value) -> String {
    match v {
        Value::Number(n) => n.as_f64().map(|f| {
            if f.abs() >= 1000. && f.fract() == 0. { thousands(f as usize) } else { show_number(f) }
        }).unwrap_or_default(),
        other => show(other),
    }
}

pub(crate) fn origin_words(origin: &str) -> String {
    match origin {
        "" => String::new(),
        "model" => "This model".into(),
        "project" => "This project".into(),
        "mine" => "My library".into(),
        s => s.strip_prefix("shared:").unwrap_or(s).to_owned(),
    }
}

/// The detail of a typed item (board A1/A3/A5, D3).
pub(crate) fn detail(inp: &Input, e: &Item, mut out: Vec<Value>) -> Vec<Value> {
    let Some(t) = e.types.as_ref() else { return out };
    let st = &inp.st.types;
    if st.editing == e.key && e.verbs.iter().any(|v| v == "typeedit") {
        return editor(e, t, st, out);
    }
    let filters = st.filters.get(&e.key).cloned().unwrap_or_default();
    let field = st.field.get(&e.key).cloned().unwrap_or_default();
    let rows = visible(t, e.shown(), &filters, &field);
    let query = if super::searching(&inp.st) { inp.st.filter.as_str() } else { "" };
    let cursor = highlighted(t, e, st, query, &rows);
    let cursor_row = cursor.as_deref().and_then(|id| t.find(id)).map(|(_, r)| r);
    let pack = e.defaults.iter().find(|r| r.0 == "Pack").map(|r| r.1.clone()).unwrap_or_default();
    let writable = e.verbs.iter().any(|v| v == "typeedit");
    let right = if writable { e.place() } else if e.source == "bundled" { "Bundled · read-only".into() } else { e.place() };
    out.push(block("heading", json!({"text": e.shown(), "right": right})));
    let mut lines: Vec<String> = Vec::new();
    if let Some(about) = e.defaults.iter().find(|r| r.0 == "About") {
        lines.push(about.1.clone());
    }
    let prov = t.provisional();
    let mut count = format!("{} type{}", t.rows.len(), if t.rows.len() == 1 { "" } else { "s" });
    let own = t.rows.iter().filter(|r| r.origin.is_empty()).count();
    if own != t.rows.len() && !pack.is_empty() {
        count.push_str(&format!(" · {own} from {pack}"));
    } else if !pack.is_empty() {
        count.push_str(&format!(" · from {pack}"));
    }
    if prov > 0 {
        count.push_str(&format!(" · provisional · {prov}"));
    }
    if !writable && !pack.is_empty() {
        count.push_str(" · read-only pack table");
    }
    lines.push(count);
    out.push(block("text", json!({"text": lines.join("\n"), "tone": "faint"})));
    let mut buttons = Vec::new();
    match cursor_row {
        Some(r) => buttons.push(verb("typeplace", &format!("Place {}", t.type_name(e.shown(), r)), "↩", PRIMARY)),
        None if t.rows.is_empty() => buttons.push(verb("apply", &format!("Place custom {}…", e.shown()), "↩", PRIMARY)),
        None => {}
    }
    out.push(block("buttons", json!({"buttons": buttons, "align": "fill"})));
    let mut second = Vec::new();
    if writable {
        second.push(verb("typeedit", "Edit table", "", 0));
    } else if !t.rows.is_empty() {
        second.push(verb("typedup", "Duplicate to edit", "", 0));
    }
    if !t.rows.is_empty() {
        second.push(verb("typecsv", "Export CSV…", "", 0));
        second.push(verb("typehide", "Hide types in pickers…", "", 0));
    }
    if writable {
        second.push(verb("typeimport", "Import CSV…", "", 0));
    }
    if !second.is_empty() {
        out.push(block("buttons", json!({"buttons": second, "align": "left"})));
    }
    if t.rows.is_empty() {
        out.push(block("caption", json!({"text": "Types"})));
        out.push(block("text", json!({"text": "No catalogue sizes here yet. Standard sections (HEA, IPE, W, UB…) come as packs, with every size as a type and its source. Built ships none, so you choose the standards you use. You can also place a custom one now and Save as type… later."})));
        out.push(block("buttons", json!({"buttons": [verb("typeact:pack", "Import pack…", "", 0), verb("typenew", "New type table…", "", 0)], "align": "left"})));
        return out;
    }
    out.push(block("caption", json!({"text": "Types", "right": format!("{} of {}", rows.len(), t.rows.len())})));
    let last = st.last.get(&e.collection_uid()).map(String::as_str);
    let mut list = list(t, e.shown(), &e.key, &rows, cursor.as_deref(), None, last, &filters, &field, st.all, 0);
    list.reveal = st.reveal || !query.is_empty();
    out.push(json!({"kind": "types", "types": list}));
    if let Some(r) = cursor_row.filter(|r| !r.aliases.is_empty()) {
        out.push(block("text", json!({"text": format!("Also searched as {}", r.aliases.join(", ")), "tone": "faint"})));
    }
    out.push(block("text", json!({"text": "Double-click, Enter or Place arms the tool with the type · ↑↓ steps · Esc back to the model", "tone": "faint"})));
    out
}

/// The table editor (board D1–D2): a toolbar, the grid, every problem in
/// one bar, a column's settings on a header click.
fn editor(e: &Item, t: &Table, st: &State, mut out: Vec<Value>) -> Vec<Value> {
    use crate::ui::kit::type_list::{GridCol, GridRow, TypeGrid};
    out.push(block("heading", json!({"text": e.shown(), "right": format!("{} · editing", e.place())})));
    let drives: Vec<String> = t.columns.iter().filter(|c| !c.drives.is_empty()).map(|c| format!("{} = {}", c.drives, c.key)).collect();
    out.push(block("text", json!({"text": format!("{} types · {} pick key{} · drives {}", t.rows.len(), t.picks().len(), if t.picks().len() == 1 { "" } else { "s" }, if drives.is_empty() { "nothing yet".into() } else { drives.join(", ") }), "tone": "faint"})));
    out.push(block("buttons", json!({"buttons": [verb("typerowadd", "Row", "", 0), verb("typerowdup", "Duplicate", "⌘D", 0), verb("typecoladd", "Column", "", 0),
        verb("typeimport", "Import CSV…", "", 0), verb("typecsv", "Export CSV…", "", 0), verb("typedone", "Done", "↩", PRIMARY)], "align": "left"})));
    let problems = t.validate();
    let columns: Vec<GridCol> = t.picks().into_iter().chain(t.columns.iter().filter(|c| c.pick == 0)).map(|c| GridCol {
        key: c.key.clone(), label: c.shown().to_owned(),
        sub: if c.computed { "computed".into() } else if c.unit.is_empty() { c.kind.word().into() } else { format!("{} · {}", c.kind.word(), c.unit) },
        kind: c.kind.word().into(), unit: c.unit.clone(), pick: c.pick, drives: c.drives.clone(), computed: c.computed,
    }).collect();
    let rows = t.sorted().into_iter().enumerate().map(|(n, i)| {
        let r = &t.rows[i];
        GridRow { id: r.id.clone(), cells: columns.iter().map(|c| r.values.get(&c.key).map(show).unwrap_or_default()).collect(),
                  bad: problems.iter().filter(|p| p.row == Some(i)).map(|p| p.column.clone()).collect::<Vec<_>>().into_iter().chain((n == usize::MAX).then(String::new)).collect() }
    }).collect();
    let grid = TypeGrid { item: e.key.clone(), columns, rows, problems: problems.iter().map(|p| p.message.clone()).collect(), column: st.column.clone(),
        drives: ["width", "height", "web", "flange", "radius", "toe"].iter().map(|s| s.to_string()).collect() };
    out.push(json!({"kind": "type_grid", "grid": grid}));
    out.push(block("text", json!({"text": "Tab next cell · a header opens its settings · right-click a row number to duplicate or delete it · saved as you go", "tone": "faint"})));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use built_types::{Column, Kind, TypeRow};
    use std::collections::BTreeMap;

    fn table() -> Table {
        Table {
            label: "Size".into(),
            columns: vec![
                Column { key: "size".into(), label: "Size".into(), pick: 1, ..Default::default() },
                Column { key: "h".into(), kind: Kind::Length, unit: "mm".into(), drives: "height".into(), ..Default::default() },
                Column { key: "Iy".into(), kind: Kind::Number, unit: "cm⁴".into(), computed: true, more: true, ..Default::default() },
            ],
            rows: (0..24)
                .map(|i| TypeRow { id: format!("en/he{}a", 100 + i * 20), values: BTreeMap::from([("size".into(), json!((100 + i * 20).to_string())), ("h".into(), json!(96 + i * 20)), ("Iy".into(), json!(3692.0))]), aliases: vec![format!("HE {} A", 100 + i * 20)], provisional: true, ..Default::default() })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn the_list_filters_highlights_and_folds_columns() {
        let t = table();
        let rows = visible(&t, "HEA", &HashMap::new(), "200–300");
        assert_eq!(rows.len(), 6);
        let rows = visible(&t, "HEA", &HashMap::new(), "he 240 a");
        assert_eq!(t.rows[rows[0]].id, "en/he240a");
        let rows = visible(&t, "HEA", &HashMap::from([("size".into(), "≥ 500".into())]), "");
        assert_eq!(rows.len(), 4);
        let all = visible(&t, "HEA", &HashMap::new(), "");
        let l = list(&t, "HEA", "k", &all, Some("en/he200a"), None, Some("en/he240a"), &HashMap::new(), "", false, 0);
        assert_eq!(l.columns.len(), 2, "Iy waits behind Show all");
        assert_eq!(l.more, "Show all 3 columns");
        assert_eq!(l.columns[0].label, "Size");
        assert!(l.rows.iter().any(|r| r.selected && r.id == "en/he200a"));
        assert!(l.rows.iter().any(|r| r.last && r.id == "en/he240a"));
        assert_eq!(l.filters[0].chips.len(), 4);
        let l = list(&t, "HEA", "k", &all, None, None, None, &HashMap::new(), "", true, 0);
        assert_eq!(l.columns.len(), 3);
        assert_eq!(l.rows[0].cells[2], "3\u{2009}692");
        let e = Item { key: "k".into(), name: "HEA".into(), types: Some(t.clone()), ..Default::default() };
        let st = State::default();
        assert_eq!(highlighted(&t, &e, &st, "hea200", &all).as_deref(), Some("en/he200a"));
        assert_eq!(highlighted(&t, &e, &st, "", &all).as_deref(), Some(t.rows[all[12]].id.as_str()));
    }
}
