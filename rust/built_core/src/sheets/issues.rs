// SPDX-License-Identifier: GPL-3.0-or-later
//! The sheet record's revisions and the model's issues
//! (docs/documentation.md §1.1, §1.4).
//!
//! A sheet's `revisions` are `{rev, issue, date, purpose, drawn}`, oldest
//! first. The last one is *open* while its `issue` is empty (started, not
//! yet sent) and *issued* otherwise. A sheet whose last revision is issued
//! is frozen: its paper shows the issued drawing until the next revision
//! starts. A label (P01, P02…) is given once and never renumbered.
//!
//! The issues live in the journalled root table `sheet_issues`:
//! `{"store": "file" | "folder", "issues": [{key, date, purpose, sheets:
//! [{sheet, number, title, rev, file}]}]}`. Each issued sheet keeps two
//! files, `issued/<issue>/<file>.pdf` (the page as sent, the record a
//! compare reads) and `issued/<issue>/<file>.frames` (what its frames draw
//! while frozen, as `sheet_redraw::set_sheet_issued` returned it, packed by
//! `encode_receipt`). While the model is open they are held in the scene's
//! `_issued_blobs`; a save writes them into the archive (`store: "file"`,
//! and every recovery autosave) or into `<model folder>/<model name>
//! issued/` (`store: "folder"`).
use pyo3::exceptions::{PyKeyError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList, PyString, PyTuple};
use serde_json::{json, Value as J};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

type Obj<'p> = Bound<'p, PyAny>;

pub(crate) const TABLE: &str = "sheet_issues";
pub(crate) const PREFIX: &str = "issued/";
const BLOBS: &str = "_issued_blobs";
/// The default revision scheme (a set recipe's `revision_scheme`, G1).
const REV_PREFIX: &str = "P";
const REV_DIGITS: usize = 2;

// ---- Plain data ---------------------------------------------------------------

fn plain(v: &Obj<'_>) -> PyResult<J> {
    let py = v.py();
    let p = py.import("built_core.doc_model")?.call_method1("plain", (v,))?;
    let text: String = py.import("json")?.call_method1("dumps", (p,))?.extract()?;
    serde_json::from_str(&text).map_err(|e| PyValueError::new_err(e.to_string()))
}

fn to_py<'p>(py: Python<'p>, v: &J) -> PyResult<Obj<'p>> {
    py.import("json")?.call_method1("loads", (v.to_string(),))
}

fn text(v: &J, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_owned()
}

// ---- Revisions ----------------------------------------------------------------

/// Where a sheet's revisions stand.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RevState {
    /// Never issued and nothing started.
    Never,
    /// This revision is started and not yet issued.
    Open(String),
    /// This revision is the last issued; the sheet is frozen.
    Issued(String),
}

pub fn rev_state(revs: &[J]) -> RevState {
    match revs.last() {
        None => RevState::Never,
        Some(r) if text(r, "issue").is_empty() => RevState::Open(text(r, "rev")),
        Some(r) => RevState::Issued(text(r, "rev")),
    }
}

/// `P01`, `P02`… for revision `n`.
pub fn rev_label(n: u32) -> String {
    format!("{REV_PREFIX}{n:0REV_DIGITS$}")
}

/// The number at the end of a label (`P03` → 3).
fn rev_number(label: &str) -> Option<u32> {
    let digits: String = label.chars().rev().take_while(|c| c.is_ascii_digit()).collect();
    digits.chars().rev().collect::<String>().parse().ok()
}

/// The label the next revision gets: one past the highest given, so a label
/// is never given twice.
pub fn next_rev(revs: &[J]) -> String {
    rev_label(revs.iter().filter_map(|r| rev_number(&text(r, "rev"))).max().unwrap_or(0) + 1)
}

/// A started revision appended (nothing when one is open already).
pub fn started(revs: &[J]) -> Option<Vec<J>> {
    if matches!(rev_state(revs), RevState::Open(_)) {
        return None;
    }
    let mut out = revs.to_vec();
    out.push(json!({"rev": next_rev(revs), "issue": "", "date": "", "purpose": "", "drawn": ""}));
    Some(out)
}

/// The revisions after issue `key`: the open one filled, else a new one.
pub fn issued(revs: &[J], key: &str, date: &str, purpose: &str, drawn: &str) -> (Vec<J>, String) {
    let mut out = revs.to_vec();
    if !matches!(rev_state(revs), RevState::Open(_)) {
        out = started(revs).expect("no open revision");
    }
    let last = out.last_mut().expect("a revision");
    last["issue"] = json!(key);
    last["date"] = json!(date);
    last["purpose"] = json!(purpose);
    last["drawn"] = json!(drawn);
    let rev = text(last, "rev");
    (out, rev)
}

fn json_of(v: &crate::doc::value::Value) -> J {
    use crate::doc::value::Value as V;
    match v {
        V::None | V::ElementKey(_) | V::Opaque(_) => J::Null,
        V::Bool(b) => json!(b),
        V::Int(i) => json!(i),
        V::Float(f) => json!(f),
        V::Str(s) => json!(s),
        V::Vector(p) => json!(p),
        V::List(l) | V::Tuple(l) => J::Array(l.iter().map(json_of).collect()),
        V::Dict(d) => J::Object(
            d.iter()
                .filter_map(|(k, x)| match k {
                    V::Str(k) => Some((k.clone(), json_of(x))),
                    _ => None,
                })
                .collect(),
        ),
    }
}

/// A sheet's revisions, read straight from the document.
pub(crate) fn revisions(sheet: &Obj<'_>) -> PyResult<Vec<J>> {
    if let Ok(key) = crate::doc::py::handle_key(sheet) {
        if let Ok(f) = crate::sheets::model::read_fields(key) {
            if let Some(v) = f.0.get("revisions") {
                return Ok(json_of(v).as_array().cloned().unwrap_or_default());
            }
        }
    }
    let v = plain(&sheet.getattr("revisions")?)?;
    Ok(v.as_array().cloned().unwrap_or_default())
}

// ---- The issue table ----------------------------------------------------------

pub(crate) fn table(scene: &Obj<'_>) -> PyResult<J> {
    let v = match scene.getattr_opt(TABLE)? {
        Some(t) if !t.is_none() => plain(&t)?,
        _ => J::Null,
    };
    Ok(if v.is_object() { v } else { json!({}) })
}

pub(crate) fn store_of(t: &J) -> &str {
    match t["store"].as_str() {
        Some("folder") => "folder",
        _ => "file",
    }
}

fn issues_of(t: &J) -> Vec<J> {
    t["issues"].as_array().cloned().unwrap_or_default()
}

/// `001`, `002`…: one past the highest key.
fn next_issue_key(issues: &[J]) -> String {
    let n = issues.iter().filter_map(|i| text(i, "key").parse::<u32>().ok()).max().unwrap_or(0) + 1;
    format!("{n:03}")
}

/// A file name from a sheet's number and revision (no path separators, no
/// characters a file system refuses).
pub fn file_stem(number: &str, rev: &str) -> String {
    let raw = format!("{} {}", number.trim(), rev).trim().to_owned();
    let clean: String = raw
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '-' } else { c })
        .collect();
    let clean = clean.trim_matches(|c: char| c == '.' || c.is_whitespace()).to_owned();
    if clean.is_empty() { rev.to_owned() } else { clean }
}

/// The member of an issued sheet's file, `ext` `pdf` or `frames`.
pub fn member(issue: &str, file: &str, ext: &str) -> String {
    format!("{PREFIX}{issue}/{file}.{ext}")
}

/// Every member the issue table names.
fn members(t: &J) -> Vec<String> {
    let mut out = Vec::new();
    for issue in issues_of(t) {
        let key = text(&issue, "key");
        for s in issue["sheets"].as_array().into_iter().flatten() {
            let file = text(s, "file");
            for ext in ["pdf", "frames"] {
                out.push(member(&key, &file, ext));
            }
        }
    }
    out
}

/// The issue and sheet entry of revision `rev` of the sheet whose uid is
/// `uid` (the last issued when `rev` is empty).
fn find_issue(t: &J, revs: &[J], uid: &str, rev: &str) -> Option<(J, J, J)> {
    let r = revs
        .iter()
        .rev()
        .find(|r| !text(r, "issue").is_empty() && (rev.is_empty() || text(r, "rev") == rev))?
        .clone();
    let key = text(&r, "issue");
    let issue = issues_of(t).into_iter().find(|i| text(i, "key") == key)?;
    let entry = issue["sheets"].as_array()?.iter().find(|s| text(s, "sheet") == uid)?.clone();
    Some((r, issue, entry))
}

// ---- The drawings held while the model is open --------------------------------

fn blobs<'p>(scene: &Obj<'p>) -> PyResult<Bound<'p, PyDict>> {
    if let Some(d) = scene.getattr_opt(BLOBS)?.and_then(|d| d.cast_into::<PyDict>().ok()) {
        return Ok(d);
    }
    let d = PyDict::new(scene.py());
    scene.setattr(BLOBS, &d)?;
    Ok(d)
}

/// The bytes of an issued member, if the model holds them.
#[pyfunction]
pub fn sheet_issued_blob<'p>(scene: &Obj<'p>, member: &str) -> PyResult<Option<Bound<'p, PyBytes>>> {
    Ok(blobs(scene)?.get_item(member)?.and_then(|b| b.cast_into::<PyBytes>().ok()))
}

// ---- Sheets by key ------------------------------------------------------------

/// A sheet named by its record, its document key, its uid or its number.
pub(crate) fn find_sheet<'p>(scene: &Obj<'p>, which: &Obj<'p>) -> PyResult<Obj<'p>> {
    let class = which.py().import("built_core.composition")?.getattr("Composicion")?;
    if which.is_instance(&class)? {
        return Ok(which.clone());
    }
    for sheet in scene.getattr("compositions")?.try_iter()? {
        let sheet = sheet?;
        if let Ok(k) = which.extract::<i64>() {
            if sheet.getattr("_doc_key")?.extract::<i64>().ok() == Some(k) {
                return Ok(sheet);
            }
        } else if let Ok(s) = which.extract::<String>() {
            if !s.is_empty()
                && (sheet.getattr("uid")?.extract::<String>()? == s || sheet.getattr("number")?.extract::<String>()? == s)
            {
                return Ok(sheet);
            }
        }
    }
    Err(PyKeyError::new_err(format!("No sheet {}", which.repr()?)))
}

pub(crate) fn uid_of(sheet: &Obj<'_>) -> PyResult<String> {
    sheet.getattr("uid")?.extract()
}

fn new_uid(py: Python<'_>) -> PyResult<String> {
    py.import("uuid")?.call_method0("uuid4")?.getattr("hex")?.extract()
}

// ---- Numbers ------------------------------------------------------------------

/// The number after `last`: its trailing digits plus one, as wide
/// (`A-109` → `A-110`); `S-<n>` when it has none.
pub fn number_after(last: &str, count: usize) -> String {
    let digits: String = last.chars().rev().take_while(|c| c.is_ascii_digit()).collect::<String>().chars().rev().collect();
    if digits.is_empty() {
        return format!("S-{}", count + 1);
    }
    let head = &last[..last.len() - digits.len()];
    let n: u64 = digits.parse().unwrap_or(0) + 1;
    format!("{head}{n:0w$}", w = digits.len())
}

/// A sheet entering the model (a new sheet, a duplicate, a pasted or
/// template sheet): a number of its own; a copy also leaves its source's
/// uid, revisions and rule behind (its uid comes with its first issue).
/// Runs inside the step that adds it.
pub(crate) fn settle_new_sheet(scene: &Obj<'_>, sheet: &Obj<'_>) -> PyResult<()> {
    let py = sheet.py();
    let mut uids = Vec::new();
    let mut numbers = Vec::new();
    for other in scene.getattr("compositions")?.try_iter()? {
        let other = other?;
        if other.is(sheet) {
            continue;
        }
        uids.push(uid_of(&other)?);
        numbers.push(other.getattr("number")?.extract::<String>()?);
    }
    let uid = uid_of(sheet)?;
    let copy = !uid.is_empty() && uids.contains(&uid);
    if copy {
        sheet.setattr("uid", "")?;
        // A copy of an issued sheet is a new sheet: it was never sent.
        sheet.setattr("revisions", PyList::empty(py))?;
        sheet.setattr("made_by", py.None())?;
    }
    let number: String = sheet.getattr("number")?.extract()?;
    if number.is_empty() || numbers.contains(&number) {
        let mut next = number_after(numbers.iter().rev().find(|n| !n.is_empty()).map_or("", |s| s), numbers.len());
        while numbers.contains(&next) {
            next = number_after(&next, numbers.len());
        }
        sheet.setattr("number", next)?;
    }
    Ok(())
}

/// A sheet written without a number is written numbered, as an open would
/// number it (`migrate_sheet`), so a save, an open and a save again write
/// the same file.
pub(crate) fn number_archived(raw: &Bound<'_, PyDict>, index: usize) -> PyResult<()> {
    let py = raw.py();
    if raw.get_item("number")?.is_some_and(|n| n.is_truthy().unwrap_or(false)) {
        return Ok(());
    }
    let mut number = String::new();
    if let Some(block) = raw.get_item("cajetin")?.and_then(|b| b.cast_into::<PyDict>().ok()) {
        let mut row = None;
        if let Some(rows) = block.get_item("campos")? {
            for r in rows.try_iter()? {
                let r = r?;
                if crate::sheets::composition::field_key(py, &r.get_item(0)?.str()?.to_string())? == Some("lamina") {
                    row = Some(r);
                    break;
                }
            }
        }
        let value = match &row {
            Some(r) => r.get_item(1)?,
            None => block.get_item("lamina")?.unwrap_or_else(|| py.None().into_bound(py)),
        };
        let value = if value.is_truthy()? { value.str()?.to_string() } else { String::new() };
        if !value.trim().is_empty() && !value.contains('{') {
            number = value.trim().to_owned();
            match &row {
                Some(r) => r.set_item(1, "{sheet.number}")?,
                None => block.set_item("lamina", "{sheet.number}")?,
            }
        }
    }
    if number.is_empty() {
        number = format!("S-{}", index + 1);
    }
    raw.set_item("number", number)
}

/// Today's sheets: a number from the title block's sheet row (else
/// `S-<index>`); the row then reads the number (`{sheet.number}`). The uid
/// comes with the first issue (`sheet_issue`), so an open and a save
/// without changes write the same file.
pub(crate) fn migrate_sheet(sheet: &Obj<'_>, raw: &Bound<'_, PyDict>, index: usize) -> PyResult<()> {
    let py = sheet.py();
    if raw.get_item("number")?.is_some_and(|n| n.is_truthy().unwrap_or(false)) {
        return Ok(());
    }
    let mut number = String::new();
    let block = sheet.getattr("cajetin")?;
    if !block.is_none() {
        let mut row = None;
        for r in block.getattr("campos")?.try_iter()? {
            let r = r?;
            let label = r.get_item(0)?.str()?.to_string();
            if crate::sheets::composition::field_key(py, &label)? == Some("lamina") {
                row = Some(r);
                break;
            }
        }
        let value = match &row {
            Some(r) => r.get_item(1)?,
            None => block.getattr("lamina")?,
        };
        let value = if value.is_truthy()? { value.str()?.to_string() } else { String::new() };
        if !value.trim().is_empty() && !value.contains('{') {
            number = value.trim().to_owned();
            match &row {
                Some(r) => r.set_item(1, "{sheet.number}")?,
                None => block.setattr("lamina", "{sheet.number}")?,
            }
        }
    }
    if number.is_empty() {
        number = format!("S-{}", index + 1);
    }
    sheet.setattr("number", number)
}

// ---- Steps --------------------------------------------------------------------

/// One journalled change of sheet records and the issue table, run inside a
/// `SheetCommand` (History replays its transaction for undo).
#[pyclass(module = "built_core", frozen)]
pub struct SheetRecordEdit {
    /// `(sheet, field, value)` writes.
    fields: Vec<(Py<PyAny>, String, Py<PyAny>)>,
    /// The new issue table, when it changes, and the scene that holds it.
    table: Option<(Py<PyAny>, Py<PyAny>)>,
}

#[pymethods]
impl SheetRecordEdit {
    #[pyo3(name = "do")]
    fn run(&self, py: Python<'_>) -> PyResult<()> {
        for (sheet, field, value) in &self.fields {
            let v = py.import("copy")?.call_method1("deepcopy", (value.bind(py),))?;
            sheet.bind(py).setattr(field.as_str(), v)?;
        }
        if let Some((scene, t)) = &self.table {
            let v = py.import("copy")?.call_method1("deepcopy", (t.bind(py),))?;
            scene.bind(py).setattr(TABLE, v)?;
        }
        Ok(())
    }
    fn undo(&self) -> PyResult<()> {
        Err(pyo3::exceptions::PyNotImplementedError::new_err("replayed by History"))
    }
    fn journalled(&self) -> bool {
        true
    }
    fn restore_preview(&self) {}
    /// The scene and records it holds, for the cycle collector.
    fn __traverse__(&self, visit: pyo3::PyVisit<'_>) -> Result<(), pyo3::PyTraverseError> {
        for (sheet, _, value) in &self.fields {
            visit.call(sheet)?;
            visit.call(value)?;
        }
        if let Some((scene, t)) = &self.table {
            visit.call(scene)?;
            visit.call(t)?;
        }
        Ok(())
    }
}

fn run_edit<'p>(
    history: &Obj<'p>,
    fields: Vec<(Obj<'p>, &str, Obj<'p>)>,
    table: Option<&J>,
) -> PyResult<Bound<'p, PyDict>> {
    let py = history.py();
    let scene = history.getattr("scene")?;
    let edit = SheetRecordEdit {
        fields: fields.into_iter().map(|(s, f, v)| (s.unbind(), f.to_owned(), v.unbind())).collect(),
        table: table.map(|t| to_py(py, t).map(|v| (scene.clone().unbind(), v.unbind()))).transpose()?,
    };
    let command = py.import("built_core.history")?.call_method1("SheetCommand", (Py::new(py, edit)?,))?;
    crate::protocol::execute(history, &command)
}

fn refused<'p>(py: Python<'p>, why: &str) -> PyResult<Bound<'p, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("ok", false)?;
    d.set_item("step", py.None())?;
    d.set_item("error", py.None())?;
    d.set_item("rejected", why)?;
    Ok(d)
}

/// Start the next revision of `sheet` (record, document key, uid or
/// number): an issued sheet's paper follows the model again. One step;
/// refused when a revision is open. Answers `rev`, the label started.
#[pyfunction]
pub fn sheet_rev_start<'p>(history: &Obj<'p>, sheet: &Obj<'p>) -> PyResult<Bound<'p, PyDict>> {
    let py = history.py();
    let sheet = find_sheet(&history.getattr("scene")?, sheet)?;
    let revs = revisions(&sheet)?;
    let Some(next) = started(&revs) else {
        if let RevState::Open(r) = rev_state(&revs) {
            return refused(py, &format!("{r} is already started"));
        }
        unreachable!()
    };
    let rev = text(next.last().unwrap(), "rev");
    let out = run_edit(history, vec![(sheet, "revisions", to_py(py, &J::Array(next))?)], None)?;
    out.set_item("rev", rev)?;
    Ok(out)
}

/// Issue `sheets` (records, keys, uids or numbers) as one issue: each gets
/// its open revision filled or the next one, and keeps the drawing it was
/// issued with. `drawings` maps each sheet's uid to `{"pdf": bytes,
/// "frames": bytes, "drawn": content stamp}` (the window makes them:
/// `sheet_workspace` issue). One step; answers `issue` (its key) and
/// `revs` (uid → label).
#[pyfunction]
#[pyo3(signature = (history, sheets, drawings, purpose = "", date = None))]
pub fn sheet_issue<'p>(
    history: &Obj<'p>,
    sheets: &Obj<'p>,
    drawings: &Bound<'p, PyDict>,
    purpose: &str,
    date: Option<String>,
) -> PyResult<Bound<'p, PyDict>> {
    let py = history.py();
    let scene = history.getattr("scene")?;
    let mut chosen = Vec::new();
    for s in sheets.try_iter()? {
        let sheet = find_sheet(&scene, &s?)?;
        if !chosen.iter().any(|c: &Obj| c.is(&sheet)) {
            chosen.push(sheet);
        }
    }
    if chosen.is_empty() {
        return refused(py, "No sheet to issue");
    }
    // Every drawing is checked before anything changes.
    let mut parts = Vec::new();
    let mut fields = Vec::new();
    for sheet in &chosen {
        let mut uid = uid_of(sheet)?;
        let d = match drawings.get_item(&uid)?.filter(|_| !uid.is_empty()) {
            Some(d) => Some(d),
            None => drawings.get_item(sheet.getattr("_doc_key")?)?,
        }
        .ok_or_else(|| PyValueError::new_err(format!("no drawing for sheet {}", sheet.getattr("name").map(|n| n.to_string()).unwrap_or_default())))?;
        if uid.is_empty() {
            // An older sheet: the issue gives it its identity.
            uid = new_uid(py)?;
            fields.push((sheet.clone(), "uid", PyString::new(py, &uid).into_any()));
        }
        let pdf = d.get_item("pdf")?.cast_into::<PyBytes>()?;
        if !pdf.as_bytes().starts_with(b"%PDF") {
            return Err(PyValueError::new_err("the issued drawing is not a PDF"));
        }
        let frames = d.get_item("frames")?.cast_into::<PyBytes>()?;
        decode(frames.as_bytes())?;
        let drawn: String = d.get_item("drawn")?.extract()?;
        parts.push((uid, pdf, frames, drawn));
    }
    let date = match date {
        Some(d) if !d.is_empty() => d,
        _ => py.import("datetime")?.getattr("date")?.call_method0("today")?.call_method0("isoformat")?.extract()?,
    };
    let mut t = table(&scene)?;
    let mut issues = issues_of(&t);
    let key = next_issue_key(&issues);
    let held = blobs(&scene)?;
    let mut entries = Vec::new();
    let revs_out = PyDict::new(py);
    let mut files: Vec<String> = Vec::new();
    for (sheet, (uid, pdf, frames, drawn)) in chosen.iter().zip(parts) {
        let (revs, rev) = issued(&revisions(sheet)?, &key, &date, purpose, &drawn);
        let number: String = sheet.getattr("number")?.extract()?;
        let mut file = file_stem(&number, &rev);
        let base = file.clone();
        let mut n = 2;
        while files.contains(&file) {
            file = format!("{base} ({n})");
            n += 1;
        }
        files.push(file.clone());
        held.set_item(member(&key, &file, "pdf"), pdf)?;
        held.set_item(member(&key, &file, "frames"), frames)?;
        entries.push(json!({"sheet": uid, "number": number,
            "title": sheet.getattr("name")?.extract::<String>()?, "rev": rev, "file": file}));
        revs_out.set_item(&uid, &rev)?;
        fields.push((sheet.clone(), "revisions", to_py(py, &J::Array(revs))?));
    }
    issues.push(json!({"key": key, "date": date, "purpose": purpose, "sheets": entries}));
    t["issues"] = J::Array(issues);
    if t["store"].is_null() {
        t["store"] = json!("file");
    }
    let out = run_edit(history, fields, Some(&t))?;
    out.set_item("issue", &key)?;
    out.set_item("revs", revs_out)?;
    Ok(out)
}

/// Where issued drawings are kept: `file` (inside the model file) or
/// `folder` (next to the model, `<name> issued/`). One step; the drawings
/// move at the next save.
#[pyfunction]
pub fn set_issued_store<'p>(history: &Obj<'p>, store: &str) -> PyResult<Bound<'p, PyDict>> {
    let py = history.py();
    if !matches!(store, "file" | "folder") {
        return Err(PyValueError::new_err(format!("store is file or folder, not {store:?}")));
    }
    let mut t = table(&history.getattr("scene")?)?;
    if store_of(&t) == store {
        return refused(py, "Already so");
    }
    t["store"] = json!(store);
    run_edit(history, vec![], Some(&t))
}

// ---- Queries ------------------------------------------------------------------

/// A sheet's revision state: `{"state": "never" | "open" | "issued", "rev"
/// (the open or last issued label), "next" (the label a new revision would
/// get), "issue", "date", "purpose", "drawn", "member" (the frames of the
/// issued drawing, when issued)}`.
#[pyfunction]
pub fn sheet_rev_state<'p>(scene: &Obj<'p>, sheet: &Obj<'p>) -> PyResult<Bound<'p, PyDict>> {
    let py = scene.py();
    let sheet = find_sheet(scene, sheet)?;
    let revs = revisions(&sheet)?;
    let d = PyDict::new(py);
    let (state, rev) = match rev_state(&revs) {
        RevState::Never => ("never", String::new()),
        RevState::Open(r) => ("open", r),
        RevState::Issued(r) => ("issued", r),
    };
    d.set_item("state", state)?;
    d.set_item("rev", rev)?;
    d.set_item("next", next_rev(&revs))?;
    let last = revs.last().cloned().unwrap_or(J::Null);
    for k in ["issue", "date", "purpose", "drawn"] {
        d.set_item(k, text(&last, k))?;
    }
    let mut frames = py.None().into_bound(py);
    if state == "issued" {
        if let Some((_, issue, entry)) = find_issue(&table(scene)?, &revs, &uid_of(&sheet)?, "") {
            frames = PyString::new(py, &member(&text(&issue, "key"), &text(&entry, "file"), "frames")).into_any();
        }
    }
    d.set_item("member", frames)?;
    Ok(d)
}

/// The drawing revision `rev` (the last issued when empty) of `sheet` was
/// issued with, from the model alone (no linked file, no folder needed when
/// it is kept inside the file): `{"rev", "issue", "date", "purpose",
/// "drawn", "pdf": bytes | None, "frames": bytes | None, "member"}`, or None
/// when that revision was never issued.
#[pyfunction]
#[pyo3(signature = (scene, sheet, rev = ""))]
pub fn sheet_issued_drawing<'p>(scene: &Obj<'p>, sheet: &Obj<'p>, rev: &str) -> PyResult<Option<Bound<'p, PyDict>>> {
    let py = scene.py();
    let sheet = find_sheet(scene, sheet)?;
    let revs = revisions(&sheet)?;
    let Some((r, issue, entry)) = find_issue(&table(scene)?, &revs, &uid_of(&sheet)?, rev) else {
        return Ok(None);
    };
    let d = PyDict::new(py);
    for k in ["rev", "issue", "date", "purpose", "drawn"] {
        d.set_item(k, text(&r, k))?;
    }
    let key = text(&issue, "key");
    let file = text(&entry, "file");
    d.set_item("pdf", sheet_issued_blob(scene, &member(&key, &file, "pdf"))?)?;
    d.set_item("frames", sheet_issued_blob(scene, &member(&key, &file, "frames"))?)?;
    d.set_item("member", member(&key, &file, "frames"))?;
    Ok(Some(d))
}

/// Every issued revision of `sheet`, oldest first: `[(rev, member)]`.
#[pyfunction]
pub fn sheet_issued_revisions<'p>(scene: &Obj<'p>, sheet: &Obj<'p>) -> PyResult<Vec<(String, String)>> {
    let sheet = find_sheet(scene, sheet)?;
    let revs = revisions(&sheet)?;
    let t = table(scene)?;
    let uid = uid_of(&sheet)?;
    let mut out = Vec::new();
    for r in revs.iter().filter(|r| !text(r, "issue").is_empty()) {
        if let Some((_, issue, entry)) = find_issue(&t, &revs, &uid, &text(r, "rev")) {
            out.push((text(r, "rev"), member(&text(&issue, "key"), &text(&entry, "file"), "frames")));
        }
    }
    Ok(out)
}

/// A sheet's revisions in brief, without the issue table: `(state, rev,
/// drawn, next)` (`state` never | open | issued).
#[pyfunction]
pub fn sheet_rev_brief(sheet: &Obj<'_>) -> PyResult<(String, String, String, String)> {
    let revs = revisions(sheet)?;
    let (state, rev) = match rev_state(&revs) {
        RevState::Never => ("never", String::new()),
        RevState::Open(r) => ("open", r),
        RevState::Issued(r) => ("issued", r),
    };
    let drawn = revs.last().map(|r| text(r, "drawn")).unwrap_or_default();
    Ok((state.into(), rev, drawn, next_rev(&revs)))
}

/// For every frozen sheet (its last revision issued), the member of the
/// frames it was issued with: `{sheet document key: member}`.
#[pyfunction]
pub fn sheet_frozen_members<'p>(scene: &Obj<'p>) -> PyResult<Bound<'p, PyDict>> {
    let py = scene.py();
    let out = PyDict::new(py);
    let mut t = None;
    for sheet in scene.getattr("compositions")?.try_iter()? {
        let sheet = sheet?;
        let revs = revisions(&sheet)?;
        if !matches!(rev_state(&revs), RevState::Issued(_)) {
            continue;
        }
        if t.is_none() {
            t = Some(table(scene)?);
        }
        if let Some((_, issue, entry)) = find_issue(t.as_ref().unwrap(), &revs, &uid_of(&sheet)?, "") {
            out.set_item(sheet.getattr("_doc_key")?, member(&text(&issue, "key"), &text(&entry, "file"), "frames"))?;
        }
    }
    Ok(out)
}

/// The model's issued-drawings store: `file` or `folder`.
#[pyfunction]
pub fn sheet_issued_store(scene: &Obj<'_>) -> PyResult<String> {
    Ok(store_of(&table(scene)?).to_owned())
}

// ---- The frozen frames' payload (receipt) codec -------------------------------
//
// `set_sheet_issued` answers `{frame uid: (drawing dict | None, picture |
// None, annotation rows)}` of plain values and numpy arrays. Kept as
// `BRCP1\n` + zlib(u32 header length, JSON header, raw buffers); the
// header tags what JSON cannot say: `{"$t": [...]}` a tuple, `{"$d":
// [[k, v], ...]}` a dict, `{"$b": [at, len]}` bytes, `{"$a": [at, len,
// dtype, shape]}` an array, `{"$f": "nan" | "inf" | "-inf"}`. Nothing in
// it runs code when read.

const MAGIC: &[u8] = b"BRCP1\n";
const DTYPES: &[&str] = &["<f8", "<f4", "<i8", "<i4", "<i2", "|i1", "|u1", "<u4", "<u8", "|b1"];

fn pack(v: &Obj<'_>, buf: &mut Vec<u8>, depth: usize) -> PyResult<J> {
    use pyo3::types::{PyBool, PyFloat, PyInt};
    if depth > 64 {
        return Err(PyValueError::new_err("drawing nested too deep"));
    }
    if v.is_none() {
        return Ok(J::Null);
    }
    if let Ok(b) = v.cast::<PyBool>() {
        return Ok(J::Bool(b.is_true()));
    }
    if v.is_instance_of::<PyInt>() {
        return Ok(json!(v.extract::<i64>()?));
    }
    if v.is_instance_of::<PyFloat>() {
        let x: f64 = v.extract()?;
        return Ok(if x.is_finite() {
            json!(x)
        } else {
            json!({"$f": if x.is_nan() { "nan" } else if x > 0.0 { "inf" } else { "-inf" }})
        });
    }
    if let Ok(s) = v.cast::<PyString>() {
        return Ok(J::String(s.to_str()?.to_owned()));
    }
    if let Ok(b) = v.cast::<PyBytes>() {
        let at = buf.len();
        buf.extend_from_slice(b.as_bytes());
        return Ok(json!({"$b": [at, b.as_bytes().len()]}));
    }
    let py = v.py();
    let np = py.import("numpy")?;
    if v.is_instance(&np.getattr("ndarray")?)? {
        let a = np.call_method1("ascontiguousarray", (v,))?;
        let dtype: String = a.getattr("dtype")?.getattr("str")?.extract()?;
        if !DTYPES.contains(&dtype.as_str()) {
            return Err(PyValueError::new_err(format!("an issued drawing cannot keep {dtype} arrays")));
        }
        let shape: Vec<usize> = a.getattr("shape")?.extract()?;
        let bytes = a.call_method0("tobytes")?.cast_into::<PyBytes>()?;
        let at = buf.len();
        buf.extend_from_slice(bytes.as_bytes());
        return Ok(json!({"$a": [at, bytes.as_bytes().len(), dtype, shape]}));
    }
    if v.is_instance(&np.getattr("generic")?)? {
        return pack(&v.call_method0("item")?, buf, depth + 1);
    }
    if let Ok(t) = v.cast::<PyTuple>() {
        let items = t.iter().map(|x| pack(&x, buf, depth + 1)).collect::<PyResult<Vec<_>>>()?;
        return Ok(json!({"$t": items}));
    }
    if let Ok(l) = v.cast::<PyList>() {
        return Ok(J::Array(l.iter().map(|x| pack(&x, buf, depth + 1)).collect::<PyResult<Vec<_>>>()?));
    }
    if let Ok(d) = v.cast::<PyDict>() {
        let mut pairs = Vec::new();
        for (k, x) in d.iter() {
            pairs.push(J::Array(vec![pack(&k, buf, depth + 1)?, pack(&x, buf, depth + 1)?]));
        }
        return Ok(json!({"$d": pairs}));
    }
    Err(PyValueError::new_err(format!(
        "an issued drawing cannot keep a {}",
        v.get_type().name()?
    )))
}

fn unpack<'p>(py: Python<'p>, v: &J, buf: &[u8], depth: usize) -> PyResult<Obj<'p>> {
    let bad = || PyValueError::new_err("damaged issued drawing");
    if depth > 64 {
        return Err(bad());
    }
    Ok(match v {
        J::Null => py.None().into_bound(py),
        J::Bool(b) => pyo3::types::PyBool::new(py, *b).to_owned().into_any(),
        J::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.into_pyobject(py)?.into_any()
            } else {
                n.as_f64().ok_or_else(bad)?.into_pyobject(py)?.into_any()
            }
        }
        J::String(s) => PyString::new(py, s).into_any(),
        J::Array(items) => PyList::new(py, items.iter().map(|x| unpack(py, x, buf, depth + 1)).collect::<PyResult<Vec<_>>>()?)?.into_any(),
        J::Object(o) => {
            let slice = |at: &J, len: &J| -> PyResult<&[u8]> {
                let (at, len) = (at.as_u64().ok_or_else(bad)? as usize, len.as_u64().ok_or_else(bad)? as usize);
                buf.get(at..at.checked_add(len).ok_or_else(bad)?).ok_or_else(bad)
            };
            if let Some(t) = o.get("$t").and_then(J::as_array) {
                PyTuple::new(py, t.iter().map(|x| unpack(py, x, buf, depth + 1)).collect::<PyResult<Vec<_>>>()?)?.into_any()
            } else if let Some(pairs) = o.get("$d").and_then(J::as_array) {
                let d = PyDict::new(py);
                for p in pairs {
                    let p = p.as_array().filter(|p| p.len() == 2).ok_or_else(bad)?;
                    d.set_item(unpack(py, &p[0], buf, depth + 1)?, unpack(py, &p[1], buf, depth + 1)?)?;
                }
                d.into_any()
            } else if let Some(b) = o.get("$b").and_then(J::as_array).filter(|b| b.len() == 2) {
                PyBytes::new(py, slice(&b[0], &b[1])?).into_any()
            } else if let Some(a) = o.get("$a").and_then(J::as_array).filter(|a| a.len() == 4) {
                let dtype = a[2].as_str().filter(|d| DTYPES.contains(d)).ok_or_else(bad)?;
                let shape: Vec<usize> = a[3].as_array().ok_or_else(bad)?.iter().map(|x| x.as_u64().map(|n| n as usize).ok_or_else(bad)).collect::<PyResult<_>>()?;
                let bytes = PyBytes::new(py, slice(&a[0], &a[1])?);
                let np = py.import("numpy")?;
                np.call_method1("frombuffer", (bytes, dtype))?
                    .call_method1("reshape", (PyTuple::new(py, shape)?,))?
                    .call_method0("copy")?
            } else if let Some(f) = o.get("$f").and_then(J::as_str) {
                match f {
                    "nan" => f64::NAN,
                    "inf" => f64::INFINITY,
                    "-inf" => f64::NEG_INFINITY,
                    _ => return Err(bad()),
                }
                .into_pyobject(py)?
                .into_any()
            } else {
                return Err(bad());
            }
        }
    })
}

/// The frozen frames' payload as bytes (`set_sheet_issued`'s answer).
#[pyfunction]
pub fn encode_receipt<'p>(receipt: &Obj<'p>) -> PyResult<Bound<'p, PyBytes>> {
    let mut buf = Vec::new();
    let head = pack(receipt, &mut buf, 0)?.to_string().into_bytes();
    let mut body = Vec::with_capacity(4 + head.len() + buf.len());
    body.extend_from_slice(&(head.len() as u32).to_le_bytes());
    body.extend_from_slice(&head);
    body.extend_from_slice(&buf);
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    z.write_all(&body).map_err(|e| PyValueError::new_err(e.to_string()))?;
    let mut out = MAGIC.to_vec();
    out.extend(z.finish().map_err(|e| PyValueError::new_err(e.to_string()))?);
    Ok(PyBytes::new(receipt.py(), &out))
}

fn decode(data: &[u8]) -> PyResult<(J, Vec<u8>)> {
    let bad = || PyValueError::new_err("damaged issued drawing");
    let rest = data.strip_prefix(MAGIC).ok_or_else(bad)?;
    let mut body = Vec::new();
    flate2::read::ZlibDecoder::new(rest).read_to_end(&mut body).map_err(|_| bad())?;
    let n = u32::from_le_bytes(body.get(..4).ok_or_else(bad)?.try_into().map_err(|_| bad())?) as usize;
    let head = body.get(4..4 + n).ok_or_else(bad)?;
    let head: J = serde_json::from_slice(head).map_err(|_| bad())?;
    Ok((head, body[4 + n..].to_vec()))
}

/// The frozen frames' payload read back from `encode_receipt`'s bytes.
#[pyfunction]
pub fn decode_receipt<'p>(py: Python<'p>, data: &[u8]) -> PyResult<Obj<'p>> {
    let (head, buf) = decode(data)?;
    unpack(py, &head, &buf, 0)
}

// ---- Saving and opening -------------------------------------------------------

/// The folder `store: "folder"` keeps a model's issued drawings in.
pub fn folder_for(model: &Path) -> Option<PathBuf> {
    let stem = model.file_stem()?.to_string_lossy().to_string();
    Some(model.parent()?.join(format!("{stem} issued")))
}

/// Write the issue table into the payload, and the drawings it names: into
/// the archive (`_issued_blobs`) when kept in the file or for a recovery
/// autosave, else for the folder (`_issued_folder`, written next to the
/// file after it). `_issued_cleanup` lists folder files a file store no
/// longer needs.
pub(crate) fn archive(scene: &Obj<'_>, out: &Bound<'_, PyDict>, recovery: bool) -> PyResult<()> {
    let py = scene.py();
    let t = table(scene)?;
    if t.as_object().is_none_or(|o| o.is_empty()) {
        return Ok(());
    }
    out.set_item(TABLE, to_py(py, &t)?)?;
    let held = blobs(scene)?;
    let named = PyDict::new(py);
    for m in members(&t) {
        if let Some(b) = held.get_item(&m)? {
            named.set_item(&m, b)?;
        }
    }
    if recovery || store_of(&t) == "file" {
        if !named.is_empty() {
            out.set_item("_issued_blobs", named)?;
        }
        if !recovery {
            out.set_item("_issued_cleanup", members(&t))?;
        }
    } else if !named.is_empty() {
        out.set_item("_issued_folder", named)?;
    }
    Ok(())
}

/// After a save to `path`: write the folder's drawings, or remove the
/// folder copies a file store took back (only the files the table names,
/// then the folders left empty).
pub(crate) fn after_save(path: &Path, folder: Option<&Bound<'_, PyDict>>, cleanup: Option<Vec<String>>) -> PyResult<()> {
    let Some(root) = folder_for(path) else { return Ok(()) };
    let io = |e: std::io::Error| pyo3::exceptions::PyOSError::new_err(format!("{}: {e}", root.display()));
    if let Some(files) = folder {
        for (m, data) in files.iter() {
            let m: String = m.extract()?;
            let Some(rel) = m.strip_prefix(PREFIX) else { continue };
            let target = root.join(rel);
            let data = data.cast_into::<PyBytes>()?;
            if std::fs::read(&target).is_ok_and(|old| old == data.as_bytes()) {
                continue;
            }
            std::fs::create_dir_all(target.parent().unwrap_or(&root)).map_err(io)?;
            let tmp = target.with_extension("part");
            std::fs::write(&tmp, data.as_bytes()).map_err(io)?;
            std::fs::rename(&tmp, &target).map_err(io)?;
        }
    }
    if let Some(names) = cleanup {
        if root.is_dir() {
            let mut dirs = std::collections::BTreeSet::new();
            for m in names {
                let Some(rel) = m.strip_prefix(PREFIX) else { continue };
                let target = root.join(rel);
                if target.is_file() {
                    std::fs::remove_file(&target).map_err(io)?;
                }
                if let Some(p) = target.parent() {
                    dirs.insert(p.to_path_buf());
                }
            }
            for d in dirs.iter().rev() {
                let _ = std::fs::remove_dir(d);
            }
            let _ = std::fs::remove_dir(&root);
        }
    }
    Ok(())
}

/// The issue table back from a payload.
pub(crate) fn restore(scene: &Obj<'_>, payload: &Bound<'_, PyDict>) -> PyResult<()> {
    let py = scene.py();
    let t = match payload.get_item(TABLE)? {
        Some(v) if v.is_instance_of::<PyDict>() => plain(&v)?,
        _ => json!({}),
    };
    scene.setattr(TABLE, to_py(py, &t)?)
}

/// The drawings an archive holds (`issued/…` members).
pub(crate) fn read_archive(scene: &Obj<'_>, archive: &Obj<'_>) -> PyResult<()> {
    let held = PyDict::new(scene.py());
    scene.setattr(BLOBS, &held)?;
    for name in archive.call_method0("namelist")?.try_iter()? {
        let name = name?;
        if name.extract::<String>()?.starts_with(PREFIX) {
            held.set_item(&name, archive.call_method1("read", (&name,))?)?;
        }
    }
    Ok(())
}

/// A folder store's drawings, read next to the model at `path` (those the
/// archive did not hold already). A missing one stays missing: the sheet
/// says so and shows its current drawing.
pub(crate) fn read_folder(scene: &Obj<'_>, path: &Path) -> PyResult<()> {
    let t = table(scene)?;
    if store_of(&t) != "folder" {
        return Ok(());
    }
    let Some(root) = folder_for(path) else { return Ok(()) };
    let held = blobs(scene)?;
    for m in members(&t) {
        if held.contains(&m)? {
            continue;
        }
        if let Ok(data) = std::fs::read(root.join(m.trim_start_matches(PREFIX))) {
            held.set_item(&m, PyBytes::new(scene.py(), &data))?;
        }
    }
    Ok(())
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<SheetRecordEdit>()?;
    for f in [
        wrap_pyfunction!(sheet_rev_state, m)?,
        wrap_pyfunction!(sheet_issued_drawing, m)?,
        wrap_pyfunction!(sheet_issued_revisions, m)?,
        wrap_pyfunction!(sheet_issued_store, m)?,
        wrap_pyfunction!(sheet_rev_brief, m)?,
        wrap_pyfunction!(sheet_frozen_members, m)?,
        wrap_pyfunction!(sheet_issued_blob, m)?,
        wrap_pyfunction!(encode_receipt, m)?,
        wrap_pyfunction!(decode_receipt, m)?,
    ] {
        m.add_function(f)?;
    }
    Ok(())
}

/// The commands, on `built_core.command_protocol`.
pub(crate) fn register_commands(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(sheet_rev_start, m)?)?;
    m.add_function(wrap_pyfunction!(sheet_issue, m)?)?;
    m.add_function(wrap_pyfunction!(set_issued_store, m)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rev(r: &str, issue: &str) -> J {
        json!({"rev": r, "issue": issue, "date": "", "purpose": "", "drawn": ""})
    }

    #[test]
    fn labels_follow_the_highest_and_are_never_given_twice() {
        assert_eq!(next_rev(&[]), "P01");
        assert_eq!(next_rev(&[rev("P01", "001"), rev("P02", "002")]), "P03");
        // A revision given out of order still advances past it.
        assert_eq!(next_rev(&[rev("P07", "001"), rev("P02", "002")]), "P08");
        assert_eq!(rev_label(12), "P12");
    }

    #[test]
    fn an_issue_fills_the_open_revision_else_appends_one() {
        let (open, _) = (started(&[rev("P01", "001")]).unwrap(), ());
        assert_eq!(rev_state(&open), RevState::Open("P02".into()));
        assert!(started(&open).is_none(), "one open revision at a time");
        let (after, label) = issued(&open, "002", "2026-12-05", "For comment", "s");
        assert_eq!((after.len(), label.as_str()), (2, "P02"));
        assert_eq!(rev_state(&after), RevState::Issued("P02".into()));
        let (again, label) = issued(&after, "003", "2026-12-06", "", "t");
        assert_eq!((again.len(), label.as_str()), (3, "P03"));
        // Earlier revisions are never rewritten.
        assert_eq!(again[..2], after[..]);
        assert_eq!(rev_state(&[]), RevState::Never);
    }

    #[test]
    fn numbers_and_file_names() {
        assert_eq!(number_after("A-109", 3), "A-110");
        assert_eq!(number_after("A-099", 3), "A-100");
        assert_eq!(number_after("Plans", 3), "S-4");
        assert_eq!(number_after("", 0), "S-1");
        assert_eq!(file_stem("A/1:01", "P02"), "A-1-01 P02");
        assert_eq!(file_stem("", "P02"), "P02");
        assert_eq!(member("001", "A-101 P01", "pdf"), "issued/001/A-101 P01.pdf");
        assert_eq!(next_issue_key(&[json!({"key": "009"})]), "010");
    }

    #[test]
    fn the_folder_sits_next_to_the_model() {
        assert_eq!(folder_for(Path::new("/p/House.built")).unwrap(), Path::new("/p/House issued"));
    }

    #[test]
    fn a_damaged_receipt_is_refused() {
        assert!(decode(b"nope").is_err());
        assert!(decode(b"BRCP1\nxx").is_err());
    }
}
