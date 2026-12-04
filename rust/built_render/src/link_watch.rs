//! Watch linked documents across atomic replacement, disappearance and recreation.
//! The native event loop consumes the next deadline returned by poll().
use super::model_edit::translated;
use pyo3::{prelude::*, types::PyDict};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, UNIX_EPOCH},
};

const SCAN: Duration = Duration::from_secs(1);
const SETTLE: Duration = Duration::from_millis(400);

#[derive(PartialEq, Eq)]
struct Stamp {
    modified_ns: u128,
    len: u64,
    #[cfg(unix)]
    inode: (u64, u64),
}
fn stamp(path: &Path) -> Option<Stamp> {
    let m = fs::metadata(path).ok().filter(|m| m.is_file())?;
    Some(Stamp {
        modified_ns: m
            .modified()
            .ok()?
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_nanos(),
        len: m.len(),
        #[cfg(unix)]
        inode: (
            std::os::unix::fs::MetadataExt::dev(&m),
            std::os::unix::fs::MetadataExt::ino(&m),
        ),
    })
}

#[derive(Default)]
struct Files {
    watched: BTreeMap<PathBuf, (Option<Stamp>, Option<Instant>)>,
    next: Option<Instant>,
}
impl Files {
    fn refresh(&mut self, paths: BTreeSet<PathBuf>, now: Instant) -> bool {
        let before = self.watched.len();
        self.watched.retain(|path, _| paths.contains(path));
        let mut changed = before != self.watched.len();
        for path in paths {
            self.watched.entry(path).or_insert_with_key(|p| {
                changed = true;
                (stamp(p), None)
            });
        }
        if self.watched.is_empty() {
            self.next = None;
        } else if self.next.is_none() {
            self.next = Some(now + SCAN);
        }
        changed
    }

    fn tick(&mut self, now: Instant) -> Vec<PathBuf> {
        let mut ready = Vec::new();
        if !self.next.is_some_and(|t| t <= now) {
            return ready;
        }
        let mut next = now + SCAN;
        for (path, (old, settled)) in &mut self.watched {
            let current = stamp(path);
            if *old != current {
                *old = current;
                *settled = Some(now + SETTLE);
            }
            if let Some(deadline) = *settled {
                if deadline <= now {
                    ready.push(path.clone());
                    *settled = None;
                } else {
                    next = next.min(deadline);
                }
            }
        }
        self.next = (!self.watched.is_empty()).then_some(next);
        ready
    }
}

#[derive(Default)]
struct Subscriptions {
    windows: BTreeMap<usize, BTreeSet<PathBuf>>,
    files: Files,
}

impl Subscriptions {
    fn update(&mut self, id: usize, paths: BTreeSet<PathBuf>) {
        if paths.is_empty() {
            self.windows.remove(&id);
        } else {
            self.windows.insert(id, paths);
        }
        self.files.refresh(
            self.windows.values().flatten().cloned().collect(),
            Instant::now(),
        );
    }
}

thread_local! {
    static SUBSCRIPTIONS: RefCell<Subscriptions> = RefCell::new(Subscriptions::default());
}

#[pyclass(unsendable)]
pub struct LinkWatch {
    window: Py<PyAny>, // weakref: neither a timer nor a source owns the host
    id: usize,
    mounts: RefCell<BTreeSet<PathBuf>>,
}

impl Drop for LinkWatch {
    fn drop(&mut self) {
        let _ = SUBSCRIPTIONS.try_with(|s| s.borrow_mut().update(self.id, BTreeSet::new()));
    }
}

impl LinkWatch {
    pub fn new(win: &Bound<'_, PyAny>) -> PyResult<Self> {
        Ok(Self {
            window: win
                .py()
                .import("weakref")?
                .call_method1("ref", (win,))?
                .unbind(),
            id: win.as_ptr() as usize,
            mounts: Default::default(),
        })
    }

    fn reload(&self, win: &Bound<'_, PyAny>, paths: &[PathBuf]) -> PyResult<()> {
        let py = win.py();
        let links = py.import("built_core.links")?;
        let mut names = BTreeSet::new();
        let mut failures = Vec::new();
        for doc in win.call_method0("documents")?.try_iter()? {
            let doc = doc?;
            let vp = doc.getattr("viewport")?;
            if vp.is_none() {
                continue;
            }
            let scene = vp.getattr("scene")?;
            let sources: BTreeSet<_> = links
                .call_method1("sources", (&scene,))?
                .extract::<Vec<PathBuf>>()?
                .into_iter()
                .collect();
            let mut dirty = false;
            for path in paths.iter().filter(|p| sources.contains(*p)) {
                dirty = true;
                if !path.is_file()
                    || crate::host_context::core_module(scene.py())?
                        .call_method1("link_is_packed", (&scene, path))?
                        .is_truthy()?
                {
                    continue;
                }
                let before = scene.getattr("content_version")?;
                match links.call_method1("reload", (&scene, path, doc.getattr("path")?)) {
                    Ok(_) => {
                        let bumps = scene.getattr("content_version")?.sub(before)?;
                        let total = scene
                            .getattr_opt("_mounted_view_bumps")?
                            .map_or(Ok(bumps.clone()), |n| n.add(bumps))?;
                        scene.setattr("_mounted_view_bumps", total)?;
                        vp.call_method0("notify_scene_changed")?;
                        vp.call_method0("update")?;
                        names.insert(
                            path.file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned(),
                        );
                    }
                    Err(e) if e.is_instance(py, &links.getattr("LinkError")?) => {
                        failures.push(e.value(py).str()?.to_string())
                    }
                    Err(e) => return Err(e),
                }
            }
            let view = doc.getattr("stand_in")?;
            if dirty && !view.is_none() {
                for k in ["_ui_rules_cache", "_ui_tree_sig", "_ui_insp_sig"] {
                    view.setattr(k, py.None())?;
                }
                view.call_method0("update")?;
            }
        }
        let mut messages = Vec::new();
        if !names.is_empty() {
            let vars = PyDict::new(py);
            vars.set_item("names", names.into_iter().collect::<Vec<_>>().join(", "))?;
            messages.push(translated(py, "Reloaded {names}", Some(&vars))?.extract::<String>()?);
        }
        if let Some(error) = failures.first() {
            messages.push(error.clone());
        }
        if !messages.is_empty() {
            win.call_method0("statusBar")?
                .call_method1("showMessage", (messages.join("  ·  "), 5000))?;
        }
        Ok(())
    }
}
#[pymethods]
impl LinkWatch {
    #[getter]
    fn paths(&self) -> Vec<PathBuf> {
        self.mounts.borrow().iter().cloned().collect()
    }

    fn acknowledge(&self, path: PathBuf, stat: &Bound<'_, PyAny>) -> PyResult<()> {
        let path = path.canonicalize().unwrap_or(path);
        let written = Stamp {
            modified_ns: stat.getattr("st_mtime_ns")?.extract()?,
            len: stat.getattr("st_size")?.extract()?,
            #[cfg(unix)]
            inode: (
                stat.getattr("st_dev")?.extract()?,
                stat.getattr("st_ino")?.extract()?,
            ),
        };
        SUBSCRIPTIONS.with(|s| {
            if let Some(state) = s.borrow_mut().files.watched.get_mut(&path) {
                *state = (Some(written), None);
            }
        });
        Ok(())
    }

    fn release(&self) {
        SUBSCRIPTIONS.with(|s| s.borrow_mut().update(self.id, BTreeSet::new()));
    }

    fn refresh(&self, py: Python<'_>) -> PyResult<()> {
        let win = self.window.bind(py).call0()?;
        if win.is_none() {
            return Ok(());
        }
        let links = py.import("built_core.links")?;
        let mut paths = BTreeSet::new();
        let mut editors = BTreeSet::new();
        for doc in win.call_method0("documents")?.try_iter()? {
            let doc = doc?;
            if doc.hasattr("_disk_stamp")? {
                if let Some(path) = doc.getattr("path")?.extract::<Option<PathBuf>>()? {
                    editors.insert(path.canonicalize().unwrap_or(path));
                }
            }
            let vp = doc.getattr("viewport")?;
            if vp.is_none() {
                continue;
            }
            let scene = vp.getattr("scene")?;
            for path in links.call_method1("sources", (&scene,))?.try_iter()? {
                let path = path?;
                if !crate::host_context::core_module(scene.py())?
                    .call_method1("link_is_packed", (&scene, &path))?
                    .is_truthy()?
                {
                    paths.insert(path.extract::<PathBuf>()?);
                }
            }
        }
        *self.mounts.borrow_mut() = paths.clone();
        paths.extend(editors);
        let changed = SUBSCRIPTIONS.with(|s| {
            let mut s = s.borrow_mut();
            if s.windows.get(&self.id) == Some(&paths) {
                return false;
            }
            s.update(self.id, paths);
            true
        });
        if changed {
            win.call_method0("_wake_link_watch")?;
        }
        Ok(())
    }

    fn poll(&self, py: Python<'_>) -> PyResult<Option<u64>> {
        let ready = SUBSCRIPTIONS.with(|s| s.borrow_mut().files.tick(Instant::now()));
        if !ready.is_empty() {
            let win = self.window.bind(py).call0()?;
            if win.is_none() {
                return Ok(None);
            }
            let mut mounted_only = Vec::new();
            for path in ready {
                let p = py.import("pathlib")?.call_method1("Path", (&path,))?;
                if let Some((window, doc)) = crate::document_disk::editor(&win, &p)? {
                    if py
                        .import("built_render.chrome_dialogs")?
                        .call_method1("modal", (&window,))?
                        .is_truthy()?
                    {
                        SUBSCRIPTIONS.with(|s| {
                            if let Some(entry) = s.borrow_mut().files.watched.get_mut(&path) {
                                entry.1 = Some(Instant::now() + SETTLE);
                            }
                        });
                    } else {
                        crate::document_disk::resolve(&window, &doc, &p, false)?;
                    }
                } else {
                    mounted_only.push(path);
                }
            }
            if !mounted_only.is_empty() {
                for window in crate::document_disk::windows(&win)? {
                    self.reload(&window, &mounted_only)?;
                    window
                        .call_method0("_link_watcher")?
                        .call_method0("refresh")?;
                }
            }
        }
        Ok(SUBSCRIPTIONS.with(|s| {
            let s = s.borrow();
            s.windows
                .contains_key(&self.id)
                .then_some(s.files.next)
                .flatten()
                .map(|t| t.saturating_duration_since(Instant::now()).as_millis() as u64 + 1)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recheck_after_each_write_and_keep_missing_source_subscribed() {
        let path = std::env::temp_dir().join(format!("built-link-watch-{}", std::process::id()));
        let now = Instant::now();
        let mut f = Files::default();
        fs::write(&path, b"first").unwrap();
        f.refresh(BTreeSet::from([path.clone()]), now);
        fs::write(&path, b"second").unwrap();
        assert!(f.tick(now + SCAN).is_empty());
        fs::write(&path, b"third pass").unwrap();
        assert!(f.tick(now + SCAN + SETTLE).is_empty());
        assert_eq!(f.tick(now + SCAN + SETTLE * 2), vec![path.clone()]);
        fs::remove_file(&path).unwrap();
        let removed = now + SCAN * 3;
        assert!(f.tick(removed).is_empty());
        assert_eq!(f.tick(removed + SETTLE), vec![path.clone()]);
        fs::write(&path, b"recreated").unwrap();
        assert!(f.tick(removed + SCAN * 2).is_empty());
        assert_eq!(f.tick(removed + SCAN * 2 + SETTLE), vec![path.clone()]);
        f.refresh(BTreeSet::new(), removed + SCAN * 3);
        assert!(f.next.is_none());
        fs::remove_file(path).unwrap();
    }
}
