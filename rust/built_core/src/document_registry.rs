// SPDX-License-Identifier: GPL-3.0-or-later
//! Live locators identify consumers; archive members belong to a disk generation.
//! The process index holds weak locators. A reader pins its generation while
//! decoding so concurrent replacements cannot mix bytes from different files.
use pyo3::{
    exceptions::PyOSError,
    prelude::*,
    sync::MutexExt,
    types::{PyBytes, PyDict, PyList},
};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Condvar, LazyLock, Mutex, Weak,
    },
    time::SystemTime,
};

pyo3::create_exception!(built_core, RevisionChanged, PyOSError);

#[derive(Clone, PartialEq, Eq, Hash)]
struct Stamp {
    #[cfg(unix)]
    inode: (u64, u64),
    #[cfg(not(unix))]
    path: PathBuf,
    size: u64,
    modified: SystemTime,
}
impl Stamp {
    fn read(path: &Path) -> std::io::Result<Self> {
        let m = fs::metadata(path)?;
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Ok(Self {
            #[cfg(unix)]
            inode: (m.dev(), m.ino()),
            #[cfg(not(unix))]
            path: path.to_owned(),
            size: m.len(),
            modified: m.modified()?,
        })
    }
}

struct Descriptor {
    data: Py<PyAny>,
    nonfinite: bool,
}
#[derive(Default)]
struct IndexState {
    reader: Option<std::thread::ThreadId>,
    data: Option<Descriptor>,
}
#[derive(Default)]
struct Coverage {
    loaded: HashMap<String, Arc<Py<PyBytes>>>,
    pending: HashMap<String, Weak<Py<PyBytes>>>,
}
struct Revision {
    indexed: Condvar,
    descriptor: Mutex<IndexState>,
    digests: Mutex<HashMap<String, Vec<u8>>>,
    stamp: Stamp,
    members: Mutex<Coverage>,
    editor_scene: Mutex<Option<Py<PyAny>>>,
    projections: Mutex<Option<Py<PyAny>>>,
}
#[pyclass(frozen, module = "built_core")]
pub struct DocumentModel {
    revision: Arc<Revision>,
}

#[pymethods]
impl DocumentModel {
    /// A caller-owned placement tree for a projection. Mutating it does not
    /// alter this disk revision or another consumer's view.
    fn descriptor<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let data = self
            .revision
            .descriptor
            .lock()
            .unwrap()
            .data
            .as_ref()
            .map(|index| index.data.clone_ref(py))
            .ok_or_else(|| PyOSError::new_err("Document index unavailable"))?;
        DocumentRead::copy_tree(data.bind(py))
    }

    fn member(&self, py: Python<'_>, name: &str) -> Option<Py<PyBytes>> {
        self.revision
            .members
            .lock_py_attached(py)
            .unwrap()
            .loaded
            .get(name)
            .map(|b| b.clone_ref(py))
    }
}
struct Entry {
    #[cfg(any(unix, windows))]
    draw_blocks: Arc<crate::resident::shared_blocks::Blocks>,
    journal: Arc<crate::mount_changes::Journal>,
    model: Py<DocumentModel>,
    id: u64,
    revision: Arc<Revision>,
}
struct Locator {
    entry: Mutex<Arc<Entry>>,
    editors: AtomicU64,
}

#[derive(Default)]
struct DocumentRegistry {
    paths: HashMap<PathBuf, Weak<Locator>>,
    generations: HashMap<Stamp, Weak<Revision>>,
}
static DOCUMENTS: LazyLock<Mutex<DocumentRegistry>> = LazyLock::new(Default::default);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

#[pyclass(frozen)]
pub struct DocumentLease {
    locator: Arc<Locator>,
    editor: bool,
    acquired_epoch: u64,
}
#[cfg(any(unix, windows))]
impl DocumentLease {
    pub(crate) fn draw_blocks(&self) -> Arc<crate::resident::shared_blocks::Blocks> {
        self.locator.entry.lock().unwrap().draw_blocks.clone()
    }
}
impl Drop for DocumentLease {
    fn drop(&mut self) {
        if self.editor {
            self.locator.editors.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

#[pyclass(frozen)]
pub struct DocumentRead {
    staged: Mutex<HashMap<String, Arc<Py<PyBytes>>>>,
    path: PathBuf,
    revision: Arc<Revision>,
}

impl DocumentRegistry {
    fn begin(&mut self, path: &Path) -> std::io::Result<DocumentRead> {
        let path = fs::canonicalize(path)?;
        let stamp = Stamp::read(&path)?;
        self.generations.retain(|_, v| v.strong_count() > 0);
        let revision = self
            .generations
            .get(&stamp)
            .and_then(Weak::upgrade)
            .unwrap_or_else(|| {
                let r = Arc::new(Revision {
                    stamp: stamp.clone(),
                    descriptor: Mutex::default(),
                    editor_scene: Mutex::default(),
                    projections: Mutex::default(),
                    indexed: Condvar::new(),
                    digests: Mutex::default(),
                    members: Mutex::default(),
                });
                self.generations.insert(stamp, Arc::downgrade(&r));
                r
            });
        Ok(DocumentRead {
            path,
            revision,
            staged: Mutex::default(),
        })
    }

    fn publish(
        &mut self,
        py: Python<'_>,
        read: &DocumentRead,
        editor: bool,
        continuing: Option<&DocumentLease>,
    ) -> PyResult<DocumentLease> {
        read.verify()?;

        self.paths.retain(|_, v| v.strong_count() > 0);
        let existing = self.paths.get(&read.path).and_then(Weak::upgrade);
        let prior = existing.as_ref().map(|s| s.entry.lock().unwrap().clone());
        let mut followers = Vec::new();
        let mut split = Vec::new();
        let mut matched = None;
        for (alias, weak) in &self.paths {
            let Some(slot) = weak.upgrade() else { continue };
            let entry = slot.entry.lock().unwrap().clone();
            if Arc::ptr_eq(&entry.revision, &read.revision) {
                matched = Some(entry.clone());
            }
            if prior.as_ref().is_some_and(|p| p.id == entry.id) {
                if alias == &read.path || Stamp::read(alias).is_ok_and(|s| s == read.revision.stamp)
                {
                    followers.push(slot);
                } else {
                    split.push(slot);
                }
            }
        }
        let fresh_id = || NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let entry = if let Some(entry) = matched {
            entry
        } else {
            let keep_old = split.is_empty()
                || (editor && !split.iter().any(|s| s.editors.load(Ordering::Relaxed) != 0))
                || followers
                    .iter()
                    .any(|s| s.editors.load(Ordering::Relaxed) != 0);
            let id = prior
                .as_ref()
                .filter(|_| keep_old)
                .map_or_else(fresh_id, |p| p.id);
            Arc::new(Entry {
                #[cfg(any(unix, windows))]
                draw_blocks: prior.as_ref().filter(|old| old.id == id)
                    .map(|old| old.draw_blocks.clone()).unwrap_or_default(),
                journal: prior.as_ref().filter(|old| old.id == id && continuing.is_some_and(|lease|
                    existing.as_ref().is_some_and(|slot| Arc::ptr_eq(slot, &lease.locator))))
                    .map(|old| old.journal.clone()).unwrap_or_default(),
                model: Py::new(
                    py,
                    DocumentModel {
                        revision: read.revision.clone(),
                    },
                )?,
                id,
                revision: read.revision.clone(),
            })
        };
        if let Some(old) = &prior {
            if old.id == entry.id && !split.is_empty() {
                let fork = Arc::new(Entry {
                    #[cfg(any(unix, windows))]
                    draw_blocks: Default::default(),
                    journal: Default::default(),
                    model: old.model.clone_ref(py),
                    id: fresh_id(),
                    revision: old.revision.clone(),
                });
                for slot in split {
                    *slot.entry.lock().unwrap() = fork.clone();
                }
            }
        }
        for slot in followers {
            *slot.entry.lock().unwrap() = entry.clone();
        }
        let acquired_epoch = entry.journal.epoch;
        let locator = existing.unwrap_or_else(|| {
            Arc::new(Locator {
                entry: Mutex::new(entry),
                editors: AtomicU64::new(0),
            })
        });
        self.paths
            .insert(read.path.clone(), Arc::downgrade(&locator));
        if editor {
            locator.editors.fetch_add(1, Ordering::Relaxed);
        }
        Ok(DocumentLease { locator, editor, acquired_epoch })
    }
}

impl DocumentRead {
    pub fn begin(path: &Path) -> PyResult<Self> {
        Ok(DOCUMENTS.lock().unwrap().begin(path)?)
    }
    pub fn projections<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let mut slot = self.revision.projections.lock_py_attached(py).unwrap();
        if slot.is_none() {
            *slot = Some(py.import("weakref")?.getattr("WeakValueDictionary")?.call0()?.unbind());
        }
        Ok(slot.as_ref().unwrap().bind(py).clone())
    }

    pub fn editor(&self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        // While a file-change question is outstanding (or after Keep Mine),
        // new mounts still project the revision owned by the open editor.
        let locator = DOCUMENTS.lock().unwrap().paths.get(&self.path).and_then(Weak::upgrade);
        if let Some(slot) = locator {
            let revision = slot.entry.lock().unwrap().revision.clone();
            if !Arc::ptr_eq(&revision, &self.revision) {
                if let Some(scene) = Self::revision_editor(&revision, py)? {
                    if scene.bind(py).getattr_opt("_editor_open")?.is_some_and(|v| v.is_truthy().unwrap_or(false)) {
                        return Ok(Some(scene));
                    }
                }
            }
        }
        Self::revision_editor(&self.revision, py)
    }

    pub fn mount_editor(&self, py: Python<'_>, scene: &Bound<'_, PyAny>) -> PyResult<DocumentLease> {
        let lease = scene.getattr("_document_lease")?.extract::<Py<DocumentLease>>()?;
        if scene.hasattr("_editor_open")? {
            self.verify()?;
            let lease = lease.get();
            let slot = DOCUMENTS.lock().unwrap().paths.get(&self.path).and_then(Weak::upgrade);
            if slot.as_ref().is_some_and(|s| Arc::ptr_eq(s, &lease.locator)) {
                return Ok(DocumentLease { locator: lease.locator.clone(), editor: false, acquired_epoch: lease.acquired_epoch });
            }
        }
        self.publish(py, false)
    }

    fn revision_editor(revision: &Arc<Revision>, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        let weak = revision.editor_scene.lock().unwrap().as_ref().map(|w| w.clone_ref(py));
        let editor = weak.map(|weak| weak.call0(py)).transpose()?;
        let Some(editor) = editor else { return Ok(None) };
        let matching = editor.bind(py).getattr_opt("_projection_revision")?
            .and_then(|v| v.cast_into::<DocumentModel>().ok())
            .is_some_and(|model| Arc::ptr_eq(&model.get().revision, revision));
        Ok(matching.then_some(editor))
    }

    pub fn remember_editor(&self, scene: &Bound<'_, PyAny>) -> PyResult<()> {
        scene.setattr("_projection_revision", scene.getattr("_document_lease")?.getattr("source")?)?;
        let weak = scene.py().import("weakref")?.call_method1("ref", (scene,))?;
        *self.revision.editor_scene.lock().unwrap() = Some(weak.unbind());
        Ok(())
    }

    pub fn publish(&self, py: Python<'_>, editor: bool) -> PyResult<DocumentLease> {
        let mut members = self.revision.members.lock_py_attached(py).unwrap();
        let lease = DOCUMENTS.lock().unwrap().publish(py, self, editor, None)?;
        members.loaded.extend(self.staged.lock().unwrap().drain());

        Ok(lease)
    }
    pub fn verify(&self) -> PyResult<()> {
        if Stamp::read(&self.path)? != self.revision.stamp {
            return Err(RevisionChanged::new_err("Document changed while reading"));
        }
        Ok(())
    }
    /// A projection may consume its file tree in-place. Copy the container
    /// spine; immutable scalars, native file matrices and live rows are shared.
    fn copy_tree<'p>(node: &Bound<'p, PyAny>) -> PyResult<Bound<'p, PyAny>> {
        let py = node.py();
        if let Ok(d) = node.cast::<PyDict>() {
            let copy = PyDict::new(py);
            for (key, value) in d {
                copy.set_item(key, Self::copy_tree(&value)?)?;
            }
            Ok(copy.into_any())
        } else if let Ok(l) = node.cast::<PyList>() {
            let copy = PyList::empty(py);
            for value in l {
                copy.append(Self::copy_tree(&value)?)?;
            }
            Ok(copy.into_any())
        } else if node.hasattr("__array_interface__")? {
            node.call_method0("copy")
        } else {
            Ok(node.clone())
        }
    }

    pub fn descriptor<'p>(
        &self,
        flag: &Bound<'p, PyAny>,
        load: impl FnOnce() -> PyResult<Bound<'p, PyAny>>,
    ) -> PyResult<Bound<'p, PyAny>> {
        let py = flag.py();
        let current = std::thread::current().id();
        let cached = py
            .detach(|| -> Result<_, &'static str> {
                let mut state = self.revision.descriptor.lock().unwrap();
                while let Some(reader) = state.reader {
                    if reader == current {
                        return Err("Recursive document index read");
                    }
                    state = self.revision.indexed.wait(state).unwrap();
                }
                if state.data.is_some() {
                    return Ok(true);
                }
                state.reader = Some(current);
                Ok(false)
            })
            .map_err(PyOSError::new_err)?;
        if cached {
            let (tree, nonfinite) = {
                let state = self.revision.descriptor.lock().unwrap();
                let d = state.data.as_ref().unwrap();
                (d.data.clone_ref(py), d.nonfinite)
            };
            if nonfinite {
                flag.set_item(0, true)?;
            }
            return Self::copy_tree(tree.bind(py));
        }
        let loaded = (|| -> PyResult<_> {
            let tree = load()?;
            self.verify()?;
            let data = Self::copy_tree(&tree)?.unbind();
            Ok((
                tree,
                Descriptor {
                    data,
                    nonfinite: flag.get_item(0)?.is_truthy()?,
                },
            ))
        })();
        let mut state = self.revision.descriptor.lock().unwrap();
        state.reader = None;
        self.revision.indexed.notify_all();
        loaded.map(|(tree, index)| {
            state.data = Some(index);
            tree
        })
    }

    pub fn compressed_digest(
        &self,
        py: Python<'_>,
        name: &str,
        read: impl FnOnce() -> PyResult<Vec<u8>>,
    ) -> PyResult<Vec<u8>> {
        let mut digests = self.revision.digests.lock_py_attached(py).unwrap();
        if let Some(value) = digests.get(name) {
            return Ok(value.clone());
        }
        let value = read()?;
        digests.insert(name.to_owned(), value.clone());
        Ok(value)
    }

    /// Serialize only readers of the same revision. Failed reads leave the
    /// previous coverage intact. Metadata validation belongs to the caller.
    pub fn hydrate<'py>(
        &self,
        names: &Bound<'py, PyList>,
        out: &Bound<'py, PyAny>,
        read: impl FnOnce(&Bound<'py, PyList>) -> PyResult<()>,
    ) -> PyResult<()> {
        let py = names.py();
        let mut members = self.revision.members.lock_py_attached(py).unwrap();
        let missing = PyList::empty(py);
        members.pending.retain(|_, v| v.strong_count() > 0);
        let mut staged = self.staged.lock().unwrap();
        for name in names {
            let key: String = name.extract()?;
            if let Some(bytes) = members.loaded.get(&key) {
                out.set_item(name, bytes.bind(py))?;
            } else if let Some(bytes) = members.pending.get(&key).and_then(Weak::upgrade) {
                out.set_item(name, bytes.bind(py))?;
                staged.insert(key, bytes);
            } else {
                missing.append(name)?;
            }
        }
        if !missing.is_empty() {
            read(&missing)?;
        }
        self.verify()?;
        for name in missing {
            let key: String = name.extract()?;
            let bytes = Arc::new(out.get_item(name)?.cast_into::<PyBytes>()?.unbind());
            members.pending.insert(key.clone(), Arc::downgrade(&bytes));
            staged.insert(key, bytes);
        }
        Ok(())
    }
}

#[pymethods]
impl DocumentLease {
    #[getter]
    fn document_id(&self) -> u64 {
        self.locator.entry.lock().unwrap().id
    }
    #[getter]
    fn member_count(&self, py: Python<'_>) -> usize {
        let entry = self.locator.entry.lock().unwrap().clone();
        let count = entry
            .revision
            .members
            .lock_py_attached(py)
            .unwrap()
            .loaded
            .len();
        count
    }
    #[getter]
    fn source(&self, py: Python<'_>) -> Py<DocumentModel> {
        self.locator.entry.lock().unwrap().model.clone_ref(py)
    }
    fn invalidate_projections(&self) {
        let entry = self.locator.entry.lock().unwrap().clone();
        *entry.revision.projections.lock().unwrap() = None;
        entry.journal.invalidate();
    }
    fn __deepcopy__(&self, _memo: &Bound<'_, PyDict>) -> Option<()> {
        None
    }
}

impl DocumentLease {
    pub(crate) fn current_editor(&self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        let revision = self.locator.entry.lock().unwrap().revision.clone();
        DocumentRead::revision_editor(&revision, py)
    }

    pub(crate) fn journal(&self) -> (u64, Arc<crate::mount_changes::Journal>) {
        let entry = self.locator.entry.lock().unwrap();
        (entry.id, entry.journal.clone())
    }

    pub(crate) fn publish_step(&self, step: &Bound<'_, PyAny>) -> PyResult<()> {
        let (_, journal) = self.journal();
        if self.editor && journal.epoch == self.acquired_epoch {
            journal.publish(step)?;
        }
        Ok(())
    }
}

/// Adopt the written inode without decoding it. Existing mounts of this path
/// follow the new disk generation while retaining their journal position.
#[pyfunction]
pub fn document_written(scene: &Bound<'_, PyAny>, path: PathBuf) -> PyResult<()> {
    let py = scene.py();
    let read = DocumentRead::begin(&path)?;
    let previous = scene.getattr_opt("_document_lease")?
        .and_then(|v| v.extract::<Py<DocumentLease>>().ok());
    let lease = DOCUMENTS.lock().unwrap().publish(py, &read, true, previous.as_ref().map(Py::get))?;
    if let Some(old) = previous {
        if old.get().document_id() != lease.document_id() {
            old.get().journal().1.invalidate();
        }
    }
    scene.setattr("_document_lease", Py::new(py, lease)?)?;
    read.remember_editor(scene)
}
