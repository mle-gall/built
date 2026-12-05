use super::{choice_label, label, select_key, send};
use crate::ui::{kit, tokens};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// The rule a Repeat switches to, laying out what it has now: the same
/// copies over the same extent (council FL4); Count keeps the step.
fn switched_rule(row: &Value, rule: &str) -> Value {
    let copies = row["copies"].as_u64().unwrap_or(0);
    let extent = row["extent"].as_f64().filter(|e| *e > 0.);
    match (rule, extent) {
        (_, Some(e)) if copies > 0 => {
            let step = (e / copies as f64 * 10.).round() / 10.;
            match rule {
                "count" => json!({"count": copies, "step": e / copies as f64}),
                "divide" => json!({"divide": copies}),
                _ => json!({(rule): step}),
            }
        }
        ("count" | "divide", _) => json!({(rule): 4}),
        _ => json!({(rule): 600}),
    }
}

/// Keep the draft across frames and commit the complete number as one edit.
fn number(ui: &mut egui::Ui, title: &str, key: impl std::hash::Hash, old: f64, unit: &str) -> Option<f64> {
    let mut result = None;
    kit::property_control(ui, title, |ui| {
        let id = ui.make_persistent_id(key);
        let mut value = ui.data(|d| d.get_temp(id)).unwrap_or(old);
        let response = ui.add(kit::number(&mut value, unit));
        if response.changed() {
            ui.data_mut(|d| d.insert_temp(id, value));
        }
        if response.drag_stopped() || response.lost_focus()
            || (response.changed() && !response.has_focus() && !response.dragged())
        {
            ui.data_mut(|d| d.remove::<f64>(id));
            if value != old { result = Some(value); }
        }
    });
    result
}

#[derive(Default)]
pub(super) struct Records {
    pub(super) editor: super::record_editor::Editor,
    pub rows: BTreeMap<Vec<String>, Row>,
    sweep:Value,
    cuts:Value,
    junction:Value,
    repeat:Value,
    sweep_editable:bool,
    total: usize,
    writable: Vec<String>,
    set_name: String,
    property_name: String,
    property_value: String,
    property_kind: String,
    error: String,
}
#[derive(Default)]
pub(super) struct Row {
    value: Value,
    mixed: bool,
    count: usize,
    owner: String,
    targets: Vec<String>,
    draft: String,
    editing: bool,
    kind: String,
}

impl Records {
    pub fn new(data: &Value, selection_count: usize) -> Self {
        let mut result = Self::default();
        for object in data.as_array().into_iter().flatten() {
            if selection_count==1{
                result.sweep=object["sweep"].clone();
                result.repeat=object["repeat"].clone();
                result.cuts=object["cut_rows"].clone();
                result.junction=object["junction"].clone();
                result.sweep_editable=object["editable"]==true;
            }
            result.total += 1;
            if object["editable"] == true {
                result.writable.push(label(&object["uid"]).into());
            }
            for f in object["fields"].as_array().into_iter().flatten() {
                let path = f["path"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| label(v).to_owned())
                    .collect();
                let r = result.rows.entry(path).or_insert_with(|| Row {
                    value: f["value"].clone(),
                    owner: label(&f["owner"]).into(),
                    kind: label(&f["kind"]).into(),
                    ..Default::default()
                });
                r.count += 1;
                r.mixed |= r.value != f["value"];
                if r.owner != label(&f["owner"]) {
                    r.owner = "Mixed sources".into();
                }
                if f["editable"] == true && r.kind == label(&f["kind"]) {
                    r.targets.push(label(&object["uid"]).into());
                }
            }
        }
        result.total = result.total.max(selection_count);
        for r in result.rows.values_mut() {
            r.mixed |= r.count != result.total;
            r.draft = if r.mixed {
                String::new()
            } else {
                r.value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| r.value.to_string())
            };
        }
        result
    }

    pub fn driven(&self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        let row = &self.repeat;
        if !self.sweep["path"]["along"].is_object() && !row["selected_copy"].is_string()
            && !row["manual"].is_object() {
            return;
        }
        ui.add_enabled_ui(self.sweep_editable, |ui| {
            if self.sweep["path"]["along"].is_object() {
                let manual = &self.sweep["manual"]["outline"];
                let source = if manual.is_object() { crate::ui::tr("Your outline") }
                    else if self.sweep["path"]["along"]["face"] == "over" { crate::ui::tr("From supporting members") }
                    else { crate::ui::tr("From member run") };
                kit::property_control(ui, "Outline", |ui| {
                    let names: Vec<_> = self.sweep["outline_sources"].as_array().into_iter()
                        .flatten().filter_map(Value::as_str).collect();
                    ui.label(source).on_hover_text(names.join(", "));
                });
                if manual["review"] == true {
                    ui.label(crate::ui::tr("Source changed · your outline kept"));
                }
                if let Some(sketch) = self.sweep["profile"]["sketch"].as_str().filter(|_| self.sweep["path"]["depth"].is_number()) {
                    if kit::quiet(ui,"Edit outline").clicked() { send(out,"sweep.outline",json!(sketch)); }
                } else if kit::quiet(ui, "Edit outline").clicked() {
                    send(out, "sweep.path", self.sweep["owner"].clone());
                }
                if manual.is_object() {
                    let available = self.sweep["outline_sources"].as_array().zip(
                        self.sweep["path"]["along"]["members"].as_array()
                    ).is_none_or(|(sources, members)| sources.len() == members.len());
                    ui.add_enabled_ui(available, |ui| {
                        if kit::quiet(ui, "Follow source").on_disabled_hover_text(crate::ui::tr("Restore the missing source first")).clicked() {
                            send(out, "sweep.field", json!([self.sweep["owner"], "driven_edit", {"follow": "outline"}]));
                        }
                    });
                }
            }
            if let Some(uid) = row["selected_copy"].as_str() {
                // This copy's own position, and nothing about the others
                // (council E15).
                let manual = &row["manual"][uid];
                let review = manual["review"] == true;
                kit::property_control(ui, "Position", |ui| {
                    ui.label(if review { crate::ui::tr("Station changed · review") }
                        else if manual["position"].is_array() { crate::ui::tr("Your position") } else { crate::ui::tr("From Repeat") });
                });
                for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
                    if let Some(metres) = row["copy_position"][i].as_f64() {
                        if let Some(mm) = number(ui, axis, (uid, axis), metres * 1000., " mm") {
                            let mut next = row.clone();
                            let mut position = row["copy_position"].clone();
                            position[i] = json!(mm / 1000.);
                            next["driven_edit"] = json!({"set_position": {"copy": uid, "position": position}});
                            send(out, "repeat.edit", next);
                        }
                    }
                }
                if review && manual["position"].is_array() && kit::quiet(ui, "Use saved position").clicked() {
                    let mut next = row.clone();
                    next["driven_edit"] = json!({"use_saved_position": uid});
                    send(out, "repeat.edit", next);
                }
                if manual["position"].is_array() && kit::quiet(ui, "Follow source").clicked() {
                    let mut next = row.clone();
                    next["driven_edit"] = json!({"follow": uid});
                    send(out, "repeat.edit", next);
                }
            } else if let Some(edits) = row["edits"].as_array().filter(|e| !e.is_empty()) {
                // The Repeat: each copy placed by hand, by its station and
                // source, so an edit is never cleared for the wrong copy.
                let source = row["source_name"].as_str().filter(|s| !s.is_empty()).unwrap_or("the source");
                for edit in edits {
                    let Some(uid) = edit["copy"].as_str() else { continue };
                    let name = match edit["station"].as_u64() {
                        Some(k) => format!("{} {k} · {}", crate::ui::tr("Copy"), source),
                        None => format!("{} · {}", crate::ui::tr("A copy"), source),
                    };
                    ui.push_id(uid, |ui| {
                        let review = edit["review"] == true;
                        kit::property_control(ui, &name, |ui| {
                            ui.label(if review { crate::ui::tr("Station changed · review") } else if edit["position"].is_array() { crate::ui::tr("Your position") } else { crate::ui::tr("Set here") });
                        });
                        if let Some(v) = edit["position"].as_array().filter(|_| review) {
                            let at = format!("{:.0}, {:.0}, {:.0} mm", v[0].as_f64().unwrap_or_default()*1000., v[1].as_f64().unwrap_or_default()*1000., v[2].as_f64().unwrap_or_default()*1000.);
                            ui.add(egui::Label::new(egui::RichText::new(at).font(tokens::meta()).color(tokens::DIM)));
                        }
                        if review && edit["present"] == true && kit::quiet(ui, if edit["position"].is_array() { "Use saved position" } else { "Use saved values" }).clicked() {
                            let mut next = row.clone();
                            next["driven_edit"] = json!({"use_saved_position": uid});
                            send(out, "repeat.edit", next);
                        }
                        if kit::quiet(ui, if review && edit["position"].is_array() { "Clear position edit" } else { "Follow source" }).clicked() {
                            let mut next = row.clone();
                            next["driven_edit"] = json!({"follow": uid});
                            send(out, "repeat.edit", next);
                        }
                    });
                }
            }
            if row["selected_copy"].is_string() && kit::quiet(ui, "Edit the original").clicked() {
                send(out, "repeat.source", row["source_path"].clone());
            }
        });
    }

    pub fn draw(
        &mut self,
        ui: &mut egui::Ui,
        out: &mut Vec<String>,
        layers: &mut Vec<egui::Id>,
        measured: &[(String, String)],
    ) {
        self.draw_rest(ui, out, layers, measured);
    }

    /// A Repeat's record (rule, count or spacing, copies, Edit the original):
    /// with the identity and type, never under Export details, where a
    /// person changing a Repeat's count would not look.
    pub fn repeat(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>, layers: &mut Vec<egui::Id>) {
        if self.repeat.is_object() {
            let row = &self.repeat;
            kit::disclosure(ui, "repeat record", "Repeat", true, |ui| {
                if let Some(names) = row["breadcrumb"].as_array().filter(|names| names.len() > 1) {
                    ui.label(
                        names
                            .iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(" › "),
                    );
                }
                if let Some(name) = row["repeat_preset"]["name"].as_str() {
                    kit::property_control(ui, "Preset", |ui| {
                        ui.label(name);
                    });
                }
                let n = |key: &str| row[key].as_u64().unwrap_or(0) as usize;
                ui.label(format!(
                    "{} · {}",
                    built_types::words::count(n("copies"), "copy", "copies"),
                    built_types::words::counted(n("distinct"), "distinct part")
                ));
                ui.add_enabled_ui(self.sweep_editable, |ui| {
                    let rules = ["count", "spacing", "divide", "fit_max"];
                    let names = ["Count", "Spacing", "Divide", "Fit ≤"];
                    let current = rules
                        .iter()
                        .position(|k| row["rule"][*k].is_number())
                        .unwrap_or(0);
                    kit::property_control(ui, "Rule", |ui| {
                        let (choice, popup) =
                            kit::select(ui, "repeat rule", names[current], &names);
                        layers.extend(popup);
                        if let Some(i) = choice {
                            let mut next = row.clone();
                            next["rule"] = switched_rule(row, rules[i]);
                            send(out, "repeat.edit", next);
                        }
                    });
                    let key = rules[current];
                    let old = row["rule"][key].as_f64().unwrap_or(1.);
                    kit::property_control(ui, names[current], |ui| {
                        let id = ui.make_persistent_id(("repeat value", row["uid"].as_str(), key));
                        let mut n = ui.data(|d| d.get_temp(id)).unwrap_or(old);
                        let r = ui.add(kit::number(
                            &mut n,
                            if current % 2 == 0 {
                                ""
                            } else if row["run"]["polar"].is_object() {
                                "°"
                            } else {
                                " mm"
                            },
                        ));
                        if r.changed() {
                            ui.data_mut(|d| d.insert_temp(id, n));
                        }
                        if r.drag_stopped() || r.lost_focus() {
                            ui.data_mut(|d| d.remove::<f64>(id));
                            if old != n && n > 0. {
                                let mut next = row.clone();
                                next["rule"][key] = if current % 2 == 0 {
                                    json!(n.round() as u64)
                                } else {
                                    json!(n)
                                };
                                send(out, "repeat.edit", next);
                            }
                        }
                    });
                    // What the copies are laid over (council FL4).
                    if let Some(extent) = row["extent"].as_f64() {
                        let polar = row["run"]["polar"].is_object();
                        kit::prop_row(ui, "Extent", &if polar { format!("{extent:.1}°") } else { format!("{} mm", built_types::show_number((extent * 10.).round() / 10.)) });
                    }
                    // A detail its source has at one meeting, which its
                    // copies lack until it goes along the Repeat (FL3).
                    for d in row["source_details"].as_array().into_iter().flatten() {
                        let name = d["name"].as_str().unwrap_or("Detail");
                        ui.push_id(("source detail", d["junction"].as_str()), |ui| {
                            ui.add(egui::Label::new(egui::RichText::new(format!("{name} {}", crate::ui::tr("is on the source only")))
                                .font(tokens::meta()).color(tokens::WARN)).wrap());
                            if kit::quiet(ui, "Apply along…").clicked() {
                                send(out, "repeat.along", json!({"repeat": row["uid"], "junction": d["junction"]}));
                            }
                        });
                    }
                    for (field, title, options) in [
                        ("adapt", "Copies", &["auto", "identical", "adaptive"][..]),
                        (
                            "orientation",
                            "Orientation",
                            &["fixed", "follow", "alternate"][..],
                        ),
                    ] {
                        if field == "adapt" && row["can_adapt"] != true {
                            continue;
                        }
                        kit::property_control(ui, title, |ui| {
                            let current = row[field].as_str().unwrap_or(
                                if field == "orientation" && row["run"]["polar"].is_object() {
                                    "follow"
                                } else {
                                    options[0]
                                },
                            );
                            if let Some(i) = select_key(ui, field, current, options, layers) {
                                let mut next = row.clone();
                                next[field] = json!(options[i]);
                                send(out, "repeat.edit", next);
                            }
                        });
                    }
                    if let Some(hosts) = row["between_options"].as_array().filter(|h| !h.is_empty())
                    {
                        let names: Vec<_> = hosts
                            .iter()
                            .map(|h| h[1].as_str().unwrap_or("Repeat"))
                            .collect();
                        kit::property_control(ui, "Between", |ui| {
                            let current = hosts
                                .iter()
                                .position(|h| h[0] == row["run"]["between"])
                                .map(|i| names[i])
                                .unwrap_or("Choose Repeat…");
                            let (choice, popup) =
                                kit::select(ui, "between repeat", current, &names);
                            layers.extend(popup);
                            if let Some(i) = choice {
                                let mut next = row.clone();
                                next["run"] = json!({"between":hosts[i][0]});
                                send(out, "repeat.edit", next);
                            }
                        });
                    }
                    if row["selected_copy"].is_null() && kit::quiet(ui, "Edit the original").clicked() {
                        send(out, "repeat.source", row["source_path"].clone());
                    }
                    if kit::quiet(ui, "Edit run").clicked() {
                        send(out, "repeat.run", row.clone());
                    }
                    if kit::quiet(ui, "Release").clicked() {
                        send(out, "repeat.release", row["uid"].clone());
                    }
                    kit::disclosure(ui, "repeat ends", "Ends and skips", false, |ui| {
                        let polar = row["run"]["polar"].is_object();
                        let measure = row["measure"].as_str().unwrap_or("pitch");
                        if !polar {
                            kit::property_control(ui, "Measure", |ui| {
                                let options = ["pitch", "gap"];
                                if let Some(i) = select_key(ui, "repeat measure", measure, &options, layers) {
                                    let mut next = row.clone();
                                    next["measure"] = json!(options[i]);
                                    send(out, "repeat.edit", next);
                                }
                            });
                        }
                        for (key, title, flag, default) in [
                            ("start", "Start inset", "at_start", false),
                            ("end", "End inset", "at_end", true),
                        ] {
                            kit::property_control(ui, title, |ui| {
                                let old = row["ends"][key].as_f64().unwrap_or(0.);
                                let id = ui.make_persistent_id(("repeat inset", row["uid"].as_str(), key));
                                let mut n = ui.data(|d| d.get_temp(id)).unwrap_or(old);
                                let response = ui.add(kit::number(&mut n, if polar { "°" } else { " mm" }));
                                if response.changed() {
                                    ui.data_mut(|d| d.insert_temp(id, n));
                                }
                                if response.drag_stopped() || response.lost_focus() {
                                    ui.data_mut(|d| d.remove::<f64>(id));
                                    if n >= 0. && n != old {
                                        let mut next = row.clone();
                                        next["ends"][key] = json!(n);
                                        send(out, "repeat.edit", next);
                                    }
                                }
                            });
                            let mut include = row["ends"][flag].as_bool().unwrap_or(default);
                            if ui.checkbox(&mut include, if default { "Include end" } else { "Include start" }).changed() {
                                let mut next = row.clone();
                                next["ends"][flag] = json!(include);
                                send(out, "repeat.edit", next);
                            }
                        }
                        for (index, skip) in row["skips"].as_array().into_iter().flatten().enumerate() {
                            ui.horizontal(|ui| {
                                let at = skip["at"].as_f64().unwrap_or_default();
                                let unit = if polar { "°" } else { " mm" };
                                let from = skip["from"].as_str().unwrap_or("start");
                                ui.label(format!("{at:.1}{unit} · {}", choice_label(from)));
                                if kit::quiet(ui, "Restore copy").clicked() {
                                    let mut next = row.clone();
                                    next["skips"].as_array_mut().unwrap().remove(index);
                                    send(out, "repeat.edit", next);
                                }
                            });
                        }
                    });
                });
            });
        }
    }

    fn draw_rest(
        &mut self,
        ui: &mut egui::Ui,
        out: &mut Vec<String>,
        layers: &mut Vec<egui::Id>,
        measured: &[(String, String)],
    ) {
        if let Some(row)=self.sweep.as_object(){
            kit::disclosure(ui,"sweep record","Sweep",true,|ui|{
                let property = |ui: &mut egui::Ui, name: &str, value: &str| {
                    kit::property_control(ui, name, |ui| { ui.label(value); });
                };
                let owner=&self.sweep["owner"];
                ui.add_enabled_ui(self.sweep_editable,|ui|{
                    for (key,title,display) in [("preset","Preset","preset"),("profile","Profile","profile_name")]{
                        let entries:Vec<_>=self.sweep[format!("{key}_options")].as_array().into_iter().flatten()
                            .filter(|p|key!="preset" || p["preset"]["primitive"]=="sweep").collect();
                        let names:Vec<_>=entries.iter().map(|p|label(&p["name"])).collect();
                        kit::property_control(ui,title,|ui|{
                            // Rows converted from older files name their preset by its id.
                            let shown=self.sweep[display].as_str().map(|v|{
                                let id_like=v.len()>=12 && v.chars().all(|c|c.is_ascii_hexdigit());
                                if !id_like{return v.to_owned();}
                                entries.iter().find(|p|p["preset"]["uid"]==v || p["key"]==v).map(|p|label(&p["name"]).to_owned()).unwrap_or_default()
                            }).filter(|v|!v.is_empty()).unwrap_or_else(||crate::ui::tr("Choose…"));
                            let (choice,popup)=kit::select(ui,key,&shown,&names);
                            layers.extend(popup);
                            if let Some(i)=choice{
                                let p=entries[i];
                                let val=if key=="preset"{p["preset"].clone()}else if let Some(d)=p.get("sketch"){
                                    if p["key"].as_str().is_some_and(|k|k.starts_with("sketch:")){json!({"sketch":d["uid"]})}else{json!({"drawing":d})}
                                }else{json!({"library":p["key"]})};
                                send(out,"sweep.field",json!([owner,key,val]));
                            }
                        });
                    }
                    kit::property_control(ui,"Attachment",|ui|{
                        let names=["centre","bottom","bottom_left","left","top_left","top","top_right","right","bottom_right"];
                        if let Some(i)=select_key(ui,"sweep attachment",label(&self.sweep["attachment"]),&names,layers){send(out,"sweep.field",json!([owner,"attachment",names[i]]));}
                    });
                    kit::property_control(ui,"Rotation",|ui|{
                        let id=ui.make_persistent_id(("sweep rotation",owner.as_str()));
                        let old=self.sweep["rotation"].as_f64().unwrap_or(0.);
                        let mut value=ui.data(|d|d.get_temp(id)).unwrap_or(old);
                        let response=ui.add(kit::number(&mut value,"°"));
                        if response.changed(){ui.data_mut(|d|d.insert_temp(id,value));}
                        if response.drag_stopped() || response.lost_focus() || (response.changed() && !response.has_focus() && !response.dragged()){
                            ui.data_mut(|d|d.remove::<f64>(id));
                            if value!=old{send(out,"sweep.field",json!([owner,"rotation",value]));}
                        }
                    });
                    kit::property_control(ui,"Mirror",|ui|{
                        let mut on=self.sweep["mirror"]==true;
                        if kit::toggle(ui,&mut on,"Mirror section").clicked(){send(out,"sweep.field",json!([owner,"mirror",on]));}
                    });
                    // An extrusion (a slab, a pad): its thickness and the
                    // profile of its edge.
                    if let Some(depth)=self.sweep["path"]["depth"].as_f64(){
                        // A rectangular outline is two numbers.
                        let params=&self.sweep["profile"]["params"];
                        if let (Some(w),Some(h),false)=(params["width"].as_f64(),params["height"].as_f64(),self.sweep["profile"]["sketch"].is_string()){
                            let resize=|out:&mut Vec<String>,w:f64,h:f64|{
                                let mut profile=self.sweep["profile"].clone();
                                profile["params"]["width"]=json!(w);
                                profile["params"]["height"]=json!(h);
                                send(out,"sweep.field",json!([owner,"profile",profile]));
                            };
                            if let Some(v)=number(ui,"Width",("sweep outline width",owner.as_str()),w," mm"){if v>0.{resize(out,v,h);}}
                            if let Some(v)=number(ui,"Length",("sweep outline length",owner.as_str()),h," mm"){if v>0.{resize(out,w,v);}}
                        }
                        if let Some(v)=number(ui,"Thickness",("sweep depth",owner.as_str()),depth," mm"){
                            if v>0.{send(out,"sweep.field",json!([owner,"depth",v]));}
                        }
                        let edge=&self.sweep["edge"];
                        let shapes=["square","chamfer","round","step","downstand"];
                        let names=["Square","Chamfered","Rounded","Stepped","Edge beam"];
                        let at=shapes.iter().position(|s|edge["shape"]==*s).unwrap_or(0);
                        let size=edge["size"].as_f64().unwrap_or(50.);
                        let reach=edge["depth"].as_f64().filter(|d|*d>0.).unwrap_or(size.abs());
                        // Which end face the edge meets, in the slab's own words.
                        let down=self.sweep["path"]["dir"][2].as_f64().unwrap_or(0.);
                        let sides=if down< -0.5{["Top","Bottom","Both"]}else if down>0.5{["Bottom","Top","Both"]}else{["Near face","Far face","Both"]};
                        let side_keys=["start","end","both"];
                        let side=side_keys.iter().position(|k|edge["side"]==*k).unwrap_or(0);
                        let set=|out:&mut Vec<String>,shape:&str,size:f64,reach:f64,side:&str|{
                            let value=if shape=="square"{Value::Null}else{json!({"shape":shape,"size":size,"depth":reach,"side":side})};
                            send(out,"sweep.field",json!([owner,"edge",value]));
                        };
                        kit::property_control(ui,"Edge",|ui|{
                            let (choice,popup)=kit::select(ui,"sweep edge",names[at],&names);
                            layers.extend(popup);
                            if let Some(i)=choice{
                                // An edge beam hangs under the far face; the others start at the drawn one.
                                let side=if shapes[i]=="downstand"{"end"}else if edge["shape"]=="downstand"{"start"}else{side_keys[side]};
                                // A beam and a chamfer are not the same size: each kind starts from its own.
                                let kept=edge.is_object() && (shapes[i]=="downstand")==(edge["shape"]=="downstand");
                                let (size,reach)=if kept{(size,reach)}else if shapes[i]=="downstand"{(300.,300.)}else{(50.,50.)};
                                set(out,shapes[i],size,reach,side);
                            }
                        });
                        if at>0{
                            if let Some(v)=number(ui,if shapes[at]=="downstand"{"Beam width"}else{"Edge size"},("sweep edge size",owner.as_str()),size," mm"){
                                if v!=0.{set(out,shapes[at],v,reach,side_keys[side]);}
                            }
                            if let Some(v)=number(ui,if shapes[at]=="downstand"{"Beam depth"}else{"Edge depth"},("sweep edge depth",owner.as_str()),reach," mm"){
                                if v>0.{set(out,shapes[at],size,v,side_keys[side]);}
                            }
                            if shapes[at]!="downstand"{
                                kit::property_control(ui,"Edge at",|ui|{
                                    let (choice,popup)=kit::select(ui,"sweep edge side",sides[side],&sides);
                                    layers.extend(popup);
                                    if let Some(i)=choice{set(out,shapes[at],size,reach,side_keys[i]);}
                                });
                            }
                        }
                    }
                    // Sized from a host member: what follows it, and a way out.
                    if let Some(values)=self.sweep["fit"]["values"].as_object().filter(|v|!v.is_empty()){
                        let host=self.sweep["fit_host"].as_str().unwrap_or("its host");
                        let words:Vec<String>=values.iter().map(|(field,e)|{
                            let name=match field.as_str(){"profile.params.width"=>"width","profile.params.height"=>"depth","path.depth"=>"thickness","shift.x"|"shift.y"=>"position",other=>other.rsplit('.').next().unwrap_or(other)};
                            format!("{name} = {}",e.as_str().unwrap_or("").replace("host.",""))
                        }).collect();
                        kit::property_control(ui,"Sized from",|ui|{ui.label(host).on_hover_text(words.join("\n"));});
                        for line in &words{
                            ui.label(egui::RichText::new(line).small().weak());
                        }
                        if kit::quiet(ui,"Keep these sizes").on_hover_text("Stop following the host: the sizes stay as they are").clicked(){
                            send(out,"sweep.field",json!([owner,"fit",Value::Null]));
                        }
                    }
                });
                if let Some(state)=row.get("state").and_then(Value::as_str){property(ui,"State",&choice_label(state));}
                if let Some(path) = self.sweep["resolved_points"].as_array() {
                    let count = path.len().saturating_sub(1) + usize::from(self.sweep["path"]["closed"] == true);
                    property(ui, "Path", &built_types::words::counted(count as usize, "span"));
                    if path.len()>2{
                        let current=usize::from(self.sweep["corner"]=="butt");
                        let mut selected=current;
                        ui.add_enabled_ui(self.sweep_editable,|ui|ui.horizontal(|ui|{
                            ui.label("Corner");
                            kit::choice(ui,"sweep corner",&mut selected,&["Mitre","Butt"]);
                        }));
                        if current!=selected{send(out,if selected==1{"sweep.butt"}else{"sweep.mitre"},self.sweep["owner"].clone());}
                    }
                }
                ui.add_enabled_ui(self.sweep_editable,|ui|ui.horizontal(|ui|{
                    if self.sweep["path"]["points"].is_array() && kit::quiet(ui,"Edit path").clicked(){
                        send(out,"sweep.path",self.sweep["owner"].clone());
                    }
                    if kit::quiet(ui,"Release").clicked(){send(out,"sweep.release",self.sweep["owner"].clone());}
                }));
            });
        }
        if let Some(cuts)=self.cuts.as_array().filter(|v|!v.is_empty()){
            kit::disclosure(ui,"cut record","Cuts",true,|ui|{
                for cut in cuts{
                    let kind=cut["cutter"].as_object().and_then(|c|c.keys().next()).map(|k|choice_label(k)).unwrap_or_else(||crate::ui::tr("Cut"));
                    let title=format!("{} · {kind}",cut["name"].as_str().map(str::to_owned).unwrap_or_else(||choice_label(cut["operation"].as_str().unwrap_or("subtract"))));
                    kit::property_control(ui,&title,|ui|{
                        let on=cut["on"]!=false;
                        ui.add_enabled_ui(self.sweep_editable,|ui|{
                            let (rect,eye)=ui.allocate_exact_size(egui::vec2(20.,20.),egui::Sense::click());
                            kit::paint_eye(ui,rect,on);
                            if eye.on_hover_text("Enable or disable cut").clicked(){
                                let mut edited=cut.clone();edited["on"]=json!(!on);
                                send(out,"cut.edit",edited);
                            }
                        });
                        ui.add_enabled_ui(self.sweep_editable,|ui|{
                            if kit::quiet(ui,"Release").on_hover_text("Bake through this cut").clicked(){send(out,"cut.release",cut["uid"].clone());}
                        });
                        if let Some(state)=cut["state"].as_str().filter(|s|*s!="ok"){ui.label(choice_label(state));}
                    });
                }
            });
        }
        kit::disclosure(ui, "record identity", "Identity", true, |ui| {
            self.editor.identity(ui, out, layers)
        });
        let ready = self.editor.ready();
        kit::disclosure(ui, "record psets", "Property sets", false, |ui| {
            ui.add_enabled_ui(ready, |ui| self.properties(ui, out))
        });
        kit::disclosure(ui, "record quantities", "Quantities", false, |ui| {
            for (unit, total) in measured {
                kit::prop_row(ui, &format!("Measured · {unit}"), total);
            }
            ui.add_enabled_ui(ready && !self.writable.is_empty(), |ui| {
                self.editor.quantities(ui, out)
            })
        });
        kit::disclosure(
            ui,
            "record classifications",
            "Classifications",
            false,
            |ui| {
                ui.add_enabled_ui(ready && !self.writable.is_empty(), |ui| {
                    self.editor.classifications(ui, out)
                })
            },
        );
    }
    /// The junction record (docs/junctions.md §6.1, §11): status with its
    /// ways out, roles with Swap, "All N · This one", parameters with their
    /// relation and amber overrides, parts, and the use's actions.
    pub(super) fn junction_record(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>, layers: &mut Vec<egui::Id>) {
        if !self.junction.is_object() {
            return;
        }
        let j = self.junction.clone();
        let uid = j["uid"].clone();
        let uses = j["uses"].as_u64().unwrap_or(0);
        let editable = self.sweep_editable || !self.writable.is_empty();
        kit::disclosure(ui, "junction record", "Junction", true, |ui| {
            let name = j["detail"]["name"].as_str().unwrap_or("Custom junction");
            kit::inspector_title(ui, name, &if j["detail"].is_null() { "Custom".to_string() } else if uses == 1 { "1 use".to_string() } else { format!("{uses} uses") });
            let (status, tone) = match j["state"].as_str().unwrap_or("") {
                "ok" if j["forced"] == true => ("custom fit · outside its rule".to_string(), tokens::WARN),
                "ok" => ("fits".to_string(), tokens::OK),
                "outside" => ("outside the rule".to_string(), tokens::WARN),
                "failed" => ("failed".to_string(), tokens::WARN),
                "lost" => ("lost: a member is gone".to_string(), tokens::WARN),
                other => (choice_label(other), tokens::DIM),
            };
            kit::property_control(ui, "Status", |ui| kit::status_chip(ui, &status, tone));
            let reason = &j["reason"];
            let heading = reason["criterion"].as_str().map(built_types::problems::heading);
            if let Some(words) = reason["words"].as_str().or(reason["message"].as_str()).or(heading.as_deref()) {
                ui.add(egui::Label::new(words).wrap());
            }
            if j["state"] == "outside" && j["meeting"] != "interaction" {
                ui.horizontal(|ui| {
                    if (!reason["widen_to"].is_null() || (reason.get("widen_to").is_none() && matches!(reason["criterion"].as_str(), Some("angle" | "size" | "profile")))) && kit::quiet(ui, "Widen the detail").clicked() { send(out, "junction.widen", uid.clone()); }
                    if kit::quiet(ui, "Keep as custom").clicked() { send(out, "junction.detach", uid.clone()); }
                });
            }
            if let Some(parent) = j["parent"].as_object() {
                kit::prop_row(ui, "Inside", parent.get("name").and_then(Value::as_str).unwrap_or("junction"));
            }
            if j["stations"].is_number() {
                kit::prop_row(ui, "Along the Repeat", &format!("{} meetings", j["stations"]));
            }
            for (i, role) in j["roles"].as_array().into_iter().flatten().enumerate() {
                let label = role["role_label"].as_str().unwrap_or_else(|| match role["role"].as_str().unwrap_or("") { "main" => "Main", "joining" => "Joining", r => r });
                kit::property_control(ui, label, |ui| {
                    let words: Vec<&str> = ["name", "profile", "how"].iter().filter_map(|k| role[*k].as_str()).filter(|w| !w.is_empty()).collect();
                    ui.label(egui::RichText::new(words.join(" · ")).font(tokens::meta()).color(tokens::INK_2));
                    if i == 0 && editable && j["meeting"] != "interaction" && kit::row_link(ui, "Swap").clicked() { send(out, "junction.swap", uid.clone()); }
                });
            }
            let id = ui.make_persistent_id(("junction scope", uid.as_str()));
            let mut this_one = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
            if !j["detail"].is_null() && uses > 1 {
                let all = format!("All {uses}");
                if let Some(i) = kit::segmented(ui, &[all.as_str(), "This one"], usize::from(this_one), ui.available_width().min(220.)) {
                    this_one = i == 1;
                    ui.data_mut(|d| d.insert_temp(id, this_one));
                }
            }
            let scope = if this_one || j["detail"].is_null() { "one" } else { "all" };
            for p in j["params"].as_array().into_iter().flatten() {
                let key = p["key"].as_str().unwrap_or("");
                let overridden = !p["override"].is_null();
                let label = format!("{}{}", if overridden { "● " } else { "" }, p["name"].as_str().unwrap_or(key));
                if let Some(choices) = p["choices"].as_array() {
                    let names: Vec<_> = choices.iter().filter_map(Value::as_str).collect();
                    kit::property_control(ui, &label, |ui| {
                        ui.add_enabled_ui(editable, |ui| {
                            let (selected, popup) = kit::select(ui, key, p["value"].as_str().unwrap_or(""), &names);
                            layers.extend(popup);
                            if let Some(i) = selected {
                                send(out, "junction.param", json!({"uid": uid, "key": key, "value": names[i], "scope": scope}));
                            }
                        });
                    });
                    continue;
                }
                if p["switch"] == true {
                    let mut on = p["value"].as_f64().unwrap_or(0.) != 0.;
                    kit::property_control(ui, &label, |ui| {
                        ui.add_enabled_ui(editable, |ui| {
                            let word = if on { "On" } else { "Off" };
                            if kit::toggle(ui, &mut on, word).changed() {
                                send(out, "junction.param", json!({"uid": uid, "key": key, "value": if on { 1. } else { 0. }, "scope": scope}));
                            }
                        });
                        if overridden {
                            ui.label(egui::RichText::new("this one").font(tokens::meta()).color(tokens::WARN));
                        }
                    });
                    continue;
                }
                kit::property_control(ui, &label, |ui| {
                    let before = p["value"].as_f64().unwrap_or(0.);
                    // The draft lives in memory while the field is edited.
                    let draft = ui.make_persistent_id(("junction value", uid.as_str(), key));
                    let mut v = ui.data(|d| d.get_temp(draft)).unwrap_or(before);
                    ui.add_enabled_ui(editable && p["derived"] != true, |ui| {
                        let r = ui.add(kit::number(&mut v, match p["unit"].as_str() { Some("count") => "", u => u.unwrap_or("mm") }));
                        if r.changed() {
                            ui.data_mut(|d| d.insert_temp(draft, v));
                        }
                        if r.lost_focus() || r.drag_stopped() {
                            ui.data_mut(|d| d.remove::<f64>(draft));
                            if (v - before).abs() > 1e-9 {
                                send(out, "junction.param", json!({"uid": uid, "key": key, "value": v, "scope": scope}));
                            }
                        }
                    });
                    if let Some(rel) = p["relation"].as_str().filter(|r| !r.is_empty() && !overridden) {
                        ui.label(egui::RichText::new(rel).font(tokens::meta()).color(tokens::ACCENT));
                    }
                    if overridden {
                        ui.label(egui::RichText::new("this one").font(tokens::meta()).color(tokens::WARN));
                    } else if p["overridden_uses"].as_u64().unwrap_or(0) > 0 && scope == "all" {
                        ui.label(egui::RichText::new(format!("{} own", p["overridden_uses"])).font(tokens::meta()).color(tokens::DIM));
                    }
                });
            }
            let contents = j["contents"].as_array().cloned().unwrap_or_default();
            if !contents.is_empty() {
                kit::caption(ui, &format!("Parts · {}", contents.len()));
                for c in &contents {
                    let class = c["class"].as_str().unwrap_or("");
                    let status = if c["kind"] == "left_out" {
                        crate::ui::tr("Left out")
                    } else if let Some(n) = c["pieces"].as_u64().filter(|n| *n > 1) {
                        format!("{n} {}", crate::ui::tr("pieces"))
                    } else if class == "cut" {
                        crate::ui::tr("Cut")
                    } else {
                        class.to_owned()
                    };
                    kit::prop_row(ui, &format!("{}{}", c["label"].as_str().unwrap_or(""), if c["local"] == true { " · this one" } else { "" }), &status);
                }
            }
            ui.add_enabled_ui(editable, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if kit::quiet(ui, "Open for editing").on_hover_text("Double-click the junction marker or its row").clicked() { send(out, "junction.edit", uid.clone()); }
                    if uses > 1 && kit::quiet(ui, &format!("Select all {uses}")).clicked() { send(out, "junction.select_all", j["detail"]["uid"].clone()); }
                    if !j["detail"].is_null() && kit::quiet(ui, "Similar…").clicked() { send(out, "junction.review", j["detail"]["uid"].clone()); }
                    if j["overrides"].as_array().is_some_and(|o| !o.is_empty()) {
                        if kit::quiet(ui, "Upgrade to detail").on_hover_text("This use's values become the detail's").clicked() { send(out, "junction.upgrade", uid.clone()); }
                        if kit::quiet(ui, "Reset").on_hover_text("Drop this use's own values").clicked() { send(out, "junction.reset", uid.clone()); }
                    }
                    if !j["detail"].is_null() && kit::quiet(ui, "Detach").on_hover_text("Keep it as a custom junction").clicked() { send(out, "junction.detach", uid.clone()); }
                    if kit::quiet(ui, "Release").on_hover_text("One level: its cuts stay live, its parts stay").clicked() { send(out, "junction.release", uid.clone()); }
                    if kit::quiet(ui, "Release all").on_hover_text("Bake its cuts and parts too").clicked() { send(out, "junction.release_all", uid.clone()); }
                });
            });
        });
    }

    fn properties(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        for (path, r) in self
            .rows
            .iter_mut()
            .filter(|(path, _)| path.first().is_some_and(|s| s == "psets"))
        {
            ui.push_id(path, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let title = path[1..].join(" › ");
                    ui.strong(title);
                    ui.add_space(tokens::SPACE_S);
                    ui.weak(&r.owner);
                    ui.add_space(tokens::SPACE_XS);
                    if path[0] == "psets"
                        && r.owner == "This object"
                        && kit::quiet(ui, "Reset")
                            .on_hover_text("Restore inherited value")
                            .clicked()
                    {
                        send(out, "record.patch", json!([r.targets, path, Value::Null]));
                    }
                });
                if r.targets.is_empty() {
                    ui.label(if r.mixed { "Mixed" } else { &r.draft });
                    return;
                }
                let response = ui.add(
                    kit::field(&mut r.draft)
                        .desired_width(ui.available_width())
                        .hint_text(if r.mixed { "Mixed" } else { "Enter value" }),
                );
                r.editing |= response.changed();
                if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    r.draft = if r.mixed {
                        String::new()
                    } else {
                        r.value
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| r.value.to_string())
                    };
                    r.editing = false;
                }
                if r.editing
                    && response.lost_focus()
                    && ui
                        .input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Tab))
                {
                    let val = match r.kind.as_str() {
                        "text" | "label" | "enum" => Some(json!(r.draft)),
                        "boolean" => r.draft.parse::<bool>().ok().map(Value::Bool),
                        "integer" => r.draft.parse::<i64>().ok().map(Value::from),
                        _ => r
                            .draft
                            .parse::<f64>()
                            .ok()
                            .filter(|n| n.is_finite())
                            .map(Value::from),
                    };
                    if let Some(v) = val {
                        r.editing = false;
                        self.error.clear();
                        let targets = if r.targets.len() == r.count {
                            &self.writable
                        } else {
                            &r.targets
                        };
                        send(out, "record.patch", json!([targets, path, v, r.kind]));
                    } else {
                        self.error = format!("Enter a {} value", r.kind);
                        response.request_focus();
                    }
                }
            });
        }
        if !self.error.is_empty() {
            ui.label(&self.error);
        }
        if !self.writable.is_empty() {
            kit::disclosure(ui, "add property", "Add property", false, |ui| {
                ui.add(kit::field(&mut self.set_name).hint_text("Property set"));
                ui.add(kit::field(&mut self.property_name).hint_text("Property name"));
                let kinds = [
                    "Automatic",
                    "text",
                    "label",
                    "enum",
                    "boolean",
                    "integer",
                    "real",
                    "length",
                    "area",
                    "volume",
                ];
                kit::property_control(ui, "Property kind", |ui| {
                    let value = if self.property_kind.is_empty() {
                        kinds[0]
                    } else {
                        &self.property_kind
                    };
                    if let (Some(index), _) = kit::select(ui, "property kind", value, &kinds) {
                        self.property_kind = if index == 0 {
                            String::new()
                        } else {
                            kinds[index].into()
                        };
                    }
                });
                ui.add(
                    kit::field(&mut self.property_value).hint_text("Text, number, or true / false"),
                );
                if ui
                    .add_enabled_ui(
                        !self.set_name.trim().is_empty() && !self.property_name.trim().is_empty(),
                        |ui| kit::quiet(ui, "Add property"),
                    )
                    .inner
                    .clicked()
                {
                    let path = vec![
                        "psets".to_string(),
                        self.set_name.trim().into(),
                        self.property_name.trim().into(),
                    ];
                    if self.rows.contains_key(&path) {
                        self.error = "This property already has a row above".into();
                    } else {
                        let raw = &self.property_value;
                        let (kind, value) = match serde_json::from_str::<Value>(raw) {
                            Ok(v @ Value::Bool(_)) => ("boolean", v),
                            Ok(v @ Value::Number(_)) if v.is_i64() => ("integer", v),
                            Ok(v @ Value::Number(_)) => ("real", v),
                            _ => ("text", json!(raw)),
                        };
                        self.error.clear();
                        let (kind, value) = match self.property_kind.as_str() {
                            "" => (kind, value),
                            k @ ("text" | "label" | "enum") => (k, json!(raw)),
                            k @ ("real" | "length" | "area" | "volume") if value.is_number() => {
                                (k, value)
                            }
                            k if k == kind => (k, value),
                            k => {
                                self.error = format!("Enter a {k} value");
                                return;
                            }
                        };
                        send(
                            out,
                            "record.patch",
                            json!([self.writable, path, value, kind]),
                        );
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_rule_switch_keeps_the_copies_over_the_extent() {
        // Joists ×9 at 400 (3600 mm), Rule → Spacing: 400 over the same
        // run, not 600 over one step (council FL4).
        let row = json!({"copies": 9, "extent": 3600.0, "rule": {"count": 9, "step": 400.0}});
        assert_eq!(switched_rule(&row, "spacing"), json!({"spacing": 400.0}));
        assert_eq!(switched_rule(&row, "divide"), json!({"divide": 9}));
        assert_eq!(switched_rule(&row, "fit_max"), json!({"fit_max": 400.0}));
        assert_eq!(switched_rule(&json!({"copies": 4, "extent": 1000.0}), "count"), json!({"count": 4, "step": 250.0}));
        assert_eq!(switched_rule(&json!({"copies": 0}), "spacing"), json!({"spacing": 600}));
    }
    #[test]
    fn mixed_patch_excludes_linked_and_absent_fields() {
        let field = |value, editable| json!({"path":["psets","Survey","Checked"],"value":value,"owner":"This object","kind":"boolean","editable":editable});
        let data = json!([{"uid":"a","fields":[field(true,true)]},{"uid":"b","fields":[field(false,true)]},{"uid":"link","fields":[field(true,false)]},{"uid":"wall","fields":[]}]);
        let vm = Records::new(&data, 4);
        let row = vm.rows.values().next().unwrap();
        assert!(row.mixed);
        assert_eq!(vm.total, 4);
        assert_eq!(row.targets, ["a", "b"]);
    }
}
