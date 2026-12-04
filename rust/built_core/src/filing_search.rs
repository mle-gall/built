// SPDX-License-Identifier: GPL-3.0-or-later
//! The Project tree's search over every placement. What a query can match
//! (name, kind, extension kind, IFC class, tag) is read once per model
//! version, a slice per frame, and kept: typing then filters it in Rust, and
//! a query that extends the previous one filters only the previous hits.
//! Queries with `is:`/`has:` words read live state and keep the full walk.
use crate::text_search::text_matches;
use pyo3::prelude::*;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::time::{Duration, Instant};

/// Object addresses as keys: one multiply, not SipHash (a search tests
/// every filed placement).
#[derive(Default)]
pub(crate) struct PtrHash(u64);
impl Hasher for PtrHash {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0 ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3);
        }
    }
    fn write_usize(&mut self, n: usize) {
        self.0 = (n as u64 >> 3).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}
pub(crate) type PtrSet = HashSet<usize, BuildHasherDefault<PtrHash>>;
type PtrMap<V> = HashMap<usize, V, BuildHasherDefault<PtrHash>>;

type Obj<'py> = Bound<'py, PyAny>;

struct Entry {
    group: Py<PyAny>,
    ptr: usize,
    parent: Option<u32>,
    /// Lowercase name, kind, extension kind, IFC class and tag.
    fields: [Box<str>; 5],
}

/// A query in the words the index answers: lowercase, trimmed, and whether
/// it is inverted (`! words`). None: it needs live state (`is:`, `has:`).
fn plain(query: &str) -> Option<(bool, String)> {
    let query = query.trim().to_lowercase();
    if query.contains(':') {
        return None;
    }
    if query == "!" {
        return Some((true, String::new()));
    }
    Some(match query.strip_prefix("! ") {
        Some(rest) => (true, rest.trim().to_owned()),
        None => (false, query),
    })
}

/// `project_tree::item_matches` on the kept fields, for plain words.
fn matches(fields: &[Box<str>; 5], query: &str) -> bool {
    let [name, kind, ext, class, tag] = fields;
    if query.contains(['*', '?']) && !query.split_whitespace().any(|w| w.starts_with('-')) && text_matches(name, query) {
        return true;
    }
    query.split_whitespace().all(|word| {
        let (negative, token) = word.strip_prefix('-').map_or((false, word), |s| (true, s));
        let hit = text_matches(name, token)
            || text_matches(kind, token)
            || (!ext.is_empty() && text_matches(ext, token))
            || (!class.is_empty() && text_matches(class, token))
            || (!tag.is_empty() && text_matches(tag, token));
        hit != negative
    })
}

pub(crate) fn group_kind(g: &Obj<'_>) -> PyResult<&'static str> {
    kind_with(g, crate::model::links::is_linked(g)?)
}

/// The kind the index keeps: read without a flush per placement.
fn stored_kind(g: &Obj<'_>) -> PyResult<&'static str> {
    kind_with(g, crate::model::links::is_linked_as_stored(g)?)
}

fn kind_with(g: &Obj<'_>, linked: bool) -> PyResult<&'static str> {
    Ok(if linked {
        "link"
    } else if g.call_method0("is_component")?.is_truthy()? {
        "component"
    } else {
        "group"
    })
}

pub(crate) fn extension_kind(group: &Obj<'_>, providers: Option<&Obj<'_>>) -> PyResult<(String, String)> {
    let Some(providers) = providers else { return Ok(Default::default()) };
    let description = group.py().import("built_core.outliner")?.call_method1("custom_kind", (group, providers))?;
    if description.is_none() {
        return Ok(Default::default());
    }
    let kind = description.get_item("type")?.extract()?;
    let properties: Vec<(String, String)> = description.get_item("props")?.extract()?;
    Ok((kind, properties.into_iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join("\n")))
}

fn lower(value: Option<String>) -> Box<str> {
    value.map(|s| s.to_lowercase()).unwrap_or_default().into_boxed_str()
}

#[pyclass(module = "built_core")]
#[derive(Default)]
pub(crate) struct FilingSearch {
    /// (scene id, content version, providers id) the entries were read at.
    stamp: Option<(usize, i64, usize)>,
    walk: Option<Py<PyAny>>,
    path: Vec<u32>,
    entries: Vec<Entry>,
    complete: bool,
    /// The last plain query and its direct hits.
    last: Option<((bool, String), Vec<u32>)>,
    /// Each entry's position by object address, once read.
    index_of: PtrMap<u32>,
    /// Each node's filed placements as entries, for the tree read at
    /// (tree address): a search tests these, not Python lists. None: a
    /// filed placement is not in the index (the lists are walked then).
    filed: Option<(usize, Option<Vec<(String, Vec<u32>)>>)>,
    /// The filed lists being read: (tree address, each node's list, how
    /// many are read, what they gave).
    filing: Option<Filing>,
}

type Filing = (usize, Vec<(String, Py<PyAny>)>, usize, Vec<(String, Vec<u32>)>);

/// What a query found: every placement on the way to a hit (`branches`,
/// `mask` by entry) and how many hit directly.
pub(crate) struct Found {
    pub branches: PtrSet,
    pub mask: Vec<bool>,
    pub count: usize,
}

impl FilingSearch {
    /// The entries matching `query` directly. None: not read yet, or a
    /// query the index cannot answer.
    pub(crate) fn hits(&mut self, query: &str) -> Option<&[u32]> {
        if !self.complete {
            return None;
        }
        let (invert, words) = plain(query)?;
        let narrows = !invert && self.last.as_ref().is_some_and(|((was_inverted, was), _)| {
            !was_inverted && !was.is_empty() && words.starts_with(was.as_str())
                && !format!("{was} {words}").contains(['*', '?', '-'])
        });
        let reuse = self.last.as_ref().is_some_and(|(q, _)| q.0 == invert && q.1 == words);
        if !reuse {
            let found: Vec<u32> = if narrows {
                let (_, previous) = self.last.as_ref().unwrap();
                previous.iter().copied().filter(|&i| matches(&self.entries[i as usize].fields, &words)).collect()
            } else if invert && words.is_empty() {
                Vec::new()
            } else {
                let entries = &self.entries;
                (0..entries.len() as u32)
                    .into_par_iter()
                    .filter(|&i| matches(&entries[i as usize].fields, &words) != invert)
                    .collect()
            };
            self.last = Some(((invert, words), found));
        }
        self.last.as_ref().map(|(_, hits)| hits.as_slice())
    }

    /// A plain query waiting for the read to finish.
    pub(crate) fn waits(&self, query: &str) -> bool {
        !self.complete && plain(query).is_some()
    }

    /// The hits and every placement holding one: the branches a search
    /// opens. None as for `hits`.
    pub(crate) fn branches(&mut self, query: &str) -> Option<Found> {
        let hits = self.hits(query)?.to_vec();
        let mut mask = vec![false; self.entries.len()];
        let mut branches = PtrSet::with_capacity_and_hasher(hits.len(), Default::default());
        for &i in &hits {
            let mut at = Some(i);
            while let Some(k) = at {
                if std::mem::replace(&mut mask[k as usize], true) {
                    break;
                }
                let e = &self.entries[k as usize];
                branches.insert(e.ptr);
                at = e.parent;
            }
        }
        Some(Found { branches, mask, count: hits.len() })
    }

    /// Read each node's filed placements of `tree` as entries until `until`
    /// (all of them without one). False: not done yet.
    fn read_filed(&mut self, tree: &Bound<'_, PyAny>, until: Option<Instant>) -> PyResult<bool> {
        let py = tree.py();
        let at = tree.as_ptr() as usize;
        if self.filed.as_ref().is_some_and(|(t, _)| *t == at) {
            return Ok(true);
        }
        let mut filing = match self.filing.take() {
            Some(filing) if filing.0 == at => filing,
            _ => {
                let mut lists = Vec::new();
                for item in tree.getattr("direct")?.call_method0("items")?.try_iter()? {
                    let (key, groups): (Bound<'_, PyAny>, Bound<'_, PyAny>) = item?.extract()?;
                    if let Ok(key) = key.extract::<String>() {
                        lists.push((key, groups.unbind()));
                    }
                }
                (at, lists, 0, Vec::new())
            }
        };
        while filing.2 < filing.1.len() {
            if until.is_some_and(|until| Instant::now() >= until) {
                self.filing = Some(filing);
                return Ok(false);
            }
            let (key, groups) = &filing.1[filing.2];
            let mut at_entries = Vec::new();
            for g in groups.bind(py).try_iter()? {
                match self.index_of.get(&(g?.as_ptr() as usize)) {
                    Some(&i) => at_entries.push(i),
                    None => {
                        self.filed = Some((at, None));
                        return Ok(true);
                    }
                }
            }
            filing.3.push((key.clone(), at_entries));
            filing.2 += 1;
        }
        self.filed = Some((at, Some(filing.3)));
        Ok(true)
    }

    /// The placements each node files directly that `mask` holds, in their
    /// order. None when a filed placement is not in the index (the walk
    /// answers then).
    pub(crate) fn filed_hits<'py>(&mut self, tree: &Bound<'py, PyAny>, mask: &[bool]) -> PyResult<Option<HashMap<String, Vec<Bound<'py, PyAny>>>>> {
        let py = tree.py();
        self.read_filed(tree, None)?;
        let Some((_, Some(filed))) = self.filed.as_ref() else {
            return Ok(None);
        };
        let mut out = HashMap::new();
        for (key, at_entries) in filed {
            let hits: Vec<_> = at_entries.iter().filter(|&&i| mask[i as usize])
                .map(|&i| self.entries[i as usize].group.bind(py).clone()).collect();
            if !hits.is_empty() {
                out.insert(key.clone(), hits);
            }
        }
        Ok(Some(out))
    }
}

#[pymethods]
impl FilingSearch {
    #[new]
    fn new() -> Self {
        Self::default()
    }

    /// Read on for at most `budget_ms`; true once every placement of this
    /// version of `scene` is read. A changed model starts over.
    #[pyo3(signature = (scene, providers=None, budget_ms=8.0, tree=None))]
    fn advance(&mut self, scene: &Obj<'_>, providers: Option<&Obj<'_>>, budget_ms: f64, tree: Option<&Obj<'_>>) -> PyResult<bool> {
        let py = scene.py();
        let providers = providers.filter(|p| p.is_truthy().unwrap_or(false));
        let stamp = (
            scene.as_ptr() as usize,
            scene.getattr("content_version")?.extract::<i64>()?,
            providers.map_or(0, |p| p.as_ptr() as usize),
        );
        if self.stamp != Some(stamp) {
            *self = Self { stamp: Some(stamp), ..Self::default() };
        }
        let until = Instant::now() + Duration::from_secs_f64(budget_ms.max(0.0) / 1000.0);
        if self.complete {
            // Then the tree's filed lists, as entries.
            return match tree.filter(|t| !t.is_none()) {
                Some(tree) => self.read_filed(tree, Some(until)),
                None => Ok(true),
            };
        }
        let walk = match &self.walk {
            Some(walk) => walk.bind(py).clone(),
            None => {
                let walk = py.import("built_core.outliner")?.call_method1("walk", (scene.getattr("groups")?,))?;
                self.walk = Some(walk.clone().unbind());
                walk
            }
        };
        let mut count = 0u32;
        loop {
            count += 1;
            if count % 64 == 0 && Instant::now() >= until {
                return Ok(false);
            }
            let Some(entry) = walk.call_method0("__next__").map(Some).or_else(|e| {
                if e.is_instance_of::<pyo3::exceptions::PyStopIteration>(py) { Ok(None) } else { Err(e) }
            })?
            else {
                break;
            };
            let group = entry.get_item(0)?;
            let depth: usize = entry.get_item(2)?.extract()?;
            self.path.truncate(depth);
            let kind = stored_kind(&group)?;
            let ext = extension_kind(&group, providers)?.0;
            let class = match group.getattr("ifc") {
                Ok(record) if !record.is_none() => record.call_method1("get", ("class",))?.extract::<Option<String>>()?,
                _ => None,
            };
            let tag = match group.getattr("layer") {
                Ok(tag) => tag.extract::<Option<String>>()?,
                Err(_) => None,
            };
            let index = self.entries.len() as u32;
            self.entries.push(Entry {
                ptr: group.as_ptr() as usize,
                parent: self.path.last().copied(),
                fields: [
                    lower(group.getattr("name")?.extract()?),
                    kind.into(),
                    lower(Some(ext)),
                    lower(class),
                    lower(tag),
                ],
                group: group.unbind(),
            });
            self.path.push(index);
        }
        self.walk = None;
        self.path = Vec::new();
        self.index_of = self.entries.iter().enumerate().map(|(i, e)| (e.ptr, i as u32)).collect();
        self.complete = true;
        // The filed lists follow on the next frames.
        Ok(tree.is_none_or(|t| t.is_none()))
    }

    /// Whether every placement is read (for the current model).
    #[getter]
    fn ready(&self) -> bool {
        self.complete
    }

    /// The placements matching `query` directly, for Select all; None when
    /// the index cannot answer it.
    fn matches(&mut self, py: Python<'_>, query: &str) -> Option<Vec<Py<PyAny>>> {
        let hits = self.hits(query)?.to_vec();
        Some(hits.into_iter().map(|i| self.entries[i as usize].group.clone_ref(py)).collect())
    }

    /// How many placements match `query` directly (None as for `matches`).
    fn count(&mut self, query: &str) -> Option<usize> {
        self.hits(query).map(<[u32]>::len)
    }

    fn __len__(&self) -> usize {
        self.entries.len()
    }

    fn __traverse__(&self, visit: pyo3::PyVisit<'_>) -> Result<(), pyo3::PyTraverseError> {
        if let Some(walk) = &self.walk {
            visit.call(walk)?;
        }
        for e in &self.entries {
            visit.call(&e.group)?;
        }
        Ok(())
    }

    fn __clear__(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn f(name: &str, tag: &str) -> [Box<str>; 5] {
        [name.into(), "group".into(), "".into(), "".into(), tag.into()]
    }
    #[test]
    fn plain_words_match_any_field_and_negate() {
        let e = f("rail 12", "ride enveloppe clearance");
        assert!(matches(&e, "rail"));
        assert!(matches(&e, "envel"));
        assert!(matches(&e, "rail envel"));
        assert!(!matches(&e, "rail -envel"));
        assert!(matches(&e, "group"));
        assert!(matches(&e, "r*12"));
        assert!(!matches(&e, "post"));
    }
    #[test]
    fn live_words_are_not_plain() {
        assert!(plain("is:hidden").is_none());
        assert_eq!(plain(" ! Rail "), Some((true, "rail".into())));
        assert_eq!(plain("Rail"), Some((false, "rail".into())));
    }
}
