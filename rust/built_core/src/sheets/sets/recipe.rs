// SPDX-License-Identifier: GPL-3.0-or-later
//! A set recipe (`built.set_recipe`, docs/documentation.md §1.3): the rules
//! that make a sheet set. Each rule makes pages for each target of one kind
//! (storey, façade, section plane, schedule), with a view template, a
//! number pattern (`A-1{nn}`), a title pattern (`{storey} plan`) and how
//! many targets share a page (a count, or `fill` for schedules, which run
//! on to the next numbered sheet). No trade words: a pack's recipe names
//! its own rules.
use serde_json::{json, Value as J};

pub const FORMAT: &str = "built.set_recipe";
pub const KINDS: [&str; 4] = ["storey", "facade", "plane", "schedule"];

/// How many targets a page holds.
#[derive(Clone, Debug, PartialEq)]
pub enum PerSheet {
    Count(usize),
    /// Schedules: one after the other, continued on the next numbered sheet.
    Fill,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub key: String,
    pub name: String,
    pub enabled: bool,
    /// `storey`, `facade`, `plane` or `schedule`.
    pub kind: String,
    /// `plane`: only section planes on this tag (key or name).
    pub tag: String,
    /// `schedule`: the Library schedule ids (empty: every schedule the model keeps).
    pub items: Vec<String>,
    /// The view template (Library `scenes` id) every view follows.
    pub template: String,
    pub number: String,
    pub title: String,
    pub per_sheet: PerSheet,
    /// Targets reversed (`desc`: storeys from the top down).
    pub descending: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recipe {
    pub name: String,
    pub paper: String,
    pub landscape: bool,
    /// Library `title_blocks` id; empty: the sheet's default title block.
    pub title_block: String,
    pub rules: Vec<Rule>,
}

fn text(v: &J, k: &str) -> String {
    v[k].as_str().unwrap_or("").trim().to_owned()
}

/// The words a rule's kind makes, for its default title.
fn default_title(kind: &str) -> &'static str {
    match kind {
        "storey" => "{storey} plan",
        "plane" => "Section {plane}",
        "schedule" => "{schedule}",
        _ => "{facade}",
    }
}

impl Rule {
    pub fn parse(v: &J, index: usize) -> Result<Rule, String> {
        let name = text(v, "name");
        let mut key = text(v, "key");
        if key.is_empty() {
            key = if name.is_empty() { format!("rule{}", index + 1) } else { name.to_lowercase().replace(' ', "_") };
        }
        let label = if name.is_empty() { key.clone() } else { name.clone() };
        let kind = v["for_each"]["kind"].as_str().unwrap_or("");
        if !KINDS.contains(&kind) {
            return Err(format!("{label}: for each storey, facade, plane or schedule, not “{kind}”"));
        }
        let per_sheet = match &v["per_sheet"] {
            J::Null => if kind == "schedule" { PerSheet::Fill } else { PerSheet::Count(1) },
            J::String(s) if s == "fill" => PerSheet::Fill,
            n => match n.as_u64() {
                Some(n) if (1..=12).contains(&n) => PerSheet::Count(n as usize),
                _ => return Err(format!("{label}: per sheet is 1 to 12, or fill")),
            },
        };
        if per_sheet == PerSheet::Fill && kind != "schedule" {
            return Err(format!("{label}: only schedules fill a sheet"));
        }
        let number = text(v, "number");
        let number = if number.is_empty() { format!("{}-{{nn}}", key.chars().next().unwrap_or('S').to_ascii_uppercase()) } else { number };
        let title = text(v, "title");
        Ok(Rule {
            key,
            name: label,
            enabled: v["enabled"].as_bool().unwrap_or(true),
            kind: kind.to_owned(),
            tag: v["for_each"]["tag"].as_str().unwrap_or("").to_owned(),
            items: v["for_each"]["items"].as_array().into_iter().flatten().filter_map(J::as_str).map(str::to_owned).collect(),
            template: text(v, "template"),
            number,
            title: if title.is_empty() { default_title(kind).to_owned() } else { title },
            per_sheet,
            descending: matches!(v["order"].as_str(), Some("desc" | "elevation_desc")),
        })
    }
}

impl Recipe {
    /// Read and check a recipe's data. Every problem is named.
    pub fn parse(v: &J) -> Result<Recipe, String> {
        if v["format"] != FORMAT {
            return Err(format!("Not a {FORMAT}"));
        }
        if v["v"].as_u64().unwrap_or(1) != 1 {
            return Err("This set recipe needs a newer Built".into());
        }
        let mut rules: Vec<Rule> = Vec::new();
        for (i, r) in v["rules"].as_array().into_iter().flatten().enumerate() {
            let rule = Rule::parse(r, i)?;
            if rules.iter().any(|o| o.key == rule.key) {
                return Err(format!("Two rules are called {}", rule.key));
            }
            rules.push(rule);
        }
        if rules.is_empty() {
            return Err("A set recipe needs at least one rule".into());
        }
        let paper = text(v, "paper");
        Ok(Recipe {
            name: { let n = text(v, "name"); if n.is_empty() { "Sheet set".into() } else { n } },
            paper: if paper.is_empty() { "A3".into() } else { paper },
            landscape: v["landscape"].as_bool().unwrap_or(true),
            title_block: text(v, "title_block"),
            rules,
        })
    }

    /// The Library ids it names: view templates, schedules, the title block.
    pub fn needs(&self) -> Vec<(&'static str, String)> {
        let mut out: Vec<(&'static str, String)> = Vec::new();
        let mut add = |k: &'static str, id: &str| {
            if !id.is_empty() && !out.iter().any(|(kk, i)| *kk == k && i == id) {
                out.push((k, id.to_owned()));
            }
        };
        for r in &self.rules {
            add("scenes", &r.template);
            for i in &r.items {
                add("schedules", i);
            }
        }
        add("title_blocks", &self.title_block);
        out
    }
}

/// A pattern filled for page `n` (1-based): `{n}`, `{nn}`, `{nnn}` its
/// number padded; `{storey}`, `{facade}`, `{plane}`, `{schedule}`,
/// `{target}`, `{name}` the targets' labels (joined with “ · ”).
pub fn fill(pattern: &str, n: usize, labels: &[String]) -> String {
    let joined = labels.join(" · ");
    let mut out = pattern.to_owned();
    for (k, width) in [("{nnn}", 3usize), ("{nn}", 2), ("{n}", 1)] {
        out = out.replace(k, &format!("{n:0width$}"));
    }
    for k in ["{storey}", "{facade}", "{plane}", "{schedule}", "{target}", "{name}"] {
        out = out.replace(k, &joined);
    }
    out.trim().to_owned()
}

/// The plain recipe, when no Library holds one: a plan of each storey, the
/// façades two to a page, each section plane. Its views follow plain
/// templates of their kind (overall dimensions; openings on plans).
pub fn plain() -> J {
    json!({"format": FORMAT, "v": 1, "name": "Drawing set", "paper": "A3", "landscape": true,
        "rules": [
            {"key": "plans", "name": "Plans", "for_each": {"kind": "storey"}, "number": "A-1{nn}", "title": "{storey} plan"},
            {"key": "elevations", "name": "Elevations", "for_each": {"kind": "facade"}, "per_sheet": 2, "number": "A-2{nn}", "title": "{facade}"},
            {"key": "sections", "name": "Sections", "for_each": {"kind": "plane"}, "number": "A-3{nn}", "title": "Section {plane}"}]})
}

/// The recipe a model keeps for a set: only its recipe part (what Save
/// recipe to Library writes).
pub fn recipe_part(v: &J) -> J {
    let mut r = json!({});
    for k in ["format", "v", "name", "paper", "landscape", "title_block", "revision_scheme", "rules"] {
        if !v[k].is_null() {
            r[k] = v[k].clone();
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn permit() -> J {
        json!({"format": FORMAT, "v": 1, "name": "Permit set", "paper": "A3", "landscape": true,
            "rules": [
                {"key": "plans", "name": "Plans", "for_each": {"kind": "storey"}, "template": "tp", "number": "A-1{nn}", "title": "{storey} plan"},
                {"key": "elev", "name": "Elevations", "for_each": {"kind": "facade"}, "per_sheet": 2, "template": "te", "number": "A-2{nn}"},
                {"name": "Door lists", "for_each": {"kind": "schedule", "items": ["doors"]}, "number": "A-6{nn}"}]})
    }

    #[test]
    fn a_recipe_reads_its_rules_and_defaults() {
        let r = Recipe::parse(&permit()).unwrap();
        assert_eq!(r.rules.len(), 3);
        assert_eq!(r.rules[1].per_sheet, PerSheet::Count(2));
        assert_eq!(r.rules[1].title, "{facade}");
        assert_eq!(r.rules[2].key, "door_lists");
        assert_eq!(r.rules[2].per_sheet, PerSheet::Fill);
        assert_eq!(r.needs(), vec![("scenes", "tp".to_owned()), ("scenes", "te".to_owned()), ("schedules", "doors".to_owned())]);
    }

    #[test]
    fn a_bad_recipe_names_its_problem() {
        let mut v = permit();
        v["rules"][0]["for_each"]["kind"] = json!("room");
        assert!(Recipe::parse(&v).unwrap_err().contains("not “room”"));
        let mut v = permit();
        v["rules"][0]["per_sheet"] = json!("fill");
        assert_eq!(Recipe::parse(&v).unwrap_err(), "Plans: only schedules fill a sheet");
        let mut v = permit();
        v["rules"][1]["key"] = json!("plans");
        assert_eq!(Recipe::parse(&v).unwrap_err(), "Two rules are called plans");
        assert!(Recipe::parse(&json!({"format": "x"})).is_err());
    }

    #[test]
    fn the_plain_recipe_reads() {
        let r = Recipe::parse(&plain()).unwrap();
        assert_eq!(r.rules.iter().map(|r| r.kind.as_str()).collect::<Vec<_>>(), ["storey", "facade", "plane"]);
        assert!(r.needs().is_empty(), "it names nothing a Library must hold");
    }

    #[test]
    fn patterns_fill_numbers_and_labels() {
        assert_eq!(fill("A-1{nn}", 3, &[]), "A-103");
        assert_eq!(fill("S{n}", 12, &[]), "S12");
        assert_eq!(fill("{storey} plan", 1, &["Ground".into()]), "Ground plan");
        assert_eq!(fill("{facade}", 1, &["North façade".into(), "East façade".into()]), "North façade · East façade");
    }
}
