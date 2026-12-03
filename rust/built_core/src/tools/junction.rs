// SPDX-License-Identifier: GPL-3.0-or-later
//! The Junction tool (docs/junctions.md §11, rail, J): a detail in the
//! chip; hovering a meeting previews it (ghost) with its fit; a click
//! applies it; Alt-click applies it outside its rule as custom; L opens the
//! junction details, ↓ cycles those that fit the meeting under the cursor.
//! On a Repeat copy it asks once: every copy, this end, or this meeting.
//! A detail between parts (a bolt group) binds its plies by pick order.
use super::*;
use serde_json::{json, Value as Json};

const INFO: ToolInfo = ToolInfo::basic(
    "junction",
    "Junction",
    "",
    "Apply a junction detail at meetings.",
    false,
    None,
);

#[derive(Default)]
pub struct JunctionTool {
    detail: Json,
    hover: Json,
    plies: Vec<Json>,
    point: Option<P3>,
    message: Option<String>,
    pack_hint: Option<String>,
    /// A parts detail starts from the selected part (as the Cut tool
    /// starts from its selected target): checked once per detail.
    selection_read: bool,
    /// The selection when the tool armed (picking a detail may clear it).
    armed: Json,
    /// The detail is the tool's own choice (the last used, the model's
    /// most used), not one picked: a meeting it does not fit switches it to
    /// a detail that does (a steel meeting after wall corners).
    auto: bool,
    /// The meeting a better detail was last looked for.
    tried: Option<String>,
    /// The meeting ↓ cycles details for, kept until the pointer finds
    /// another one (cycling clears the hover until the next move).
    cycling: Json,
}

/// A meeting kind in plain words.
fn meeting_words(kind: &str) -> &'static str {
    match kind {
        "end_face" => "an end on a face",
        "end_end" => "ends together",
        "crossing" => "a crossing",
        "lap" => "a lap",
        "corner" => "a corner",
        "base" => "an end on a slab",
        "hosted" => "a door or window in a wall",
        "parts" => "parts fastened together",
        _ => "another meeting",
    }
}

/// Separation of two finite flat plies. Triangulation preserves cut-outs
/// and concave boundaries. Parallel triangles overlap in projection when
/// their intervals overlap along every in-plane edge normal.
fn ply_gap(first: &Json, second: &Json) -> Option<f64> {
    use glam::DVec3;
    let read = |v: &Json| serde_json::from_value::<Vec<[DVec3; 3]>>(v.clone()).ok();
    let (a, b) = (read(first)?, read(second)?);
    let mut gap = f64::INFINITY;
    for x in &a {
        let edges = |t: &[DVec3; 3]| [t[1] - t[0], t[2] - t[1], t[0] - t[2]];
        let ex = edges(x);
        let Some(n) = ex[0].cross(ex[1]).try_normalize() else {
            continue;
        };
        for y in &b {
            let ey = edges(y);
            let ny = ey[0].cross(ey[1]).normalize_or_zero();
            if n.dot(ny).abs() < 0.99999 {
                continue;
            }
            let mut plane_gap = (x[0] - y[0]).dot(n).abs();
            for edge in ex.into_iter().chain(ey) {
                let axis = n.cross(edge).normalize_or_zero();
                let range = |t: &[DVec3; 3]| {
                    let p = t.map(|p| p.dot(axis));
                    (p[0].min(p[1]).min(p[2]), p[0].max(p[1]).max(p[2]))
                };
                let (u, v) = (range(x), range(y));
                plane_gap = plane_gap.max(u.0 - v.1).max(v.0 - u.1);
            }
            gap = gap.min(plane_gap);
        }
    }
    Some(gap * 1000.)
}

impl JunctionTool {
    fn name(&self) -> &str {
        self.detail["name"].as_str().unwrap_or("No detail")
    }
    fn parts(&self) -> bool {
        self.detail["values"]["meeting"] == "parts"
    }
    fn uid(&self) -> &str {
        self.detail["uid"].as_str().unwrap_or("")
    }
    fn fit_words(&self) -> &str {
        if self.parts() {
            return if self.hover["placement"].is_string() { "click to pick" } else { "" };
        }
        match self.hover["fit"].as_str() {
            Some("match") => "fits",
            Some("near") => "outside",
            Some("applied") => "applied",
            Some("detailed") => "has another junction",
            Some("skipped") => "skipped before",
            _ if self.detail.is_null() && self.hover["kind"].is_string() => meeting_words(self.hover["kind"].as_str().unwrap_or("")),
            _ if self.hover.is_null() => "",
            _ => "other meeting",
        }
    }
    fn prompt(&self) -> String {
        if let Some(m) = &self.message {
            return m.clone();
        }
        if self.detail.is_null() {
            if self.hover["key"].is_string() {
                return "↓ for a detail that fits this meeting · L for all details".into();
            }
            return self.pack_hint.clone().unwrap_or_else(|| "Press L for junction details".into());
        }
        if self.hover.is_null() && self.plies.is_empty() {
            if let Some(hint) = &self.pack_hint { return hint.clone(); }
        }
        if self.parts() {
            return if self.plies.is_empty() {
                "Click the first ply (the part the fasteners go through first), or select it first".into()
            } else {
                "Click the member it is fastened to".into()
            };
        }
        match self.hover["fit"].as_str() {
            Some("match") => "Click applies · Alt-click custom · ↓ next detail".into(),
            // Which term failed and by how much: the detail is widened in
            // the review, or applied as custom; the model is never changed.
            Some("near") => format!(
                "Outside the detail: {} · Alt-click applies it as custom",
                self.hover["near"]["words"].as_str().or(self.hover["near"]["criterion"].as_str()).unwrap_or("rule")
            ),
            Some("applied") => "This meeting already has this detail".into(),
            Some("detailed") => "This meeting has another junction".into(),
            Some(_) => format!(
                "{} · this detail is for {} · ↓ for one that fits",
                meeting_words(self.hover["kind"].as_str().unwrap_or("")),
                meeting_words(self.detail["values"]["rule"]["meeting"].as_str().or(self.detail["values"]["meeting"].as_str()).unwrap_or(""))
            ),
            None => "Hover a meeting of two members".into(),
        }
    }
    fn apply(&mut self, host: &mut dyn ToolHost, bindings: Json, force: bool, repeat: bool) -> Reply {
        let answer = host.call("junction_apply", json!({"detail": self.uid(), "preset": self.detail, "bindings": bindings, "force": force, "repeat": repeat}));
        if answer["ok"] == true {
            self.message = answer["message"].as_str().map(str::to_owned);
            self.hover = Json::Null;
            return if answer["asked"] == true { Reply::redraw() } else { Reply::committed() };
        }
        self.message = Some(answer["error"].as_str().unwrap_or("Could not apply the detail").to_owned());
        Reply::redraw()
    }
}

impl Tool for JunctionTool {
    fn info(&self) -> &'static ToolInfo {
        &INFO
    }
    fn busy(&self) -> bool {
        !self.plies.is_empty()
    }
    fn state(&self) -> Json {
        let roles = if self.parts() {
            format!("ply {}", self.plies.len() + 1)
        } else {
            self.hover["label"].as_str().unwrap_or("").to_owned()
        };
        let mut chip = self.name().to_owned();
        for part in [roles.as_str(), self.fit_words()] {
            if !part.is_empty() {
                chip.push_str(" · ");
                chip.push_str(part);
            }
        }
        json!({"chip": chip, "prompt": self.prompt(), "detail": self.detail["uid"], "hover": self.hover,
               "hover_point": self.point, "fit": self.hover["fit"], "plies": self.plies.len()})
    }
    fn set(&mut self, key: &str, value: &Json) -> bool {
        match key {
            "preset" if value["primitive"] == "junction" => {
                self.detail = value.clone();
                self.auto = false;
                self.plies.clear();
                self.selection_read = false;
                self.hover = Json::Null;
                self.message = None;
                true
            }
            _ => false,
        }
    }
    fn preview(&self) -> Preview {
        let mut out = Preview::default();
        for line in self.hover["ghost"].as_array().into_iter().flatten() {
            if let (Some(a), Some(b)) = (super::json_p3(&line[0]), super::json_p3(&line[1])) {
                out.lines.push(Preview::rubber(a, b));
            }
        }
        out
    }
    fn event(&mut self, e: &ToolEvent, host: &mut dyn ToolHost) -> Reply {
        match e {
            ToolEvent::Activate => {
                self.armed = host.call("junction_selection", Json::Null);
                self.pack_hint = host.call("junction_pack_hint", Json::Null).as_str().map(str::to_owned);
                let d = host.call("junction_default", Json::Null);
                if !d.is_null() {
                    self.detail = d;
                    self.auto = true;
                    self.tried = None;
                }
            }
            ToolEvent::Cancel | ToolEvent::Deactivate => {
                self.cycling = Json::Null;
                self.plies.clear();
                self.selection_read = matches!(e, ToolEvent::Cancel);
                self.hover = Json::Null;
                self.message = None;
            }
            ToolEvent::Key { key, .. } if key.eq_ignore_ascii_case("l") => {
                host.call("junction_picker", self.hover["kind"].clone());
            }
            ToolEvent::Key { key, .. } if matches!(key.to_lowercase().as_str(), "down" | "arrowdown" | "key_down") => {
                let first = self.cycling.is_null() || (self.hover["key"].is_string() && self.cycling != self.hover["key"]);
                if self.hover["key"].is_string() {
                    self.cycling = self.hover["key"].clone();
                }
                let next = host.call("junction_cycle", json!({"key": self.cycling, "detail": self.uid(), "first":first}));
                if next.is_object() {
                    self.detail = next;
                    self.hover = Json::Null;
                    self.message = None;
                } else {
                    self.message = Some("No other detail fits this meeting".into());
                }
            }
            ToolEvent::Hover(p) => {
                self.message = None;
                self.point = p.world;
                if self.detail.is_null() {
                    // No detail yet: the meeting under the cursor, for ↓.
                    self.hover = host.call("junction_hover", json!({"px": p.px, "world": p.world, "detail": null}));
                    return Reply::redraw();
                }
                if self.parts() && self.plies.is_empty() && !self.selection_read {
                    self.selection_read = true;
                    let mut picked = host.call("junction_selection", Json::Null);
                    if !picked["placement"].is_string() {
                        picked = std::mem::take(&mut self.armed);
                    }
                    if picked["placement"].is_string() {
                        self.plies.push(json!({"placement": picked["placement"]}));
                    }
                }
                self.hover = if self.parts() {
                    host.call("junction_ply", json!({"px": p.px}))
                } else {
                    host.call("junction_hover", json!({"px": p.px, "world": p.world, "detail": self.detail}))
                };
                // A detail the tool chose that does not fit this meeting:
                // the first that does, looked for once per meeting.
                let key = self.hover["key"].as_str().map(str::to_owned);
                let fits = matches!(self.hover["fit"].as_str(), Some("match" | "skipped"));
                if self.auto && !self.parts() && !fits && key.is_some() && key != self.tried {
                    self.tried = key.clone();
                    let next = host.call("junction_cycle", json!({"key": key, "detail": self.uid()}));
                    if next.is_object() {
                        self.detail = next;
                        self.hover = host.call("junction_hover", json!({"px": p.px, "world": p.world, "detail": self.detail}));
                    }
                }
            }
            ToolEvent::Click(p) => {
                self.message = None;
                if self.detail.is_null() {
                    host.call("junction_picker", self.hover["kind"].clone());
                    return Reply::redraw();
                }
                if self.parts() {
                    let ply = host.call("junction_ply", json!({"px": p.px,"contact":true}));
                    if !ply["placement"].is_string() {
                        self.message = Some("Click a part or a member".into());
                        return Reply::redraw();
                    }
                    if self.plies.iter().any(|q| q["placement"] == ply["placement"]) {
                        return Reply::redraw();
                    }
                    let mut binding = json!({"placement": ply["placement"]});
                    if let Some(face) = ply["face"].as_str() {
                        binding["face"] = json!(face);
                    }
                    if let Some(first) = self.plies.first_mut() {
                        if first["surface"].is_null() {
                            first["surface"] = host.call("junction_selected_surface",first["placement"].clone());
                        }
                        let Some(gap) = ply_gap(&first["surface"], &ply["surface"]) else {
                            self.message = Some("Pick a flat face on each part".into());
                            return Reply::redraw();
                        };
                        if gap > 0.01 {
                                self.message = Some(if gap.is_finite() { format!("The picked faces are {gap:.1} mm apart") } else { "The picked faces are not parallel".into() });
                            return Reply::redraw();
                        }
                    }
                    binding["surface"] = ply["surface"].clone();
                    self.plies.push(binding);
                    if self.plies.len() == 2 {
                        for b in &mut self.plies { b.as_object_mut().unwrap().remove("surface"); }
                        let bindings = json!({"ply_1": self.plies[0], "ply_2": self.plies[1]});
                        self.plies.clear();
                        return self.apply(host, bindings, false, false);
                    }
                    return Reply::redraw();
                }
                let hover = host.call("junction_hover", json!({"px": p.px, "world": p.world, "detail": self.detail}));
                self.hover = hover.clone();
                let alt = p.mods.alt;
                match hover["fit"].as_str() {
                    Some("match" | "skipped") => return self.apply(host, hover["roles"].clone(), false, hover["repeat"] == true),
                    Some("near") | Some("other") if alt => return self.apply(host, hover["roles"].clone(), true, false),
                    _ => {}
                }
                self.message = Some(self.prompt());
            }
            _ => return Reply::ignored(),
        }
        Reply::redraw()
    }
}

#[cfg(test)]
mod default_tests {
    use super::*;

    #[derive(Default)]
    struct Host { cycles: usize }
    impl ToolHost for Host {
        fn run(&mut self, _c: &Command) -> Answer { Answer::default() }
        fn call(&mut self, verb: &str, args: Json) -> Json {
            match verb {
                "junction_default" => json!({"uid": "wall", "name": "Wall corner", "primitive": "junction", "values": {"meeting": "corner"}}),
                "junction_hover" => {
                    let fit = if args["detail"]["uid"] == "steel" { "match" } else { "other" };
                    json!({"key": "m1", "fit": fit})
                }
                "junction_cycle" => {
                    self.cycles += 1;
                    json!({"uid": "steel", "name": "End plate", "primitive": "junction", "values": {"meeting": "end"}})
                }
                _ => Json::Null,
            }
        }
    }

    #[test]
    fn unarmed_chip_names_the_meeting() {
        let t = JunctionTool { hover: json!({"kind":"end_face","fit":"other"}), ..Default::default() };
        assert!(t.state()["chip"].as_str().unwrap().contains("an end on a face"));
    }

    #[test]
    fn ply_contact_uses_finite_faces() {
        let flat = json!([[[0,0,0],[1,0,0],[0,1,0]]]);
        assert_eq!(ply_gap(&flat,&flat),Some(0.));
        assert_eq!(ply_gap(&flat,&json!([[[0,0,0.095],[1,0,0.095],[0,1,0.095]]])),Some(95.));
        assert!(ply_gap(&flat,&json!([[[2,0,0],[3,0,0],[2,1,0]]])).unwrap()>0.);
    }

    #[test]
    fn a_default_detail_gives_way_to_one_that_fits_the_meeting() {
        // After wall corners the tool armed Wall corner on a steel meeting
        // (garage demo): its own choice now switches once to a fitting one.
        let mut t = JunctionTool::default();
        let mut h = Host::default();
        t.event(&ToolEvent::Activate, &mut h);
        assert_eq!(t.uid(), "wall");
        let at = Pointer { world: Some([0., 0., 0.]), ..Default::default() };
        t.event(&ToolEvent::Hover(at.clone()), &mut h);
        assert_eq!(t.uid(), "steel");
        assert_eq!(t.hover["fit"], "match");
        t.event(&ToolEvent::Hover(at.clone()), &mut h);
        assert_eq!(h.cycles, 1, "looked for once per meeting");
        // A detail picked by hand stays, fit or not.
        assert!(t.set("preset", &json!({"uid": "wall", "primitive": "junction", "values": {"meeting": "corner"}})));
        t.event(&ToolEvent::Hover(at), &mut h);
        assert_eq!(t.uid(), "wall");
    }
}
