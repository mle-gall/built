//! The sheet record in a window (docs/documentation.md §1.7, §3.2): which
//! issued drawing each sheet's paper shows, each sheet's content stamp and
//! its derived status. The model says which revision is issued
//! (`built_core.sheet_frozen_members`); this installs that revision's kept
//! frames through `set_sheet_issued`, so an issued sheet never redraws
//! until its next revision starts, in every window, after a reopen too.
use super::*;
use pyo3::types::{PyList, PyModule};

fn core(py: Python<'_>) -> PyResult<Bound<'_, PyModule>> {
    py.import("built_core")
}

/// Install the issued drawings the model (and this window's comparison,
/// `_sheet_compare`: `{sheet key: member}`) asks for. Replans only when the
/// document or the comparison changed.
pub(super) fn plan(view: &Obj<'_>, scene: &Obj<'_>) -> PyResult<()> {
    let py = view.py();
    let version: i64 = scene.getattr("version")?.extract()?;
    let compare = view
        .getattr_opt("_sheet_compare")?
        .filter(|v| v.is_truthy().unwrap_or(false));
    let compare_sig = match &compare {
        Some(c) => c.repr()?.to_string(),
        None => String::new(),
    };
    let c = state(view)?;
    if c.borrow().issued_plan.as_ref() == Some(&(version, compare_sig.clone())) {
        return Ok(());
    }
    let core = core(py)?;
    let want = core
        .call_method1("sheet_frozen_members", (scene,))?
        .cast_into::<PyDict>()?;
    if let Some(cmp) = &compare {
        if let Ok(d) = cmp.cast::<PyDict>() {
            want.update(d.as_mapping())?;
        }
    }
    let mut keep = HashSet::new();
    for sheet in scene.getattr("compositions")?.try_iter()? {
        let sheet = sheet?;
        let key = id(&sheet)?;
        keep.insert(key);
        let member: Option<String> = want.get_item(key)?.map(|m| m.extract()).transpose()?;
        let (have, missing) = {
            let b = c.borrow();
            (b.issued.get(&key).cloned(), b.missing.contains(&key))
        };
        if member == have && !missing {
            continue;
        }
        match member {
            Some(m) => {
                let blob = core.call_method1("sheet_issued_blob", (scene, &m))?;
                let receipt = if blob.is_none() {
                    None
                } else {
                    match core.call_method1("decode_receipt", (&blob,)) {
                        Ok(r) => Some(r.cast_into::<PyDict>()?),
                        Err(e) => {
                            e.print(py);
                            None
                        }
                    }
                };
                match receipt {
                    Some(r) => {
                        set_sheet_issued(view, &sheet, true, None, Some(&r))?;
                        c.borrow_mut().missing.remove(&key);
                    }
                    None => {
                        // Not held (a folder store moved or deleted): the
                        // sheet says so and shows its current drawing.
                        if have.is_some() {
                            set_sheet_issued(view, &sheet, false, None, None)?;
                        }
                        c.borrow_mut().missing.insert(key);
                    }
                }
                c.borrow_mut().issued.insert(key, m);
            }
            None => {
                if have.is_some() {
                    set_sheet_issued(view, &sheet, false, None, None)?;
                }
                let mut b = c.borrow_mut();
                b.issued.remove(&key);
                b.missing.remove(&key);
            }
        }
    }
    let mut b = c.borrow_mut();
    b.issued.retain(|k, _| keep.contains(k));
    b.missing.retain(|k| keep.contains(k));
    b.issued_plan = Some((version, compare_sig));
    Ok(())
}

/// After an issue in this window: the frames it froze are that member's.
pub fn note_issued(view: &Obj<'_>, sheet: &Obj<'_>, member: &str) -> PyResult<()> {
    let c = state(view)?;
    let mut b = c.borrow_mut();
    let key = id(sheet)?;
    b.issued.insert(key, member.to_owned());
    b.missing.remove(&key);
    Ok(())
}

fn is_vector(f: &Obj<'_>) -> PyResult<bool> {
    Ok(f.getattr("style")?.eq("vectorial")? && !f.getattr("perspective")?.is_truthy()?)
}

/// A raster frame's hash: its fields, and the model changes that touched
/// it while frozen (its pixels are not compared).
fn raster_hash(f: &Obj<'_>, touched: u64) -> PyResult<String> {
    Ok(format!("raster:{}:{touched}", signature(f)?))
}

/// What frame `f` draws now (its drawing, or the current one behind a
/// frozen paper), hashed; None while that drawing is not made yet.
fn frame_hash(py: Python<'_>, cache: &mut FrameCache, f: &Obj<'_>) -> PyResult<Option<String>> {
    let key = id(f)?;
    let Some(entry) = cache.frames.get_mut(&key) else {
        return Ok(None);
    };
    if !is_vector(f)? {
        return Ok(if entry.frozen {
            Some(raster_hash(f, entry.touched)?)
        } else if entry.drawn == Some(entry.generation) {
            Some(raster_hash(f, 0)?)
        } else {
            None
        });
    }
    let (drawing, ready) = if entry.frozen {
        (&entry.live, entry.live_drawn == Some(entry.generation))
    } else {
        (&entry.product, entry.drawn == Some(entry.generation))
    };
    if !ready {
        return Ok(None);
    }
    if let Some((g, h)) = &entry.hash {
        if *g == entry.generation {
            return Ok(Some(h.clone()));
        }
    }
    let h: String = match drawing {
        Some(d) => core(py)?.call_method1("sheet_drawing_hash", (d.bind(py),))?.extract()?,
        None => "empty".into(),
    };
    entry.hash = Some((entry.generation, h.clone()));
    Ok(Some(h))
}

fn frame_keys<'p>(sheet: &Obj<'p>) -> PyResult<Vec<(Obj<'p>, Obj<'p>)>> {
    let py = sheet.py();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (i, f) in sheet.getattr("frames")?.try_iter()?.enumerate() {
        let f = f?;
        let uid: String = f.getattr("uid")?.extract()?;
        let key = if uid.is_empty() || !seen.insert(uid.clone()) {
            i.into_pyobject(py)?.into_any()
        } else {
            uid.into_pyobject(py)?.into_any()
        };
        out.push((key, f));
    }
    Ok(out)
}

/// The content stamp of what `sheet` would print from the current model
/// (`built_core.sheet_content_stamp`), None while a drawing is pending.
#[pyfunction]
pub fn sheet_stamp(view: &Obj<'_>, sheet: &Obj<'_>) -> PyResult<Option<String>> {
    let py = view.py();
    let scene = view.getattr("source_viewport")?.getattr("scene")?;
    let c = state(view)?;
    let mut cache = c.borrow_mut();
    // Placed schedules' tables change between model versions (they settle).
    let tables: u64 = core(py)?.call_method0("sheet_schedules_generation")?.extract()?;
    let mut sig = format!("{}:{tables}", scene.getattr("version")?.extract::<i64>()?);
    let frames = frame_keys(sheet)?;
    for (_, f) in &frames {
        let k = cache.observe(f)?;
        let e = &cache.frames[&k];
        sig.push_str(&format!(
            ";{}:{:?}:{:?}:{}:{}",
            e.generation, e.drawn, e.live_drawn, e.touched, e.frozen
        ));
    }
    let key = id(sheet)?;
    if let Some((s, stamp)) = cache.stamps.get(&key) {
        if *s == sig {
            return Ok(stamp.clone());
        }
    }
    let hashes = PyDict::new(py);
    for (k, f) in &frames {
        match frame_hash(py, &mut cache, f)? {
            Some(h) => hashes.set_item(k, h)?,
            None => {
                cache.stamps.insert(key, (sig, None));
                return Ok(None);
            }
        }
    }
    let stamp: Option<String> = core(py)?
        .call_method1("sheet_content_stamp", (sheet, hashes))?
        .extract()?;
    cache.stamps.insert(key, (sig, stamp.clone()));
    Ok(stamp)
}

/// The stamp of the drawing an issue is made with: `receipt` is
/// `set_sheet_issued`'s answer.
#[pyfunction]
pub fn receipt_stamp(sheet: &Obj<'_>, receipt: &Bound<'_, PyDict>) -> PyResult<Option<String>> {
    let py = sheet.py();
    let hashes = PyDict::new(py);
    for (k, f) in frame_keys(sheet)? {
        let Some(row) = receipt.get_item(&k)? else { continue };
        let drawing = row.get_item(0)?;
        let h: String = if !drawing.is_none() {
            core(py)?.call_method1("sheet_drawing_hash", (drawing,))?.extract()?
        } else if row.get_item(1)?.is_none() && is_vector(&f)? {
            "empty".into()
        } else {
            raster_hash(&f, 0)?
        };
        hashes.set_item(k, h)?;
    }
    core(py)?.call_method1("sheet_content_stamp", (sheet, hashes))?.extract()
}

/// The sheet's derived status in this window: `{"key", "word", "hand",
/// "lost", "state", "rev", "next", "missing"}` (built_core.sheet_status,
/// plus the revision and whether an issued drawing is missing).
#[pyfunction]
pub fn sheet_status<'p>(view: &Obj<'p>, sheet: &Obj<'p>) -> PyResult<Bound<'p, PyDict>> {
    let py = view.py();
    let core = core(py)?;
    let (state_word, rev, drawn, next): (String, String, String, String) =
        core.call_method1("sheet_rev_brief", (sheet,))?.extract()?;
    let scene = view.getattr("source_viewport")?.getattr("scene")?;
    let key = id(sheet)?;
    let c = state(view)?;
    let (pending, sig, missing) = {
        let mut cache = c.borrow_mut();
        // A placed schedule waiting for a change to settle is pending too.
        let mut pending = core.call_method1("sheet_schedules_pending", (sheet,))?.is_truthy()?;
        let tables: u64 = core.call_method0("sheet_schedules_generation")?.extract()?;
        let lost_gen: u64 = core.call_method0("sheet_lost_generation")?.extract()?;
        let mut sig = format!("{}:{tables}:{state_word}:{rev}:{drawn}:{lost_gen}", scene.getattr("version")?.extract::<i64>()?);
        for f in sheet.getattr("frames")?.try_iter()? {
            let f = f?;
            let k = cache.observe(&f)?;
            let e = &cache.frames[&k];
            pending |= !e.frozen && e.drawn != Some(e.generation);
            sig.push_str(&format!(
                ";{}:{:?}:{:?}:{}:{}",
                e.generation, e.drawn, e.live_drawn, e.touched, e.frozen
            ));
        }
        let missing = cache.missing.contains(&key);
        sig.push_str(if missing { ":missing" } else { "" });
        if let Some((s, d)) = cache.statuses.get(&key) {
            if *s == sig {
                return Ok(d.bind(py).clone());
            }
        }
        (pending, sig, missing)
    };
    let changed = if state_word == "issued" {
        sheet_stamp(view, sheet)?.map(|now| now != drawn)
    } else {
        None
    };
    let facts = PyDict::new(py);
    facts.set_item("pending", pending)?;
    facts.set_item("state", &state_word)?;
    facts.set_item("rev", &rev)?;
    facts.set_item("changed", changed)?;
    facts.set_item("hand", sheet.getattr("made_by")?.is_none())?;
    facts.set_item("left_out", false)?;
    facts.set_item("lost", core.call_method1("sheet_lost_count", (sheet, &scene))?)?;
    let out = core.call_method1("sheet_status", (facts,))?.cast_into::<PyDict>()?;
    out.set_item("state", state_word)?;
    out.set_item("rev", rev)?;
    out.set_item("next", next)?;
    out.set_item("missing", missing)?;
    c.borrow_mut().statuses.insert(key, (sig, out.clone().unbind()));
    Ok(out)
}

/// Issue `sheets` from this window (docs/documentation.md §1.4): each
/// sheet's frames freeze on what they draw now, its page is written as a
/// PDF with the same writer as export, and `sheet_issue` records the issue
/// as one step with both kept. Answers the command's reply; a refused or
/// failed issue leaves the sheets as they were.
#[pyfunction]
#[pyo3(signature = (view, history, sheets, purpose = "", ground = None, doc_path = None, providers = None, date = None))]
#[allow(clippy::too_many_arguments)]
pub fn issue_sheets<'p>(
    view: &Obj<'p>,
    history: &Obj<'p>,
    sheets: &Obj<'p>,
    purpose: &str,
    ground: Option<&Obj<'p>>,
    doc_path: Option<&Obj<'p>>,
    providers: Option<&Obj<'p>>,
    date: Option<String>,
) -> PyResult<Bound<'p, PyDict>> {
    let py = view.py();
    let core = core(py)?;
    let frames = py.import("built_render.sheet_frames")?;
    let sheets: Vec<Obj<'p>> = sheets.try_iter()?.collect::<PyResult<_>>()?;
    // Placed schedules issue as the current model makes them (no change
    // left waiting to settle).
    core.call_method1("sheet_schedules_sync", (history.getattr("scene")?, history, false, true))?;
    let drawings = PyDict::new(py);
    let mut frozen = Vec::new();
    let result = (|| -> PyResult<Bound<'p, PyDict>> {
        let dir = py.import("tempfile")?.call_method0("mkdtemp")?;
        let out = (|| -> PyResult<()> {
            for (i, sheet) in sheets.iter().enumerate() {
                // A sheet issued before is issued again as it draws now
                // (its next revision), never as its last issue froze it.
                set_sheet_issued(view, sheet, false, None, None)?;
                // Kept frames are found again by uid, whatever reorders them.
                for f in sheet.getattr("frames")?.try_iter()? {
                    let f = f?;
                    if f.getattr("uid")?.extract::<String>()?.is_empty() {
                        let uid = py.import("uuid")?.call_method0("uuid4")?.getattr("hex")?;
                        f.setattr("uid", uid)?;
                    }
                }
                let receipt = set_sheet_issued(view, sheet, true, providers, None)?
                    .ok_or_else(|| pyo3::exceptions::PyValueError::new_err("nothing to issue"))?;
                // Each placed schedule part as it prints now: the paper
                // shows it until the next revision (sheets/items_e.rs).
                receipt.update(core.call_method1("sheet_schedule_receipt", (sheet,))?.cast::<PyDict>()?.as_mapping())?;
                frozen.push(sheet.clone());
                let path = py
                    .import("os.path")?
                    .call_method1("join", (&dir, format!("sheet-{i}.pdf")))?;
                frames.call_method1(
                    "export_pdf",
                    (view, PyList::new(py, [sheet])?, &path, ground, doc_path, providers),
                )?;
                let pdf = py
                    .import("pathlib")?
                    .call_method1("Path", (&path,))?
                    .call_method0("read_bytes")?;
                let entry = PyDict::new(py);
                entry.set_item("pdf", pdf)?;
                entry.set_item("frames", core.call_method1("encode_receipt", (&receipt,))?)?;
                entry.set_item("drawn", receipt_stamp(sheet, &receipt)?)?;
                let uid: String = sheet.getattr("uid")?.extract()?;
                if uid.is_empty() {
                    drawings.set_item(sheet.getattr("_doc_key")?, entry)?;
                } else {
                    drawings.set_item(uid, entry)?;
                }
            }
            Ok(())
        })();
        py.import("shutil")?.call_method1("rmtree", (&dir, true))?;
        out?;
        let kw = PyDict::new(py);
        kw.set_item("sheets", PyList::new(py, &sheets)?)?;
        kw.set_item("drawings", &drawings)?;
        kw.set_item("purpose", purpose)?;
        kw.set_item("date", date)?;
        py.import("built_core.command_protocol")?
            .getattr("run")?
            .call((history, "sheet_issue"), Some(&kw))?
            .cast_into::<PyDict>()
            .map_err(PyErr::from)
    })();
    let ok = result
        .as_ref()
        .is_ok_and(|r| r.get_item("ok").ok().flatten().is_some_and(|v| v.is_truthy().unwrap_or(false)));
    if ok {
        let scene = history.getattr("scene")?;
        for sheet in &sheets {
            let state = core.call_method1("sheet_rev_state", (&scene, sheet))?;
            let member = state.get_item("member")?;
            if !member.is_none() {
                note_issued(view, sheet, &member.extract::<String>()?)?;
            }
        }
    } else {
        for sheet in &frozen {
            set_sheet_issued(view, sheet, false, None, None)?;
        }
        // What the model says is issued comes back at the next tick.
        let c = state(view)?;
        let mut b = c.borrow_mut();
        for sheet in &sheets {
            b.issued.remove(&id(sheet)?);
        }
        b.issued_plan = None;
    }
    result
}
