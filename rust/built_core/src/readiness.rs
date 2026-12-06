// SPDX-License-Identifier: GPL-3.0-or-later
//! Join the retained record/IDS/solid check results to the selected delivery.
//! Count distinct placements rather than checks so two defects never double-count a wall.
//! The report annotates the Project tree's rows (their Readiness cell) and
//! feeds the Fix checklist; it never adds, removes or reorders a row.
use pyo3::prelude::*;
use pyo3::types::PyDict;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

type Failures = BTreeMap<String, (String, Vec<Value>)>;

/// Whether a package's outputs print sheets (its PDF set or drawings).
fn package_outputs_print(outputs: &[Value]) -> bool {
    outputs.iter().any(|o| matches!(o["format"].as_str(), Some("pdf" | "dxf")))
}

/// Count the placements needing filing or record fixes once per owning detail.
#[pyfunction]
pub(crate) fn filing_problem_count(scene: &Bound<'_, PyAny>, unfiled: &Bound<'_, PyAny>, fixes: &Bound<'_, PyAny>) -> PyResult<usize> {
    let parts = crate::live::detail_parts(scene)?;
    let mut owners = HashSet::new();
    for group in unfiled.try_iter()?.chain(fixes.try_iter()?) {
        let group = group?;
        let key = group.as_ptr() as usize;
        owners.insert(parts.get(&key).map_or(key, |owner| owner.as_ptr() as usize));
    }
    Ok(owners.len())
}

#[pyfunction]
pub(crate) fn export_readiness(
    scene: &Bound<'_, PyAny>,
    tree: &Bound<'_, PyAny>,
    records: &Bound<'_, PyDict>,
    preferred: &str,
    rules: &Bound<'_, PyAny>,
) -> PyResult<String> {
    let deliveries: Vec<(String, String)> = records
        .iter()
        .map(|(k, v)| Ok((k.extract()?, v.get_item("name")?.extract()?)))
        .collect::<PyResult<_>>()?;
    let active = if records.contains(preferred)? {
        preferred
    } else {
        deliveries.first().map_or("", |r| r.0.as_str())
    };
    let delivery = records.get_item(active)?;
    let scope: String = delivery
        .as_ref()
        .and_then(|v| v.get_item("scope").ok()?.extract().ok())
        .unwrap_or_else(|| "whole".into());
    let mut format: Option<String> = delivery
        .as_ref()
        .and_then(|r| r.get_item("format").ok()?.extract().ok());
    let package = format.as_deref() == Some("package");
    let mut package_outputs = Vec::<Value>::new();
    let mut package_outputs_seen = Vec::<Value>::new();
    if package {
        let raw = delivery.as_ref().unwrap().get_item("outputs")?;
        let encoded: String = scene
            .py()
            .import("json")?
            .call_method1("dumps", (raw,))?
            .extract()?;
        package_outputs = serde_json::from_str(&encoded).unwrap_or_default();
        package_outputs_seen = package_outputs.clone();
        if package_outputs.iter().any(|v| v["format"] == "ifc") {
            format = Some("ifc".into());
        }
    }
    let by_node = tree.getattr("nodes")?;
    let membership = tree.getattr("member")?;
    let mut eligible = HashMap::new();
    let mut notes = Vec::<String>::new();
    let mut candidates = Vec::new();
    match scope.as_str() {
        "node" => {
            let key = delivery.as_ref().unwrap().get_item("node")?;
            if by_node.contains(&key)? {
                candidates = tree.call_method1("members", (key,))?.extract()?;
            } else {
                notes.push("Delivery node is missing".into());
            }
        }
        "selection" => {
            for obj in scene.getattr("selection")?.try_iter()? {
                let obj = obj?;
                if obj.hasattr("children")? {
                    candidates.push(obj);
                } else {
                    notes.push("Loose geometry has no placement record".into());
                }
            }
        }
        "visible" | "whole" => {
            for branch in ["direct", "links"] {
                for items in tree.getattr(branch)?.call_method0("values")?.try_iter()? {
                    candidates.extend(items?.extract::<Vec<Bound<'_, PyAny>>>()?);
                }
            }
            candidates.extend(
                tree.getattr("unfiled")?
                    .extract::<Vec<Bound<'_, PyAny>>>()?,
            );
        }
        _ => notes.push(format!("Placement checks do not cover {scope}")),
    }
    let config = if format.as_deref() == Some("ifc") {
        let profiles = scene
            .py()
            .import("core.bim_registry")?
            .call_method1("get", (scene,))?
            .call_method1("get", ("export_profiles", PyDict::new(scene.py())))?;
        let mut profile = delivery
            .as_ref()
            .and_then(|d| d.get_item("options").ok())
            .and_then(|options| options.call_method1("get", ("profile",)).ok())
            .and_then(|key| key.extract::<String>().ok())
            .unwrap_or_default();
        if let Some(output) = package_outputs.iter().find(|v| v["format"] == "ifc") {
            profile = output["options"]["profile"]
                .as_str()
                .unwrap_or("")
                .to_owned();
        }
        if !profile.is_empty() && !profiles.contains(&profile)? {
            notes.push(format!("Missing export profile: {profile}"));
        }
        profiles.call_method1("get", (profile, PyDict::new(scene.py())))?
    } else {
        PyDict::new(scene.py()).into_any()
    };
    let predicate = config.call_method1("get", ("filter",))?;
    let allowed = if !predicate.is_none() {
        let facets = scene.py().import("built_core.facets")?;
        let index = facets.call_method1("build", (scene,))?;
        let groups = index.getattr("groups")?;
        let mut ids = HashSet::new();
        for key in facets
            .call_method1("evaluate", (&index, predicate))?
            .try_iter()?
        {
            ids.insert(groups.get_item(key?)?.as_ptr() as usize);
        }
        Some(ids)
    } else {
        None
    };
    let include_links = format.as_deref() != Some("ifc")
        || config
            .call_method1("get", ("include_links", false))?
            .is_truthy()?;
    let parts = crate::live::detail_parts(scene)?;
    for g in candidates {
        let g = parts.get(&(g.as_ptr() as usize)).cloned().unwrap_or(g);
        let id = g.as_ptr() as usize;
        if allowed.as_ref().is_some_and(|ids| !ids.contains(&id)) {
            continue;
        }
        if !include_links
            && membership
                .call_method1("get", (id,))?
                .extract::<Option<String>>()?
                .is_some_and(|k| k.starts_with("link:"))
        {
            continue;
        }
        if scope != "visible" || scene.call_method1("entity_visible", (&g,))?.is_truthy()? {
            eligible.insert(g.as_ptr() as usize, g);
        }
    }
    // The rows a placement counts under: its node and the nodes above it,
    // or its tag (and the "Not filed" row) when it is not filed.
    let rows_of = |group: &Bound<'_, PyAny>| -> PyResult<Vec<String>> {
        let node: Option<String> = membership
            .call_method1("get", (group.as_ptr() as usize,))?
            .extract()?;
        let mut rows = vec!["*".to_owned()];
        let mut k = node;
        if k.is_none() {
            let tag = group
                .getattr("layer")?
                .extract::<Option<String>>()?
                .unwrap_or_else(|| "Layer 0".into());
            rows.push(format!("preview-tag:{tag}"));
            rows.push("n:".into());
        }
        while let Some(key) = k {
            rows.push(format!("n:{key}"));
            k = by_node.get_item(key)?.get_item("parent")?.extract()?;
        }
        Ok(rows)
    };
    let mut in_scope = HashMap::<String, usize>::new();
    for group in eligible.values() {
        for key in rows_of(group)? {
            *in_scope.entry(key).or_default() += 1;
        }
    }
    let mut checks = BTreeMap::<String, Failures>::new();
    let mut blockers = HashMap::<String, HashSet<usize>>::new();
    let mut items = BTreeMap::<String, usize>::new();
    for rule in rules.try_iter()? {
        let r = rule?;
        let severity: String = r.get_item(0)?.extract()?;
        let code: String = r.get_item(1)?.extract()?;
        let label: String = r.get_item(2)?.extract()?;
        if !matches!(format.as_deref(), None | Some("ifc"))
            && !matches!(code.as_str(), "links" | "solid" | "solidcut")
            && !code.starts_with("template:")
        {
            continue;
        }
        if severity == "Info" {
            if code == "solidcut" || code == "noids" {
                notes.push(label);
            }
            continue;
        }
        let mut affected: Vec<Bound<'_, PyAny>> = r.get_item(3)?.extract()?;
        if code == "solid" && !affected.is_empty() {
            // Geometry checks run once per definition; each scoped instance
            // of that definition counts separately towards delivery readiness.
            let mut meshes = HashSet::new();
            for item in &affected {
                if !item.is_none() {
                    meshes.insert(item.getattr("mesh")?.as_ptr());
                }
            }
            for item in eligible.values() {
                if meshes.contains(&item.getattr("mesh")?.as_ptr()) {
                    affected.push(item.clone());
                }
            }
        }
        let mut seen = HashSet::new();
        for obj in affected {
            if !seen.insert(obj.as_ptr()) {
                continue;
            }
            if obj.is_none() {
                if scope == "whole" || scope == "visible" {
                    checks.entry("*".into()).or_default().insert(
                        "active-solid".into(),
                        (
                            label.clone(),
                            vec![json!({"name":"Loose geometry","path":null,"fix":""})],
                        ),
                    );
                }
                continue;
            }
            let path: Vec<String> = scene.call_method1("occurrence_path", (&obj,))?.extract()?;
            // A nested mesh can invalidate its filed assembly. Count the
            // scoped placement once, but reveal the exact faulty part.
            let mut owner = obj.clone();
            if !eligible.contains_key(&(owner.as_ptr() as usize)) {
                if code != "solid" {
                    continue;
                }
                let mut found = false;
                for end in (1..path.len()).rev() {
                    owner = scene.call_method1("resolve_occurrence", (path[..end].to_vec(),))?;
                    if eligible.contains_key(&(owner.as_ptr() as usize)) {
                        found = true;
                        break;
                    }
                }
                if !found {
                    continue;
                }
            }
            let id = owner.as_ptr() as usize;
            let name: String = obj
                .getattr("name")?
                .extract::<Option<String>>()?
                .unwrap_or_else(|| "Group".into());
            let parents = rows_of(&owner)?;
            // The placement's own row, by the tree's row id.
            let row_id: String = tree.call_method1("row_id", (&owner,))?.extract()?;
            *items.entry(row_id.clone()).or_default() += 1;
            let mut fix = String::new();
            if code == "status" && !obj.getattr("locked")?.is_truthy()? {
                let rec = obj.getattr("ifc")?;
                if let Some(class) = rec
                    .call_method1("get", ("class",))?
                    .extract::<Option<String>>()?
                {
                    fix = format!("Pset_{}Common", class.trim_start_matches("Ifc"));
                }
            }
            let rule_key = format!("{code}/{fix}");
            let element = json!({"name":name,"path":path,"row":row_id,"fix":fix,"visible":!obj.getattr("hidden")?.is_truthy()?});
            for key in parents {
                blockers.entry(key.clone()).or_default().insert(id);
                checks
                    .entry(key)
                    .or_default()
                    .entry(rule_key.clone())
                    .or_insert_with(|| (label.clone(), Vec::new()))
                    .1
                    .push(element.clone());
            }
        }
    }
    // Sheets: hand annotations whose model point is gone (the Handover
    // check "No lost annotation", docs/documentation.md §1.6), for a
    // delivery that prints sheets.
    let prints_sheets = if package {
        package_outputs_print(&package_outputs_seen)
    } else {
        match format.as_deref() {
            None => delivery.is_none(),
            Some(f) => matches!(f, "pdf" | "dxf" | "sheets"),
        }
    };
    if prints_sheets {
        let lost = crate::sheets::sets::anchor::sheet_lost_annotations(scene)?;
        let mut rows = Vec::new();
        for l in lost.try_iter()? {
            let l = l?;
            let number: String = l.get_item("number")?.extract()?;
            let title: String = l.get_item("title")?.extract()?;
            let kind: String = l.get_item("kind")?.extract()?;
            let sheet = if number.is_empty() { title } else { number };
            rows.push(json!({"name": format!("{sheet} · {kind}"), "path": null, "fix": "",
                "sheet": l.get_item("sheet")?.extract::<String>()?, "item": l.get_item("item")?.extract::<i64>()?}));
        }
        if !rows.is_empty() {
            let label = built_types::problems::heading("annotation_lost");
            checks.entry("*".into()).or_default().insert("annotation_lost/".into(), (label, rows));
        }
    }
    notes.sort();
    notes.dedup();
    let blocked = blockers.get("*").map_or(0, HashSet::len);
    let total = eligible.len();
    // Per row: placements to fix and placements in the delivery's scope.
    let rows: BTreeMap<&String, [usize; 2]> = in_scope
        .iter()
        .map(|(key, count)| (key, [blockers.get(key).map_or(0, HashSet::len), *count]))
        .collect();
    let mut outputs = Vec::new();
    let runs = if let Some(record) = delivery.as_ref() {
        if package {
            for output in package_outputs {
                let filename = crate::delivery_form::PACKAGE_OUTPUTS
                    .iter()
                    .find(|v| v.0 == output["format"])
                    .map_or("", |v| v.2);
                outputs.push(json!({"format":output["format"],"scope":output["scope"],"destination":filename}));
            }
        } else {outputs.push(json!({
            "format": format.as_deref().unwrap_or(""),
            "destination": record.call_method1("get", ("destination", ""))?.str()?.to_str()?,
        }));}
        let raw = record.call_method1("get", ("runs", pyo3::types::PyList::empty(scene.py())))?;
        let encoded: String = scene.py().import("json")?.call_method1("dumps", (raw,))?.extract()?;
        let mut runs: Vec<Value> = serde_json::from_str(&encoded).unwrap_or_default();
        if runs.is_empty() {
            if let Some(time) = record.call_method1("get", ("last_run",))?.extract::<Option<String>>()? {
                runs.push(json!({"result":"Delivered","time":time}));
            }
        }
        Value::Array(runs)
    } else { Value::Null };
    let report = json!({"choices":deliveries,"active":active,"scope":scope,"ready":total-blocked,"total":total,
        "package":package,"outputs":outputs,"runs":runs,"rows":rows,"items":items,"checks":checks,"notes":notes});
    Ok(report.to_string())
}
