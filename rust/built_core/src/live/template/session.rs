// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use pyo3::types::PyList;

fn invalid(e: impl ToString) -> PyErr {
    PyValueError::new_err(e.to_string())
}

#[pyclass(unsendable)]
struct EditSession {
    history: Py<PyAny>,
    placement: Py<PyAny>,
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
    closed: bool,
}

/// The editor draws into an isolated copy of the unstretched master. The
/// preview overlays the resolved parts and stretch for the selected type.
#[pymethods]
impl EditSession {
    #[getter]
    fn inspector<'p>(&self, py: Python<'p>) -> PyResult<Obj<'p>> {
        self.open()?;
        to_py(py, &Template(&self.working).inspect())
    }
    #[getter]
    fn master<'p>(&mut self, py: Python<'p>) -> PyResult<Obj<'p>> {
        self.open()?;
        if let Some(master) = &self.master {
            return Ok(master.bind(py).clone());
        }
        let scene = self.history.bind(py).getattr("scene")?;
        let master = if let Some(source) = component::master_of(&scene, &self.working)? {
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
        self.master_stamp = repeat::stamp(&master)?;
        self.master = Some(master.clone().unbind());
        Ok(master)
    }
}

impl EditSession {
    fn open(&self) -> PyResult<()> {
        if self.closed {
            Err(invalid("Template session is closed"))
        } else {
            Ok(())
        }
    }
    fn stage<'p>(&mut self, py: Python<'p>, p: Preset) -> PyResult<Obj<'p>> {
        p.check().map_err(invalid)?;
        let compiled = Compiled::new(&p).map_err(invalid)?;
        let result = compiled.evaluate_at(&p, self.type_id.as_deref(), &self.values, &self.dims);
        let reply = PyDict::new(py);
        match result {
            Ok(r) => {
                let scene = self.history.bind(py).getattr("scene")?;
                reply.set_item("preview", component::build(&scene, &p, &r)?)?;
            }
            Err(reason) => reply.set_item("reason", reason)?,
        }
        reply.set_item("template", to_py(py, &persisted(&p))?)?;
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
    let (state, working, junction, dims) = if let Some(state) = component::copy_state(&g)? {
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
            .filter(|r| r.kind == "junction")
            .ok_or_else(|| invalid("Pick a template copy or junction use"))?;
        let p = junction::detail(&table, row)?;
        let (_, dims) = junction::geometry(&scene, &table, row)?
            .ok_or_else(|| invalid("The junction has missing roles"))?;
        let mut state = Map::new();
        state.insert("values".into(), row.joint.overrides.clone());
        (state, p, Some(row.uid.clone()), dims)
    };
    let compiled = if table.presets.contains_key(&working.uid) {
        table
            .template_cache
            .get(&table.presets, &working.uid)
            .map_err(invalid)?
    } else {
        Arc::new(Compiled::new(&working).map_err(invalid)?)
    };
    Bound::new(
        py,
        EditSession {
            history: history.clone().unbind(),
            placement: g.unbind(),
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
            closed: false,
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
                        if path.starts_with("box.") || path.starts_with("repeat.") {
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
    component::build(
        &session.history.bind(py).getattr("scene")?,
        &session.working,
        &r,
    )
}

#[pyfunction]
#[pyo3(signature=(session,offset=0,limit=8))]
fn template_layout<'p>(
    py: Python<'p>,
    session: PyRef<'p, EditSession>,
    offset: usize,
    limit: usize,
) -> PyResult<Obj<'p>> {
    session.open()?;
    let items = PyList::empty(py);
    let scene = session.history.bind(py).getattr("scene")?;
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
        if index <= offset {
            continue;
        }
        if items.len() >= limit {
            break;
        }
        item.set_item("type", &row.id)?;
        match r {
            Ok(r) => item.set_item("preview", component::build(&scene, &session.working, &r)?)?,
            Err(e) => item.set_item("reason", e)?,
        }
        items.append(item)?;
    }
    Ok(items.into_any())
}

#[pyfunction]
#[pyo3(signature=(session,a,b,name,moves="second"))]
fn template_param_from_dimension<'p>(
    py: Python<'p>,
    mut session: PyRefMut<'p, EditSession>,
    a: &Obj<'p>,
    b: &Obj<'p>,
    name: &str,
    moves: &str,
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
        defs.push(json!({"key":name,"name":name,"kind":"length","unit":"mm","expr":delta.abs()}));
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
    planes.push(json!({"param":key,"at":(a+b)*0.5,"normal":normal,"side":if moves=="both"{"both"}else{"far"},"saved":delta.abs()}));
    let compiled = Compiled::new(&p).map_err(invalid)?;
    for row in p.table().into_iter().flat_map(|t| t.rows) {
        compiled
            .evaluate(&p, Some(&row.id), &Map::new())
            .map_err(|e| invalid(format!("{}: {e}", row.id)))?;
    }
    session.stage(py, p)
}

#[pyfunction]
fn template_edit_cancel(mut session: PyRefMut<'_, EditSession>) -> PyResult<()> {
    session.open()?;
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
        .ok_or_else(|| invalid("Template was removed"))?;
    if old.rev != session.base_rev {
        return Err(invalid("Template changed during editing"));
    }
    let mut p = session.working.clone();
    let master = session.master.as_ref().map(|m| m.bind(py));
    let master = match master {
        Some(m) if repeat::stamp(m)? != session.master_stamp => {
            p.values.insert(
                "master".into(),
                json!(m.getattr("uid")?.extract::<String>()?),
            );
            for part in p
                .values
                .get_mut("contents")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                if let Some(to) = part["replaces"]
                    .as_str()
                    .and_then(|k| session.replaced.get(k))
                {
                    part["replaces"] = json!(to);
                }
            }
            Some(m)
        }
        _ => None,
    };
    let duplicate = (!p.pack.is_empty() && p.pack != "Project") || p.source.is_some();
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
    let placements = if duplicate {
        p.uid = eid::new_uid();
        p.pack.clear();
        p.source = None;
        p.rev = 1;
        Some(PyList::new(py, [session.placement.bind(py)])?.into_any())
    } else {
        None
    };
    let reply = if let Some(id) = &session.junction {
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
        )?
    };
    if reply
        .get_item("ok")?
        .is_none_or(|v| v.is_truthy().unwrap_or(false))
    {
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
