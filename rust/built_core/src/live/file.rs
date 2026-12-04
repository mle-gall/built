// SPDX-License-Identifier: GPL-3.0-or-later
//! Optional format-2 data. Opening validates the baked result in place.
use super::*;
pub(crate) fn save(scene: &Obj<'_>, out: &Bound<'_, PyDict>) -> PyResult<()> {
    let py = scene.py();
    // A stamp not checked since the open is checked before the file is
    // written again, so a stale row is never saved as fresh.
    verify(scene, None, None)?;
    let table = current(py,root(scene)?);
    let mut rows:std::collections::BTreeMap<_,_> = table.iter().flat_map(|t|t.presets.iter()).map(|(k,p)|(k.clone(),template::persisted(p))).collect();
    template::save_registry(out,&mut rows)?;
    if table.is_none() && rows.is_empty(){return Ok(())}
    let t=table.unwrap_or_default();
    let ext = match out.get_item("_doc_ext")? {
        Some(e) => e.cast_into::<PyDict>()?,
        None => PyDict::new(py),
    };
    let data = PyDict::new(py);
    data.set_item("v", 1)?;
    data.set_item("rows", to_py(py, &saved_rows(&t))?)?;
    ext.set_item(EXT, data)?;
    if let Some(prefs) = meetings::save_prefs(&t) {
        ext.set_item(meetings::PREFS_EXT, to_py(py, &prefs)?)?;
    }
    if !rows.is_empty() {
        ext.set_item(
            "built.presets",
            to_py(
                py,
                &serde_json::json!({"v":1,"rows":rows.into_values().collect::<Vec<_>>()}),
            )?,
        )?;
    }
    out.set_item("_doc_ext", ext)
}
/// The rows as saved. A junction keeps only the frames read before its next
/// evaluation recomputes them all: `meet` (its marker), the frames its
/// contents are placed at, and those other rows reference (anchors, and the
/// last good frames Release falls back on). The datum frames of every role
/// would otherwise be most of the file's recipe data.
fn saved_rows(t: &LiveTable) -> Vec<std::borrow::Cow<'_, Row>> {
    let mut wanted: HashMap<&str, HashSet<String>> = HashMap::new();
    for r in t.rows.values() {
        for reference in r.references() {
            if let Reference::Frame { junction, frame } = reference {
                wanted.entry(junction.as_str()).or_default().insert(frame.clone());
            }
        }
        if r.kind == "junction" {
            let keep = wanted.entry(r.uid.as_str()).or_default();
            keep.insert("meet".into());
            for item in r.joint.contents.as_array().into_iter().flatten() {
                if let Some(frame) = item["at"]["frame"].as_str() {
                    keep.insert(frame.trim_start_matches('@').to_string());
                }
            }
        }
    }
    t.by_creation()
        .into_iter()
        .map(|r| {
            let keep = wanted.get(r.uid.as_str());
            if r.kind != "junction" || r.frames.keys().all(|k| keep.is_some_and(|w| w.contains(k))) {
                return std::borrow::Cow::Borrowed(r);
            }
            let mut r = r.clone();
            r.frames.retain(|k, _| keep.is_some_and(|w| w.contains(k)));
            std::borrow::Cow::Owned(r)
        })
        .collect()
}
// Read placement extension data from the arena. Building ten thousand
// tracked Python dictionaries just to compare their stamps dominates open.
fn field<'a>(v: &'a doc::value::Value, name: &str) -> Option<&'a doc::value::Value> {
    let doc::value::Value::Dict(items) = v else {
        return None;
    };
    items
        .iter()
        .find_map(|(k, v)| matches!(k,doc::value::Value::Str(s) if s==name).then_some(v))
}
fn marker(py: Python<'_>, k: doc::Key, attr: u16, uid: &str) -> Option<(String, Py<PyAny>)> {
    let d = doc::lock();
    let node = d.node(k)?;
    let Data::Placement(p) = &node.data else {
        return None;
    };
    let data = field(node.attr(attr)?, EXT)?;
    let doc::value::Value::Str(row) = field(data, "row")? else {
        return None;
    };
    let doc::value::Value::Str(stamp) = field(data, "stamp")? else {
        return None;
    };
    (row == uid).then(|| {
        Some((
            stamp.clone(),
            p.definition.as_ref()?.0.get().geometry.clone_ref(py),
        ))
    })?
}
pub(crate) fn load(scene: &Obj<'_>, ext: &Bound<'_, PyDict>) -> PyResult<()> {
    let Some(data) = ext.get_item(EXT)? else {
        return Ok(());
    };
    let raw = data.extract::<PyRef<FileLive>>().ok();
    if let Some(raw) = raw {
        if let Ok(pack) = serde_json::from_str::<FileRows>(raw.0.get()) {
            if pack.v == 1 && load_rows(scene, ext, pack.rows)? {
                return Ok(());
            }
        }
        let foreign = scene
            .py()
            .import("json")?
            .call_method1("loads", (raw.0.get(),))?;
        return ext.set_item(EXT, foreign);
    }
    let Ok(data) = data.cast::<PyDict>() else {
        return Ok(());
    };
    if data.get_item("v")?.and_then(|v| v.extract::<u32>().ok()) != Some(1) {
        return Ok(());
    }
    if let Some(raw) = data.get_item("rows")? {
        if let Ok(rows) = json::<Vec<Row>>(&raw) {
            load_rows(scene, ext, rows)?;
        }
    }
    Ok(())
}

#[pyclass(frozen)]
pub(crate) struct FileLive(pub Box<serde_json::value::RawValue>);

#[derive(serde::Deserialize)]
struct FileRows {
    v: u32,
    rows: Vec<Row>,
}

/// Older sweeps saved just a catalogue key and the dimensions the user
/// overrode. Recover the base dimensions from an installed pack once on open.
fn installed_profiles(scene: &Obj<'_>) -> PyResult<HashMap<String, profile::Profile>> {
    let mut sizes = HashMap::new();
    let rows = scene.py().import("built_render.wgpu_library")?
        .call_method1("library_items", ("presets", scene))?;
    for row in rows.try_iter()? {
        let preset = row?.get_item("preset")?;
        if preset.call_method1("get", ("profile_size", false))?.is_truthy()? {
            let size: profile::Profile = json(&preset.get_item("values")?.get_item("profile")?)?;
            sizes.entry(size.library.clone()).or_insert(size);
        } else if preset.call_method1("get", ("profile_item", false))?.is_truthy()? {
            // A series with its sizes as types: the old key is the type id,
            // so the member comes back as item + type (docs/general-base.md, Types).
            let item: serde_json::Value = json(&preset)?;
            for r in item["types"]["rows"].as_array().into_iter().flatten() {
                let Some(id) = r["id"].as_str() else { continue };
                let mut size = profile::Profile::default();
                if super::types::apply_json(&mut size, &item, id, false).is_ok() {
                    sizes.entry(id.to_owned()).or_insert(size);
                }
            }
        }
    }
    Ok(sizes)
}

fn recover_size(profile: &mut profile::Profile, scene: &Obj<'_>, sizes: &mut Option<HashMap<String, profile::Profile>>) {
    if profile.sketch.is_some() || profile.drawing.is_some() || !profile.family.is_empty()
        || profile.library.is_empty() || profile::built_in(&profile.library) { return; }
    if let Some(size) = sizes.get_or_insert_with(|| installed_profiles(scene).unwrap_or_default()).get(&profile.library) {
        let mut recovered = size.clone();
        recovered.params.append(&mut profile.params);
        *profile = recovered;
    }
}

fn load_rows(scene: &Obj<'_>, ext: &Bound<'_, PyDict>, rows: Vec<Row>) -> PyResult<bool> {
    let py = scene.py();

    let mut t = LiveTable::default();
    t.groups = Arc::new(index(root(scene)?));
    // One digest per mesh for the whole open: a junction's stamp covers its
    // assembly, nested junctions' assemblies and shared fastener definitions,
    // which other rows' stamps cover again.
    let mut stamps = repeat::MeshStamps::new();
    let mut unverified = Vec::new();
    let attr = doc::attr_id("ext").map_err(PyValueError::new_err)?;
    let mut sizes = None;
    for mut row in rows {
        if let Some(sweep) = row.sweep.as_mut() {
            recover_size(&mut sweep.profile, scene, &mut sizes);
        }
        let id = row.uid.clone();
        if row.uid.is_empty()
            || row.v != 1
            || !matches!(
                row.kind.as_str(),
                "test_box" | "sweep" | "sketch" | "cut" | "cut_stack" | "repeat" | "junction"
            )
            || t.rows.contains_key(&id)
        {
            return Ok(false);
        }
        if row.kind == "cut" {
            if !t.groups.contains_key(&row.owner) {
                row.state = "ref_lost".into();
            }
        } else if matches!(row.kind.as_str(), "repeat" | "junction") {
            if let Some(g) = group(py, &t, &row.owner) {
                if row.state == "ok" {
                    // A junction's or Repeat's stamp covers its whole assembly:
                    // checking it would load every part's deferred geometry
                    // during the open. It is checked after the open instead
                    // (`verify`), before anything reads the row's state.
                    let saved = metadata(&g)?
                        .get_item(EXT)?
                        .and_then(|v| v.get_item("stamp").ok())
                        .and_then(|v| v.extract::<String>().ok());
                    if saved.is_some() {
                        unverified.push(id.clone());
                    } else {
                        row.state = "stale".into();
                    }
                }
            } else {
                row.state = if row.kind == "junction" {
                    "lost"
                } else {
                    "ref_lost"
                }
                .into();
            }
        } else if let Some(k) = t.groups.get(&row.owner) {
            if let Some((stamp, mesh)) = marker(py, *k, attr, &id) {
                let mesh = mesh.bind(py);
                let actual = match stamps.entry(mesh.as_ptr() as usize) {
                    std::collections::hash_map::Entry::Occupied(entry) => &entry.into_mut().1,
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        let store = mesh.getattr("_store")?.cast_into::<PyMeshStore>()?;
                        let digest = geometry::stamp(&store.try_borrow()?.inner);
                        &entry.insert((mesh.clone().unbind(), digest)).1
                    }
                };
                if &stamp != actual {
                    row.state = "stale".into();
                }
            } else if row.state == "ok" {
                row.state = "stale".into();
            }
        } else if row.kind != "sketch" {
            row.state = "ref_lost".into();
        }
        let has_inputs = row.references().next().is_some();
        if t.insert(row).is_err() {
            return Ok(false);
        }
        if has_inputs && t.schedule([id.clone()]).is_err() {
            t.set_state(&id, "cycle");
        }
    }
    for uid in t.junctions.iter().cloned().collect::<Vec<_>>() {
        let old = &t.rows[&uid];
        let mut row = (**old).clone();
        for (role, binding) in row.joint.roles.as_object_mut().into_iter().flat_map(|roles| roles.iter_mut()) {
            junction::bind_station_inputs(&t, binding, &mut row.inputs);
            let Some((id, copy, _)) = junction::station_of(binding) else { continue };
            let Some(repeat) = t.rows.get(&id) else { continue };
            if binding.get("station_number").is_none() {
                if let Some(number) = repeat::copies::ordinal(&t, repeat, &copy) {
                    binding["station_number"] = serde_json::json!(number);
                }
            }
            if row.joint.reason["criterion"] == "copy_gone" && row.joint.reason["role"] == role.as_str() {
                if let Some(number) = binding["station_number"].as_u64() {
                    let owner = group(scene.py(), &t, &repeat.owner)
                        .and_then(|g| g.getattr("name").ok()?.extract::<String>().ok()).unwrap_or_else(|| "Repeat".into());
                    row.joint.reason["words"] = serde_json::json!(format!("{owner} no longer has copy {number}"));
                }
            }
        }
        if row.state == "failed" && row.joint.reason["words"].is_null() {
            if let Some(child) = row.joint.reason["child"].as_str().and_then(|id| t.rows.get(id)) {
                row.joint.reason = child_failure(&t, child);
            }
        }
        if row.inputs != old.inputs || row.joint.roles != old.joint.roles || row.joint.reason != old.joint.reason {
            t.insert(row).map_err(PyValueError::new_err)?;
        }
    }
    t.verify = Arc::new(std::sync::Mutex::new(super::table::Verify { pending: unverified, stale: Vec::new() }));
    for uid in t.rows.keys().cloned().collect::<Vec<_>>() {
        if t.rows[&uid].kind == "cut" {
            cut::bind_placements(scene, &t, &t.rows[&uid])?;
        }
        super::reference::bind_frames(&mut t, &uid);
        if t.rows[&uid].joint.meeting.as_deref() == Some("hosted") {
            junction::hosting::migrate_anchor(&mut t, &uid);
        }
    }
    if let Some(pack) = ext.get_item("built.presets")? {
        if pack.get_item("v").is_ok_and(|v| v.eq(1).unwrap_or(false)) {
            if let Some(rows) = pack
                .get_item("rows")
                .ok()
                .and_then(|r| json::<Vec<presets::Preset>>(&r).ok())
            {
                for mut p in rows {
                    template::classify(&mut p);
                    if let Some(v) = p.values.get_mut("profile") {
                        if let Ok(mut profile) = serde_json::from_value::<profile::Profile>(v.clone()) {
                            if profile.family.is_empty() && !profile.library.is_empty() && !profile::built_in(&profile.library) {
                                recover_size(&mut profile, scene, &mut sizes);
                                if !profile.family.is_empty() { *v = serde_json::json!(profile); }
                            }
                        }
                    }
                    // Bare on/off contents become Show when conditions.
                    presets::bind_face_keys(&t, &mut p);
                    presets::version_faces(&mut p, true);
                    presets::migrate_when(&mut p);
                    presets::migrate_symbols(&mut p);
                    Arc::make_mut(&mut t.presets).insert(p.uid.clone(), p);
                }
                ext.del_item("built.presets")?;
            }
        }
    }
    // Files with one frame on the host still carry each recess's exact
    // extent on its live cutter. Restore that extent to the opening record.
    for target in t.rows.values().filter(|row| !row.cuts.is_empty()) {
        let Some(host) = group(py, &t, &target.owner) else { continue };
        if host.getattr("ext")?.get_item("opening_frame").is_err() { continue; }
        let Ok(entries) = host.getattr("ifc")?.get_item("openings") else { continue };
        for entry in entries.try_iter()? {
            let entry = entry?;
            let Some(id) = entry.get_item("cut").ok().and_then(|v| v.extract::<String>().ok()) else { continue };
            if let Some(cut::Cutter::Opening(o)) = t.rows.get(&id).and_then(|r| r.cutter.as_ref()) {
                entry.set_item("frame", o.frame)?;
                entry.set_item("depth", o.depth.unwrap_or([0., 1.]))?;
            }
        }
        host.getattr("ext")?.del_item("opening_frame")?;
    }
    let openings: Vec<_> = t
        .rows
        .values()
        .filter(|r| r.junction.is_none() && matches!(r.cutter, Some(cut::Cutter::Opening(_))))
        .cloned()
        .collect();
    for row in openings {
        let Some(cut::Cutter::Opening(o)) = &row.cutter else {
            continue;
        };
        let host_link =
            group(py, &t, &o.fill).and_then(|g| g.getattr("ext").ok()?.get_item("wall_host").ok());
        if host_link.is_some_and(|h| {
            h.get_item("uid")
                .is_ok_and(|v| v.eq(&row.owner).unwrap_or(false))
                && h.get_item("profile")
                    .is_ok_and(|v| v.extract::<[[f64; 3]; 4]>().is_ok())
        }) && DMat4::from_cols_array(&o.frame).inverse().is_finite()
            && t.owners
                .get(&row.owner)
                .and_then(|id| t.rows.get(id))
                .is_some_and(|target| target.cuts.contains(&row.uid))
            && !t.groups.contains_key(&junction::id(
                &eid::derived_uid(&format!(
                    "built:junction:v1:hosted:{}:{}",
                    row.owner, o.fill
                )),
                "owner",
            ))
        {
            junction::hosting::adopt(scene, &mut t, &row, &o.fill, true)?;
        }
    }
    if let Some(raw) = ext.get_item(meetings::PREFS_EXT)? {
        if let Some(prefs) = json::<serde_json::Value>(&raw).ok().and_then(meetings::load_prefs) {
            t.prefs = Arc::new(prefs);
            ext.del_item(meetings::PREFS_EXT)?;
        }
    }
    put(scene, t)?;
    ext.del_item(EXT)?;
    Ok(true)
}

/// Check the stamps an open left for later (`LiveTable::verify`), one
/// row at a time, until `budget` runs out (`None`: all of them). Returns how many are
/// left and whether a row was found stale. Checking writes nothing to the
/// document: the rows found stale read stale from then on (`current`).
pub(crate) fn verify(scene: &Obj<'_>, budget: Option<std::time::Duration>, only: Option<&str>) -> PyResult<(usize, bool)> {
    let py = scene.py();
    let Some(t) = current(py, root(scene)?) else { return Ok((0, false)) };
    let started = std::time::Instant::now();
    let mut stamps = repeat::MeshStamps::new();
    let mut found = false;
    loop {
        let next = {
            let v = t.verify.lock().map_err(|_| PyValueError::new_err("verify lock"))?;
            match only {
                Some(uid) => v.pending.iter().find(|u| *u == uid).cloned(),
                None => v.pending.last().cloned(),
            }
        };
        let Some(uid) = next else { return Ok((0, found)) };
        if budget.is_some_and(|b| started.elapsed() >= b) {
            let left = t.verify.lock().map(|v| v.pending.len()).unwrap_or(0);
            return Ok((left, found));
        }
        let stale = match t.rows.get(&uid).filter(|r| r.state == "ok").and_then(|r| group(py, &t, &r.owner)) {
            Some(g) => {
                let saved = metadata(&g)?
                    .get_item(EXT)?
                    .and_then(|v| v.get_item("stamp").ok())
                    .and_then(|v| v.extract::<String>().ok());
                match saved {
                    Some(s) if s != repeat::stamp_shared(&g, &mut stamps)? => Some(s),
                    _ => None,
                }
            }
            None => None,
        };
        let mut v = t.verify.lock().map_err(|_| PyValueError::new_err("verify lock"))?;
        v.pending.retain(|u| u != &uid);
        if let Some(stamp) = stale {
            v.stale.push((uid, stamp));
            found = true;
        }
    }
}
