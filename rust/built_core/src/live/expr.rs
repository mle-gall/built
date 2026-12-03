// SPDX-License-Identifier: GPL-3.0-or-later
//! Detail expressions contain only arithmetic, named dimensions and pure functions.
#[allow(unused_imports)] // Used by the template editor.
pub(crate) use built_types::completion::{identifier_char, complete, Completion, Vocabulary};
use serde_json::Value;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::rc::Rc;

#[derive(Debug)]
pub(super) enum Expr {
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
pub(super) fn parse(v: &Value) -> Result<std::sync::Arc<Expr>, String> {
    thread_local! {
        static FIELDS: RefCell<BTreeMap<String,std::sync::Arc<Expr>>> = const { RefCell::new(BTreeMap::new()) };
    }
    if let Some(x) = v.as_f64() {
        return Ok(std::sync::Arc::new(Expr::Number(x)));
    }
    let s = v.as_str().ok_or("Expected a numeric expression")?;
    if s.len() > 512 {
        return Err("Expression too long".into());
    }
    if let Some(e) = FIELDS.with(|cache| cache.borrow().get(s).cloned()) {
        return Ok(e);
    }
    let mut p = Parser(s);
    let e = p.expr(0)?;
    if p.peek().is_some() {
        return Err("Unexpected text after expression".into());
    }
    let e = std::sync::Arc::new(e);
    FIELDS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= 1024 {
            cache.clear();
        }
        cache.insert(s.into(), e.clone());
    });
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
    walk(parse(v)?.as_ref(), &mut out);
    Ok(out)
}
pub(crate) fn field(v: &Value, params: &Values, dims: &Values) -> Result<f64, String> {
    field_value(&parse(v)?, params, dims)
}

pub(super) fn field_value(
    e: &std::sync::Arc<Expr>,
    params: &Values,
    dims: &Values,
) -> Result<f64, String> {
    e.eval(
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
    resolve_compiled(defs, overrides, dims, &BTreeMap::new()).map(|(values, limited)| (values, !limited.is_empty()))
}

pub(super) fn resolve_compiled(
    defs: &[Value],
    overrides: &Value,
    dims: &Values,
    expressions: &BTreeMap<String, std::sync::Arc<Expr>>,
) -> Result<(Values, Vec<String>), String> {
    let mut inputs = BTreeMap::new();
    for d in defs {
        let k = d["key"].as_str().ok_or("Expected parameter key")?;
        if inputs
            .insert(
                k,
                (
                    {
                        let input = overrides.get(k).unwrap_or(&d["expr"]);
                        match input.as_str().and_then(|s| expressions.get(s)) {
                            Some(e) => e.clone(),
                            None => parse(input)?,
                        }
                    },
                    d,
                ),
            )
            .is_some()
        {
            return Err(format!("Duplicate parameter {k}"));
        }
    }
    fn get(
        k: &str,
        inputs: &BTreeMap<&str, (std::sync::Arc<Expr>, &Value)>,
        out: &mut Values,
        active: &mut BTreeSet<String>,
        dims: &Values,
        limited: &mut Vec<String>,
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
        if raw != n { limited.push(k.into()); }
        active.remove(k);
        out.insert(k.into(), n);
        Ok(n)
    }
    let mut out = Values::new();
    let mut limited = Vec::new();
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
        names(parse(&p["expr"])?.as_ref(), &mut refs);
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ZoneTest {
    Crosses,
    Inside,
    Touches,
}

/// A candidate supplies stock geometry in the named zone's frame.
pub(crate) trait Facts {
    fn number(&self, name: &str) -> Option<f64>;
    fn text(&self, name: &str) -> Option<Cow<'_, str>>;
    fn set(&self, name: &str) -> Option<&[String]>;
    fn zone(&self, test: ZoneTest, name: &str, tolerance: f64) -> Option<bool>;
}

#[derive(Debug, PartialEq)]
pub(crate) enum Verdict {
    Pass,
    Fail { term: Range<usize>, said: String },
}

#[derive(Debug)]
pub(crate) struct ParseError {
    pub at: usize,
    pub expected: String,
}

#[derive(Debug)]
pub(crate) struct Condition {
    source: String,
    root: Clause,
}

#[derive(Debug)]
enum Clause {
    And(Box<Clause>, Box<Clause>),
    Or(Box<Clause>, Box<Clause>),
    Not(Box<Clause>),
    Term(Range<usize>, Test),
}

#[derive(Debug)]
enum Operand {
    Literal(String),
    Expression(Expr),
}

#[derive(Debug)]
enum Test {
    Truth(Operand),
    Compare(usize, Operand, &'static str, Operand),
    In(usize, Operand, Vec<Operand>),
    Has(String, Operand),
    Zone(ZoneTest, String, Option<Expr>),
}

struct ConditionParser<'a> {
    input: Parser<'a>,
    len: usize,
}

impl ConditionParser<'_> {
    fn pos(&self) -> usize {
        self.len - self.input.0.len()
    }
    fn error(&self, expected: impl Into<String>) -> ParseError {
        ParseError {
            at: self.pos(),
            expected: expected.into(),
        }
    }
    fn symbol(&mut self, s: &str) -> bool {
        self.input.peek();
        if let Some(rest) = self.input.0.strip_prefix(s) {
            self.input.0 = rest;
            true
        } else {
            false
        }
    }
    fn word(&mut self, word: &str) -> bool {
        self.input.peek();
        let s = self.input.0;
        if s.get(..word.len())
            .is_some_and(|v| v.eq_ignore_ascii_case(word))
            && !s[word.len()..].starts_with(identifier_char)
        {
            self.input.0 = &s[word.len()..];
            true
        } else {
            false
        }
    }
    fn or(&mut self) -> Result<Clause, ParseError> {
        let mut left = self.and()?;
        while self.word("or") || self.symbol("||") {
            left = Clause::Or(Box::new(left), Box::new(self.and()?));
        }
        Ok(left)
    }
    fn and(&mut self) -> Result<Clause, ParseError> {
        let mut left = self.unary()?;
        while self.word("and") || self.symbol("&&") {
            left = Clause::And(Box::new(left), Box::new(self.unary()?));
        }
        Ok(left)
    }
    fn unary(&mut self) -> Result<Clause, ParseError> {
        if self.word("not") || self.symbol("!") {
            return Ok(Clause::Not(Box::new(self.unary()?)));
        }
        let start = self.pos();
        let saved = self.input.0;
        // A group can enclose a condition or serve as the left operand
        // of a comparison or arithmetic operation.
        let mut group_error = None;
        if self.symbol("(") {
            match self.or().and_then(|inner| {
                self.require(")")?;
                Ok(inner)
            }) {
                Ok(inner) => {
                    let rest = self.input.0;
                    if self.input.peek().is_none()
                        || self.input.0.starts_with([')', '&', '|'])
                        || self.word("and")
                        || self.word("or")
                    {
                        self.input.0 = rest;
                        return Ok(inner);
                    }
                }
                Err(error) => group_error = Some(error),
            }
            self.input.0 = saved;
        }
        let test = self.test().map_err(|error| {
            group_error
                .filter(|group| group.at > error.at)
                .unwrap_or(error)
        })?;
        let end = start + saved[..self.pos() - start].trim_end().len();
        Ok(Clause::Term(start..end, test))
    }
    fn require(&mut self, s: &str) -> Result<(), ParseError> {
        self.symbol(s)
            .then_some(())
            .ok_or_else(|| self.error(format!("Expected '{s}'")))
    }
    fn operand(&mut self) -> Result<Operand, ParseError> {
        if let Some(q @ ('\'' | '"')) = self.input.peek() {
            let rest = &self.input.0[1..];
            let end = rest.find(q).ok_or_else(|| self.error("Unclosed text"))?;
            self.input.0 = &rest[end + 1..];
            Ok(Operand::Literal(rest[..end].to_owned()))
        } else {
            Ok(Operand::Expression(
                self.input.expr(0).map_err(|e| self.error(e))?,
            ))
        }
    }
    fn test(&mut self) -> Result<Test, ParseError> {
        let start = self.pos();
        let left = self.operand()?;
        let label_end = self.pos() - start;
        if self.word("in") {
            self.require("(")?;
            let mut list = vec![self.operand()?];
            while self.symbol(",") {
                list.push(self.operand()?);
            }
            self.require(")")?;
            return Ok(Test::In(label_end, left, list));
        }
        if self.word("has") {
            let Operand::Expression(Expr::Name(n)) = left else {
                return Err(self.error("Expected a set name before has"));
            };
            return Ok(Test::Has(n, self.operand()?));
        }
        for op in ["==", "!=", "<=", ">=", "=", "<", ">"] {
            if self.symbol(op) {
                return Ok(Test::Compare(label_end, left, op, self.operand()?));
            }
        }
        if let Operand::Expression(Expr::Call(name, args)) = left {
            let kind = match name.as_str() {
                "crosses" => ZoneTest::Crosses,
                "inside" => ZoneTest::Inside,
                "touches" => ZoneTest::Touches,
                _ => return Ok(Test::Truth(Operand::Expression(Expr::Call(name, args)))),
            };
            let mut args = args.into_iter();
            let Some(Expr::Name(zone)) = args.next() else {
                return Err(self.error("Expected a zone name"));
            };
            let tol = if kind == ZoneTest::Touches {
                Some(
                    args.next()
                        .ok_or_else(|| self.error("Expected a tolerance"))?,
                )
            } else {
                None
            };
            if args.next().is_some() {
                return Err(self.error("Unexpected zone argument"));
            }
            Ok(Test::Zone(kind, zone, tol))
        } else {
            Ok(Test::Truth(left))
        }
    }
}



enum Datum<'a> {
    Number(f64),
    Text(Cow<'a, str>),
}
impl std::fmt::Display for Datum<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Number(n) => write!(f, "{n}"),
            Self::Text(t) => f.write_str(t),
        }
    }
}
fn numeric(e: &Expr, f: &dyn Facts) -> Result<f64, String> {
    e.eval(
        &mut |n| f.number(n).ok_or_else(|| format!("Unknown name {n}")),
        &Values::new(),
    )
}
impl Operand {
    fn read<'a>(&'a self, f: &'a dyn Facts) -> Result<Datum<'a>, String> {
        match self {
            Self::Literal(s) => Ok(Datum::Text(Cow::Borrowed(s))),
            Self::Expression(e) => {
                if let Expr::Name(n) = e {
                    if let Some(t) = f.text(n) {
                        return Ok(Datum::Text(t));
                    }
                }
                Ok(Datum::Number(numeric(e, f)?))
            }
        }
    }
}
fn equal_text(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(b)
    } else {
        a.to_lowercase() == b.to_lowercase()
    }
}
impl Datum<'_> {
    fn compare(&self, op: &str, other: &Datum<'_>) -> Result<bool, String> {
        match (self, other) {
            (Self::Number(a), Datum::Number(b)) => Ok(match op {
                "=" | "==" => (a - b).abs() < 1e-9,
                "!=" => (a - b).abs() >= 1e-9,
                "<" => a < b,
                ">" => a > b,
                "<=" => a <= b,
                _ => a >= b,
            }),
            (Self::Text(a), Datum::Text(b)) => {
                let equal = equal_text(a, b);
                match op {
                    "=" | "==" => Ok(equal),
                    "!=" => Ok(!equal),
                    _ => Err("Texts compare with == or !=".into()),
                }
            }
            _ => Err("A text compares with a choice".into()),
        }
    }
}

impl Test {
    // Wording is produced only when the caller asks for a failed term.
    fn check(
        &self,
        f: &dyn Facts,
        source: &str,
        expected: Option<bool>,
    ) -> Result<(bool, String), String> {
        let explain = |yes| expected.is_some_and(|wanted| wanted != yes);
        let result = match self {
            Self::Truth(a) => {
                let a = a.read(f)?;
                let yes = match &a {
                    Datum::Number(n) => *n != 0.,
                    Datum::Text(s) => !s.is_empty(),
                };
                (yes, explain(yes).then(|| format!("{source} is {a}")))
            }
            Self::Compare(end, left, op, right) => {
                let a = left.read(f)?;
                let b = right.read(f)?;
                let yes = a.compare(op, &b)?;
                let required = if yes {
                    match *op {
                        "<" => ">=",
                        ">" => "<=",
                        "<=" => ">",
                        ">=" => "<",
                        "!=" => "==",
                        _ => "!=",
                    }
                } else {
                    *op
                };
                let words = match required {
                    "<" => "less than",
                    ">" => "more than",
                    "<=" => "at most",
                    ">=" => "at least",
                    "!=" => "different from",
                    _ => "equal to",
                };
                (
                    yes,
                    explain(yes).then(|| {
                        format!(
                            "{} is {a}, expected a value {words} {b}",
                            source[..*end].trim_end()
                        )
                    }),
                )
            }
            Self::In(end, left, list) => {
                let a = left.read(f)?;
                let mut yes = false;
                for item in list {
                    if a.compare("==", &item.read(f)?)? {
                        yes = true;
                        break;
                    }
                }
                let said = if explain(yes) {
                    let values = list
                        .iter()
                        .map(|item| item.read(f).map(|v| v.to_string()))
                        .collect::<Result<Vec<_>, _>>()?;
                    Some(format!(
                        "{} is {a}, {} {}",
                        source[..*end].trim_end(),
                        if yes {
                            "expected a value outside"
                        } else {
                            "expected"
                        },
                        values.join(" or ")
                    ))
                } else {
                    None
                };
                (yes, said)
            }
            Self::Has(name, item) => {
                let set = f.set(name).ok_or_else(|| format!("Unknown set {name}"))?;
                let Datum::Text(value) = item.read(f)? else {
                    return Err("Expected text after has".into());
                };
                let yes = set.iter().any(|v| equal_text(v, &value));
                (
                    yes,
                    explain(yes).then(|| {
                        format!(
                            "{name} contains {} and must {} {value}",
                            if set.is_empty() {
                                "no values".into()
                            } else {
                                set.join(", ")
                            },
                            if yes { "exclude" } else { "include" }
                        )
                    }),
                )
            }
            Self::Zone(test, name, tol) => {
                let tolerance = tol
                    .as_ref()
                    .map(|e| numeric(e, f))
                    .transpose()?
                    .unwrap_or(0.);
                let yes = f
                    .zone(*test, name, tolerance)
                    .ok_or_else(|| format!("Zone {name} is unavailable"))?;
                let relation = match test {
                    ZoneTest::Crosses => "cross",
                    ZoneTest::Inside => "lie inside",
                    ZoneTest::Touches => "touch",
                };
                (
                    yes,
                    explain(yes).then(|| {
                        format!(
                            "The member {} {relation} {name}{}",
                            if yes { "does" } else { "does not" },
                            if *test == ZoneTest::Touches {
                                format!(" within {tolerance}")
                            } else {
                                String::new()
                            }
                        )
                    }),
                )
            }
        };
        Ok((result.0, result.1.unwrap_or_default()))
    }
}

struct Witness<'a> {
    matched: bool,
    span: &'a Range<usize>,
    said: String,
}
type FactError<'a> = (&'a Range<usize>, String);
impl Clause {
    fn evaluate<'a>(
        &'a self,
        f: &dyn Facts,
        source: &str,
        expected: Option<bool>,
    ) -> Result<Witness<'a>, FactError<'a>> {
        match self {
            Self::Term(span, test) => {
                let (matched, said) = test
                    .check(f, &source[span.clone()], expected)
                    .map_err(|e| (span, e))?;
                Ok(Witness {
                    matched,
                    span,
                    said,
                })
            }
            Self::Not(inner) => {
                let mut w = inner.evaluate(f, source, expected.map(|v| !v))?;
                w.matched = !w.matched;
                Ok(w)
            }
            Self::And(a, b) | Self::Or(a, b) => {
                let left = a.evaluate(f, source, expected)?;
                let decisive = left.matched == matches!(self, Self::Or(..));
                if decisive && expected.is_some() {
                    return Ok(left);
                }
                let right = b.evaluate(f, source, expected)?;
                Ok(if decisive { left } else { right })
            }
        }
    }
}

impl Condition {
    pub(crate) fn parse(text: &str) -> Result<Self, ParseError> {
        if let Some((at, _)) = text.char_indices().nth(512) {
            return Err(ParseError {
                at,
                expected: "Condition too long".into(),
            });
        }
        let mut parser = ConditionParser {
            input: Parser(text),
            len: text.len(),
        };
        let root = parser.or()?;
        if parser.input.peek().is_some() {
            return Err(parser.error("Unexpected text after condition"));
        }
        Ok(Self {
            source: text.to_owned(),
            root,
        })
    }
    pub(super) fn matches(&self, f: &dyn Facts) -> Result<bool, String> {
        self.root.evaluate(f, &self.source, None).map(|w| w.matched).map_err(|(_, e)| e)
    }

    pub(crate) fn eval(&self, f: &dyn Facts) -> Verdict {
        match self.root.evaluate(f, &self.source, Some(true)) {
            Ok(w) if w.matched => Verdict::Pass,
            Ok(w) => Verdict::Fail {
                term: w.span.clone(),
                said: w.said,
            },
            Err((term, said)) => Verdict::Fail {
                term: term.clone(),
                said,
            },
        }
    }
}

pub(super) struct MapFacts<'a>(pub &'a Values, pub &'a BTreeMap<String, String>);
impl Facts for MapFacts<'_> {
    fn number(&self, n: &str) -> Option<f64> {
        self.0.get(n).copied()
    }
    fn text(&self, n: &str) -> Option<Cow<'_, str>> {
        self.1.get(n).map(|s| Cow::Borrowed(s.as_str()))
    }
    fn set(&self, _: &str) -> Option<&[String]> {
        None
    }
    fn zone(&self, _: ZoneTest, _: &str, _: f64) -> Option<bool> {
        None
    }
}

/// Show when has no template revision at this boundary. Cache by exact
/// source, bounded per evaluator thread. Values always come from this call.
pub(crate) fn condition(
    text: &str,
    numbers: &Values,
    texts: &BTreeMap<String, String>,
) -> Result<bool, String> {
    compiled_condition(text)?
        .root
        .evaluate(&MapFacts(numbers, texts), text, None)
        .map(|w| w.matched)
        .map_err(|(_, e)| e)
}

pub(crate) fn compiled_condition(text: &str) -> Result<Rc<Condition>, String> {
    thread_local! {
        static PARSED: RefCell<BTreeMap<String, Rc<Condition>>> = const { RefCell::new(BTreeMap::new()) };
    }
    PARSED.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(c) = cache.get(text) {
            return Ok(Rc::clone(c));
        }
        let parsed = Rc::new(Condition::parse(text).map_err(|e| e.expected)?);
        if cache.len() >= 256 {
            cache.clear();
        }
        cache.insert(text.to_owned(), Rc::clone(&parsed));
        Ok::<_, String>(parsed)
    })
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

#[cfg(test)]
mod template_condition_tests {
    use super::*;
    struct Member(Vec<String>);
    impl Facts for Member {
        fn number(&self, name: &str) -> Option<f64> {
            (name == "length").then_some(12.)
        }
        fn text(&self, name: &str) -> Option<Cow<'_, str>> {
            (name == "at").then_some(Cow::Borrowed("middle"))
        }
        fn set(&self, name: &str) -> Option<&[String]> {
            (name == "tags").then_some(&self.0)
        }
        fn zone(&self, test: ZoneTest, name: &str, tol: f64) -> Option<bool> {
            (name == "rough").then_some(match test {
                ZoneTest::Inside => false,
                ZoneTest::Crosses => tol == 0.,
                ZoneTest::Touches => tol == 5.,
            })
        }
    }
    #[test]
    fn membership_and_stock_zone_queries() {
        let f = Member(vec!["Fire rated".into()]);
        let s="at in ('top', 'MIDDLE') and tags has 'fire RATED' and crosses(rough) and not inside(rough) and touches(rough, length - 7)";
        assert_eq!(Condition::parse(s).unwrap().eval(&f), Verdict::Pass);
        assert_eq!(
            Condition::parse("(length + 2) in (12,14)")
                .unwrap()
                .eval(&f),
            Verdict::Pass
        );
        for bad in [
            "at in ()",
            "tags has",
            "inside('rough')",
            "touches(rough)",
            "crosses(rough,1)",
            "at in ('top',)",
        ] {
            assert!(Condition::parse(bad).is_err(), "{bad}");
        }
    }
    #[test]
    fn smallest_failing_term_and_actual_limit() {
        let f = Member(vec![]);
        for (s, slice, wording) in [
            (
                "length and (at in ('top','bottom') or length <= 10)",
                "length <= 10",
                "length is 12, expected a value at most 10",
            ),
            (
                "'é' and at in ('top', 'bottom')  ",
                "at in ('top', 'bottom')",
                "at is middle, expected top or bottom",
            ),
            (
                "not (length >= 5 and length < 20)",
                "length < 20",
                "length is 12, expected a value at least 20",
            ),
            ("length and missing", "missing", "Unknown name missing"),
        ] {
            let Verdict::Fail { term, said } = Condition::parse(s).unwrap().eval(&f) else {
                panic!("{s}")
            };
            assert_eq!(&s[term], slice);
            assert_eq!(said, wording);
        }
    }
    #[test]
    fn cached_show_when_uses_current_values_and_reports_invalid_names() {
        let numbers = Values::from([("width".to_owned(), 40.)]);
        let texts = BTreeMap::new();
        let source = "(not(width < 30))";
        assert_eq!(condition(source, &numbers, &texts), Ok(true));
        assert_eq!(
            condition(source, &Values::from([("width".to_owned(), 20.)]), &texts),
            Ok(false)
        );
        // Existing Show when callers validate both sides, even after a match.
        assert!(condition("width or missing", &numbers, &texts).is_err());
    }
    #[test]
    fn character_limit_and_utf8_positions() {
        let full = format!("'{}'", "é".repeat(510));
        assert!(Condition::parse(&full).is_ok());
        assert_eq!(
            Condition::parse(&(full.clone() + " ")).unwrap_err().at,
            full.len()
        );
        let unfinished = "'é' and ";
        assert_eq!(
            Condition::parse(unfinished).unwrap_err().at,
            unfinished.len()
        );
    }
}
