// SPDX-License-Identifier: GPL-3.0-or-later
//! The registry owns one bounded journal per published entry generation.
//! Cursors retain only the locator and a position, never a mesh or a history step.
use crate::document_registry::DocumentLease;
use pyo3::{prelude::*, types::PyDict};
use std::{
    collections::{BTreeSet, VecDeque},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
};

const RETAINED: usize = 256;
static NEXT_EPOCH: AtomicU64 = AtomicU64::new(1);
// (domain, definition or record family, persistent id / key)
type Change = (String, String, String);
#[derive(Default)]
struct Log {
    seq: u64,
    last_incomplete: u64,
    last_placement_edit: u64,
    entries: VecDeque<BTreeSet<Change>>,
}
pub(crate) struct Journal {
    pub epoch: u64,
    log: Mutex<Log>,
}
impl Default for Journal {
    fn default() -> Self {
        Self {
            epoch: NEXT_EPOCH.fetch_add(1, Ordering::Relaxed),
            log: Mutex::default(),
        }
    }
}

fn changes(step: &Bound<'_, PyAny>) -> PyResult<BTreeSet<Change>> {
    let mut keys = BTreeSet::new();
    for mesh in step.getattr("meshes")?.try_iter()? {
        let mesh = mesh?;
        let def: String = mesh.getattr("definition")?.extract()?;
        keys.insert(("definition".into(), String::new(), def.clone()));
        for (kind, ids) in mesh.getattr("ids")?.cast::<PyDict>()?.iter() {
            let kind: String = kind.extract()?;
            for (_, id) in ids.cast::<PyDict>()?.iter() {
                keys.insert((kind.clone(), def.clone(), id.extract()?));
            }
        }
    }
    for domain in ["placements", "materials", "tags", "records"] {
        for (kind, ids) in step.getattr(domain)?.cast::<PyDict>()?.iter() {
            let family = if domain == "records" {
                kind.extract()?
            } else {
                String::new()
            };
            for id in ids.try_iter()? {
                keys.insert((domain.into(), family.clone(), id?.str()?.to_string()));
            }
        }
    }
    for field in step.getattr("scene_fields")?.try_iter()? {
        keys.insert(("scene".into(), String::new(), field?.extract()?));
    }
    Ok(keys)
}

impl Journal {
    pub(crate) fn invalidate(&self) {
        let mut log = self.log.lock().unwrap();
        log.seq += 1;
        log.last_incomplete = log.seq;
        if log.entries.len() == RETAINED { log.entries.pop_front(); }
        log.entries.push_back(BTreeSet::new());
    }

    pub(crate) fn position(&self) -> (u64, u64) {
        (self.epoch, self.log.lock().unwrap().seq)
    }

    pub(crate) fn publish(&self, step: &Bound<'_, PyAny>) -> PyResult<()> {
        let complete = step.getattr("complete")?.is_truthy()?;
        let changes = changes(step)?;
        let placement_edit = changes.iter().any(|(domain, _, _)| domain == "placements")
            && !step
                .getattr_opt("_mesh_placement_hints")?
                .is_some_and(|v| v.is_truthy().unwrap_or(false));
        let mut log = self.log.lock().unwrap();
        log.seq += 1;
        if placement_edit {
            log.last_placement_edit = log.seq;
        }
        if !complete {
            log.last_incomplete = log.seq;
        }
        if log.entries.len() == RETAINED {
            log.entries.pop_front();
        }
        log.entries.push_back(changes);
        Ok(())
    }
}

#[pyclass(module = "built_core")]
pub(crate) struct MountCursor {
    lease: Py<DocumentLease>,
    #[pyo3(get)]
    mount_path: Vec<String>,
    epoch: u64,
    seq: u64,
}

pub(crate) fn subscribe(wrapper: &Bound<'_, PyAny>) -> PyResult<Vec<MountCursor>> {
    subscribe_at(wrapper, false)
}

pub(crate) fn subscribe_at(
    wrapper: &Bound<'_, PyAny>,
    projected: bool,
) -> PyResult<Vec<MountCursor>> {
    let mut cursors = Vec::new();
    if let Some(def) = crate::model::links::definition_of(wrapper)? {
        let mut pending = vec![(vec![wrapper.getattr("uid")?.extract()?], def.get_item(0)?)];
        while let Some((path, def)) = pending.pop() {
            if let Some(lease) = def.getattr_opt("_document_lease")? {
                let (epoch, seq) = if projected {
                    def.getattr_opt("_mount_position")?
                        .map(|p| p.extract())
                        .transpose()?
                        .unwrap_or_default()
                } else {
                    (0, 0)
                };
                cursors.push(MountCursor {
                    lease: lease.extract()?,
                    mount_path: path.clone(),
                    epoch,
                    seq,
                });
            }
            if let Some(children) = def.getattr_opt("_dependencies")? {
                for child in children.try_iter()? {
                    let child = child?;
                    let mut nested = path.clone();
                    nested.push(child.get_item(0)?.extract()?);
                    pending.push((nested, child.get_item(1)?));
                }
            }
        }
    }
    Ok(cursors)
}

impl MountCursor {
    pub(crate) fn current(&self, epoch: u64, seq: u64) -> bool {
        self.lease.get().journal().1.position() == (epoch, seq)
    }

    /// The view advances only after the prepared projection is installed.
    pub(crate) fn preview<'p>(
        &self,
        py: Python<'p>,
    ) -> PyResult<Option<(Self, Bound<'p, PyDict>)>> {
        if self.current(self.epoch, self.seq) {
            return Ok(None);
        }
        let mut next = Self {
            lease: self.lease.clone_ref(py),
            mount_path: self.mount_path.clone(),
            epoch: self.epoch,
            seq: self.seq,
        };
        Ok(next.poll_batch(py, true)?.map(|batch| (next, batch)))
    }
}

impl MountCursor {
    fn poll_batch<'py>(
        &mut self,
        py: Python<'py>,
        resident: bool,
    ) -> PyResult<Option<Bound<'py, PyDict>>> {
        let (document, journal) = self.lease.get().journal();
        let log = journal.log.lock().unwrap();
        let floor = log.seq - log.entries.len() as u64;
        let contiguous = self.epoch == journal.epoch && self.seq >= floor;
        let reload = !contiguous || self.seq < log.last_incomplete;
        if !reload && self.seq == log.seq {
            return Ok(None);
        }
        let mut changes = BTreeSet::new();
        if contiguous {
            for entry in log.entries.iter().skip((self.seq - floor) as usize) {
                changes.extend(entry.iter().cloned());
            }
        }
        if resident && self.seq >= log.last_placement_edit {
            changes.retain(|(domain, _, _)| domain != "placements");
        }
        let seq = log.seq;
        drop(log);
        let out = PyDict::new(py);
        out.set_item("document_id", document)?;
        out.set_item("epoch", journal.epoch)?;
        out.set_item("seq", seq)?;
        out.set_item("reload", reload)?;
        out.set_item("mount_path", &self.mount_path)?;
        out.set_item("changes", Vec::from_iter(changes))?;
        if !reload {
            self.seq = seq;
        }
        Ok(Some(out))
    }
}

#[pymethods]
impl MountCursor {
    fn poll<'py>(&mut self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        self.poll_batch(py, false)
    }

    fn accept_reload(&mut self, epoch: u64, seq: u64) -> bool {
        let (_, journal) = self.lease.get().journal();
        if epoch != journal.epoch || seq != journal.log.lock().unwrap().seq {
            return false;
        }
        self.epoch = epoch;
        self.seq = seq;
        true
    }
}
