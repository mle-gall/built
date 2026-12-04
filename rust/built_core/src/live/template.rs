// SPDX-License-Identifier: GPL-3.0-or-later
//! Model-owned templates and the evaluator shared by the editing protocol.
use super::{component, expr, presets::Preset, *};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

mod session;
pub(crate) mod split;

pub(super) fn store(scene: &Obj<'_>, p: Preset) -> PyResult<()> {
    let root = root(scene)?;
    let mut t = current(scene.py(), root).unwrap_or_else(|| LiveTable {
        groups: Arc::new(index(root)),
        ..Default::default()
    });
    Arc::make_mut(&mut t.presets).insert(p.uid.clone(), p);
    put(scene, t)
}

#[pyclass(frozen, dict)]
struct StoreTemplate {
    preset: Preset,
}

#[pymethods]
#[allow(non_upper_case_globals)]
impl StoreTemplate {
    #[classattr]
    const doc_undo: bool = true;
    fn bind_transaction(slf: &Bound<'_, Self>, txn: &Obj<'_>) -> PyResult<()> {
        slf.as_any().setattr("_doc_txn", txn)
    }
    fn doc_after(&self, _scene: &Obj<'_>, _phase: &str) {}
    #[pyo3(name = "do")]
    fn apply(&self, scene: &Obj<'_>) -> PyResult<()> {
        store(scene, self.preset.clone())
    }
}

pub(super) fn store_command<'p>(py: Python<'p>, p: &Preset) -> PyResult<Obj<'p>> {
    Ok(Bound::new(py, StoreTemplate { preset: p.clone() })?.into_any())
}

/// Adapt the original band-based role reader while it shares the editor
/// with the new template store. Only the template is written to the file.
pub(super) fn from_assembly(a: &roles::Assembly) -> Preset {
    let mut defs = Map::new();
    for (order, r) in a.rule.roles.iter().enumerate() {
        let mut files = json!({"class":r.class});
        if let Some(v) = &r.predefined_type {
            files["predefined_type"] = json!(v);
        }
        if let Some(v) = &r.object_type {
            files["object_type"] = json!(v);
        }
        let mut def = json!({"name":r.label,"relation":"part_of","count":"many","order":order,"files_as":files});
        if !r.condition.takes.is_empty() {
            def["takes"] = json!(r.condition.takes);
        }
        defs.insert(r.key.clone(), def);
    }
    let rule = json!({"assembly":{"key":a.key,"tags":a.tags,"classes":a.classes,"tolerance":a.rule.tolerance,"tolerance_mm":a.rule.tolerance_mm}});
    Preset {
        uid: eid::derived_uid(&format!("built:assembly:{}", a.key)),
        name: a.label.clone(),
        primitive: "template".into(),
        values: BTreeMap::from([("rule".into(), rule), ("roles".into(), Value::Object(defs))]),
        record: BTreeMap::from([("class".into(), json!(a.class))]),
        node: a.node.clone().unwrap_or_default(),
        rev: 1,
        locks: Default::default(),
        source: None,
        naming: String::new(),
        pack: String::new(),
        types: None,
        profile_item: false,
    }
}

fn as_assembly(p: &Preset) -> Option<roles::Assembly> {
    let rule = p.values.get("rule")?.get("assembly")?;
    let defs = p.values.get("roles")?.as_object()?;
    let mut rows: Vec<_> = defs.iter().collect();
    rows.sort_by_key(|(_, r)| r["order"].as_u64().unwrap_or(u64::MAX));
    let roles = rows
        .into_iter()
        .map(|(key, r)| {
            let mut out = r["files_as"].clone();
            out["key"] = json!(key);
            out["label"] = r["name"].clone();
            if let Some(takes) = r["takes"].as_str() {
                out["takes"] = json!(takes);
            }
            Some(out)
        })
        .collect::<Option<Vec<_>>>()?;
    serde_json::from_value(
        json!({"key":rule["key"],"label":p.name,"tags":rule["tags"],"classes":rule["classes"],
        "class":p.record.get("class"),"node":if p.node.is_empty(){None}else{Some(&p.node)},
        "rule":{"tolerance":rule["tolerance"].as_f64().unwrap_or(5.),"tolerance_mm":rule["tolerance_mm"].as_f64().unwrap_or(5.),"roles":roles}}),
    )
    .ok()
}

pub(crate) fn migrate_registry(scene: &Obj<'_>) -> PyResult<()> {
    let py = scene.py();
    let data = scene.getattr("plugin_data")?;
    let reg = data.call_method1("get", ("bim_registry", PyDict::new(py)))?;
    let reg = reg.cast::<PyDict>()?.copy()?;
    let section = reg.call_method1("get", ("structure", PyDict::new(py)))?;
    let section = section.cast::<PyDict>()?.copy()?;
    let components = reg.get_item("components")?;
    let assemblies = section.get_item("assemblies")?;
    let model = current(py, root(scene)?);
    let restored: Vec<_> = model
        .as_ref()
        .into_iter()
        .flat_map(|t| t.presets.values())
        .filter_map(as_assembly)
        .collect();
    let member_rule = section.get_item("roles")?.filter(|r| !r.is_none()).and_then(|r| super::json::<roles::Rule>(&r).ok());
    if let Some(rule) = &member_rule {
        section.set_item("roles", to_py(py, rule)?)?;
        reg.set_item("structure", &section)?;
    }
    if member_rule.is_none() && components.is_none() && assemblies.is_none() && restored.is_empty() {
        return Ok(());
    }
    if let Some(raw) = components {
        let rows: BTreeMap<String, Preset> = super::json(&raw)?;
        for (_, mut p) in rows {
            presets::migrate_when(&mut p);
                    presets::migrate_symbols(&mut p);
            if component::template(scene, &p.uid)?.is_none_or(|old| old.rev < p.rev) {
                store(scene, p)?;
            }
        }
        reg.del_item("components")?;
    }
    if let Some(raw) = assemblies {
        for assembly in super::json::<Vec<roles::Assembly>>(&raw)? {
            let p = from_assembly(&assembly);
            if !model
                .as_ref()
                .is_some_and(|t| t.presets.contains_key(&p.uid))
            {
                store(scene, p)?;
            }
        }
    } else if !restored.is_empty() {
        section.set_item("assemblies", to_py(py, &restored)?)?;
        reg.set_item("structure", section)?;
    }
    let data = data.call_method0("copy")?;
    data.set_item("bim_registry", reg)?;
    scene.setattr("plugin_data", data)
}

/// Migrate legacy registry rows on detached save payloads too. Extension
/// clients can still provide their registry before their first model save.
pub(super) fn save_registry(
    out: &Bound<'_, PyDict>,
    rows: &mut BTreeMap<String, Value>,
) -> PyResult<()> {
    let Some(data) = out.get_item("plugin_data")? else {
        return Ok(());
    };
    let Ok(reg) = data.get_item("bim_registry") else {
        return Ok(());
    };
    let components = reg.get_item("components").ok();
    let structure = reg.get_item("structure").ok();
    let assemblies = structure
        .as_ref()
        .and_then(|s| s.get_item("assemblies").ok());
    let member_rule = structure.as_ref().and_then(|s| s.get_item("roles").ok())
        .and_then(|r| super::json::<roles::Rule>(&r).ok());
    if components.is_none() && assemblies.is_none() && member_rule.is_none() {
        return Ok(());
    }
    let reg = reg.call_method0("copy")?;
    if let Some(raw) = components {
        for (_, mut p) in super::json::<BTreeMap<String, Preset>>(&raw)? {
            presets::migrate_when(&mut p);
                    presets::migrate_symbols(&mut p);
            rows.entry(p.uid.clone()).or_insert_with(|| persisted(&p));
        }
        reg.del_item("components")?;
    }
    if let Some(section) = structure {
        let section = section.call_method0("copy")?;
        if let Some(rule) = member_rule {
            section.set_item("roles", to_py(out.py(), &rule)?)?;
        }
        if let Some(raw) = assemblies {
            for a in super::json::<Vec<roles::Assembly>>(&raw)? {
                let p = from_assembly(&a);
                rows.entry(p.uid.clone()).or_insert_with(|| persisted(&p));
            }
            section.del_item("assemblies")?;
        }
        reg.set_item("structure", section)?;
    }
    let data = data.call_method0("copy")?;
    data.set_item("bim_registry", reg)?;
    out.set_item("plugin_data", data)
}

pub(super) fn persisted(p: &Preset) -> Value {
    let mut row = json!(p);
    if let Some(rule) = p.values.get("roles").filter(|v| v["roles"].is_array())
        .and_then(|r| serde_json::from_value::<roles::Rule>(r.clone()).ok()) {
        row["values"]["roles"] = json!(rule);
    }
    if matches!(p.primitive.as_str(), "component" | "junction") {
        row["primitive"] = json!("template");
    }
    row
}

/// A borrowed view; filter and scope are derived from the same preset the evaluator reads.
pub(super) struct Template<'a>(pub &'a Preset);

impl Template<'_> {
    pub fn use_kind(&self) -> &'static str {
        let p = self.0;
        let roles = p.values.get("roles").and_then(Value::as_object);
        if p.values
            .get("rule")
            .is_some_and(|r| r.get("assembly").is_some())
            || roles.is_some_and(|rs| rs.values().any(|r| r["relation"] == "part_of"))
        {
            return "assembly";
        }
        if roles.is_some_and(|rs| rs.values().any(|r| r["count"] == "many")) {
            return "interaction";
        }
        if p.primitive == "junction"
            || p.values.contains_key("meeting")
            || roles.is_some_and(|rs| {
                rs.iter()
                    .any(|(k, r)| r["required"].as_bool().unwrap_or(k != "host"))
            })
        {
            return "applied";
        }
        "placed"
    }
    pub fn inspect(&self) -> Value {
        let p = self.0;
        let columns = component::columns(p);
        let mut params = component::params(p);
        for d in &mut params {
            let scope = if component::formula(d) {
                "formula"
            } else if columns.contains_key(d["key"].as_str().unwrap_or("")) {
                "type"
            } else {
                "copy"
            };
            d["scope"] = json!(scope);
        }
        let mut roles: Vec<_> = p
            .values
            .get("roles")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(key, r)| {
                let mut r = r.clone();
                if let Some(obj) = r.as_object_mut() {
                    obj.insert("key".into(), json!(key));
                }
                r
            })
            .collect();
        roles.sort_by_key(|r| {
            (
                r["order"].as_i64().unwrap_or(match r["key"].as_str() {
                    Some("main") => 0,
                    Some("joining") => 1,
                    _ => 2,
                }),
                r["key"].as_str().unwrap_or("").to_string(),
            )
        });
        json!({"template":persisted(p),"use":self.use_kind(),"params":params,"roles":roles})
    }
}

pub(super) fn classify(p: &mut Preset) {
    if p.primitive == "template" {
        p.primitive = match Template(p).use_kind() {
            "assembly" => "template",
            "placed" => "component",
            _ => "junction",
        }
        .into();
    }
}

#[derive(Debug, Default)]
pub(super) struct Fields {
    pub expressions: BTreeMap<String, Arc<expr::Expr>>,
    pub conditions: BTreeMap<String, expr::Condition>,
}

impl Fields {
    fn number(&mut self, field: &Value) -> Result<(), String> {
        if let Some(text) = field.as_str() {
            if !self.expressions.contains_key(text) {
                self.expressions.insert(text.into(), expr::parse(field)?);
            }
        } else if let Some(fields) = field.as_array() {
            for field in fields {
                self.number(field)?;
            }
        }
        Ok(())
    }

    fn condition(&mut self, value: &Value) -> Result<(), String> {
        if let Some(text) = value.as_str().filter(|s| !s.trim().is_empty()) {
            if !self.conditions.contains_key(text) {
                self.conditions.insert(
                    text.into(),
                    expr::Condition::parse(text).map_err(|e| e.expected)?,
                );
            }
        }
        Ok(())
    }
}

pub(super) struct Compiled {
    params: Vec<Value>,
    fields: Arc<Fields>,
    columns: BTreeMap<String, String>,
    table: Option<built_types::Table>,
    checks: Vec<(String, String, expr::Condition)>,
    pub geometry: String,
}

impl Compiled {
    pub fn new(p: &Preset) -> Result<Self, String> {
        let mut checks = Vec::new();
        for check in p
            .values
            .get("checks")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let name = check["name"]
                .as_str()
                .or(check["key"].as_str())
                .ok_or("Expected a check name")?;
            let test = check["test"].as_str().ok_or("Expected a check condition")?;
            let condition = expr::Condition::parse(test)
                .map_err(|e| format!("{name}: {} at {}", e.expected, e.at))?;
            checks.push((name.into(), test.into(), condition));
        }
        let params = component::params(p);
        let mut fields = Fields::default();
        for d in &params {
            if component::numeric(component::kind_of(d)) {
                fields.number(&d["expr"])?;
            }
        }
        for part in p
            .values
            .get("contents")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            fields.condition(&part["when"])?;
            for value in [
                &part["box"]["size"],
                &part["box"]["at"],
                &part["repeat"]["count"],
                &part["repeat"]["step"],
            ]
            .into_iter()
            .chain(
                part["fields"]
                    .as_object()
                    .into_iter()
                    .flat_map(|f| f.values()),
            ) {
                fields.number(value)?;
            }
            if super::plan_symbols::is_symbol(part) {
                for value in super::plan_symbols::formulas(part) {
                    fields.number(value)?;
                }
                for when in super::plan_symbols::conditions(part) {
                    fields.condition(when)?;
                }
            }
        }
        for role in p
            .values
            .get("roles")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|r| r.values())
        {
            fields.condition(&role["takes"])?;
        }
        Ok(Self {
            params,
            fields: Arc::new(fields),
            columns: component::columns(p),
            table: p.table(),
            checks,
            geometry: geometry_hash(p),
        })
    }

    pub fn resolve(
        &self,
        p: &Preset,
        id: Option<&str>,
        values: &Map<String, Value>,
    ) -> Result<component::Resolved, String> {
        self.resolve_at(p, id, values, &expr::Values::new())
    }

    pub fn resolve_at(
        &self,
        p: &Preset,
        id: Option<&str>,
        values: &Map<String, Value>,
        dims: &expr::Values,
    ) -> Result<component::Resolved, String> {
        let mut r = component::resolve_with(
            p,
            id,
            values,
            &self.params,
            &self.columns,
            self.table.as_ref(),
            dims,
            &self.fields.expressions,
        )?;
        r.program = Some(self.fields.clone());
        Ok(r)
    }

    pub fn checks(&self, r: &component::Resolved) -> Result<(), String> {
        let facts = expr::MapFacts(&r.numbers, &r.texts);
        let mut failed = Vec::new();
        for (name, test, condition) in &self.checks {
            if let expr::Verdict::Fail { term, said } = condition.eval(&facts) {
                failed.push(format!("{name}: {} ({said})", &test[term]));
            }
        }
        if !failed.is_empty() {
            return Err(failed.join("\n"));
        }
        Ok(())
    }
    pub fn evaluate(
        &self,
        p: &Preset,
        id: Option<&str>,
        values: &Map<String, Value>,
    ) -> Result<component::Resolved, String> {
        self.evaluate_at(p, id, values, &expr::Values::new())
    }

    pub fn evaluate_at(
        &self,
        p: &Preset,
        id: Option<&str>,
        values: &Map<String, Value>,
        dims: &expr::Values,
    ) -> Result<component::Resolved, String> {
        let r = self.resolve_at(p, id, values, dims)?;
        self.checks(&r)?;
        if !r.limited.is_empty() {
            let reasons = r
                .limited
                .iter()
                .map(|key| {
                    let param = self.params.iter().find(|p| p["key"] == key.as_str());
                    let limit =
                        param.and_then(|p| p["limits"].get("range").or_else(|| p.get("choices")));
                    match limit {
                        Some(limit) => format!("{key} outside {limit}"),
                        None => format!("{key} outside its limits"),
                    }
                })
                .collect::<Vec<_>>();
            return Err(reasons.join(", "));
        }
        component::checked_parts(p, &r, true)?;
        component::recipe_parts(p, &r)?;
        super::plan_symbols::check(p, &r)?;
        component::stretches(
            p.values
                .get("stretch")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default(),
            &r,
        )?;
        Ok(r)
    }
}

pub(super) fn geometry_hash(p: &Preset) -> String {
    let mut params = component::params(p);
    for param in &mut params {
        if let Some(obj) = param.as_object_mut() {
            for k in ["name", "group", "prompt", "hidden"] {
                obj.remove(k);
            }
        }
    }
    // A plan symbol is 2D ink only: editing it rebuilds no 3D definition.
    let contents = p.values.get("contents").and_then(Value::as_array).map(|c| {
        Value::Array(c.iter().filter(|part| !super::plan_symbols::is_symbol(part)).cloned().collect())
    });
    let mut fields = ["contents", "stretch", "master", "zones"].map(|k| p.values.get(k));
    fields[0] = contents.as_ref();
    eid::derived_uid(&json!([p.uid, params, fields]).to_string())
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    session::register(m)
}

/// A table snapshot owns its cache. A divergent edit after Undo can have
/// the same revision as the discarded edit but a different preset map.
#[derive(Default)]
pub(super) struct TemplateCache {
    entries: std::sync::Mutex<HashMap<String, CachedTemplate>>,
}

struct CachedTemplate {
    store: std::sync::Weak<BTreeMap<String, Preset>>,
    row: Preset,
    compiled: Arc<Compiled>,
}

impl TemplateCache {
    pub(super) fn get(
        &self,
        rows: &Arc<BTreeMap<String, Preset>>,
        uid: &str,
    ) -> Result<Arc<Compiled>, String> {
        let mut entries = self.entries.lock().map_err(|_| "Template cache poisoned")?;
        let row = rows.get(uid).ok_or("Unknown template")?;
        if let Some(entry) = entries.get_mut(uid) {
            if entry.store.ptr_eq(&Arc::downgrade(rows)) || &entry.row == row {
                entry.store = Arc::downgrade(rows);
                return Ok(entry.compiled.clone());
            }
        }
        let c = Arc::new(Compiled::new(row)?);
        entries.insert(
            uid.into(),
            CachedTemplate {
                store: Arc::downgrade(rows),
                row: row.clone(),
                compiled: c.clone(),
            },
        );
        Ok(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compiled_revision_is_shared_and_undo_branch_safe() {
        let mut p:Preset=serde_json::from_value(json!({"uid":"0000000000000001","name":"Panel","pack":"","primitive":"component","record":{},"locks":{},"rev":1,
            "values":{"params":[{"key":"W","expr":100},{"key":"H","expr":"W * 2"}]}})).unwrap();
        let cache = TemplateCache::default();
        let rows = Arc::new(BTreeMap::from([(p.uid.clone(), p.clone())]));
        let first = cache.get(&rows, &p.uid).unwrap();
        assert_eq!(
            first.resolve(&p, None, &Map::new()).unwrap().numbers["H"],
            200.
        );
        assert!(Arc::ptr_eq(&first, &cache.get(&rows, &p.uid).unwrap()));
        let mut unrelated = (*rows).clone();
        let mut another = p.clone();
        another.uid = "0000000000000002".into();
        unrelated.insert(another.uid.clone(), another);
        assert!(Arc::ptr_eq(
            &first,
            &cache.get(&Arc::new(unrelated), &p.uid).unwrap()
        ));
        p.values.get_mut("params").unwrap()[0]["expr"] = json!(150);
        let branch = Arc::new(BTreeMap::from([(p.uid.clone(), p.clone())]));
        let second = cache.get(&branch, &p.uid).unwrap();
        assert!(!Arc::ptr_eq(&first, &second));
        assert_eq!(
            second.resolve(&p, None, &Map::new()).unwrap().numbers["H"],
            300.
        );
    }
}
