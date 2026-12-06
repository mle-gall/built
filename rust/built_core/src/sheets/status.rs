// SPDX-License-Identifier: GPL-3.0-or-later
//! A sheet's derived status and its content stamp (docs/documentation.md
//! §1.7, §3.4). A status is never stored: it is a function of facts the
//! window's redraw cache and the sheet record hold.
//!
//! The content stamp hashes what the paper shows: the sheet's own printed
//! fields, every item's fields, and each frame's drawing. A drawing is
//! hashed canonically (segments quantized to a micrometre of paper, each
//! segment's ends in order, the set sorted), so the same model drawn again
//! on another day, by another thread split, stamps the same.
use super::issues::RevState;
use crate::doc::value::Value;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use sha2::{Digest, Sha256};

type Obj<'p> = Bound<'p, PyAny>;

/// The headline of a sheet's status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Primary {
    /// Every view drawn from the current model, nothing changed since an issue.
    UpToDate,
    /// A view or schedule has stale inputs; its redraw is queued or running.
    OutOfDate,
    /// The last revision is issued and the paper's content now differs from it.
    ChangedSince(String),
    /// A recipe rule would make this page, and the set leaves it out (G1).
    LeftOut,
}

/// What a status is derived from.
#[derive(Clone, Debug)]
pub struct Facts {
    /// A view of the sheet waits for its redraw.
    pub pending: bool,
    pub rev: RevState,
    /// Issued sheets: whether the current content differs from the issued
    /// one (`None` while the current drawing is not known yet).
    pub changed: Option<bool>,
    /// No rule made it (`made_by` empty).
    pub hand: bool,
    pub left_out: bool,
    /// Annotations bound to a view point that is gone.
    pub lost: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub primary: Primary,
    pub hand: bool,
    pub lost: usize,
}

pub fn status(f: &Facts) -> Status {
    let primary = if f.left_out {
        Primary::LeftOut
    } else if let RevState::Issued(rev) = &f.rev {
        match f.changed {
            Some(true) => Primary::ChangedSince(rev.clone()),
            Some(false) => Primary::UpToDate,
            None => Primary::OutOfDate,
        }
    } else if f.pending {
        Primary::OutOfDate
    } else {
        Primary::UpToDate
    };
    Status { primary, hand: f.hand, lost: f.lost }
}

impl Status {
    /// The headline in English (the UI translates it).
    pub fn word(&self) -> String {
        match &self.primary {
            Primary::UpToDate => "Up to date".into(),
            Primary::OutOfDate => "Out of date".into(),
            Primary::ChangedSince(r) => format!("Changed since {r}"),
            Primary::LeftOut => "Left out".into(),
        }
    }
    pub fn key(&self) -> &'static str {
        match &self.primary {
            Primary::UpToDate => "up_to_date",
            Primary::OutOfDate => "out_of_date",
            Primary::ChangedSince(_) => "changed",
            Primary::LeftOut => "left_out",
        }
    }
}

// ---- Stamps -------------------------------------------------------------------

/// Paper millimetres to the micrometre.
fn q(v: f64) -> i64 {
    (v * 1000.0).round() as i64
}

/// A frame drawing's canonical hash: segments (`segs` n×4 paper mm, with
/// their `kinds` and `tags` when given) and fill rings (each n×2).
pub fn drawing_hash(segs: &[f64], kinds: &[i64], tags: &[String], fills: &[Vec<f64>]) -> String {
    let mut rows: Vec<([i64; 4], i64, &str)> = segs
        .chunks_exact(4)
        .enumerate()
        .map(|(i, s)| {
            let (a, b) = ((q(s[0]), q(s[1])), (q(s[2]), q(s[3])));
            let (a, b) = if a <= b { (a, b) } else { (b, a) };
            ([a.0, a.1, b.0, b.1], kinds.get(i).copied().unwrap_or(0), tags.get(i).map_or("", String::as_str))
        })
        .collect();
    rows.sort_unstable();
    let mut h = Sha256::new();
    h.update(b"segs");
    for (s, k, t) in &rows {
        for v in s {
            h.update(v.to_le_bytes());
        }
        h.update(k.to_le_bytes());
        h.update(t.as_bytes());
        h.update([0]);
    }
    let mut rings: Vec<Vec<(i64, i64)>> = fills
        .iter()
        .map(|r| {
            let mut pts: Vec<(i64, i64)> = r.chunks_exact(2).map(|p| (q(p[0]), q(p[1]))).collect();
            pts.sort_unstable();
            pts
        })
        .collect();
    rings.sort_unstable();
    h.update(b"fills");
    for r in &rings {
        h.update((r.len() as u64).to_le_bytes());
        for (x, y) in r {
            h.update(x.to_le_bytes());
            h.update(y.to_le_bytes());
        }
    }
    hex(&h.finalize())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A field value written the same way every time: record handles (they
/// change at every open) and opaque objects are left out.
fn canon(v: &Value, out: &mut String) {
    match v {
        Value::None => out.push('N'),
        Value::Bool(b) => out.push(if *b { 'T' } else { 'F' }),
        Value::Int(i) => out.push_str(&format!("i{i}")),
        Value::Float(f) => out.push_str(&format!("f{f:?}")),
        Value::Str(s) => {
            out.push_str(&format!("s{}:", s.len()));
            out.push_str(s);
        }
        Value::Vector(p) => out.push_str(&format!("v{:?}", p)),
        Value::List(items) | Value::Tuple(items) => {
            out.push('[');
            for x in items {
                canon(x, out);
                out.push(',');
            }
            out.push(']');
        }
        Value::Dict(pairs) => {
            let mut parts: Vec<(String, String)> = pairs
                .iter()
                .map(|(k, x)| {
                    let (mut a, mut b) = (String::new(), String::new());
                    canon(k, &mut a);
                    canon(x, &mut b);
                    (a, b)
                })
                .collect();
            parts.sort();
            out.push('{');
            for (a, b) in parts {
                out.push_str(&a);
                out.push(':');
                out.push_str(&b);
                out.push(',');
            }
            out.push('}');
        }
        Value::ElementKey(_) | Value::Opaque(_) => out.push('~'),
    }
}

/// The sheet fields that reach the paper (not its record bookkeeping, nor
/// guides, nor the item lists: items are stamped one by one).
const PRINTED: &[&str] = &[
    "name", "number", "paper", "landscape", "margin_mm", "border", "border_mm", "border_color",
    "border_radius_mm", "border_style",
];
/// Item fields that do not change what is printed.
const UNPRINTED: &[&str] = &["uid", "locked", "group_id", "list_name", "hold_a", "hold_b"];

fn fields_text(fields: &super::model::Fields, keep: impl Fn(&str) -> bool) -> String {
    let mut keys: Vec<&String> = fields.0.keys().filter(|k| keep(k)).collect();
    keys.sort();
    let mut out = String::new();
    for k in keys {
        out.push_str(k);
        out.push('=');
        canon(&fields.0[k], &mut out);
        out.push(';');
    }
    out
}

/// The sheet's content stamp from its records and each frame's drawing
/// hash (`frames`: frame uid, or index when it has none → hash). None when
/// a frame's hash is missing (its drawing is not known yet).
pub fn content_stamp(sheet: &Obj<'_>, frames: &Bound<'_, PyDict>) -> PyResult<Option<String>> {
    use crate::doc::py::handle_key;
    let mut h = Sha256::new();
    let own = super::model::read_fields(handle_key(sheet)?)?;
    h.update(fields_text(&own, |k| PRINTED.contains(&k)).as_bytes());
    let mut seen = std::collections::HashSet::new();
    for (i, f) in sheet.getattr("frames")?.try_iter()?.enumerate() {
        let f = f?;
        let uid: String = f.getattr("uid")?.extract()?;
        // Keyed as the issued payload keys them: a uid, else (empty or
        // repeated) the frame's place.
        let key = if uid.is_empty() || !seen.insert(uid.clone()) { i.into_pyobject(sheet.py())?.into_any() } else { uid.into_pyobject(sheet.py())?.into_any() };
        let Some(hash) = frames.get_item(&key)?.filter(|v| !v.is_none()) else {
            return Ok(None);
        };
        h.update(b"frame:");
        h.update(hash.extract::<String>()?.as_bytes());
    }
    // A placed schedule's rows from the current model (§3.4: the
    // schedule row hashes); its fields are stamped below with the others.
    for hash in super::items_e::live_hashes(sheet.py(), sheet)? {
        h.update(b"schedule:");
        h.update(hash.as_bytes());
    }
    for item in sheet.call_method0("all_items")?.try_iter()? {
        let item = item?;
        let f = super::model::read_fields(handle_key(&item)?)?;
        h.update(item.get_type().name()?.to_string().as_bytes());
        h.update(fields_text(&f, |k| !UNPRINTED.contains(&k)).as_bytes());
    }
    Ok(Some(hex(&h.finalize())))
}

/// Annotations bound to a view (`anchor_uid`) that is no longer on the sheet.
pub fn lost(sheet: &Obj<'_>) -> PyResult<usize> {
    let mut uids = std::collections::HashSet::new();
    for f in sheet.getattr("frames")?.try_iter()? {
        uids.insert(f?.getattr("uid")?.extract::<String>()?);
    }
    let mut n = 0;
    for list in ["cotas", "cotas_ang", "cotas_rad", "etiquetas", "niveles", "llamadas", "texts"] {
        let Some(items) = sheet.getattr_opt(list)?.filter(|v| !v.is_none()) else { continue };
        for item in items.try_iter()? {
            let item = item?;
            for attr in ["anchor_uid", "frame_uid"] {
                if let Some(u) = item.getattr_opt(attr)? {
                    let u: String = u.extract().unwrap_or_default();
                    if !u.is_empty() && !uids.contains(&u) {
                        n += 1;
                        break;
                    }
                }
            }
        }
    }
    Ok(n)
}

// ---- Python -------------------------------------------------------------------

fn floats(v: &Obj<'_>) -> PyResult<Vec<f64>> {
    let np = v.py().import("numpy")?;
    let a = np.call_method1("ascontiguousarray", (v, "float64"))?.call_method1("reshape", (-1,))?;
    let a = a.cast_into::<numpy::PyArray1<f64>>()?;
    use numpy::PyArrayMethods;
    Ok(a.readonly().as_slice()?.to_vec())
}

/// A frame drawing's hash (`sheet_redraw`'s product: `segs`, `kinds`,
/// `tags`, `fills`).
#[pyfunction]
pub fn sheet_drawing_hash(drawing: &Bound<'_, PyDict>) -> PyResult<String> {
    let segs = match drawing.get_item("segs")? {
        Some(v) if !v.is_none() => floats(&v)?,
        _ => Vec::new(),
    };
    let kinds: Vec<i64> = match drawing.get_item("kinds")? {
        Some(v) if !v.is_none() => floats(&v)?.into_iter().map(|k| k as i64).collect(),
        _ => Vec::new(),
    };
    let tags: Vec<String> = match drawing.get_item("tags")? {
        Some(v) if !v.is_none() => v.try_iter()?.map(|t| t?.str().map(|s| s.to_string())).collect::<PyResult<_>>()?,
        _ => Vec::new(),
    };
    let mut fills = Vec::new();
    if let Some(v) = drawing.get_item("fills")?.filter(|v| !v.is_none()) {
        for r in v.try_iter()? {
            fills.push(floats(&r?)?);
        }
    }
    Ok(drawing_hash(&segs, &kinds, &tags, &fills))
}

/// The sheet's content stamp; see `content_stamp`.
#[pyfunction]
pub fn sheet_content_stamp(sheet: &Obj<'_>, frames: &Bound<'_, PyDict>) -> PyResult<Option<String>> {
    content_stamp(sheet, frames)
}

/// The status of facts `{"pending", "state" (never|open|issued), "rev",
/// "changed" (bool | None), "hand", "left_out", "lost"}`: `{"key", "word",
/// "hand", "lost"}`.
#[pyfunction]
pub fn sheet_status<'p>(facts: &Bound<'p, PyDict>) -> PyResult<Bound<'p, PyDict>> {
    let py = facts.py();
    let get = |k: &str| facts.get_item(k);
    let flag = |k: &str| -> PyResult<bool> { Ok(get(k)?.is_some_and(|v| v.is_truthy().unwrap_or(false))) };
    let rev: String = get("rev")?.map(|v| v.extract()).transpose()?.unwrap_or_default();
    let state: String = get("state")?.map(|v| v.extract()).transpose()?.unwrap_or_default();
    let f = Facts {
        pending: flag("pending")?,
        rev: match state.as_str() {
            "issued" => RevState::Issued(rev),
            "open" => RevState::Open(rev),
            _ => RevState::Never,
        },
        changed: get("changed")?.filter(|v| !v.is_none()).map(|v| v.is_truthy()).transpose()?,
        hand: flag("hand")?,
        left_out: flag("left_out")?,
        lost: get("lost")?.map(|v| v.extract()).transpose()?.unwrap_or(0),
    };
    let s = status(&f);
    let d = PyDict::new(py);
    d.set_item("key", s.key())?;
    d.set_item("word", s.word())?;
    d.set_item("hand", s.hand)?;
    d.set_item("lost", s.lost)?;
    Ok(d)
}

/// Annotations bound to a view no longer on the sheet, and (with the
/// model) hand annotations whose model point is gone (G1, §1.6).
#[pyfunction]
#[pyo3(signature = (sheet, scene=None))]
pub fn sheet_lost_count(sheet: &Obj<'_>, scene: Option<&Obj<'_>>) -> PyResult<usize> {
    let mut n = lost(sheet)?;
    if let Some(scene) = scene.filter(|s| !s.is_none()) {
        n += super::sets::anchor::lost_items(scene, sheet)?.len();
    }
    Ok(n)
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    for f in [
        wrap_pyfunction!(sheet_drawing_hash, m)?,
        wrap_pyfunction!(sheet_content_stamp, m)?,
        wrap_pyfunction!(sheet_status, m)?,
        wrap_pyfunction!(sheet_lost_count, m)?,
    ] {
        m.add_function(f)?;
    }
    let _ = PyList::empty(m.py());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(rev: RevState, changed: Option<bool>, pending: bool) -> Facts {
        Facts { pending, rev, changed, hand: true, left_out: false, lost: 0 }
    }

    #[test]
    fn status_cases_from_fake_stamps() {
        let issued = RevState::Issued("P02".into());
        // The stamp at issue equals the stamp now: up to date, though views redraw.
        assert_eq!(status(&facts(issued.clone(), Some(false), true)).primary, Primary::UpToDate);
        assert_eq!(status(&facts(issued.clone(), Some(true), false)).word(), "Changed since P02");
        // Not known yet: its redraw runs.
        assert_eq!(status(&facts(issued, None, false)).primary, Primary::OutOfDate);
        assert_eq!(status(&facts(RevState::Open("P03".into()), Some(true), true)).primary, Primary::OutOfDate);
        assert_eq!(status(&facts(RevState::Never, None, false)).primary, Primary::UpToDate);
        let left = Facts { left_out: true, ..facts(RevState::Never, None, true) };
        assert_eq!(status(&left).word(), "Left out");
        let s = status(&Facts { lost: 2, hand: false, ..facts(RevState::Never, None, false) });
        assert_eq!((s.hand, s.lost), (false, 2));
    }

    #[test]
    fn a_drawing_hash_ignores_order_direction_and_noise() {
        let a = drawing_hash(&[0., 0., 10., 0., 5., 5., 5., 9.], &[1, 2], &[], &[vec![0., 0., 1., 0., 1., 1.]]);
        let b = drawing_hash(&[5., 9., 5., 5., 10., 0.0000001, 0., 0.], &[2, 1], &[], &[vec![1., 1., 0., 0., 1., 0.]]);
        assert_eq!(a, b);
        let moved = drawing_hash(&[0., 0., 10., 0., 5., 5., 5., 9.1], &[1, 2], &[], &[vec![0., 0., 1., 0., 1., 1.]]);
        assert_ne!(a, moved);
        let kind = drawing_hash(&[0., 0., 10., 0., 5., 5., 5., 9.], &[1, 1], &[], &[vec![0., 0., 1., 0., 1., 1.]]);
        assert_ne!(a, kind);
    }
}
