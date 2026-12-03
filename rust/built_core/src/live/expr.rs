// SPDX-License-Identifier: GPL-3.0-or-later
//! Detail expressions contain only arithmetic, named dimensions and pure functions.
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug)]
enum Expr {
    Number(f64),
    Name(String),
    List(Vec<Expr>),
    Op(char, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}
struct Parser<'a>(&'a str);
impl Parser<'_> {
    fn peek(&mut self) -> Option<char> {
        self.0 = self.0.trim_start();
        self.0.chars().next()
    }
    fn take(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.0 = &self.0[c.len_utf8()..];
            true
        } else {
            false
        }
    }
    fn list(&mut self, end: char) -> Result<Vec<Expr>, String> {
        let mut items = vec![];
        if self.take(end) {
            return Ok(items);
        }
        loop {
            items.push(self.expr(0)?);
            if self.take(end) {
                return Ok(items);
            }
            if !self.take(',') {
                return Err(format!("Expected ',' or '{end}'"));
            }
        }
    }
    fn expr(&mut self, prec: u8) -> Result<Expr, String> {
        let c = self.peek().ok_or("Expected a value")?;
        let mut lhs = if self.take('-') || self.take('−') {
            Expr::Op('-', Box::new(Expr::Number(0.)), Box::new(self.expr(3)?))
        } else if self.take('(') {
            let e = self.expr(0)?;
            if !self.take(')') {
                return Err("Missing ')'".into());
            }
            e
        } else if self.take('[') {
            Expr::List(self.list(']')?)
        } else if c.is_ascii_alphabetic() || c == '_' {
            let n = self
                .0
                .find(|x: char| !(x.is_ascii_alphanumeric() || x == '_' || x == '.'))
                .unwrap_or(self.0.len());
            let name = self.0[..n].to_owned();
            self.0 = &self.0[n..];
            if self.take('(') {
                Expr::Call(name, self.list(')')?)
            } else {
                Expr::Name(name)
            }
        } else {
            let n = self
                .0
                .find(|x: char| !x.is_ascii_digit() && x != '.')
                .unwrap_or(self.0.len());
            let value = self.0[..n].parse().map_err(|_| "Expected a number")?;
            self.0 = &self.0[n..];
            Expr::Number(value)
        };
        while let Some(op) = self.peek() {
            let power = match op {
                '+' | '-' | '−' => 1,
                '*' | '/' | '×' | '÷' => 2,
                _ => break,
            };
            if power < prec {
                break;
            }
            self.take(op);
            lhs = Expr::Op(op, Box::new(lhs), Box::new(self.expr(power + 1)?));
        }
        Ok(lhs)
    }
}
fn parse(v: &Value) -> Result<Expr, String> {
    if let Some(x) = v.as_f64() {
        return Ok(Expr::Number(x));
    }
    let s = v.as_str().ok_or("Expected a numeric expression")?;
    if s.len() > 512 {
        return Err("Expression too long".into());
    }
    let mut p = Parser(s);
    let e = p.expr(0)?;
    if p.peek().is_some() {
        return Err("Unexpected text after expression".into());
    }
    Ok(e)
}
impl Expr {
    fn eval(
        &self,
        names: &mut impl FnMut(&str) -> Result<f64, String>,
        dims: &BTreeMap<String, f64>,
    ) -> Result<f64, String> {
        let value = match self {
            Self::Number(n) => *n,
            Self::Name(n) => names(n)?,
            Self::List(_) => return Err("Expected a number".into()),
            Self::Op(op, l, r) => {
                let a = l.eval(names, dims)?;
                let b = r.eval(names, dims)?;
                match op {
                    '+' => a + b,
                    '-' | '−' => a - b,
                    '*' | '×' => a * b,
                    _ => a / b,
                }
            }
            Self::Call(f, args) if f == "sum" => {
                let [Self::Name(n)] = args.as_slice() else {
                    return Err("Expected ply dimension".into());
                };
                let dim = n.strip_prefix("ply.").ok_or("Expected ply dimension")?;
                let mut values = dims
                    .iter()
                    .filter(|(k, _)| {
                        k.split_once('.')
                            .is_some_and(|(r, d)| r.starts_with("ply_") && d == dim)
                    })
                    .map(|(_, v)| *v);
                values.next().ok_or("Missing plies")? + values.sum::<f64>()
            }
            Self::Call(f, args) if f == "pick" => {
                let [Self::List(list), val] = args.as_slice() else {
                    return Err("Expected pick(list, value)".into());
                };
                let x = val.eval(names, dims)?;
                list.iter()
                    .map(|e| e.eval(names, dims))
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .filter(|v| *v >= x)
                    .min_by(f64::total_cmp)
                    .ok_or("No suitable list value")?
            }
            Self::Call(f, args) => {
                let args = args
                    .iter()
                    .map(|e| e.eval(names, dims))
                    .collect::<Result<Vec<_>, _>>()?;
                match (f.as_str(), args.as_slice()) {
                    ("abs", [x]) => x.abs(),
                    ("min", [x, y]) => x.min(*y),
                    ("max", [x, y]) => x.max(*y),
                    ("clamp", [x, a, b]) if a <= b => x.clamp(*a, *b),
                    ("floor", [x, s]) if *s > 0. => (x / s).floor() * s,
                    ("ceil", [x, s]) if *s > 0. => (x / s).ceil() * s,
                    ("round", [x, s]) if *s > 0. => (x / s).round() * s,
                    _ => return Err(format!("Invalid arguments or unknown function {f}")),
                }
            }
        };
        if value.is_finite() {
            Ok(value)
        } else {
            Err("Non-finite expression".into())
        }
    }
}
pub(crate) type Values = BTreeMap<String, f64>;
/// Every name an expression reads: parameters and `role.dim` dimensions.
pub(crate) fn names(v: &Value) -> Result<BTreeSet<String>, String> {
    fn walk(e: &Expr, out: &mut BTreeSet<String>) {
        match e {
            Expr::Name(n) => {
                out.insert(n.clone());
            }
            Expr::Op(_, a, b) => {
                walk(a, out);
                walk(b, out);
            }
            Expr::Call(_, args) | Expr::List(args) => args.iter().for_each(|a| walk(a, out)),
            Expr::Number(_) => {}
        }
    }
    let mut out = BTreeSet::new();
    walk(&parse(v)?, &mut out);
    Ok(out)
}
pub(crate) fn field(v: &Value, params: &Values, dims: &Values) -> Result<f64, String> {
    parse(v)?.eval(
        &mut |k| {
            params
                .get(k)
                .or_else(|| dims.get(k))
                .copied()
                .ok_or_else(|| format!("Unknown name {k}"))
        },
        dims,
    )
}
pub(crate) fn resolve(
    defs: &[Value],
    overrides: &Value,
    dims: &Values,
) -> Result<(Values, bool), String> {
    let mut inputs = BTreeMap::new();
    for d in defs {
        let k = d["key"].as_str().ok_or("Expected parameter key")?;
        if inputs
            .insert(k, (parse(overrides.get(k).unwrap_or(&d["expr"]))?, d))
            .is_some()
        {
            return Err(format!("Duplicate parameter {k}"));
        }
    }
    fn get(
        k: &str,
        inputs: &BTreeMap<&str, (Expr, &Value)>,
        out: &mut Values,
        active: &mut BTreeSet<String>,
        dims: &Values,
        limited: &mut bool,
    ) -> Result<f64, String> {
        if let Some(n) = out.get(k).or_else(|| dims.get(k)) {
            return Ok(*n);
        }
        let (e, d) = inputs
            .get(k)
            .ok_or_else(|| format!("Unknown parameter {k}"))?;
        if !active.insert(k.into()) {
            return Err(format!("Parameter cycle through {k}"));
        }
        if active.len() > 128 {
            return Err("Too many dependent parameters".into());
        }
        let mut n = e.eval(
            &mut |key| get(key, inputs, out, active, dims, limited),
            dims,
        )?;
        if d["unit"] == "count" {
            n = n.round().max(0.)
        }
        let raw = n;
        if let Some(arr) = d["limits"]["range"].as_array() {
            let [a, b] = arr.as_slice() else {
                return Err("Invalid parameter range".into());
            };
            let (a, b) = (
                a.as_f64().ok_or("Invalid minimum")?,
                b.as_f64().ok_or("Invalid maximum")?,
            );
            if a > b {
                return Err("Inverted parameter range".into());
            }
            n = n.clamp(a, b);
        }
        if let Some(arr) = d["limits"]["list"].as_array() {
            n = arr
                .iter()
                .map(|v| v.as_f64().ok_or("Invalid list value"))
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .min_by(|a, b| (a - n).abs().total_cmp(&(b - n).abs()))
                .ok_or("Empty parameter list")?;
        }
        *limited |= raw != n;
        active.remove(k);
        out.insert(k.into(), n);
        Ok(n)
    }
    let mut out = Values::new();
    let mut limited = false;
    for k in inputs.keys() {
        get(
            k,
            &inputs,
            &mut out,
            &mut BTreeSet::new(),
            dims,
            &mut limited,
        )?;
    }
    Ok((out, limited))
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn sizes_and_dependencies() {
        let defs = json!([{"key":"bolt","expr":"pick([60,40,50], sum(ply.thickness) + gap)"},{"key":"gap","expr":"max(4, ceil(main.width ÷ 10, 5))"}]);
        let dims = BTreeMap::from([
            ("ply_1.thickness".into(), 15.),
            ("ply_2.thickness".into(), 25.),
            ("main.width".into(), 99.),
        ]);
        assert_eq!(
            resolve(defs.as_array().unwrap(), &Value::Null, &dims)
                .unwrap()
                .0["bolt"],
            50.
        );
        assert!(
            resolve(defs.as_array().unwrap(), &json!({"gap":"bolt"}), &dims)
                .unwrap_err()
                .contains("cycle")
        );
    }
}

// Validate the parameter dependency graph before a preset enters a model.
// Role dimensions are symbolic at this point.
pub(crate) fn validate(defs: &[Value]) -> Result<(), String> {
    fn names(e: &Expr, out: &mut BTreeSet<String>) {
        match e {
            Expr::Name(n) if !n.contains('.') => {
                out.insert(n.clone());
            }
            Expr::Op(_, a, b) => {
                names(a, out);
                names(b, out);
            }
            Expr::Call(_, args) | Expr::List(args) => {
                for a in args {
                    names(a, out)
                }
            }
            _ => (),
        }
    }
    let mut deps = BTreeMap::new();
    for p in defs {
        let key = p["key"].as_str().ok_or("Missing parameter key")?;
        let mut refs = BTreeSet::new();
        names(&parse(&p["expr"])?, &mut refs);
        if deps.insert(key.to_string(), refs).is_some() {
            return Err(format!("Duplicate parameter {key}"));
        }
    }
    let mut resolved = BTreeSet::new();
    while !deps.is_empty() {
        let Some(k) = deps
            .iter()
            .find_map(|(k, v)| v.is_subset(&resolved).then(|| k.clone()))
        else {
            for refs in deps.values() {
                for name in refs {
                    if !deps.contains_key(name) && !resolved.contains(name) {
                        return Err(format!("Unknown parameter {name}"));
                    }
                }
            }
            return Err(format!(
                "Parameter cycle through {}",
                deps.keys().next().unwrap()
            ));
        };
        deps.remove(&k);
        resolved.insert(k);
    }
    Ok(())
}

/// A `when` condition (Show when, junction contents, component parts):
/// comparisons joined by `and`, `or`, `not` and parentheses. A side is a
/// quoted text (`"Left"`) compared with a choice parameter by name, or a
/// number expression of this grammar. A bare expression is true when it is
/// not zero (the junction's on/off parameter). Texts compare without case.
pub(crate) fn condition(text: &str, numbers: &Values, texts: &BTreeMap<String, String>) -> Result<bool, String> {
    if text.len() > 512 {
        return Err("Condition too long".into());
    }
    struct C<'a> {
        s: &'a str,
        numbers: &'a Values,
        texts: &'a BTreeMap<String, String>,
    }
    impl C<'_> {
        fn ws(&mut self) {
            self.s = self.s.trim_start();
        }
        fn word(&mut self, w: &str) -> bool {
            self.ws();
            let n = w.len();
            if self.s.len() >= n
                && self.s[..n].eq_ignore_ascii_case(w)
                && !self.s[n..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            {
                self.s = &self.s[n..];
                true
            } else {
                false
            }
        }
        fn or(&mut self) -> Result<bool, String> {
            let mut v = self.and()?;
            while self.word("or") || self.sym("||") {
                let r = self.and()?;
                v = v || r;
            }
            Ok(v)
        }
        fn and(&mut self) -> Result<bool, String> {
            let mut v = self.not()?;
            while self.word("and") || self.sym("&&") {
                let r = self.not()?;
                v = v && r;
            }
            Ok(v)
        }
        fn sym(&mut self, w: &str) -> bool {
            self.ws();
            if self.s.starts_with(w) {
                self.s = &self.s[w.len()..];
                true
            } else {
                false
            }
        }
        fn not(&mut self) -> Result<bool, String> {
            if self.word("not") || (self.s.trim_start().starts_with('!') && !self.s.trim_start().starts_with("!=") && self.sym("!")) {
                return Ok(!self.not()?);
            }
            // A parenthesised condition (an arithmetic group is handled by
            // the number grammar when a comparison follows).
            let save = self.s;
            if self.sym("(") {
                if let Ok(v) = self.or() {
                    if self.sym(")") {
                        let rest = self.s.trim_start();
                        if !rest.starts_with(['=', '!', '<', '>', '+', '-', '*', '/', '×', '÷']) {
                            return Ok(v);
                        }
                    }
                }
                self.s = save;
            }
            self.compare()
        }
        /// One side: a quoted text, or the text up to an operator.
        fn side(&mut self) -> Result<Side, String> {
            self.ws();
            if let Some(q) = self.s.chars().next().filter(|c| *c == '"' || *c == '\'') {
                let rest = &self.s[1..];
                let end = rest.find(q).ok_or("Unclosed text")?;
                let text = rest[..end].to_owned();
                self.s = &rest[end + 1..];
                return Ok(Side::Text(text));
            }
            // The number expression ends at a comparison, `and`, `or` or an
            // unmatched `)`.
            let mut depth = 0i32;
            let mut end = self.s.len();
            let b = self.s.as_bytes();
            let mut i = 0;
            while i < b.len() {
                let c = b[i];
                match c {
                    b'(' | b'[' => depth += 1,
                    b')' | b']' => {
                        if depth == 0 {
                            end = i;
                            break;
                        }
                        depth -= 1
                    }
                    b'=' | b'<' | b'>' | b'!' | b'&' | b'|' if depth == 0 => {
                        end = i;
                        break;
                    }
                    _ if depth == 0 && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_')) => {
                        let tail = &self.s[i..];
                        let kw = ["and", "or"].iter().any(|w| {
                            tail.len() >= w.len()
                                && tail[..w.len()].eq_ignore_ascii_case(w)
                                && !tail[w.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                        });
                        if kw {
                            end = i;
                            break;
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            let raw = self.s[..end].trim();
            self.s = &self.s[end..];
            if raw.is_empty() {
                return Err("Expected a value".into());
            }
            if let Some(t) = self.texts.get(raw) {
                return Ok(Side::Choice(t.clone()));
            }
            let n = field(&Value::String(raw.to_owned()), self.numbers, &Values::new())?;
            Ok(Side::Number(n))
        }
        fn compare(&mut self) -> Result<bool, String> {
            let a = self.side()?;
            self.ws();
            let op = ["==", "!=", "<=", ">=", "=", "<", ">"].into_iter().find(|o| self.s.starts_with(o));
            let Some(op) = op else {
                return match a {
                    Side::Number(n) => Ok(n != 0.),
                    Side::Choice(t) | Side::Text(t) => Ok(!t.is_empty()),
                };
            };
            self.s = &self.s[op.len()..];
            let b = self.side()?;
            let text = |s: &Side| match s {
                Side::Text(t) | Side::Choice(t) => Some(t.to_lowercase()),
                Side::Number(_) => None,
            };
            match (&a, &b) {
                (Side::Number(x), Side::Number(y)) => Ok(match op {
                    "==" | "=" => (x - y).abs() < 1e-9,
                    "!=" => (x - y).abs() >= 1e-9,
                    "<" => x < y,
                    ">" => x > y,
                    "<=" => x <= y,
                    _ => x >= y,
                }),
                _ => {
                    let (Some(x), Some(y)) = (text(&a), text(&b)) else {
                        return Err("A text compares with a choice".into());
                    };
                    match op {
                        "==" | "=" => Ok(x == y),
                        "!=" => Ok(x != y),
                        _ => Err("Texts compare with == or !=".into()),
                    }
                }
            }
        }
    }
    enum Side {
        Number(f64),
        Text(String),
        Choice(String),
    }
    let mut c = C { s: text, numbers, texts };
    let v = c.or()?;
    if !c.s.trim().is_empty() {
        return Err(format!("Unexpected text in condition: {}", c.s.trim()));
    }
    Ok(v)
}

#[cfg(test)]
mod condition_tests {
    use super::*;
    #[test]
    fn choices_numbers_and_words() {
        let n = Values::from([("w".into(), 1800.), ("plate".into(), 1.), ("lights".into(), 3.)]);
        let t = BTreeMap::from([("drawer".to_owned(), "Left".to_owned())]);
        let c = |s: &str| condition(s, &n, &t).unwrap();
        assert!(c("drawer == \"Left\" or drawer == 'Both'"));
        assert!(!c("drawer == 'right'"));
        assert!(c("drawer != 'None' and w >= 1500"));
        assert!(c("plate"), "a bare on/off parameter, as junction contents use");
        assert!(!c("not plate"));
        assert!(c("(w - 100) / 150 > 10 and (lights > 2 or drawer == 'None')"));
        assert!(c("min(w, 2000) == 1800"));
        assert!(condition("drawer < 'x'", &n, &t).is_err());
        assert!(condition("w == ", &n, &t).is_err());
        assert!(condition("nope == 1", &n, &t).is_err());
    }
}
