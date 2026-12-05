//! Main-thread capture and immutable worker inputs.
use super::*;

/// A definition's geometry and ink at one document revision. Native stores
/// share immutable chunks with the editor. Deferred definitions share their
/// file arrays and are decoded privately on the drawing worker.
enum Prototype {
    Block(Py<PyAny>),
    Store(Store, FaceInk),
}

#[derive(Default)]
struct FaceInk {
    own: HashMap<u128, (bool, Option<String>)>,
    rows: Vec<(bool, Option<String>)>,
}
impl FaceInk {
    fn face(&self, store: &Store, f: u32) -> (bool, Option<String>) {
        self.own
            .get(&store.key(Kind::Face, f))
            .or_else(|| {
                store
                    .state
                    .fattr
                    .get(f as usize)
                    .checked_sub(1)
                    .and_then(|i| self.rows.get(i as usize))
            })
            .cloned()
            .unwrap_or_default()
    }
}

// A large set of individual face overrides also spans UI frames.
struct InkReader {
    keys: Option<Py<pyo3::types::PyIterator>>,
    own: Option<Py<PyDict>>,
    rows: Option<Py<PyList>>,
    ink: FaceInk,
}
impl InkReader {
    fn new(attrs: Attrs<'_>) -> PyResult<Self> {
        let keys = attrs
            .own
            .as_ref()
            .map(|d| d.try_iter().map(Bound::unbind))
            .transpose()?;
        Ok(Self {
            keys,
            own: attrs.own.map(Bound::unbind),
            rows: attrs.table.map(Bound::unbind),
            ink: FaceInk::default(),
        })
    }
    fn advance(&mut self, py: Python<'_>, start: std::time::Instant) -> PyResult<bool> {
        loop {
            for _ in 0..32 {
                if let Some(keys) = &self.keys {
                    if let Some(key) = keys.bind(py).clone().next().transpose()? {
                        let value = self
                            .own
                            .as_ref()
                            .unwrap()
                            .bind(py)
                            .as_any()
                            .get_item(&key)?;
                        self.ink.own.insert(key.extract()?, look(&value)?);
                        continue;
                    }
                    self.keys = None;
                }
                if let Some(rows) = &self.rows {
                    let i = self.ink.rows.len();
                    if i < rows.bind(py).len() {
                        self.ink.rows.push(look(&rows.bind(py).get_item(i)?)?);
                        continue;
                    }
                }
                return Ok(true);
            }
            if start.elapsed() >= SLICE {
                return Ok(false);
            }
        }
    }
}
const SLICE: std::time::Duration = std::time::Duration::from_micros(2800);

struct Instance {
    proto: usize,
    world: Option<DMat4>,
    owner: String,
    loose: bool,
    occurrence: Option<(String, Key, bool)>,
}
/// Resumable capture on the document thread. The scheduler abandons a cursor
/// when its document changes between slices.
#[pyclass(module = "built_core")]
pub struct SheetCapture {
    root: Key,
    stack: Vec<Children>,
    previous: HashMap<usize, Store>,
    parents: HashMap<Key, (String, Key, DMat4)>,
    placements: HashMap<usize, Vec<Option<Key>>>,
    occurrences: HashMap<String, Vec<scope::Occurrence>>,
    parts: std::collections::VecDeque<Part>,
    tags: Tags,
    view: ViewState,
    hypot: Hypot,
    tagged: bool,
    crop: Option<filter::Crop>,
    hidden_lines: std::collections::HashSet<Key>,
    position_offset: usize,
    partial_bounds: Option<[DVec3; 2]>,
    deferred_bounds: HashMap<usize, Option<[DVec3; 2]>>,
    ink: Option<InkReader>,
    prototypes: HashMap<usize, Prototype>,
    instances: Vec<Instance>,
    finished: bool,
    /// Plan symbols (docs/documentation.md §2.2): the detail a plan frame
    /// draws them at and its section plane; the copies the walk met; the
    /// symbol lines once the walk ends.
    symbols: Option<(crate::live::plan_symbols::Detail, Option<[[f64; 3]; 2]>)>,
    copies: Vec<crate::live::plan_symbols::Copy>,
    /// The symbols being placed once the walk ends, a slice at a time.
    placer: Option<crate::live::plan_symbols::Placer>,
    symbol_lines: Option<Vec<([[f64; 3]; 2], String, crate::live::plan_symbols::Pen)>>,
}

#[pymethods]
impl SheetCapture {
    #[new]
    #[pyo3(signature=(root, loose, view, hypot, tagged))]
    fn new(
        py: Python<'_>,
        root: &Bound<'_, PyAny>,
        loose: Option<Py<PyAny>>,
        view: Option<&Bound<'_, PyAny>>,
        hypot: &str,
        tagged: bool,
    ) -> PyResult<Self> {
        py.import("built_core.doc_model")?.call_method0("flush")?;
        let root = doc::py::handle_key(root)?;
        let view = view
            .map(|v| {
                crate::sheets::model::read_fields(doc::py::handle_key(v)?)
                    .map(|f| ViewState::of_view(&f))
            })
            .transpose()?
            .unwrap_or_default();
        let tags = Tags::read(&doc::lock(), root, &view)?;
        let parts = loose
            .into_iter()
            .map(|geometry| Part {
                occurrence: None,
                geometry,
                world: None,
                owner: DEFAULT_LAYER.to_owned(),
                loose: true,
            })
            .collect();
        Ok(Self {
            root,
            stack: vec![Children::root(root)],
            previous: HashMap::new(),
            parents: HashMap::new(),
            placements: HashMap::new(),
            occurrences: HashMap::new(),
            parts,
            tags,
            view,
            hypot: crate::hypot_of(hypot)?,
            tagged,
            crop: None,
            hidden_lines: Default::default(),
            position_offset: 0,
            partial_bounds: None,
            deferred_bounds: HashMap::new(),
            ink: None,
            prototypes: HashMap::new(),
            instances: Vec::new(),
            finished: false,
            symbols: None,
            copies: Vec::new(),
            placer: None,
            symbol_lines: None,
        })
    }

    fn set_crop(&mut self, basis: [[f64; 3]; 3], half: [f64; 2], plane: Option<[[f64; 3]; 2]>) {
        self.crop = Some(filter::Crop { basis, half, plane });
    }

    /// Plan symbols replace a placement's ink but leave its opaque faces.
    fn exclude_lines(&mut self, placements: Vec<Key>) {
        self.hidden_lines = placements.into_iter().collect();
    }

    /// Draw the copies' plan symbols at `detail` (`off`, `coarse`, `fine`)
    /// in this plan, cut by `plane` (a point and its normal) if any.
    #[pyo3(signature = (detail, plane=None))]
    fn plan_symbols(&mut self, detail: &str, plane: Option<[[f64; 3]; 2]>) -> PyResult<()> {
        use crate::live::plan_symbols::Detail;
        let detail = Detail::parse(detail)
            .ok_or_else(|| pyo3::exceptions::PyValueError::new_err(format!("unknown plan symbol detail {detail}")))?;
        self.symbols = (detail != Detail::Off).then_some((detail, plane));
        Ok(())
    }

    /// The symbol lines the walk found (world), their tags and line kinds.
    fn symbol_lines(&self) -> (Vec<[[f64; 3]; 2]>, Vec<String>, Vec<i8>) {
        use crate::live::plan_symbols::Pen;
        let mut out = (Vec::new(), Vec::new(), Vec::new());
        for (seg, tag, pen) in self.symbol_lines.iter().flatten() {
            out.0.push(*seg);
            out.1.push(tag.clone());
            out.2.push(match pen {
                Pen::Thin => crate::sheets::drawing::KIND_SYMBOL,
                Pen::Medium => crate::sheets::drawing::KIND_SYMBOL_MEDIUM,
                Pen::Cut => crate::sheets::drawing::KIND_SYMBOL_CUT,
            });
        }
        out
    }

    fn advance(&mut self, py: Python<'_>) -> PyResult<bool> {
        let start = std::time::Instant::now();
        loop {
            if let Some(part) = self.parts.front() {
                // A deferred prototype has its read-only position array even
                // before there is a topology store. A remote placement should
                // never materialize that store merely to reject its crop.
                let proto = part.geometry.as_ptr() as usize;
                let mesh = part.geometry.bind(py);
                let mut local_bound = None;
                let mut outside = false;
                if let (Some(crop), Some((_, key, leaf))) = (&self.crop, &part.occurrence) {
                    if !self.deferred_bounds.contains_key(&proto) {
                        let fields = mesh.getattr("__dict__")?.cast_into::<PyDict>()?;
                        if let Some(block) = fields
                            .get_item("_deferred_source")?
                            .filter(|v| !v.is_none())
                        {
                            let pos = block.get_item("pos")?;
                            let n = pos.len()?;
                            while self.position_offset < n {
                                let end = (self.position_offset + 2048).min(n);
                                let chunk = pos.get_item(pyo3::types::PySlice::new(
                                    py,
                                    self.position_offset as isize,
                                    end as isize,
                                    1,
                                ))?;
                                let lo =
                                    DVec3::from_array(chunk.call_method1("min", (0,))?.extract()?);
                                let hi =
                                    DVec3::from_array(chunk.call_method1("max", (0,))?.extract()?);
                                let b = self.partial_bounds.get_or_insert([lo, hi]);
                                b[0] = b[0].min(lo);
                                b[1] = b[1].max(hi);
                                self.position_offset = end;
                                if start.elapsed() >= SLICE {
                                    return Ok(false);
                                }
                            }
                        }
                        self.deferred_bounds
                            .insert(proto, self.partial_bounds.take());
                        self.position_offset = 0;
                    }
                    local_bound = self.deferred_bounds[&proto];
                    if let Some(local) = local_bound {
                        let r = scope::Occurrence {
                            key: *key,
                            local,
                            leaf: *leaf,
                            world: part.world.unwrap_or(DMat4::IDENTITY),
                        };
                        outside = !r.intersects(r.world, &crop.basis, crop.half);
                    }
                }
                if outside {
                    if let (Some((uid, key, leaf)), Some(local)) = (&part.occurrence, local_bound) {
                        self.occurrences
                            .entry(uid.clone())
                            .or_default()
                            .push(scope::Occurrence {
                                key: *key,
                                leaf: *leaf,
                                local,
                                world: part.world.unwrap_or(DMat4::IDENTITY),
                            });
                    }
                } else {
                    let mesh = part.geometry.bind(py);
                    let proto = mesh.as_ptr() as usize;
                    if let std::collections::hash_map::Entry::Vacant(slot) =
                        self.prototypes.entry(proto)
                    {
                        let fields = mesh.getattr("__dict__")?.cast_into::<PyDict>()?;
                        let block = fields.get_item("_deferred_source")?.filter(|v| {
                            !v.is_none() && !fields.contains("_deferred_exact").unwrap_or(true)
                        });
                        let value = match block {
                            Some(block) => {
                                // Published archive blocks are immutable. Edits replace the
                                // block or materialize a separate store.
                                Prototype::Block(block.unbind())
                            }
                            None => {
                                if self.ink.is_none() {
                                    self.ink = Some(InkReader::new(Attrs::of(mesh)?)?);
                                }
                                if !self.ink.as_mut().unwrap().advance(py, start)? {
                                    return Ok(false);
                                }
                                let store = mesh.getattr("_store")?;
                                let snapshot = store
                                    .cast::<PyMeshStore>()?
                                    .try_borrow()?
                                    .archive_snapshot();
                                self.previous.insert(proto, snapshot.inner.clone());
                                Prototype::Store(snapshot.inner, self.ink.take().unwrap().ink)
                            }
                        };
                        slot.insert(value);
                    }
                    self.instances.push(Instance {
                        proto,
                        world: part.world,
                        owner: part.owner.clone(),
                        loose: part.loose,
                        occurrence: part.occurrence.clone(),
                    });
                }
                if let Some((_, key, _)) = &part.occurrence {
                    let parent = self.stack.iter().rev().find(|p| p.key != *key);
                    if let Some(parent) = parent.filter(|p| p.key != self.root) {
                        if let Some(uid) = &parent.uid {
                            self.parents.insert(
                                *key,
                                (
                                    uid.clone(),
                                    parent.key,
                                    parent.world.unwrap_or(DMat4::IDENTITY),
                                ),
                            );
                        }
                    }
                }
                self.placements
                    .entry(proto)
                    .or_default()
                    .push(part.occurrence.as_ref().map(|(_, key, _)| *key));
                self.parts.pop_front();
            } else {
                if self.stack.is_empty() {
                    if let (Some((detail, plane)), None) = (self.symbols, &self.symbol_lines) {
                        // The symbols, in slices like the walk: a plan of
                        // thousands of copies never takes one long frame.
                        let placer = self.placer.get_or_insert_with(Default::default);
                        if !placer.step(py, self.root, &self.copies, detail, plane, &mut || start.elapsed() >= SLICE) {
                            return Ok(false);
                        }
                        let placed = self.placer.take().unwrap_or_default().out;
                        self.hidden_lines.extend(placed.hidden);
                        self.symbol_lines = Some(placed.lines);
                    }
                    self.finished = true;
                    return Ok(true);
                }
                let depth = self.stack.len();
                self.parts.extend(next_part(
                    py,
                    &doc::lock(),
                    &mut self.stack,
                    None,
                    &self.tags,
                    &self.view,
                ));
                // A placement just entered: a template copy draws its symbol.
                if self.symbols.is_some() && self.stack.len() > depth {
                    let top = self.stack.last().unwrap();
                    let copy = doc::attr_id("ext").is_ok_and(|ext| crate::live::plan_symbols::is_copy(&doc::lock(), top.key, ext));
                    if copy {
                        self.copies.push(crate::live::plan_symbols::Copy {
                            key: top.key,
                            world: top.world.unwrap_or(DMat4::IDENTITY),
                            tag: top.owner.clone(),
                        });
                    }
                }
            }
            if start.elapsed() >= SLICE {
                return Ok(false);
            }
        }
    }

    fn mesh_boxes(&mut self, change: &Bound<'_, PyAny>) -> PyResult<Option<Vec<[[f64; 3]; 2]>>> {
        let mesh = change.getattr("_ref")?.call0()?;
        let id = mesh.as_ptr() as usize;
        let (Some(old), Some(placements)) = (self.previous.get_mut(&id), self.placements.get(&id))
        else {
            return Ok(None);
        };
        if change.getattr("replaced")?.is_truthy()? {
            return Ok(None);
        }
        let current = mesh.getattr("_store")?.cast_into::<PyMeshStore>()?;
        let next = current.try_borrow()?.archive_snapshot().inner;
        if old.lineage != next.lineage {
            return Ok(None);
        }
        let local = [
            scope::changed_box(old, change)?,
            scope::changed_box(&next, change)?,
        ];
        let mut boxes = Vec::new();
        if placements.iter().any(Option::is_none) {
            boxes.extend(local.iter().flatten().copied());
        }
        let def = crate::doc::DefinitionRef::for_geometry(&mesh)?;
        let keys: Vec<_> = def
            .0
            .get()
            .placements
            .lock()
            .unwrap()
            .iter()
            .copied()
            .collect();
        for key in keys {
            let Some(matrix) = scope::world_matrix(key, self.root) else {
                continue;
            };
            for b in local.iter().flatten() {
                boxes.push(scope::transform_box(b.map(DVec3::from_array), matrix));
            }
            if let Some(new) = local[1] {
                let uid = {
                    let d = doc::lock();
                    d.node(key).and_then(|n| match &n.data {
                        Data::Placement(p) => p.uid.clone(),
                        _ => None,
                    })
                };
                if let Some(rows) = uid.and_then(|uid| self.occurrences.get_mut(&uid)) {
                    for row in rows {
                        row.local[0] = row.local[0].min(DVec3::from_array(new[0]));
                        row.local[1] = row.local[1].max(DVec3::from_array(new[1]));
                    }
                }
            }
        }
        *old = next;
        Ok(Some(boxes))
    }

    fn current_mesh_box(&self, group: &Bound<'_, PyAny>) -> PyResult<Option<[[f64; 3]; 2]>> {
        let key = doc::py::handle_key(group)?;
        let Some(matrix) = scope::world_matrix(key, self.root) else {
            return Ok(None);
        };
        let bounds = group
            .getattr("mesh")?
            .getattr("_store")?
            .call_method0("position_box")?
            .extract::<Option<[[f64; 3]; 2]>>()?;
        Ok(bounds.map(|b| scope::transform_box(b.map(DVec3::from_array), matrix)))
    }

    fn placement_boxes(
        &mut self,
        py: Python<'_>,
        uid: &str,
        removed: bool,
    ) -> Option<(Vec<[[f64; 3]; 2]>, Vec<[[f64; 3]; 2]>)> {
        if !self.occurrences.contains_key(uid) && !removed {
            // New root placements normally append. Limit the search for an
            // unknown id so an unresolvable journal entry stays inexpensive.
            let (key, geometry, world) = {
                let d = doc::lock();
                d.node(self.root)?
                    .children
                    .iter()
                    .rev()
                    .take(256)
                    .find_map(|&key| {
                        let n = d.node(key)?;
                        let Data::Placement(p) = &n.data else {
                            return None;
                        };
                        if !n.children.is_empty() || p.uid.as_deref() != Some(uid) {
                            return None;
                        }
                        Some((
                            key,
                            p.definition.as_ref()?.0.get().geometry.clone_ref(py),
                            matrix(p).unwrap_or(DMat4::IDENTITY),
                        ))
                    })?
            };
            let mesh = geometry.bind(py);
            let fields = mesh.getattr("__dict__").ok()?.cast_into::<PyDict>().ok()?;
            // Large deferred insertions without an existing box use the full
            // invalidation path; do not materialize a mesh on an edit.
            let local =
                if let Some(Some(local)) = self.deferred_bounds.get(&(mesh.as_ptr() as usize)) {
                    *local
                } else {
                    if fields
                        .get_item("_deferred_source")
                        .ok()?
                        .is_some_and(|s| !s.is_none())
                    {
                        return None;
                    }
                    let st = mesh
                        .getattr("_store")
                        .ok()?
                        .cast_into::<PyMeshStore>()
                        .ok()?;
                    if st.try_borrow().ok()?.inner.state.slots[Kind::Vertex as usize].len() > 4096 {
                        return None;
                    }
                    st.call_method0("position_box")
                        .ok()?
                        .extract::<Option<[[f64; 3]; 2]>>()
                        .ok()??
                        .map(DVec3::from_array)
                };
            self.occurrences.insert(
                uid.to_owned(),
                vec![scope::Occurrence {
                    key,
                    local,
                    world,
                    leaf: true,
                }],
            );
        }
        let rows = self.occurrences.get_mut(uid)?;
        let mut old = Vec::new();
        let mut new = Vec::new();
        for r in rows {
            if !r.leaf {
                return None;
            }
            old.push(r.world_box(r.world));
            if !removed {
                let matrix = r.current(self.root)?;
                new.push(r.world_box(matrix));
                r.world = matrix;
            }
        }
        Some((old, new))
    }

    fn touches(&self, uid: &str, removed: bool, basis: [[f64; 3]; 3], half: [f64; 2]) -> bool {
        self.occurrences.get(uid).is_none_or(|rows| {
            rows.iter()
                .any(|r| r.touches(self.root, removed, &basis, half))
        })
    }

    /// Raster frames need a spatial catalog, but never a hidden-line pass.
    fn finish_scope(&mut self, py: Python<'_>) -> PyResult<()> {
        if !self.finished {
            return Err(pyo3::exceptions::PyValueError::new_err(
                "incomplete sheet capture",
            ));
        }
        let instances = std::mem::take(&mut self.instances);
        let mut boxes = std::mem::take(&mut self.deferred_bounds);
        py.detach(|| {
            for (id, store) in &self.previous {
                let mut local: Option<[DVec3; 2]> = None;
                for v in store.state.slots[Kind::Vertex as usize].live_slots() {
                    let p = DVec3::from_array(*store.state.vpos.get(v as usize));
                    let b = local.get_or_insert([p, p]);
                    b[0] = b[0].min(p);
                    b[1] = b[1].max(p);
                }
                boxes.insert(*id, local);
            }
            for inst in instances {
                if let (Some((uid, key, leaf)), Some(Some(local))) =
                    (inst.occurrence, boxes.get(&inst.proto))
                {
                    self.occurrences
                        .entry(uid)
                        .or_default()
                        .push(scope::Occurrence {
                            key,
                            leaf,
                            local: *local,
                            world: inst.world.unwrap_or(DMat4::IDENTITY),
                        });
                }
            }
            self.assembly_bounds();
        });
        self.deferred_bounds = boxes;
        self.prototypes.clear();
        self.finished = false;
        Ok(())
    }

    fn finish<'py>(
        &mut self,
        py: Python<'py>,
    ) -> PyResult<(Arrays<'py>, Option<(Vec<String>, Vec<String>, Vec<String>)>)> {
        if !self.finished {
            return Err(pyo3::exceptions::PyValueError::new_err(
                "incomplete sheet capture",
            ));
        }
        let mut stores = HashMap::new();
        for (id, proto) in std::mem::take(&mut self.prototypes) {
            let pair = match proto {
                Prototype::Store(store, ink) => (store, ink),
                Prototype::Block(block) => {
                    let (store, rows) = crate::kernel::store_views::block::store_from_source(
                        block.bind(py),
                        false,
                        None,
                    )?;
                    let snapshot = store
                        .cast::<PyMeshStore>()?
                        .try_borrow()?
                        .archive_snapshot();
                    let ink = FaceInk {
                        own: HashMap::new(),
                        rows: rows.iter().map(|v| look(&v)).collect::<PyResult<_>>()?,
                    };
                    (snapshot.inner, ink)
                }
            };
            stores.insert(id, pair);
        }
        let instances = std::mem::take(&mut self.instances);
        let tags = &self.tags;
        let h = self.hypot;
        let tagged = self.tagged;
        let crop = self.crop;
        let exclude = std::mem::take(&mut self.hidden_lines);
        // A part a symbol stands in for draws no cut either: its faces the
        // section plane crosses are left out, those wholly below occlude.
        let cut = self.symbols.and_then(|(_, plane)| plane);
        let (c, rows) = py.detach(move || -> PyResult<_> {
            let mut out = Collected::default();
            let mut rows = Vec::new();
            for inst in instances {
                let (store, ink) = &stores[&inst.proto];
                let lines = !inst
                    .occurrence
                    .as_ref()
                    .is_some_and(|(_, key, _)| exclude.contains(key));
                let bounds = emit(
                    store,
                    inst.world,
                    &inst.owner,
                    inst.loose,
                    tags,
                    h,
                    &mut out,
                    tagged,
                    crop.as_ref(),
                    lines,
                    if lines { None } else { cut.as_ref() },
                    |f| Ok(ink.face(store, f)),
                )?;
                if let (Some((uid, key, leaf)), Some(local)) = (inst.occurrence, bounds) {
                    rows.push((
                        uid,
                        scope::Occurrence {
                            key,
                            leaf,
                            local,
                            world: inst.world.unwrap_or(DMat4::IDENTITY),
                        },
                    ));
                }
            }
            Ok((out, rows))
        })?;
        for (uid, row) in rows {
            self.occurrences.entry(uid).or_default().push(row);
        }
        py.detach(|| self.assembly_bounds());
        self.finished = false;
        Ok((
            (
                stack(py, c.tris)?,
                stack(py, c.hard)?,
                stack(py, c.soft)?,
                stack(py, c.soft_n)?,
            ),
            self.tagged
                .then_some((c.tri_tags, c.hard_tags, c.soft_tags)),
        ))
    }
}

impl SheetCapture {
    fn assembly_bounds(&mut self) {
        let mut assemblies: HashMap<Key, (String, DMat4, [DVec3; 2])> = HashMap::new();
        for row in self.occurrences.values().flatten() {
            let world = row.world_box(row.world).map(DVec3::from_array);
            let mut k = row.key;
            while let Some((uid, parent, matrix)) = self.parents.get(&k) {
                let b = &mut assemblies
                    .entry(*parent)
                    .or_insert_with(|| (uid.clone(), *matrix, world))
                    .2;
                b[0] = b[0].min(world[0]);
                b[1] = b[1].max(world[1]);
                k = *parent;
            }
        }
        for (key, (uid, matrix, bounds)) in assemblies {
            if matrix.determinant().abs() < 1e-14 {
                continue;
            }
            let local = scope::transform_box(bounds, matrix.inverse()).map(DVec3::from_array);
            self.occurrences.insert(
                uid,
                vec![scope::Occurrence {
                    key,
                    local,
                    world: matrix,
                    leaf: true,
                }],
            );
        }
    }
}
