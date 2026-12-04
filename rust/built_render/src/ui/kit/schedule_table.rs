// SPDX-License-Identifier: GPL-3.0-or-later
//! A schedule's table (docs/documentation.md §4.3): a header of column
//! titles with units, group rows, a row per copy or per type, a footer of
//! totals. Each cell reads as where an edit of it goes: a copy's own value
//! in ink, a type value in the accent (it changes the type), a formula or
//! a worked-out value faint, a linked element's faint with its file named,
//! a type row whose copies differ in italics. Hovering a cell says why;
//! double-clicking an editable one edits it in place (Enter commits, Esc
//! cancels); double-clicking any other says why it cannot be.
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct ScheduleColumn {
    pub key: String,
    pub title: String,
    pub unit: String,
    /// The reason every cell of the column shares (said once).
    pub reason: Option<String>,
}

#[derive(Deserialize, Serialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct ScheduleCell {
    pub text: String,
    /// copy_value, type_value, formula, computed, linked, varies.
    pub source: String,
    pub reason: String,
}

impl ScheduleCell {
    pub fn editable(&self) -> bool {
        matches!(self.source.as_str(), "copy_value" | "type_value")
    }
}

#[derive(Deserialize, Serialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct ScheduleRow {
    pub key: String,
    /// The elements the row is (one per copy; a type row's copies).
    pub elements: Vec<String>,
    pub count: usize,
    pub linked: Option<String>,
    pub cells: Vec<ScheduleCell>,
}

#[derive(Deserialize, Serialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct ScheduleGroup {
    pub label: String,
    pub rows: Vec<ScheduleRow>,
    pub totals: Vec<String>,
    pub count: usize,
}

#[derive(Deserialize, Serialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct ScheduleTable {
    pub columns: Vec<ScheduleColumn>,
    pub groups: Vec<ScheduleGroup>,
    pub totals: Vec<String>,
    pub count: usize,
    /// The selected element (a row holding it is highlighted).
    pub selected: String,
    /// What the table shows when it lists nothing.
    pub empty: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ScheduleEvent {
    /// A row was clicked: its first element.
    Select(String),
    /// A cell was edited: (element, column key, text).
    Edit(String, String, String),
    /// A cell that cannot be edited was double-clicked: why.
    Refused(String),
}

/// A column's width: its title or its widest cell, within limits.
fn widths(ui: &egui::Ui, spec: &ScheduleTable) -> Vec<f32> {
    let measure = |t: &str, f: egui::FontId| ui.painter().layout_no_wrap(t.to_owned(), f, INK).size().x;
    spec.columns
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let head = measure(&c.title, strong(TYPE_META)).max(if c.unit.is_empty() { 0.0 } else { measure(&c.unit, meta()) });
            let cells = spec.groups.iter().flat_map(|g| g.rows.iter()).take(400)
                .filter_map(|r| Some((r.cells.get(i)?, i == 0 && r.linked.is_some())))
                .map(|(c, marked)| measure(&if marked { format!("⧉ {}", c.text) } else { c.text.clone() }, body()))
                .fold(0.0, f32::max);
            (head.max(cells) + 2.0 * SPACE_S).clamp(44.0, 240.0)
        })
        .collect()
}

fn tone(cell: &ScheduleCell) -> (Color32, bool) {
    match cell.source.as_str() {
        "copy_value" => (INK, false),
        "type_value" => (ACCENT, false),
        "varies" => (DIM, true),
        _ => (FAINT, false),
    }
}

/// The table; returns its events.
pub fn schedule_table(ui: &mut egui::Ui, salt: &str, spec: &ScheduleTable, out: &mut Vec<ScheduleEvent>) {
    if spec.groups.iter().all(|g| g.rows.is_empty()) {
        ui.label(egui::RichText::new(if spec.empty.is_empty() { "Nothing in this model meets its condition." } else { &spec.empty }).font(meta()).color(FAINT));
        return;
    }
    let w = widths(ui, spec);
    let total_w: f32 = w.iter().sum::<f32>() + 2.0;
    let editing_id = ui.make_persistent_id((salt, "editing"));
    let editing: Option<(String, String)> = ui.data(|d| d.get_temp(editing_id));
    egui::ScrollArea::horizontal().id_salt((salt, "h")).auto_shrink([false, true]).show(ui, |ui| {
        ui.set_min_width(total_w);
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        // Header: titles, units under them (a line only when one has a unit).
        let units = spec.columns.iter().any(|c| !c.unit.is_empty());
        let (head, _) = ui.allocate_exact_size(vec2(total_w, PROP_H * if units { 2.0 } else { 1.0 }), Sense::hover());
        let mut x = head.min.x;
        for (c, cw) in spec.columns.iter().zip(&w) {
            let top = Rect::from_min_size(pos2(x, head.min.y), vec2(*cw, PROP_H));
            let g = super::fit(ui, &c.title, strong(TYPE_META), INK_2, cw - SPACE_S, 1);
            leading(ui.painter(), top, x + SPACE_XS, g, INK_2);
            if !c.unit.is_empty() {
                let bottom = Rect::from_min_size(pos2(x, head.min.y + PROP_H), vec2(*cw, PROP_H));
                let g = super::fit(ui, &c.unit, meta(), FAINT, cw - SPACE_S, 1);
                leading(ui.painter(), bottom, x + SPACE_XS, g, FAINT);
            }
            x += cw;
        }
        ui.painter().hline(head.x_range(), head.max.y, Stroke::new(1.0_f32, DIVIDER));
        egui::ScrollArea::vertical().id_salt((salt, "v")).max_height(PROP_H * 18.0).auto_shrink([false, true]).show(ui, |ui| {
            for (gi, group) in spec.groups.iter().enumerate() {
                if !group.label.is_empty() {
                    let (r, _) = ui.allocate_exact_size(vec2(total_w, PROP_H + 2.0), Sense::hover());
                    let label = format!("{} · {}", group.label, group.count);
                    let g = super::fit(ui, &label, strong(TYPE_META), DIM, total_w - SPACE_S, 1);
                    leading(ui.painter(), r, r.min.x + SPACE_XS, g, DIM);
                }
                for row in &group.rows {
                    let (r, resp) = ui.allocate_exact_size(vec2(total_w, PROP_H + 2.0), Sense::click());
                    let element = row.elements.first().cloned().unwrap_or_else(|| row.key.clone());
                    let selected = !spec.selected.is_empty() && row.elements.iter().any(|e| e == &spec.selected);
                    if selected {
                        ui.painter().rect_filled(r, CornerRadius::same(R_INSET), ACTIVE);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(r, CornerRadius::same(R_INSET), HOVER);
                    }
                    let mut x = r.min.x;
                    let pointer = ui.input(|i| i.pointer.hover_pos());
                    for (ci, (cell, cw)) in row.cells.iter().zip(&w).enumerate() {
                        let cr = Rect::from_min_size(pos2(x, r.min.y), vec2(*cw, r.height()));
                        x += cw;
                        let key = &spec.columns[ci].key;
                        let here = editing.as_ref().is_some_and(|(e, k)| e == &element && k == key);
                        if here {
                            let id = ui.make_persistent_id((salt, "cell"));
                            let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| cell.text.clone());
                            let edit = ui.put(cr.shrink2(vec2(1.0, 1.0)), egui::TextEdit::singleline(&mut text).id(id).font(body()).margin(egui::Margin::symmetric(3, 1)));
                            if !edit.has_focus() && !edit.lost_focus() {
                                edit.request_focus();
                            }
                            ui.data_mut(|d| d.insert_temp(id, text.clone()));
                            let cancel = ui.input(|i| i.key_pressed(egui::Key::Escape));
                            if edit.lost_focus() || cancel {
                                ui.data_mut(|d| {
                                    d.remove::<String>(id);
                                    d.remove::<(String, String)>(editing_id);
                                });
                                if !cancel && text != cell.text {
                                    out.push(ScheduleEvent::Edit(element.clone(), key.clone(), text));
                                }
                            }
                            continue;
                        }
                        let (ink, italics) = tone(cell);
                        let mut text = cell.text.clone();
                        if ci == 0 && row.linked.is_some() {
                            text = format!("⧉ {text}");
                        }
                        let mut job = egui::text::LayoutJob::single_section(text, egui::TextFormat { font_id: body(), color: ink, italics, ..Default::default() });
                        job.wrap.max_rows = 1;
                        job.wrap.max_width = cw - SPACE_S;
                        let g = ui.painter().layout_job(job);
                        leading(ui.painter(), cr, cr.min.x + SPACE_XS, g, ink);
                        let over = pointer.is_some_and(|p| cr.contains(p));
                        let reason = if cell.reason.is_empty() { spec.columns[ci].reason.clone().unwrap_or_default() } else { cell.reason.clone() };
                        if over && resp.hovered() {
                            let tip = if !reason.is_empty() {
                                reason.clone()
                            } else if cell.editable() {
                                "Double-click to edit".to_owned()
                            } else {
                                String::new()
                            };
                            if !tip.is_empty() {
                                resp.clone().on_hover_text_at_pointer(tip);
                            }
                            if resp.double_clicked() {
                                if cell.editable() {
                                    ui.data_mut(|d| d.insert_temp(editing_id, (element.clone(), key.clone())));
                                } else {
                                    out.push(ScheduleEvent::Refused(if reason.is_empty() { "This value cannot be edited here".into() } else { reason.clone() }));
                                }
                            }
                        }
                    }
                    // The first click selects; the second of a double-click edits.
                    if resp.clicked() && !resp.double_clicked() {
                        out.push(ScheduleEvent::Select(element));
                    }
                }
                if !group.totals.is_empty() && group.totals.iter().any(|t| !t.is_empty()) {
                    totals_row(ui, &group.totals, &w, total_w, FAINT);
                }
                if gi + 1 < spec.groups.len() {
                    ui.add_space(SPACE_XS);
                }
            }
        });
        if spec.totals.iter().any(|t| !t.is_empty()) {
            let y = ui.cursor().min.y;
            ui.painter().hline(head.x_range(), y, Stroke::new(1.0_f32, DIVIDER));
            totals_row(ui, &spec.totals, &w, total_w, INK_2);
        }
    });
}

fn totals_row(ui: &mut egui::Ui, totals: &[String], w: &[f32], total_w: f32, ink: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(total_w, PROP_H + 2.0), Sense::hover());
    let mut x = r.min.x;
    for (t, cw) in totals.iter().zip(w) {
        if !t.is_empty() {
            let cr = Rect::from_min_size(pos2(x, r.min.y), vec2(*cw, r.height()));
            let g = super::fit(ui, t, strong(TYPE_BODY), ink, cw - SPACE_S, 1);
            leading(ui.painter(), cr, x + SPACE_XS, g, ink);
        }
        x += cw;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_core_table_reads_as_the_spec() {
        let core = serde_json::json!({"name": "Doors", "columns": [{"key": "mark", "title": "Mark", "field": "copy.name", "unit": ""}],
            "groups": [{"label": "", "rows": [{"key": "a/b", "elements": ["a/b"], "count": 1, "linked": null,
                "cells": [{"text": "D1", "value": "D1", "source": "copy_value"}], "hash": "x"}], "totals": [], "count": 1}],
            "totals": ["1"], "count": 1});
        let spec: ScheduleTable = serde_json::from_value(core).unwrap();
        assert_eq!(spec.groups[0].rows[0].cells[0].text, "D1");
        assert!(spec.groups[0].rows[0].cells[0].editable());
        assert_eq!(tone(&ScheduleCell { source: "type_value".into(), ..Default::default() }).0, ACCENT);
        assert!(tone(&ScheduleCell { source: "varies".into(), ..Default::default() }).1);
    }
}
