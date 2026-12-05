// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use pyo3::types::PyList;

fn invalid(e: impl ToString) -> PyErr {
    PyValueError::new_err(e.to_string())
}

#[pyclass(unsendable)]
struct EditSession {
    history: Py<PyAny>,
    history_mark: usize,
    prior_redo: Py<PyList>,
    placement: Py<PyAny>,
    preview_copy: Py<PyAny>,
    pack_copy: bool,
    plain_copy: bool,
    type_chosen: bool,
    working: Preset,
    original: String,
    base_rev: u64,
    junction: Option<String>,
    dims: expr::Values,
    type_id: Option<String>,
    values: Map<String, Value>,
    compiled: Arc<Compiled>,
    master: Option<Py<PyAny>>,
    master_stamp: String,
    replaced: BTreeMap<String, String>,
    layout_bounds: HashMap<String, (f64, f64)>,
    layout_master_stamp: String,
    closed: bool,
    /// How many copies follow the template, read once per session.
    copies: Option<Value>,
}

/// The editor draws into an isolated copy of the unstretched master. The
/// preview overlays the resolved parts and stretch for the selected type.
#[pymethods]
impl EditSession {
    #[getter]
    fn copy<'p>(&self, py: Python<'p>) -> PyResult<Obj<'p>> {
        self.open()?;
        Ok(self.preview_copy.bind(py).clone())
    }
    #[getter]
    fn inspector<'p>(&self, py: Python<'p>) -> PyResult<Obj<'p>> {
        self.open()?;
        to_py(py, &Template(&self.working).inspect())
    }
    #[getter]
    fn type_values<'p>(&self, py: Python<'p>) -> PyResult<Obj<'p>> {
        self.open()?;
        let results: Vec<_> = self
            .working
            .table()
            .into_iter()
            .flat_map(|t| t.rows)
            .map(|row| {
                match self.compiled.evaluate_at(
                    &self.working,
                    Some(&row.id),
                    &Map::new(),
                    &self.dims,
                ) {
                    Ok(r) => json!({"type":row.id,"values":r.numbers}),
                    Err(reason) => json!({"type":row.id,"reason":reason}),
                }
            })
            .collect();
        to_py(py, &results)
    }
    /// A preview group's extent in its parent's frame (m): `(lo, hi)`, or
    /// None; `local`: in its own frame.
    #[pyo3(signature=(group, local=false))]
    fn extent(&self, group: &Obj<'_>, local: bool) -> PyResult<Option<([f64; 3], [f64; 3])>> {
        let to = match group.getattr("xform")? {
            _ if local => DMat4::IDENTITY,
            x if x.is_none() => DMat4::IDENTITY,
            x => crate::math::mat(&x)?,
        };
        Ok(component::extent(group, to)?.map(|(lo, hi)| (lo.to_array(), hi.to_array())))
    }
    /// The copies that follow this template: `{count, names (first, last), types: {id: n}}`.
    #[getter]
    fn copies<'p>(&mut self, py: Python<'p>) -> PyResult<Obj<'p>> {
        self.open()?;
        if self.copies.is_none() {
            let scene = self.history.bind(py).getattr("scene")?;
            let mut names: Vec<String> = Vec::new();
            let mut types = Map::new();
            let mut count = 0usize;
            let name = |g: &Obj<'_>| -> PyResult<String> {
                Ok(g.getattr("name")?.extract::<Option<String>>()?.unwrap_or_default())
            };
            if self.plain_copy {
                let mesh = self.placement.bind(py).getattr("mesh")?;
                for g in py.import("built_core.kept_components")?.call_method1("copies_of", (&scene, mesh))?.try_iter()? {
                    count += 1;
                    names.push(name(&g?)?);
                }
                count = count.max(1);
            } else {
                let walk = py.import("built_core.outliner")?.call_method1("walk", (scene.getattr("groups")?,))?;
                for entry in walk.try_iter()? {
                    let g = entry?.get_item(0)?;
                    let Some(state) = component::copy_state(&g)? else { continue };
                    if state.get("preset").and_then(Value::as_str) != Some(self.original.as_str()) {
                        continue;
                    }
                    count += 1;
                    names.push(name(&g)?);
                    if let Some(t) = state.get("type").and_then(Value::as_str) {
                        let n = types.get(t).and_then(Value::as_u64).unwrap_or(0);
                        types.insert(t.to_owned(), json!(n + 1));
                    }
                }
            }
            names.retain(|n| !n.is_empty());
            let shown: Vec<&String> = match names.as_slice() {
                [] => vec![],
                [one] => vec![one],
                [first, .., last] => vec![first, last],
            };
            self.copies = Some(json!({"count": count, "names": shown, "types": types}));
        }
        to_py(py, self.copies.as_ref().unwrap_or(&Value::Null))
    }
    /// Keep a type choice private until Done files this placement with the revision.
    fn choose_type(&mut self, py: Python<'_>, id: &str) -> PyResult<()> {
        self.open()?;
        let table = self
            .working
            .table()
            .ok_or_else(|| invalid("Expected a type table"))?;
        let (_, row) = table.find(id).ok_or_else(|| invalid("Unknown type"))?;
        if let Some(draft) = &row.draft {
            return Err(invalid(&draft.reason));
        }
        let mut values = self.values.clone();
        for key in component::columns(&self.working).keys() {
            values.remove(key);
        }
        let r = self
            .compiled
            .evaluate_at(&self.working, Some(id), &values, &self.dims)
            .map_err(invalid)?;
        let definition =
            self.preview(&self.history.bind(py).getattr("scene")?, &self.working, &r)?;
        let copy = self.preview_copy.bind(py);
        copy.setattr("definition", definition.getattr("definition")?)?;
        copy.call_method1("adopt", (definition.getattr("children")?,))?;
        self.values = values;
        self.type_id = Some(id.to_owned());
        self.type_chosen = true;
        Ok(())
    }
    #[getter]
    fn master<'p>(&mut self, py: Python<'p>) -> PyResult<Obj<'p>> {
        self.open()?;
        if let Some(master) = &self.master {
            return Ok(master.bind(py).clone());
        }
        let scene = self.history.bind(py).getattr("scene")?;
        let source = if self.plain_copy {
            Some(self.placement.bind(py).clone())
        } else {
            component::master_of(&scene, &self.working)?
        };
        let master = if let Some(source) = source {
            let master = py
                .import("built_core.group")?
                .getattr("copy_group")?
                .call1((&source, py.None(), true, py.None(), true))?;
            let mut queue = vec![(source, master.clone())];
            while let Some((src, dst)) = queue.pop() {
                dst.call_method0("make_unique")?;
                self.replaced.insert(
                    src.getattr("uid")?.extract()?,
                    dst.getattr("uid")?.extract()?,
                );
                let children = dst.getattr("children")?;
                for (a, b) in src
                    .getattr("children")?
                    .try_iter()?
                    .zip(children.try_iter()?)
                {
                    queue.push((a?, b?));
                }
            }
            master
        } else {
            py.import("built_core.group")?.getattr("Group")?.call0()?
        };
        master.setattr("uid", eid::new_uid())?;
        if self.plain_copy {
            master.setattr("xform", crate::math::Matrix4::from(DMat4::IDENTITY))?;
            self.working.values.insert(
                "master".into(),
                json!(master.getattr("uid")?.extract::<String>()?),
            );
        }
        self.master_stamp = repeat::stamp(&master)?;
        self.master = Some(master.clone().unbind());
        Ok(master)
    }
}

impl EditSession {
    // Geometry commands from the editor carry the mesh on which they ran.
    // Only fold this session's private drawings into the template revision.
    fn private_suffix(
        &self,
        py: Python<'_>,
        stack: &Bound<'_, PyList>,
        start: usize,
    ) -> PyResult<usize> {
        let Some(master) = &self.master else {
            return Ok(0);
        };
        let mut meshes = HashSet::new();
        let mut pending = vec![master.bind(py).clone()];
        while let Some(node) = pending.pop() {
            meshes.insert(node.getattr("mesh")?.as_ptr());
            for child in node.getattr("children")?.try_iter()? {
                pending.push(child?);
            }
        }
        let mut n = 0;
        for i in (start..stack.len()).rev() {
            let cmd = stack.get_item(i)?;
            let Some(mesh) = cmd.getattr_opt("_history_mesh")? else {
                break;
            };
            let owner = mesh
                .getattr("__dict__")?
                .call_method1("get", ("_instance_definition", &mesh))?;
            if !meshes.contains(&owner.as_ptr()) && !meshes.contains(&mesh.as_ptr()) {
                break;
            }
            n += 1;
        }
        Ok(n)
    }
    fn open(&self) -> PyResult<()> {
        if self.closed {
            Err(invalid("Template session is closed"))
        } else {
            Ok(())
        }
    }
    fn preview<'p>(
        &self,
        scene: &Obj<'p>,
        p: &Preset,
        r: &component::Resolved,
    ) -> PyResult<Obj<'p>> {
        let Some(master) = &self.master else {
            return component::build(scene, p, r);
        };
        let mut p = p.clone();
        self.use_master(&mut p, master.bind(scene.py()))?;
        component::build_with_master(scene, &p, r, Some(master.bind(scene.py())))
    }

    fn use_master(&self, p: &mut Preset, master: &Obj<'_>) -> PyResult<()> {
        p.values.insert(
            "master".into(),
            json!(master.getattr("uid")?.extract::<String>()?),
        );
        for part in p
            .values
            .get_mut("contents")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(to) = part["replaces"].as_str().and_then(|k| self.replaced.get(k)) {
                part["replaces"] = json!(to);
            }
        }
        Ok(())
    }

    fn stage<'p>(&mut self, py: Python<'p>, mut p: Preset) -> PyResult<Obj<'p>> {
        p.check().map_err(invalid)?;
        let duplicate = self.pack_copy && p.uid == self.original;
        if duplicate {
            p.uid = eid::new_uid();
            p.pack.clear();
            p.source = None;
            p.rev = 1;
        }
        let compiled = Compiled::new(&p).map_err(invalid)?;
        let result = compiled.evaluate_at(&p, self.type_id.as_deref(), &self.values, &self.dims);
        let reply = PyDict::new(py);
        match result {
            Ok(r) => {
                let scene = self.history.bind(py).getattr("scene")?;
                let definition = self.preview(&scene, &p, &r)?;
                let copy = self.preview_copy.bind(py);
                copy.setattr("definition", definition.getattr("definition")?)?;
                copy.call_method1("adopt", (definition.getattr("children")?,))?;
                reply.set_item("preview", copy)?;
            }
            Err(reason) => reply.set_item("reason", reason)?,
        }
        if duplicate {
            reply.set_item("toast", "Template duplicated into this model")?;
        }
        reply.set_item("template", to_py(py, &persisted(&p))?)?;
        reply.set_item("inspector", to_py(py, &Template(&p).inspect())?)?;
        self.layout_bounds.clear();
        self.working = p;
        self.compiled = Arc::new(compiled);
        Ok(reply.into_any())
    }
}

#[pyfunction]
fn template_edit_begin<'p>(
    history: &Obj<'p>,
    placement: &Obj<'p>,
) -> PyResult<Bound<'p, EditSession>> {
    let py = history.py();
    let scene = history.getattr("scene")?;
    let g = component::groups_of(history, &PyList::new(py, [placement])?.into_any())?.remove(0);
    let table = current(py, root(&scene)?).unwrap_or_default();
    let mut plain_copy = false;
    let (state, working, junction, dims) = if let Some(state) = component::copy_state(&g)? {
        if state.contains_key("linked_template") {
            return Err(invalid("Edit this template in its source document, or duplicate it locally"));
        }
        let uid = state
            .get("preset")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("Missing template id"))?;
        let p = table
            .presets
            .get(uid)
            .ok_or_else(|| invalid("Missing model template"))?
            .clone();
        (state, p, None, expr::Values::new())
    } else {
        let owner = g.getattr("uid")?.extract::<String>()?;
        let row = table
            .owners
            .get(&owner)
            .and_then(|k| table.rows.get(k))
            .filter(|r| r.kind == "junction");
        if let Some(row) = row {
            let p = junction::detail(&table, row)?;
            let (_, dims) = junction::geometry(&scene, &table, row)?
                .ok_or_else(|| invalid("The junction has missing roles"))?;
            let mut state = Map::new();
            state.insert("values".into(), row.joint.overrides.clone());
            (state, p, Some(row.uid.clone()), dims)
        } else {
            let info = roles::assembly_roles(&scene, owner)?;
            if let Some(assembly) = info.get_item("assembly").ok().filter(|v| !v.is_none()) {
                let p = from_assembly(&super::super::json(&assembly)?);
                let key = &p.values["rule"]["assembly"]["key"];
                let working = table.presets.values().find(|row| row.uid == p.uid
                    || row.uid == key.as_str().unwrap_or("") || row.values.get("rule").is_some_and(|r| r["assembly"]["key"] == *key))
                    .cloned().unwrap_or(p);
                (Map::new(), working, None, expr::Values::new())
            } else if g.call_method0("is_component")?.is_truthy()? {
                plain_copy = true;
                let p: Preset = serde_json::from_value(json!({"uid":eid::new_uid(),
                    "name":g.getattr("name")?.extract::<Option<String>>()?.unwrap_or_else(||"Component".into()),
                    "primitive":"component","values":{"params":[],"contents":[]},"rev":1,
                    "record":g.getattr("ifc")?.call_method1("get",("class",)).ok().and_then(|c|c.extract::<String>().ok()).map_or(json!({}),|c|json!({"class":c})),
                    "pack":"","locks":{}}))
                    .map_err(invalid)?;
                (Map::new(), p, None, expr::Values::new())
            } else {
                return Err(invalid(
                    "Pick a template copy, junction use or assembly group",
                ));
            }
        }
    };
    let compiled = if table.presets.contains_key(&working.uid) {
        table
            .template_cache
            .get(&table.presets, &working.uid)
            .map_err(invalid)?
    } else {
        Arc::new(Compiled::new(&working).map_err(invalid)?)
    };
    let preview_copy = py
        .import("built_core.group")?
        .getattr("copy_group")?
        .call1((&g, py.None(), true, py.None(), true))?;
    let mut private = vec![preview_copy.clone()];
    while let Some(node) = private.pop() {
        node.call_method0("make_unique")?;
        for child in node.getattr("children")?.try_iter()? {
            private.push(child?);
        }
    }
    let pack_copy =
        (!working.pack.is_empty() && working.pack != "Project") || working.source.is_some();
    let redo = history.getattr("redo_stack")?.cast_into::<PyList>()?;
    Bound::new(
        py,
        EditSession {
            history: history.clone().unbind(),
            history_mark: history.getattr("undo_stack")?.len()?,
            prior_redo: redo.get_slice(0, redo.len()).unbind(),
            placement: g.unbind(),
            preview_copy: preview_copy.unbind(),
            pack_copy,
            plain_copy,
            type_chosen: false,
            base_rev: working.rev,
            junction,
            dims,
            original: working.uid.clone(),
            working,
            type_id: state.get("type").and_then(Value::as_str).map(str::to_owned),
            values: state
                .get("values")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
            compiled,
            master: None,
            master_stamp: String::new(),
            replaced: BTreeMap::new(),
            layout_bounds: HashMap::new(),
            layout_master_stamp: String::new(),
            closed: false,
            copies: None,
        },
    )
}

fn apply(p: &mut Preset, op: &Value) -> Result<(), String> {
    let action = op["op"].as_str().ok_or("Expected op")?;
    let key = op["key"].as_str().unwrap_or("");
    let mut value = op.get("value").cloned().unwrap_or(Value::Null);
    if action == "param_set" || action == "param_add" {
        if let Some(expr) = value
            .get("expr")
            .and_then(Value::as_str)
            .and_then(|s| s.strip_prefix('='))
        {
            value["expr"] = json!(expr.trim());
        }
    }
    match action {
        "record_set" => {
            p.record = serde_json::from_value(value).map_err(|e| e.to_string())?;
        }
        "role_set" | "zone_set" => {
            if key.is_empty() {
                return Err("Expected key".into());
            }
            let entries = p
                .values
                .entry(
                    if action == "role_set" {
                        "roles"
                    } else {
                        "zones"
                    }
                    .into(),
                )
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .ok_or("Expected map")?;
            if value.is_null() {
                entries.remove(key);
            } else {
                entries.insert(key.into(), value);
            }
        }
        // The type table's own fields: its name pattern and key header.
        "types_set" => {
            let table = p
                .types
                .get_or_insert_with(|| json!({"v":1,"columns":[],"rows":[]}));
            for field in ["name", "label"] {
                if let Some(v) = value.get(field) {
                    let text = v.as_str().ok_or("Expected text")?.trim();
                    if text.is_empty() {
                        table.as_object_mut().ok_or("Expected type table")?.remove(field);
                    } else {
                        table[field] = json!(text);
                    }
                }
            }
        }
        "type_row_set" => {
            let table = p
                .types
                .get_or_insert_with(|| json!({"v":1,"columns":[],"rows":[]}));
            let rows = table["rows"].as_array_mut().ok_or("Expected type rows")?;
            let id = value["id"].as_str().unwrap_or(key);
            if id.is_empty() {
                return Err("Expected type id".into());
            }
            if let Some(i) = rows.iter().position(|r| r["id"] == id) {
                if value.is_null() {
                    rows.remove(i);
                } else {
                    rows[i] = value;
                }
            } else if !value.is_null() {
                rows.push(value);
            }
        }
        "param_scope" => {
            let param = p
                .values
                .get_mut("params")
                .and_then(Value::as_array_mut)
                .and_then(|defs| defs.iter_mut().find(|d| d["key"] == key))
                .ok_or_else(|| format!("Unknown parameter {key}"))?;
            let scope = value.as_str().ok_or("Expected parameter scope")?;
            if let Some(expr) = op.get("expr") {
                param["expr"] = match expr.as_str() {
                    Some(s) => json!(s.trim_start_matches('=')),
                    None => expr.clone(),
                };
            }
            if scope == "formula" && !component::formula(param) {
                return Err("Expected a formula".into());
            }
            if scope != "formula" && component::formula(param) {
                return Err("Supply a literal value for this scope".into());
            }
            let default = param["expr"].clone();
            let kind = param["kind"].clone();
            let label = param["name"].clone();
            let unit = param["unit"].clone();
            let mut table = p.table().unwrap_or_default();
            let column = table.columns.iter().position(|c| {
                if c.drives.is_empty() {
                    c.key == key
                } else {
                    c.drives == key
                }
            });
            match scope {
                "type" if column.is_none() => {
                    let mut spec = json!({"key":key});
                    for (field, v) in [("kind", kind), ("label", label), ("unit", unit)] {
                        if !v.is_null() {
                            spec[field] = v;
                        }
                    }
                    let col: built_types::Column =
                        serde_json::from_value(spec).map_err(|e| e.to_string())?;
                    table.columns.push(col);
                    for row in &mut table.rows {
                        row.values
                            .entry(key.to_string())
                            .or_insert_with(|| default.clone());
                    }
                }
                "type" => (),
                "copy" | "formula" => {
                    if let Some(i) = column {
                        let col = table.columns.remove(i);
                        for row in &mut table.rows {
                            row.values.remove(&col.key);
                        }
                    }
                }
                _ => return Err("Unknown parameter scope".into()),
            }
            p.types = Some(table.to_value());
        }
        "param_add" | "param_set" | "param_remove" | "param_rename" | "part_field"
        | "part_when" | "check_set" => {
            let field = if action.starts_with("param") {
                "params"
            } else if action == "check_set" {
                "checks"
            } else {
                "contents"
            };
            let rows = p
                .values
                .entry(field.into())
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .ok_or("Expected rows")?;
            let id = if key.is_empty() {
                value["key"].as_str().ok_or("Expected key")?
            } else {
                key
            };
            let pos = rows.iter().position(|r| r["key"] == id);
            if action == "param_add" || (action == "check_set" && pos.is_none()) {
                if pos.is_some() {
                    return Err(format!("Duplicate {id}"));
                }
                if value["key"] != id {
                    return Err("Expected matching key".into());
                }
                rows.push(value);
            } else {
                let i = pos.ok_or_else(|| format!("Unknown {id}"))?;
                match action {
                    "param_remove" => {
                        rows.remove(i);
                    }
                    "param_rename" => rows[i]["name"] = value,
                    "part_when" => rows[i]["when"] = value,
                    "part_field" => {
                        let path = op["field"].as_str().ok_or("Expected field")?;
                        let value = match value.as_str().and_then(|s| s.strip_prefix('=')) {
                            Some(s) => json!(s.trim()),
                            None => value,
                        };
                        if path.starts_with("box.") || path.starts_with("repeat.") || path.starts_with("plan_symbol.") {
                            let pointer = format!("/{}", path.replace('.', "/"));
                            let field = rows[i]
                                .pointer_mut(&pointer)
                                .ok_or_else(|| format!("Unknown part field {path}"))?;
                            *field = value;
                        } else {
                            if component::field_domain(path).is_none() {
                                return Err(format!("Unknown recipe field {path}"));
                            }
                            rows[i]["fields"][path] = value;
                        }
                    }
                    _ => {
                        for (k, v) in value.as_object().ok_or("Expected row fields")? {
                            if k == "key" && v != id {
                                return Err("Keys are stable".into());
                            }
                            rows[i][k] = v.clone();
                        }
                    }
                }
            }
        }
        _ => return Err(format!("Unknown template operation {action}")),
    }
    Ok(())
}

#[pyfunction]
fn template_edit_op<'p>(
    py: Python<'p>,
    mut session: PyRefMut<'p, EditSession>,
    op: &Obj<'p>,
) -> PyResult<Obj<'p>> {
    session.open()?;
    let mut p = session.working.clone();
    apply(&mut p, &super::super::json(op)?).map_err(invalid)?;
    session.stage(py, p)
}

fn row_results(s: &EditSession) -> Vec<(String, Option<String>)> {
    s.working
        .table()
        .into_iter()
        .flat_map(|t| t.rows)
        .map(|row| {
            let reason = s
                .compiled
                .evaluate_at(&s.working, Some(&row.id), &Map::new(), &s.dims)
                .err();
            (row.id, reason)
        })
        .collect()
}

#[pyfunction]
fn template_try<'p>(py: Python<'p>, session: PyRef<'p, EditSession>) -> PyResult<Obj<'p>> {
    session.open()?;
    let p = &session.working;
    let mut cases = Vec::new();
    let mut ids = vec![None];
    if let Some(t) = p.table() {
        ids.extend(t.rows.into_iter().map(|r| Some(r.id)));
    }
    for id in ids {
        let mut run = |label: &str, values: Map<String, Value>| {
            let reason = session
                .compiled
                .evaluate_at(p, id.as_deref(), &values, &session.dims)
                .err();
            cases.push(json!({"type":id,"case":label,"reason":reason}));
        };
        run("default", Map::new());
        for param in component::params(p) {
            let Some(k) = param["key"].as_str() else {
                continue;
            };
            for v in [&param["choices"], &param["limits"]["range"]]
                .into_iter()
                .filter_map(Value::as_array)
                .flatten()
            {
                run(k, Map::from_iter([(k.to_string(), v.clone())]));
            }
        }
    }
    for (role, rule) in p
        .values
        .get("rule")
        .and_then(|r| r["roles"].as_object())
        .into_iter()
        .flatten()
    {
        for (dim, range) in rule["size"].as_object().into_iter().flatten() {
            let name = format!("{role}.{dim}");
            for limit in range
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_f64)
            {
                let mut dims = session.dims.clone();
                dims.insert(name.clone(), limit);
                let reason = session
                    .compiled
                    .evaluate_at(p, session.type_id.as_deref(), &session.values, &dims)
                    .err();
                cases.push(
                    json!({"case":name,"limit":limit,"reason":reason,"type":session.type_id}),
                );
            }
        }
    }
    to_py(py, &cases)
}

#[pyfunction]
fn template_preview<'p>(
    py: Python<'p>,
    session: PyRef<'p, EditSession>,
    type_id: &str,
) -> PyResult<Obj<'p>> {
    session.open()?;
    let r = session
        .compiled
        .evaluate_at(&session.working, Some(type_id), &Map::new(), &session.dims)
        .map_err(invalid)?;
    session.preview(
        &session.history.bind(py).getattr("scene")?,
        &session.working,
        &r,
    )
}

#[pyfunction]
#[pyo3(signature=(session,offset=0,limit=8))]
fn template_layout<'p>(
    py: Python<'p>,
    mut session: PyRefMut<'p, EditSession>,
    offset: usize,
    limit: usize,
) -> PyResult<Obj<'p>> {
    session.open()?;
    let items = PyList::empty(py);
    let scene = session.history.bind(py).getattr("scene")?;
    let master_stamp = session
        .master
        .as_ref()
        .map(|m| repeat::stamp(m.bind(py)))
        .transpose()?
        .unwrap_or_default();
    if session.layout_master_stamp != master_stamp {
        session.layout_bounds.clear();
        session.layout_master_stamp = master_stamp;
    }
    let mut next_x = component::extent(session.placement.bind(py), DMat4::IDENTITY)?
        .map_or(0., |(_, hi)| hi.x)
        + 0.1;
    let mut seen = HashSet::new();
    let mut index = 0;
    for row in session
        .working
        .table()
        .into_iter()
        .flat_map(|t| t.rows)
        .take(64)
    {
        let item = PyDict::new(py);
        let r = session.compiled.evaluate_at(
            &session.working,
            Some(&row.id),
            &Map::new(),
            &session.dims,
        );
        if let Ok(ref r) = r {
            if !seen.insert(component::keyed(&session.compiled.geometry, r)) {
                continue;
            }
        }
        index += 1;
        if items.len() >= limit {
            break;
        }
        let visible = index > offset;
        item.set_item("type", &row.id)?;
        let bounds = match r {
            Ok(r) => {
                let key = component::keyed(&session.compiled.geometry, &r);
                if visible || !session.layout_bounds.contains_key(&key) {
                    let preview = session.preview(&scene, &session.working, &r)?;
                    let bounds = component::extent(&preview, DMat4::IDENTITY)?
                        .map_or((0., 0.1), |(lo, hi)| (lo.x, hi.x));
                    session.layout_bounds.insert(key.clone(), bounds);
                    if visible {
                        item.set_item("preview", preview)?;
                    }
                }
                session.layout_bounds[&key]
            }
            Err(reason) => {
                item.set_item("reason", reason)?;
                (0., 0.1)
            }
        };
        item.set_item("offset", [next_x - bounds.0, 0., 0.])?;
        next_x += bounds.1 - bounds.0 + 0.1;
        if !visible {
            continue;
        }
        items.append(item)?;
    }
    Ok(items.into_any())
}

#[pyfunction]
#[pyo3(signature=(session,a,b,name,moves="second",at=0.5))]
fn template_param_from_dimension<'p>(
    py: Python<'p>,
    mut session: PyRefMut<'p, EditSession>,
    a: &Obj<'p>,
    b: &Obj<'p>,
    name: &str,
    moves: &str,
    at: f64,
) -> PyResult<Obj<'p>> {
    session.open()?;
    let face = |f: &Obj<'p>| -> PyResult<(DVec3, DVec3)> {
        let at = DVec3::from(f.get_item("point")?.extract::<[f64; 3]>()?);
        let normal = DVec3::from(f.get_item("normal")?.extract::<[f64; 3]>()?)
            .try_normalize()
            .ok_or_else(|| invalid("Invalid face normal"))?;
        Ok((at, normal))
    };
    let ((a, n), (b, m)) = (face(a)?, face(b)?);
    let delta = (b - a).dot(n);
    if n.dot(m).abs() < 1. - 1e-8 || !delta.is_finite() || delta.abs() < 1e-6 {
        return Err(invalid("Pick two distinct parallel faces"));
    }
    if name.trim().is_empty() || !matches!(moves, "first" | "second" | "both") {
        return Err(invalid("Expected a dimension name and moving side"));
    }
    let mut p = session.working.clone();
    let mut defs = component::params(&p);
    let key = if let Some(d) = defs.iter().find(|d| d["name"] == name || d["key"] == name) {
        d["key"]
            .as_str()
            .ok_or_else(|| invalid("Expected parameter key"))?
            .to_owned()
    } else {
        // A measured length is read to a tenth of a millimetre.
        defs.push(json!({"key":name,"name":name,"kind":"length","unit":"mm","expr":(delta.abs() * 10.).round() / 10.}));
        name.into()
    };
    p.values.insert("params".into(), json!(defs));
    let normal = n * delta.signum() * if moves == "first" { -1. } else { 1. };
    let planes = p
        .values
        .entry("stretch".into())
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| invalid("Invalid stretch planes"))?;
    // The split plane: halfway between the faces unless dragged (`at`, the
    // fraction of the way from the first face).
    let split = a + (b - a) * at.clamp(0., 1.);
    planes.push(json!({"param":key,"at":split,"normal":normal,"side":if moves=="both"{"both"}else{"far"},"saved":delta.abs()}));
    let compiled = Compiled::new(&p).map_err(invalid)?;
    let scene = session.history.bind(py).getattr("scene")?;
    let master = match session.master.as_ref() {
        Some(m) => Some(m.bind(py).clone()),
        None => component::master_of(&scene, &p)?,
    };
    let bounds = master
        .as_ref()
        .map(|m| component::extent(m, DMat4::IDENTITY))
        .transpose()?
        .flatten();
    let mut ids = vec![None];
    ids.extend(
        p.table()
            .into_iter()
            .flat_map(|t| t.rows)
            .map(|row| Some(row.id)),
    );
    for id in ids {
        let r = compiled
            .evaluate_at(&p, id.as_deref(), &Map::new(), &session.dims)
            .map_err(|e| invalid(format!("{}: {e}", id.as_deref().unwrap_or(&p.name))))?;
        if let Some(bounds) = bounds {
            let why = component::stretch_limit(p.values["stretch"].as_array().unwrap(), &r, bounds)
                .map_err(invalid)?;
            if !why.is_empty() {
                return Err(invalid(format!(
                    "{}: {why}",
                    id.as_deref().unwrap_or(&p.name)
                )));
            }
        }
    }
    session.stage(py, p)
}

#[pyfunction]
fn template_edit_cancel(py: Python<'_>, mut session: PyRefMut<'_, EditSession>) -> PyResult<()> {
    session.open()?;
    let history = session.history.bind(py);
    let undo = history.getattr("undo_stack")?.cast_into::<PyList>()?;
    let redo = history.getattr("redo_stack")?.cast_into::<PyList>()?;
    let n = session.private_suffix(py, &undo, session.history_mark)?;
    for _ in 0..n {
        history.call_method0("undo")?;
    }
    let discard = session.private_suffix(py, &redo, 0)?;
    if discard > 0 {
        redo.del_slice(redo.len() - discard, redo.len())?;
        if undo.len() == session.history_mark && redo.is_empty() {
            redo.call_method1("extend", (session.prior_redo.bind(py),))?;
        }
    }
    session.closed = true;
    Ok(())
}

#[pyfunction]
fn template_edit_done<'p>(
    py: Python<'p>,
    mut session: PyRefMut<'p, EditSession>,
) -> PyResult<Obj<'p>> {
    session.open()?;
    let history = session.history.bind(py);
    let scene = history.getattr("scene")?;
    let table = current(py, root(&scene)?).unwrap_or_default();
    let old = presets::lookup(&table, &session.original)
        .or_else(|| session.plain_copy.then(|| session.working.clone()))
        .or_else(|| {
            roles::builtin_assemblies()
                .iter()
                .map(from_assembly)
                .find(|p| p.uid == session.original)
        })
        .ok_or_else(|| invalid("Template was removed"))?;
    if old.rev != session.base_rev {
        return Err(invalid("Template changed during editing"));
    }
    let mut p = session.working.clone();
    let master = session.master.as_ref().map(|m| m.bind(py));
    let master = match master {
        Some(m) if session.plain_copy || repeat::stamp(m)? != session.master_stamp => {
            session.use_master(&mut p, m)?;
            Some(m)
        }
        _ => None,
    };
    let duplicate = session.pack_copy;
    let rev = if duplicate { 1 } else { old.rev + 1 };
    let mut failures: BTreeMap<_, _> = row_results(&session).into_iter().collect();
    if let Some(mut t) = p.table() {
        for row in &mut t.rows {
            let hidden = row.draft.take().map_or(row.hidden, |d| d.was_hidden);
            row.hidden = hidden;
            if let Some(reason) = failures.remove(&row.id).flatten() {
                row.draft = Some(built_types::Draft {
                    reason,
                    rev,
                    was_hidden: hidden,
                });
                row.hidden = true;
            }
        }
        p.types = Some(t.to_value());
    }
    let placements = if session.plain_copy {
        let placed = session.placement.bind(py);
        Some(
            py.import("built_core.kept_components")?
                .call_method1("copies_of", (&scene, placed.getattr("mesh")?))?,
        )
    } else if duplicate {
        if p.uid == session.original {
            p.uid = eid::new_uid();
        }
        p.pack.clear();
        p.source = None;
        p.rev = 1;
        Some(PyList::new(py, [session.placement.bind(py)])?.into_any())
    } else if session.type_chosen {
        Some(PyList::new(py, [session.placement.bind(py)])?.into_any())
    } else {
        None
    };
    let undo = history.getattr("undo_stack")?.cast_into::<PyList>()?;
    let geometry_steps = session.private_suffix(py, &undo, session.history_mark)?;
    let reply = if Template(&p).use_kind() == "assembly" {
        let assembly =
            as_assembly(&p).ok_or_else(|| invalid("Unsupported assembly role condition"))?;
        assembly.rule.validate().map_err(invalid)?;
        p.rev = rev;
        edit(history, Edit::TemplateAssembly(assembly, p.clone()))?
    } else if let Some(id) = &session.junction {
        if duplicate {
            let mut row = (**table
                .rows
                .get(id)
                .ok_or_else(|| invalid("Junction use removed"))?)
            .clone();
            row.joint.detail = json!({"uid":p.uid,"rev":p.rev,"name":p.name});
            edit(history, Edit::Set(vec![row], vec![p.clone()]))?
        } else {
            edit(history, Edit::Presets(vec![p.clone()]))?
        }
    } else {
        component::commit_template(
            history,
            p.clone(),
            placements.as_ref(),
            session.type_id.clone(),
            master,
            true,
        )?
    };
    if reply
        .get_item("ok")?
        .is_none_or(|v| v.is_truthy().unwrap_or(false))
    {
        if geometry_steps > 0 {
            history.getattr("_native")?.call_method1(
                "fold_last",
                (
                    geometry_steps + 1,
                    py.import("built_core.history")?
                        .getattr("CompoundCommand")?,
                ),
            )?;
        }
        session.closed = true;
        reply.set_item("template", &p.uid)?;
        if duplicate {
            reply.set_item("toast", "Template duplicated into this model")?;
        }
    }
    Ok(reply.into_any())
}

#[pyfunction]
#[pyo3(signature=(session,text,cursor,context=None))]
fn template_complete<'p>(
    py: Python<'p>,
    session: PyRef<'p, EditSession>,
    text: &str,
    cursor: usize,
    context: Option<&Obj<'p>>,
) -> PyResult<Obj<'p>> {
    session.open()?;
    let mut vocab = expr::Vocabulary::default();
    vocab.dimensions.extend(session.dims.keys().cloned());
    for p in component::params(&session.working) {
        if let Some(k) = p["key"].as_str() {
            vocab.parameters.push(k.into());
        }
        vocab.values.extend(
            p["choices"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c.as_str().map(String::from)),
        );
    }
    if let Some(c) = context {
        let v: Value = super::super::json(c)?;
        for (k, out) in [
            ("dimensions", &mut vocab.dimensions),
            ("facts", &mut vocab.facts),
            ("values", &mut vocab.values),
        ] {
            out.extend(
                v[k].as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s.as_str().map(String::from)),
            );
        }
    }
    to_py(py,&expr::complete(text,cursor,&vocab).into_iter().map(|c|json!({"replace":[c.replace.start,c.replace.end],"insert":c.insert,"label":c.label})).collect::<Vec<_>>())
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(template_edit_begin, m)?)?;
    m.add_function(wrap_pyfunction!(template_edit_op, m)?)?;
    m.add_function(wrap_pyfunction!(template_edit_done, m)?)?;
    m.add_function(wrap_pyfunction!(template_edit_cancel, m)?)?;
    m.add_function(wrap_pyfunction!(template_try, m)?)?;
    m.add_function(wrap_pyfunction!(template_preview, m)?)?;
    m.add_function(wrap_pyfunction!(template_layout, m)?)?;
    m.add_function(wrap_pyfunction!(template_complete, m)?)?;
    m.add_function(wrap_pyfunction!(template_param_from_dimension, m)?)
}
