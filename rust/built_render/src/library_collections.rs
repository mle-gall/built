// SPDX-License-Identifier: GPL-3.0-or-later
//! Collection manifests reference immutable snapshots. Publishing a manifest is
//! the last step, so browsing and placement can continue during an import.
use pyo3::{
    exceptions::{PyRuntimeError, PyValueError},
    prelude::*,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
};

#[derive(Clone, Default)]
pub(crate) struct ImportStatus {
    pub active: bool,
    pub detail: String,
    pub imported: Option<usize>,
}

static JOB: Mutex<ImportStatus> = Mutex::new(ImportStatus { active: false, detail: String::new(), imported: None });
pub(crate) static REVISION: AtomicU64 = AtomicU64::new(0);

fn progress(state: ImportStatus) {
    *JOB.lock().unwrap() = state;
    REVISION.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn snapshot() -> ImportStatus { JOB.lock().unwrap().clone() }
pub(crate) fn active() -> bool { JOB.lock().unwrap().active }
pub(crate) fn status() -> String { JOB.lock().unwrap().detail.clone() }

fn root() -> PyResult<PathBuf> {
    let profile = std::env::var_os("BUILT_SETTINGS_DIR").map(PathBuf::from);
    Ok(crate::platform_paths::local_data_directory(profile)
        .ok_or_else(|| PyRuntimeError::new_err("Library directory unavailable"))?
        .join("Built")
        .join("collections"))
}

pub(crate) fn manifests() -> PyResult<Vec<Value>> {
    let mut result = Vec::new();
    let dir = root()?;
    if !dir.exists() {
        return Ok(result);
    }
    for entry in fs::read_dir(dir)? {
        let path = entry?.path().join("collection.json");
        if path.is_file() {
            result.push(
                serde_json::from_slice(&fs::read(path)?)
                    .map_err(|e| PyValueError::new_err(e.to_string()))?,
            );
        }
    }
    result.sort_by_key(|v: &Value| v["name"].as_str().unwrap_or("").to_lowercase());
    Ok(result)
}

fn digest(py: Python<'_>, text: &str) -> PyResult<String> {
    py.import("hashlib")?
        .call_method1("sha256", (pyo3::types::PyBytes::new(py, text.as_bytes()),))?
        .call_method0("hexdigest")?
        .extract()
}

fn collect(dir: &Path, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            collect(&path, files)?;
        } else if kind.is_file()
            && path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("rfa"))
        {
            files.push(path);
        }
    }
    Ok(())
}

// Catalog rows describe parameters. A new row without saved type geometry uses
// the reader's dimension-based placeholder instead of another type's mesh.
fn merge_catalog(py: Python<'_>, path: &Path, data: &mut Value) -> PyResult<()> {
    let path = path.with_extension("txt");
    if !path.is_file() {
        return Ok(());
    }
    let bytes = fs::read(path)?;
    let encoding = if bytes.starts_with(&[255, 254]) || bytes.starts_with(&[254, 255]) {
        "utf-16"
    } else {
        "utf-8-sig"
    };
    let text: String = pyo3::types::PyBytes::new(py, &bytes)
        .call_method1("decode", (encoding,))?
        .extract()?;
    let delimiter = text
        .chars()
        .next()
        .filter(|c| matches!(c, ',' | ';' | '\t'))
        .ok_or_else(|| PyValueError::new_err("Unknown type catalog delimiter"))?;
    let kw = pyo3::types::PyDict::new(py);
    kw.set_item("delimiter", delimiter.to_string())?;
    let input = py.import("io")?.call_method1("StringIO", (text,))?;
    let table = py
        .import("csv")?
        .getattr("reader")?
        .call((input,), Some(&kw))?;
    let mut rows = table.try_iter()?;
    let header: Vec<String> = rows
        .next()
        .transpose()?
        .ok_or_else(|| PyValueError::new_err("Empty type catalog"))?
        .extract()?;
    let types = data["types"]
        .as_array_mut()
        .ok_or_else(|| PyValueError::new_err("Invalid family types"))?;
    for row in rows {
        let row: Vec<String> = row?.extract()?;
        if row.is_empty() {
            continue;
        }
        if row.len() != header.len() || row[0].trim().is_empty() {
            return Err(PyValueError::new_err("Incomplete catalog row"));
        }
        let name = row[0].trim();
        let index = types
            .iter()
            .position(|t| t["name"] == name)
            .unwrap_or_else(|| {
                types.push(
                    json!({"name":name,"geometry_source":"none","components":[],"parameters":[]}),
                );
                types.len() - 1
            });
        let params = types[index]["parameters"]
            .as_array_mut()
            .ok_or_else(|| PyValueError::new_err("Invalid type parameters"))?;
        for (key, value) in header.iter().zip(row.iter()).skip(1) {
            let mut parts = key.split("##");
            let param = parts.next().unwrap_or("").trim();
            let kind = parts.next().unwrap_or("Text");
            let units = match parts.next().unwrap_or("").to_ascii_lowercase().as_str() {
                "millimeters" => "mm".into(),
                "centimeters" => "cm".into(),
                "meters" => "m".into(),
                "inches" => "in".into(),
                "feet" => "ft".into(),
                other => other.to_owned(),
            };
            let (kind, units, value) = if kind.eq_ignore_ascii_case("length") {
                let to_mm = match units.as_str() {
                    "mm" => 1.,
                    "cm" => 10.,
                    "m" => 1000.,
                    "ft" => 304.8,
                    "in" => 25.4,
                    _ => {
                        return Err(PyValueError::new_err(format!(
                            "Unsupported length units for {param}"
                        )))
                    }
                };
                let n: f64 = value
                    .parse()
                    .map_err(|_| PyValueError::new_err(format!("Invalid length for {param}")))?;
                if !n.is_finite() {
                    return Err(PyValueError::new_err("Non-finite catalog length"));
                }
                ("Length", "mm".to_owned(), (n * to_mm).to_string())
            } else {
                (kind, units, value.to_owned())
            };
            params.retain(|p| p["name"] != param);
            params.push(json!({"name":param,"kind":kind,"units":units,"value":value}));
        }
    }
    Ok(())
}

fn import_file(
    py: Python<'_>,
    path: &Path,
    dir: &Path,
    source: &str,
    relative: &str,
    mappings: &Value,
) -> PyResult<(Vec<Value>, Vec<String>)> {
    let raw: String = py
        .import("built_rfa")?
        .call_method1("read_family", (path.to_string_lossy().as_ref(),))?
        .extract()?;
    let mut data: Value =
        serde_json::from_str(&raw).map_err(|e| PyValueError::new_err(e.to_string()))?;
    let catalog_warning = if path.with_extension("txt").is_file() {
        let mut catalog_data = data.clone();
        match merge_catalog(py, path, &mut catalog_data) {
            Ok(()) => {
                data = catalog_data;
                None
            }
            Err(e) => Some(format!("Catalog: {e}")),
        }
    } else {
        None
    };
    let raw = data.to_string();
    let types = data["types"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| PyValueError::new_err("No family types"))?;
    let file = dir.join(format!("{}.json", digest(py, relative)?));
    fs::write(&file, &raw)?;
    let payload = py.import("json")?.call_method1("loads", (raw,))?;
    // Draw type geometry for each row, even if the family has a shared cover image.
    payload.set_item("preview_png_base64", py.None())?;
    let defs = py
        .import("built_core")?
        .call_method1("rfa_library_definitions", (&payload,))?;
    let mut rows = Vec::new();
    let mut warnings: Vec<String> =
        serde_json::from_value(data["warnings"].clone()).unwrap_or_default();
    warnings.extend(catalog_warning);
    let family = data["family"]["name"].as_str().unwrap_or("");
    let category = data["family"]["category"].as_str().unwrap_or("");
    for (index, ty) in types.iter().enumerate() {
        let name = ty["name"].as_str().unwrap_or("");
        let image = file.with_extension(format!("{index}.png"));
        let raster = py
            .import("built_render")?
            .call_method1("component_raster", (defs.get_item(index)?, 192))?;
        if !raster.call_method1("save", (&image,))?.is_truthy()? {
            return Err(PyRuntimeError::new_err("Cannot save preview"));
        }
        let export_as = ty["parameters"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| matches!(p["name"].as_str(), Some("IfcExportAs" | "Export to IFC As")))
            .and_then(|p| p["value"].as_str());
        let (class, role) = mapped(mappings, export_as, category);
        let mut defaults = vec![
            json!(["Family", family, ""]),
            json!(["Category", category, ""]),
            json!(["Host", host_label(role.as_ref()), ""]),
        ];
        if let Some(role) = &role {
            defaults.push(json!(["Along face from base", format!("{} mm", role["sill"].as_f64().unwrap_or(0.)), ""]));
        }
        for p in ty["parameters"].as_array().into_iter().flatten() {
            defaults.push(json!([
                p["name"].as_str().unwrap_or(""),
                format!(
                    "{} {}",
                    p["value"].as_str().unwrap_or(""),
                    p["units"].as_str().unwrap_or("")
                )
                .trim(),
                ""
            ]));
        }
        if ty["geometry_source"] == "none" {
            warnings.push(format!(
                "{name}: no saved geometry, using a size placeholder"
            ));
        }
        // Keyed by the file's path inside the folder and the type's name
        // (pass 8, decision 9): the same folder on another machine, or
        // moved, gives the same keys. Keys of older imports stay type ids.
        rows.push(
            json!({"key":format!("family:rel:{}",digest(py, &format!("{relative}\0{name}"))?),
            "name": name, "label": name, "category": family, "family": family, "relative": relative, "source":source, "defaults":defaults,
            "thumb":image,"file":file,"index":index,"family_category":category,"host_role":role,"class":class,"verbs":["apply"],
            "geometry_source": ty["geometry_source"].as_str().unwrap_or("as_saved"), "parameters": ty["parameters"],
            "type_columns": data["family"]["type_columns"]}),
        );
    }
    Ok((rows, warnings))
}

fn import_folder(folder: &Path, name: &str) -> PyResult<ImportStatus> {
    let mapping = mappings(folder)?;
    let id = Python::attach(|py| digest(py, &folder.to_string_lossy()))?;
    let source = format!("collection:{id}");
    let dir = root()?.join(id);
    fs::create_dir_all(&dir)?;
    let snapshot: PathBuf = Python::attach(|py| {
        py.import("tempfile")?
            .call_method1("mkdtemp", ("", "assets-", &dir))?
            .extract()
    })?;
    let mut files = Vec::new();
    collect(folder, &mut files)?;
    files.sort();
    let mut rows = Vec::new();
    let mut reports = Vec::new();
    for (i, path) in files.iter().enumerate() {
        let relative = path.strip_prefix(folder).unwrap().to_string_lossy();
        progress(ImportStatus {
            active: true, detail: format!("{name} · {} of {} · {relative}", i + 1, files.len()), imported: None,
        });
        match Python::attach(|py| import_file(py, path, &snapshot, &source, &relative, &mapping)) {
            Ok((items, warnings)) => {
                rows.extend(items);
                reports.extend(warnings.into_iter().map(|w| format!("{relative}: {w}")));
            }
            Err(e) => reports.push(format!("{relative}: {e}")),
        }
    }
    if files.is_empty() {
        reports.push("No .rfa files in this folder".into());
    }
    let summary = ImportStatus {
        active: false, imported: Some(rows.len()),
        detail: format!("{name} · {} types · {} messages", rows.len(), reports.len()),
    };
    let manifest = json!({"name":name,"source":source,"items":rows,"reports":reports});
    let pending = snapshot.join("manifest.tmp");
    fs::write(&pending, manifest.to_string())?;
    fs::rename(pending, dir.join("collection.json"))?;
    Ok(summary)
}

#[pyfunction]
#[pyo3(signature=(folder,name=None))]
pub(crate) fn import_collection(folder: PathBuf, name: Option<String>) -> PyResult<()> {
    let folder = folder.canonicalize()?;
    if !folder.is_dir() {
        return Err(PyValueError::new_err("Choose a folder"));
    }
    let name = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| {
        folder
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    });
    let mut job = JOB.lock().unwrap();
    if job.active {
        return Err(PyRuntimeError::new_err("A collection is already importing"));
    }
    *job = ImportStatus { active: true, detail: format!("Reading {name}…"), imported: None };
    REVISION.fetch_add(1, Ordering::Relaxed);
    drop(job);
    std::thread::spawn(move || {
        let result = import_folder(&folder, &name);
        progress(result.unwrap_or_else(|e| ImportStatus { detail: format!("{name}: {e}"), ..Default::default() }));
    });
    Ok(())
}

const DEFAULT_MAPPINGS: &str = include_str!("../../../resources/components/import-defaults.json");

fn bundled_mappings() -> &'static Value {
    static DATA: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    DATA.get_or_init(|| serde_json::from_str(DEFAULT_MAPPINGS).expect("valid import defaults"))
}

fn mappings(folder: &Path) -> PyResult<Value> {
    let base: PathBuf = Python::attach(|py| py.import("built_core.paths")?.call_method0("app_root")?.extract())?;
    let read = |file: &Path| -> PyResult<Value> {
        serde_json::from_slice(&fs::read(file)?).map_err(|e| PyValueError::new_err(format!("{}: {e}", file.display())))
    };
    let mut defaults = read(&base.join("resources/components/import-defaults.json"))?;
    let local = folder.join("import-defaults.json");
    if local.is_file() {
        let overrides = read(&local)?;
        for (category, fields) in overrides.as_object().ok_or_else(|| PyValueError::new_err("Expected category mappings"))? {
            for (key, value) in fields.as_object().ok_or_else(|| PyValueError::new_err("Expected class or role mapping"))? {
                defaults[category][key] = value.clone();
            }
        }
    }
    Ok(defaults)
}

fn mapped(data: &Value, export_as: Option<&str>, category: &str) -> (Option<String>, Option<Value>) {
    let words = category.trim().to_lowercase();
    let row = data.get(&words).or_else(|| words.strip_suffix('s').and_then(|s| data.get(s)));
    let class = export_as.map(str::trim).filter(|c| c.starts_with("Ifc") && c.len() > 3)
        .or_else(|| row.and_then(|r| r["class"].as_str()));
    let role = row.and_then(|r| r.get("role")).or_else(|| {
        data.as_object()?.values().find_map(|r| (r["class"].as_str() == class).then(|| r.get("role")).flatten())
    }).filter(|v| v.is_object()).cloned();
    (class.map(str::to_owned), role)
}

pub(crate) fn family_class(export_as: Option<&str>, category: &str) -> Option<String> {
    mapped(bundled_mappings(), export_as, category).0
}

/// A hosted role's hosts in words ("Wall", "Slab or Roof"); "Free
/// placement" without a role.
pub(crate) fn host_label(role: Option<&serde_json::Value>) -> String {
    let Some(role) = role else { return "Free placement".into() };
    let classes: Vec<&str> = role["class"].as_array().or(role["hosts"].as_array())
        .into_iter().flatten().filter_map(|c| c.as_str()).collect();
    let names: Vec<_> = classes.iter()
        .filter(|class| !classes.iter().any(|base| base != *class && built_types::hosting::is_class(class, base)))
        .map(|class| crate::inspector::class_words(class)).collect();
    if names.is_empty() { "Wall".into() } else { names.join(" or ") }
}

/// The hosted role of an imported family type: its category's, else the
/// role of the category its class files (a Generic Model exported as a
/// door is hosted as a door). `None`: placed freely.
pub(crate) fn family_host_role(category: &str, class: Option<&str>) -> Option<serde_json::Value> {
    mapped(bundled_mappings(), class, category).1
}

#[cfg(test)]
mod class_tests {
    use super::*;

    #[test]
    fn collection_role_controls_host_while_explicit_export_class_wins() {
        let mut data = bundled_mappings().clone();
        data["electrical fixture"]["role"] = json!({"hosts":["IfcDuctSegment"],"sill":75});
        let (class, role) = mapped(&data, Some("IfcSensor"), "Electrical Fixtures");
        assert_eq!(class.as_deref(), Some("IfcSensor"));
        assert_eq!(role, Some(json!({"hosts":["IfcDuctSegment"],"sill":75})));
        data["electrical fixture"]["role"] = Value::Null;
        assert!(mapped(&data, Some("IfcWindow"), "Electrical Fixtures").1.is_none());
    }

    #[test]
    fn a_family_files_by_its_ifc_parameter_then_its_category() {
        assert_eq!(family_class(Some("IfcWindow"), "Generic Models").as_deref(), Some("IfcWindow"));
        assert_eq!(family_class(None, "Doors").as_deref(), Some("IfcDoor"));
        assert_eq!(family_class(None, "door").as_deref(), Some("IfcDoor"));
        assert_eq!(family_class(None, "Plumbing Fixtures").as_deref(), Some("IfcSanitaryTerminal"));
        assert_eq!(family_class(Some(""), "Entourage"), None);
        assert_eq!(family_host_role("Doors", Some("IfcDoor")).unwrap()["symbol"], "swing");
        assert_eq!(family_host_role("Generic Models", Some("IfcWindow")).unwrap()["sill"], 900.);
        assert!(family_host_role("Furniture", Some("IfcFurniture")).is_none());
        assert!(family_host_role("Electrical Fixtures", None).is_some(), "a socket box is hosted too");
    }
}

/// A family's stretch planes as saved with its Library item (board D2):
/// `{"planes": [...], "master": <type index whose saved mesh stretches>}`.
pub(crate) fn stretch_of(source: &str, stem: &str) -> PyResult<Option<Value>> {
    let Some(id) = source.strip_prefix("collection:") else { return Ok(None) };
    let path = root()?.join(id).join("collection.json");
    let Ok(bytes) = fs::read(&path) else { return Ok(None) };
    let manifest: Value = serde_json::from_slice(&bytes).map_err(|e| PyValueError::new_err(e.to_string()))?;
    Ok(manifest["stretch"].get(stem).filter(|s| s["planes"].as_array().is_some_and(|p| !p.is_empty())).cloned())
}

/// Save (or, with None, remove) a family's stretch planes beside its
/// Library item. The manifest is rewritten whole and atomically.
pub(crate) fn set_stretch(source: &str, stem: &str, stretch: Option<Value>) -> PyResult<()> {
    let id = source.strip_prefix("collection:").ok_or_else(|| PyValueError::new_err("Not an imported folder"))?;
    let dir = root()?.join(id);
    let path = dir.join("collection.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path)?).map_err(|e| PyValueError::new_err(e.to_string()))?;
    if !manifest["stretch"].is_object() {
        manifest["stretch"] = json!({});
    }
    match stretch {
        Some(s) => manifest["stretch"][stem] = s,
        None => {
            if let Some(m) = manifest["stretch"].as_object_mut() {
                m.remove(stem);
            }
        }
    }
    let pending = dir.join("collection.json.tmp");
    fs::write(&pending, manifest.to_string())?;
    fs::rename(pending, path)?;
    REVISION.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

// ---- Families as Components with types (UX pass 8, board A) -----------------

/// How honestly a family type's geometry follows its values (board A2):
/// read from the reader's `geometry_source` (research §1.2).
pub(crate) fn geometry_word(source: &str) -> &'static str {
    match source {
        "nested_type" => "Parts swap",
        "saved_instance" => "As saved",
        "none" => "Box placeholder",
        _ => "Same geometry",
    }
}

/// The item's honesty, as the Geometry filter and its chip say it:
/// `swaps` (a type swaps nested parts), `same` (one mesh for every type),
/// `box` (no geometry at all), `stretched` (opt-in stretch planes).
pub(crate) fn geometry_facet(sources: &[&str], stretched: bool) -> &'static str {
    if stretched {
        "stretched"
    } else if sources.iter().any(|s| matches!(*s, "nested_type" | "saved_instance")) {
        "swaps"
    } else if !sources.is_empty() && sources.iter().all(|s| *s == "none") {
        "box"
    } else {
        "same"
    }
}

pub(crate) fn geometry_label(facet: &str) -> &'static str {
    match facet {
        "follows" => "Follows values",
        "swaps" => "Parts swap per type",
        "box" => "Box placeholder",
        "stretched" => "Stretched from the saved size",
        _ => "Same geometry for every type",
    }
}

/// A type's own parameters and geometry source. Manifests written before
/// pass 8 keep neither on the row: they are read once from the family's
/// snapshot (immutable, so cached by path).
fn type_details(row: &Value) -> (String, Vec<Value>) {
    if let Some(source) = row["geometry_source"].as_str() {
        return (source.to_owned(), row["parameters"].as_array().cloned().unwrap_or_default());
    }
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static SNAPSHOTS: OnceLock<Mutex<HashMap<String, Option<Value>>>> = OnceLock::new();
    let Some(file) = row["file"].as_str() else { return ("as_saved".into(), Vec::new()) };
    let index = row["index"].as_u64().unwrap_or(0) as usize;
    let cache = SNAPSHOTS.get_or_init(Default::default);
    let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
    let data = cache
        .entry(file.to_owned())
        .or_insert_with(|| fs::read(file).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()));
    let ty = data.as_ref().map(|d| &d["types"][index]);
    (
        ty.and_then(|t| t["geometry_source"].as_str()).unwrap_or("as_saved").to_owned(),
        ty.and_then(|t| t["parameters"].as_array().cloned()).unwrap_or_default(),
    )
}

fn parameter_number(p: &Value) -> Option<f64> {
    match &p["value"] {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().replace(',', ".").parse().ok(),
        _ => None,
    }
}

/// Collection manifests as Library items: one per family file (an
/// imported folder is a source, as a pack is), its types a type table
/// whose columns are the family's parameters plus Geometry. Row ids are the
/// manifest keys verbatim (old `family:<collection>:<digest>` keys stay the
/// type ids placed definitions name).
pub(crate) fn family_items(manifests: &[Value]) -> Vec<Value> {
    use built_types::{Column, Kind, Table, TypeRow};
    use std::collections::BTreeMap;
    let mut out = Vec::new();
    for manifest in manifests {
        let source = manifest["source"].as_str().unwrap_or("");
        let collection = manifest["name"].as_str().unwrap_or("");
        let stretch = &manifest["stretch"];
        // Group by file, in manifest order.
        let mut files: Vec<(String, Vec<&Value>)> = Vec::new();
        for row in manifest["items"].as_array().into_iter().flatten() {
            let file = row["file"].as_str().unwrap_or("").to_owned();
            match files.iter_mut().find(|(f, _)| *f == file) {
                Some((_, rows)) => rows.push(row),
                None => files.push((file, vec![row])),
            }
        }
        for (file, rows) in files {
            let first = rows[0];
            let stem = Path::new(&file).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let item_key = format!("family:item:{source}:{stem}");
            let family = first["family"].as_str().or_else(|| first["category"].as_str()).unwrap_or("Family").to_owned();
            let stretched = stretch[&stem]["planes"].as_array().is_some_and(|p| !p.is_empty());
            let mut columns: Vec<Column> = vec![Column { key: "type".into(), label: "Type".into(), pick: 1, ..Default::default() }];
            let mut table_rows = Vec::new();
            let mut sources = Vec::new();
            let mut placements = serde_json::Map::new();
            for row in &rows {
                let (geometry, params) = type_details(row);
                let name = row["name"].as_str().unwrap_or("").to_owned();
                let mut values = BTreeMap::from([("type".to_owned(), json!(name))]);
                for p in &params {
                    let Some(pname) = p["name"].as_str().filter(|n| !n.is_empty()) else { continue };
                    let length = p["kind"].as_str().is_some_and(|k| k.eq_ignore_ascii_case("length"));
                    let key = format!("p:{pname}");
                    if !columns.iter().any(|c| c.key == key) {
                        columns.push(Column {
                            key: key.clone(),
                            label: pname.to_owned(),
                            kind: if length { Kind::Length } else { Kind::Text },
                            unit: if length { "mm".into() } else { String::new() },
                            ..Default::default()
                        });
                    }
                    let value = if length { parameter_number(p).map(|n| json!(n)) } else { None };
                    values.insert(key, value.unwrap_or_else(|| json!(p["value"].as_str().map(str::to_owned).unwrap_or_else(|| p["value"].to_string()))));
                }
                let word = if stretched && geometry != "saved_instance" {
                    if geometry == "nested_type" { "Stretched + swap" } else { "Stretched" }
                } else {
                    geometry_word(&geometry)
                };
                values.insert("geometry".into(), json!(word));
                sources.push(geometry.clone());
                let id = row["key"].as_str().unwrap_or("").to_owned();
                let mut placing = (*row).clone();
                placing["geometry_source"] = json!(geometry);
                placements.insert(id.clone(), placing);
                table_rows.push(TypeRow { id, values, ..Default::default() });
            }
            // The main columns: the ones the catalogue's author names as
            // identifying its types (`type_columns`), in that order; else
            // the lengths, then the data, each in the family's own order.
            // More than three wait behind Show all columns.
            let mut params: Vec<Column> = columns.drain(1..).collect();
            let named: Vec<String> = first["type_columns"].as_array().into_iter().flatten().filter_map(|c| c.as_str().map(str::to_owned)).collect();
            let main = if named.is_empty() {
                params.sort_by_key(|c| c.kind != Kind::Length);
                3
            } else {
                params.sort_by_key(|c| named.iter().position(|n| *n == c.label).unwrap_or(usize::MAX));
                params.iter().filter(|c| named.contains(&c.label)).count()
            };
            for (i, c) in params.iter_mut().enumerate() {
                c.more = i >= main;
            }
            columns.extend(params);
            columns.push(Column { key: "geometry".into(), label: "Geometry".into(), computed: true, ..Default::default() });
            let table = Table { label: "Type".into(), columns, rows: table_rows, ..Default::default() };
            let refs: Vec<&str> = sources.iter().map(String::as_str).collect();
            let facet = geometry_facet(&refs, stretched);
            let catalog_only = refs.iter().filter(|s| **s == "none").count();
            let n = rows.len();
            let mut sub = format!("{n} type{}", if n == 1 { "" } else { "s" });
            if catalog_only > 0 && catalog_only < n {
                sub.push_str(&format!(" · {catalog_only} catalog-only"));
            }
            let class = first["class"].clone();
            let category = first["family_category"].as_str().unwrap_or("").to_owned();
            let role = match first.get("host_role") {
                Some(role) => role.as_object().map(|_| role.clone()),
                None => family_host_role(&category, class.as_str()),
            };
            let hosted = role.is_some();
            let middle = &rows[n / 2];
            out.push(json!({
                "key": item_key, "name": family, "category": format!("Imported .rfa · {collection}"),
                "source": source, "collection": collection, "sub": sub,
                "classes": class.as_str().map(|c| vec![c.to_owned()]).unwrap_or_default(),
                "explicit_class": class.as_str().unwrap_or(""),
                "thumb": middle["thumb"], "types": table.to_value(), "geometry": facet,
                "defaults": [["Category", category, ""], ["Host", host_label(role.as_ref()), ""], ["Geometry", geometry_label(facet), ""]],
                "verbs": ["typeplace"], "family_rows": placements, "family_file": file, "hosted": hosted,
                "uses": 0, "hex": "",
            }));
        }
    }
    out
}

#[cfg(test)]
mod family_tests {
    use super::*;

    fn manifest() -> Value {
        let row = |name: &str, i: usize, w: &str, src: &str| json!({"key": format!("family:collection:abc:{i}"), "name": name, "label": name,
            "category": "Interior door single", "family": "Interior door single", "source": "collection:abc", "file": "/x/d1.json", "index": i,
            "thumb": format!("/x/d1.{i}.png"), "family_category": "Doors", "class": "IfcDoor", "geometry_source": src,
            "parameters": [{"name": "Width", "kind": "Length", "units": "mm", "value": w}, {"name": "Fire rating", "kind": "Text", "units": null, "value": "EI30"}]});
        json!({"name": "Interior doors", "source": "collection:abc", "items": [
            row("800 × 2100", 0, "800", "nested_type"), row("900 × 2100", 1, "900", "saved_instance"), row("1000 × 2400", 2, "1000", "none"),
            {"key": "family:collection:abc:9", "name": "Basin", "family": "Basin", "file": "/x/b.json", "index": 0, "class": "IfcSanitaryTerminal",
             "family_category": "Plumbing Fixtures", "geometry_source": "as_saved", "parameters": []}]})
    }

    #[test]
    fn one_item_per_family_with_its_types_and_honest_geometry() {
        let items = family_items(&[manifest()]);
        assert_eq!(items.len(), 2, "one item per file, not per type");
        let door = &items[0];
        assert_eq!(door["name"], "Interior door single");
        assert_eq!(door["sub"], "3 types · 1 catalog-only");
        assert_eq!(door["geometry"], "swaps");
        assert_eq!(door["category"], "Imported .rfa · Interior doors");
        let t = built_types::Table::from_value(&door["types"]).unwrap();
        // Old keys are the type ids, verbatim.
        assert_eq!(t.rows[0].id, "family:collection:abc:0");
        assert_eq!(t.rows[1].values["p:Width"], json!(900.0));
        assert_eq!(t.rows[2].values["geometry"], "Box placeholder");
        assert_eq!(t.type_name("Interior door single", &t.rows[1]), "Interior door single 900 × 2100");
        assert_eq!(t.columns.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["Type", "Width", "Fire rating", "Geometry"]);
        assert!(door["family_rows"]["family:collection:abc:2"]["index"] == 2);
        assert_eq!(items[1]["geometry"], "same");
        assert_eq!(items[1]["defaults"][2][1], "Same geometry for every type");
    }

    #[test]
    fn type_columns_follow_the_authors_metadata_or_the_familys_order() {
        // Council G12: Travel and Pitch before Width stay first; no English
        // label is promoted. The author's `type_columns` choose otherwise.
        let row = |i: usize, extra: Value| {
            let parameters: Vec<Value> = ["Travel", "Pitch", "Width", "Depth", "Height"].iter().map(|n| json!({"name": n, "kind": "Length", "units": "mm", "value": format!("{}", 100 + i)})).collect();
            let mut r = json!({"key": format!("family:collection:abc:{i}"), "name": format!("T{i}"), "family": "Actuator", "file": "/x/a.json",
                "index": i, "source": "collection:abc", "geometry_source": "as_saved", "parameters": parameters});
            if let Some(o) = extra.as_object() {
                for (k, v) in o {
                    r[k] = v.clone();
                }
            }
            r
        };
        let labels = |m: Value| -> Vec<(String, bool)> {
            let items = family_items(&[m]);
            let t = built_types::Table::from_value(&items[0]["types"]).unwrap();
            t.columns[1..t.columns.len() - 1].iter().map(|c| (c.label.clone(), c.more)).collect()
        };
        let plain = json!({"name": "Set", "source": "collection:abc", "items": [row(0, json!({})), row(1, json!({}))]});
        let want = |v: &[(&str, bool)]| v.iter().map(|(l, m)| (l.to_string(), *m)).collect::<Vec<_>>();
        assert_eq!(labels(plain), want(&[("Travel", false), ("Pitch", false), ("Width", false), ("Depth", true), ("Height", true)]));
        let meta = json!({"name": "Set", "source": "collection:abc", "items": [row(0, json!({"type_columns": ["Pitch", "Height"]})), row(1, json!({}))]});
        assert_eq!(labels(meta), want(&[("Pitch", false), ("Height", false), ("Travel", true), ("Width", true), ("Depth", true)]));
    }

    #[test]
    fn stretch_planes_change_the_honesty_words() {
        let mut m = manifest();
        m["stretch"] = json!({"d1": {"planes": [{"param": "Width"}]}});
        let items = family_items(&[m]);
        assert_eq!(items[0]["geometry"], "stretched");
        let t = built_types::Table::from_value(&items[0]["types"]).unwrap();
        assert_eq!(t.rows[0].values["geometry"], "Stretched + swap");
        assert_eq!(t.rows[1].values["geometry"], "As saved");
        assert_eq!(t.rows[2].values["geometry"], "Stretched");
    }
}
