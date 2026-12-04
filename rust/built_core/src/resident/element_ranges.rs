// SPDX-License-Identifier: GPL-3.0-or-later
//! Index runs owned by tagged faces and edges. Vertex and material slots
//! never move, including while a whole tag folder is hidden.
use crate::facegeom::V3;
use numpy::{PyArray1, PyArray2, PyArrayMethods, PyReadonlyArray1, PyReadwriteArray1};
use pyo3::{prelude::*, types::PyDict};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(crate) struct Source {
    pub names: Vec<String>,
    pub faces: Vec<u32>,
    pub edges: Vec<u32>,
}

#[derive(Default, Hash, Eq, PartialEq, Clone)]
struct Rule {
    // All explicit duplicates must be visible (their suppression flags OR).
    explicit: Vec<u32>,
    // A ring-only side survives if at least one incident face survives.
    adjacent: Vec<u32>,
}

#[derive(Default)]
pub(crate) struct Part {
    names: Vec<String>,
    source_edges: Vec<u32>,
    edge_count: usize,
    counts: [u32; 4],
    rules: Vec<Rule>,
    runs: [Vec<(u32, u32)>; 4], // rule, length in index words, in source order
}

impl Part {
    pub(crate) fn build(
        source: &Source,
        triangles: &[usize],
        visible_faces: usize,
        baked_edges: &[[u32; 2]],
        visible_edges: usize,
        explicit: &[[u32; 2]],
        points: &[V3],
        corners: &[u32],
        sizes: &[i64],
        counts: &[i64],
    ) -> Self {
        let pair = |[a, b]: [u32; 2]| (a.min(b), a.max(b));
        let mut sides = HashMap::<_, Rule>::with_capacity(explicit.len());
        let mut required = HashMap::<_, Vec<u32>>::new();
        let geometry_key = |[a, b]: [u32; 2]| {
            let at = |i: u32| {
                let v = points[i as usize];
                [v.0, v.1, v.2].map(|x| if x == 0. { 0 } else { x.to_bits() })
            };
            let (a, b) = (at(a), at(b));
            if a <= b {
                (a, b)
            } else {
                (b, a)
            }
        };
        for (&ends, &tag) in explicit.iter().zip(&source.edges) {
            sides.entry(pair(ends)).or_default();
            if tag != 0 {
                required.entry(geometry_key(ends)).or_default().push(tag);
            }
        }
        let (mut ring, mut corner) = (0, 0);
        for (face, &n) in counts.iter().enumerate() {
            for _ in 0..n {
                let side = &corners[corner..corner + sizes[ring] as usize];
                for (i, &v) in side.iter().enumerate() {
                    use std::collections::hash_map::Entry;
                    match sides.entry(pair([v, side[(i + 1) % side.len()]])) {
                        Entry::Vacant(slot) => {
                            slot.insert(Rule {
                                adjacent: vec![source.faces[face]],
                                explicit: vec![],
                            });
                        }
                        Entry::Occupied(mut slot) if !slot.get().adjacent.is_empty() => {
                            slot.get_mut().adjacent.push(source.faces[face])
                        }
                        _ => (),
                    }
                }
                corner += side.len();
                ring += 1;
            }
        }
        let mut out = Self {
            names: source.names.clone(),
            source_edges: if source.edges.iter().any(|&tag| tag != 0) {
                source.edges.clone()
            } else {
                Vec::new()
            },
            edge_count: source.edges.len(),
            ..Self::default()
        };
        let mut ids = HashMap::<Rule, u32>::new();
        let mut add = |table: usize, rule: Rule, len: u32| {
            out.counts[table] += len;
            let code = *ids.entry(rule.clone()).or_insert_with(|| {
                out.rules.push(rule);
                (out.rules.len() - 1) as u32
            });
            match out.runs[table].last_mut() {
                Some((last, n)) if *last == code => *n += len,
                _ => out.runs[table].push((code, len)),
            }
        };
        for (i, &f) in triangles.iter().enumerate() {
            let tag = source.faces[f];
            add(
                if i < visible_faces { 0 } else { 2 },
                Rule {
                    explicit: if tag == 0 { vec![] } else { vec![tag] },
                    adjacent: vec![],
                },
                3,
            );
        }
        for (i, &ends) in baked_edges.iter().enumerate() {
            let mut rule = sides.get(&pair(ends)).cloned().unwrap_or_default();
            if !required.is_empty() {
                if let Some(tags) = required.get(&geometry_key(ends)) {
                    rule.explicit.clone_from(tags);
                }
            }
            rule.explicit.sort_unstable();
            rule.explicit.dedup();
            if rule.adjacent.contains(&0) {
                rule.adjacent.clear();
            }
            rule.adjacent.sort_unstable();
            rule.adjacent.dedup();
            add(if i < visible_edges { 1 } else { 3 }, rule, 2);
        }
        out
    }

    /// A part whose faces and drawn edges each carry one tag code (0 is
    /// untagged), in draw order: `tables[k]` holds (tag, index words) for
    /// table k. This is the layout of an edit that rewrote the prototype in
    /// place, where every ring side is an explicit edge.
    pub(crate) fn from_tags(names: Vec<String>, source_edges: Vec<u32>, tables: [Vec<(u32, u32)>; 4]) -> Self {
        let mut out = Self {
            names,
            edge_count: source_edges.len(),
            source_edges: if source_edges.iter().any(|&tag| tag != 0) { source_edges } else { Vec::new() },
            ..Self::default()
        };
        let mut rule_of = HashMap::<u32, u32>::new();
        for (k, table) in tables.into_iter().enumerate() {
            for (tag, len) in table {
                if len == 0 {
                    continue;
                }
                out.counts[k] += len;
                let code = *rule_of.entry(tag).or_insert_with(|| {
                    out.rules.push(Rule { explicit: if tag == 0 { vec![] } else { vec![tag] }, adjacent: vec![] });
                    (out.rules.len() - 1) as u32
                });
                match out.runs[k].last_mut() {
                    Some((last, n)) if *last == code => *n += len,
                    _ => out.runs[k].push((code, len)),
                }
            }
        }
        out
    }

    pub(crate) fn names(&self) -> &[String] {
        &self.names
    }

    /// Index words of each of the four draws before any tag is hidden.
    pub(crate) fn counts(&self) -> [u32; 4] {
        self.counts
    }
}

#[pyclass(module = "built_core")]
#[derive(Clone, Default)]
pub(crate) struct ElementRanges {
    pub(crate) parts: HashMap<usize, std::sync::Arc<Part>>,
    hidden: HashSet<String>,
    dirty: HashSet<usize>,
    inactive: HashSet<usize>,
}

const TABLES: [&str; 4] = [
    "commands",
    "edge_commands",
    "hidden_commands",
    "hidden_edge_commands",
];

#[derive(Default)]
pub(crate) struct PrimitiveMask {
    pub triangles: Vec<bool>,
    pub edges: Vec<bool>,
}

#[pyclass(module = "built_core")]
#[derive(Default)]
pub(crate) struct PickMasks(pub HashMap<usize, PrimitiveMask>);

impl ElementRanges {
    pub fn snap_inputs<'p>(
        &self,
        py: Python<'p>,
        code: usize,
        keep: &[bool],
    ) -> Option<Bound<'p, PyArray1<u32>>> {
        let part = self.parts.get(&code)?;
        if keep.len() != part.edge_count {
            return None;
        }
        Some(PyArray1::from_vec(
            py,
            part.source_edges
                .iter()
                .zip(keep)
                .filter_map(|(&tag, &shown)| shown.then_some(tag))
                .collect(),
        ))
    }
    pub fn mask_for(&self, code: usize, edge_tags: &[u32]) -> Option<PrimitiveMask> {
        let part = self.parts.get(&code)?;
        if !part.names.iter().any(|tag| self.hidden.contains(tag)) {
            return None;
        }
        let allowed: Vec<_> = std::iter::once(true)
            .chain(part.names.iter().map(|name| !self.hidden.contains(name)))
            .collect();
        let triangles = part.runs[0]
            .iter()
            .flat_map(|&(rule, len)| {
                let keep = part.rules[rule as usize]
                    .explicit
                    .iter()
                    .all(|&tag| allowed[tag as usize]);
                std::iter::repeat_n(keep, len as usize / 3)
            })
            .collect();
        Some(PrimitiveMask {
            triangles,
            edges: edge_tags.iter().map(|&tag| allowed[tag as usize]).collect(),
        })
    }
    pub fn triangle_count(&self, code: usize) -> Option<usize> {
        self.parts
            .get(&code)
            .map(|p| p.counts[0] as usize)
    }
}

impl ElementRanges {
    pub(crate) fn part(&self, code: usize) -> Option<std::sync::Arc<Part>> {
        self.parts.get(&code).cloned()
    }

    /// Install the runs of a prototype rewritten in place. Its next
    /// `apply` writes the whole index range of `code` again.
    pub(crate) fn set_part(&mut self, code: usize, part: Part) {
        self.dirty.insert(code);
        self.parts.insert(code, std::sync::Arc::new(part));
    }

    pub(crate) fn replace_part(&mut self, code: usize, other: Option<(&ElementRanges, usize)>) {
        self.parts.remove(&code);
        if let Some(part) = other.and_then(|(plan, staged)| plan.parts.get(&staged).cloned()) {
            if part.names.iter().any(|name| self.hidden.contains(name)) {
                self.dirty.insert(code);
            }
            self.parts.insert(code, part);
        }
    }
}

#[pymethods]
impl ElementRanges {
    /// The inference worker reads its own visibility state while sharing all
    /// immutable tag runs with the view.
    fn snapshot(&self) -> Self {
        self.clone()
    }

    /// Account for the retained tag index separately from the geometry buffers.
    #[getter]
    fn retained_bytes(&self) -> usize {
        self.parts
            .values()
            .map(|p| {
                p.source_edges.capacity() * 4
                    + p.runs.iter().map(|r| r.capacity() * 8).sum::<usize>()
                    + p.rules.capacity() * std::mem::size_of::<Rule>()
                    + p.rules
                        .iter()
                        .map(|r| (r.explicit.capacity() + r.adjacent.capacity()) * 4)
                        .sum::<usize>()
                    + p.names.capacity() * std::mem::size_of::<String>()
                    + p.names.iter().map(String::capacity).sum::<usize>()
            })
            .sum::<usize>()
            + self.parts.capacity() * std::mem::size_of::<(usize, Part)>()
    }

    /// Upload the original draw capacity even when the file opens with some
    /// tags hidden. Only that initial filtered upload needs a temporary copy.
    fn full_upload<'py>(
        &self,
        packed: &Bound<'py, PyAny>,
        commands: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let indices = packed.getattr("indices")?;
        if self.hidden.is_empty() {
            return Ok(indices);
        }
        let full = indices.call_method0("copy")?;
        let mut ix = full.extract::<PyReadwriteArray1<u32>>()?;
        let dst = ix.as_slice_mut()?;
        let cmd = commands.call_method1("view", ("uint32",))?;
        let mut cmd = cmd.extract::<PyReadwriteArray1<u32>>()?;
        let words = cmd.as_slice_mut()?;
        let n = words.len() / 10;
        let sprites: HashSet<usize> = packed.getattr("_sprite_codes")?.extract()?;
        for (&code, part) in &self.parts {
            for k in 0..2 {
                if k == 1 && sprites.contains(&code) {
                    continue;
                }
                let row = &mut words[(k * n + code) * 5..][..5];
                row[0] = part.counts[k];
                for j in row[2]..row[2] + row[0] {
                    dst[j as usize] = j - row[3];
                }
            }
        }
        drop(ix);
        Ok(full)
    }

    #[pyo3(signature=(packed,changed=None,all=false))]
    fn draws<'py>(
        &self,
        py: Python<'py>,
        packed: &Bound<'py, PyAny>,
        changed: Option<PyReadonlyArray1<'py, u32>>,
        all: bool,
    ) -> PyResult<Bound<'py, PyArray2<u32>>> {
        let tables = TABLES
            .map(|name| -> PyResult<_> {
                Ok(packed
                    .getattr(name)?
                    .call_method1("view", ("uint32",))?
                    .extract::<PyReadonlyArray1<u32>>()?)
            })
            .into_iter()
            .collect::<PyResult<Vec<_>>>()?;
        let tables = tables
            .iter()
            .map(|t| t.as_slice())
            .collect::<Result<Vec<_>, _>>()?;
        let codes = match changed {
            Some(ids) => ids.as_slice()?.to_vec(),
            None => self
                .parts
                .iter()
                .filter(|(_, part)| all || part.names.iter().any(|tag| self.hidden.contains(tag)))
                .map(|(&code, _)| code as u32)
                .collect(),
        };
        let mut out = Vec::with_capacity(codes.len() * 10);
        let sprites: HashSet<usize> = packed.getattr("_sprite_codes")?.extract()?;
        for code in codes {
            let at = code as usize;
            let part = &self.parts[&at];
            let col = |k: usize, i: usize| tables[k][at * 5 + i];
            out.extend([
                code,
                col(0, 3),
                part.counts[0],
                col(0, 0),
                col(1, 2),
                if sprites.contains(&at) { 0 } else { part.counts[1] },
                col(1, 0),
                col(3, 2),
                part.counts[3],
                col(3, 0),
            ]);
        }
        let n = out.len() / 10;
        PyArray1::from_vec(py, out).reshape([n, 10])
    }

    /// Update four command counts and compact only their index runs. The
    /// source value of each index is its stable vertex offset in the prototype.
    pub(crate) fn apply<'py>(
        &mut self,
        py: Python<'py>,
        packed: &Bound<'py, PyAny>,
        hidden: HashSet<String>,
    ) -> PyResult<Bound<'py, PyArray1<u32>>> {
        let n = packed.getattr("commands")?.len()?;
        let active = match packed
            .getattr("__dict__")?
            .call_method1("pop", ("_range_active", py.None()))?
        {
            v if !v.is_none() => v.extract::<PyReadonlyArray1<bool>>()?.as_slice()?.to_vec(),
            _ => {
                let info = packed
                    .getattr("instances")?
                    .get_item("info")?
                    .extract::<numpy::PyReadonlyArray2<u32>>()?;
                let mut active = vec![false; n];
                for row in info.as_array().rows() {
                    if row[2] & 160 == 0 {
                        active[row[0] as usize] = true;
                    }
                }
                active
            }
        };
        let inactive: HashSet<_> = self
            .parts
            .keys()
            .filter(|&&c| !active[c])
            .copied()
            .collect();
        let mut affected: Vec<_> = self
            .parts
            .iter()
            .filter(|(code, part)| {
                self.dirty.contains(code)
                    || part.names.iter().any(|name| {
                        (!inactive.contains(code) && hidden.contains(name))
                            != (!self.inactive.contains(code) && self.hidden.contains(name))
                    })
            })
            .map(|(&code, _)| code)
            .collect();
        affected.sort_unstable();
        if !affected.is_empty() {
            let sprites: HashSet<usize> = packed.getattr("_sprite_codes")?.extract()?;
            let indices = packed.getattr("indices")?;
            let mut indices = indices.extract::<PyReadwriteArray1<u32>>()?;
            let dst = indices.as_slice_mut()?;
            let mut tables = TABLES
                .map(|name| -> PyResult<_> {
                    Ok(packed
                        .getattr(name)?
                        .call_method1("view", ("uint32",))?
                        .extract::<PyReadwriteArray1<u32>>()?)
                })
                .into_iter()
                .collect::<PyResult<Vec<_>>>()?;
            let mut allowed = Vec::new();
            let mut keep = Vec::new();
            for &code in &affected {
                let part = &self.parts[&code];
                let restore = hidden.is_empty() || inactive.contains(&code);
                if !restore {
                    allowed.clear();
                    allowed.push(true);
                    allowed.extend(part.names.iter().map(|name| !hidden.contains(name)));
                    let visible = |t: &u32| allowed[*t as usize];
                    keep.clear();
                    keep.extend(part.rules.iter().map(|r| r.explicit.iter().all(visible)
                        && (r.adjacent.is_empty() || r.adjacent.iter().any(visible))));
                }
                for (k, table) in tables.iter_mut().enumerate() {
                    let words = table.as_slice_mut()?;
                    let row = &mut words[code * 5..code * 5 + 5];
                    let first = row[2] as usize;
                    // Billboard edge commands are intentionally empty.
                    if k == 1 && sprites.contains(&code) {
                        continue;
                    }
                    let origin = first as u32 - row[3];
                    let mut at = first;
                    // Write continuous visible spans in one pass, even when
                    // neighboring runs have different tags. Restoring all
                    // faces needs only one span.
                    let mut write = |begin: u32, end: u32| {
                        let count = (end - begin) as usize;
                        for (i, dst) in dst[at..at + count].iter_mut().enumerate() {
                            *dst = origin + begin + i as u32;
                        }
                        at += count;
                    };
                    let mut begin = 0;
                    if !restore {
                        let mut cursor = 0;
                        for &(rule, len) in &part.runs[k] {
                            if !keep[rule as usize] {
                                if cursor > begin { write(begin, cursor); }
                                begin = cursor + len;
                            }
                            cursor += len;
                        }
                    }
                    if begin < part.counts[k] { write(begin, part.counts[k]); }
                    row[0] = (at - first) as u32;
                }
            }
        }
        self.dirty.clear();
        self.hidden = hidden;
        self.inactive = inactive;
        Ok(PyArray1::from_vec(
            py,
            affected.into_iter().map(|c| c as u32).collect(),
        ))
    }
}

pub(crate) fn read_inputs(d: &Bound<'_, PyDict>) -> PyResult<HashMap<usize, Source>> {
    d.iter()
        .map(|(key, value)| {
            let (names, faces, edges) =
                value.extract::<(Vec<String>, PyReadonlyArray1<u32>, PyReadonlyArray1<u32>)>()?;
            Ok((
                key.extract()?,
                Source {
                    names,
                    faces: faces.as_slice()?.to_vec(),
                    edges: edges.as_slice()?.to_vec(),
                },
            ))
        })
        .collect()
}
