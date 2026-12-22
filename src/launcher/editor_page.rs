/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The "Save editor" page: every field from editor.rs in a scrolling list,
//! with a search box, section tabs and quick actions. Edits are held as
//! pending changes until Apply (one backup first, then every change is
//! written); Revert drops them.

use crate::editor::{self, Field, Kind, Section};
use crate::ui::*;
use crate::{App, SPICE};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

/// Height of a field row (label and a line of detail).
const RH: i32 = 52;
/// Height of a section heading in search results.
const HEAD_H: i32 = 30;
const SCROLL_ID: u32 = 900;
const SEARCH_ID: u32 = 901;
const TABS_ID: u32 = 902;
const QUICK_ID: u32 = 903;

#[derive(Default)]
pub struct EditorState {
    sections: Vec<Section>,
    /// Why the save could not be read, if it couldn't.
    error: Option<String>,
    section: usize,
    /// Changes not written yet, in the order they were made.
    pending: Vec<(String, Kind)>,
}

impl EditorState {
    pub fn reload(&mut self, sandbox: &std::path::Path) {
        match editor::load(sandbox) {
            Ok(s) => {
                self.sections = s;
                self.error = None;
            }
            Err(e) => {
                self.sections.clear();
                self.error = Some(e);
            }
        }
        self.section = self.section.min(self.sections.len().saturating_sub(1));
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    pub fn drop_pending(&mut self) {
        self.pending.clear();
    }

    fn pending_value(&self, id: &str) -> Option<&Kind> {
        self.pending.iter().find(|(k, _)| k == id).map(|(_, v)| v)
    }

    /// Records a change, or forgets it when it puts the value back.
    fn change(&mut self, f: &Field, v: Kind) {
        self.pending.retain(|(k, _)| *k != f.id);
        // Level and XP move together, and the rank follows the level, so the
        // other fields show what Apply will write.
        let linked: Vec<(&str, Kind)> = match (f.id.as_str(), &v) {
            ("player:level", Kind::Number(n)) => {
                let n = (n.round() as i64).clamp(1, 999);
                vec![
                    ("player:xppoints", Kind::Number(editor::xp_for_level(n))),
                    ("player:rank", editor::rank_choice(n)),
                ]
            }
            ("player:xppoints", Kind::Number(xp)) => {
                let n = editor::level_for_xp(xp.max(0.0));
                vec![
                    ("player:level", Kind::Number(n as f64)),
                    ("player:rank", editor::rank_choice(n)),
                ]
            }
            _ => vec![],
        };
        let changed = v != f.kind;
        if changed {
            self.pending.push((f.id.clone(), v));
        }
        for (id, value) in linked {
            self.pending.retain(|(k, _)| k != id);
            if changed {
                // Level before XP: applying XP last leaves both in step.
                if id == "player:level" {
                    self.pending.insert(0, (id.to_string(), value));
                } else {
                    self.pending.push((id.to_string(), value));
                }
            }
        }
    }
}

fn short_name(section: &str) -> &str {
    match section {
        editor::UPGRADES => "Upgrades",
        editor::OUTFITS => "Outfits",
        editor::OTHER => "Other",
        s => s,
    }
}

/// A stable widget id for a field (text boxes keep focus by id).
fn widget_id(field: &str, salt: u8) -> u32 {
    let mut h = DefaultHasher::new();
    field.hash(&mut h);
    salt.hash(&mut h);
    (h.finish() as u32 & 0x0fff_ffff) | 0x1000_0000
}

fn fmt_num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{:.2}", v)
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    }
}

/// Shortens text to fit `max` pixels, ending it with "...".
pub(crate) fn elide(c: &Canvas, size: f32, s: &str, bold: bool, max: i32) -> String {
    if c.text_width(size, s, bold) <= max {
        return s.to_string();
    }
    // Cut the translation, as the cut English has none.
    let mut t: Vec<char> = touchHLE::lang::tr(s).chars().collect();
    while !t.is_empty() {
        t.pop();
        let cut = t.iter().collect::<String>();
        let cand = touchHLE::lang::raw(&format!("{}...", cut.trim_end()));
        if c.text_width(size, &cand, bold) <= max {
            return cand;
        }
    }
    String::new()
}

fn matches(f: &Field, section: &str, q: &str) -> bool {
    let q = q.to_lowercase();
    q.split_whitespace().all(|w| {
        f.label.to_lowercase().contains(w)
            || f.detail.to_lowercase().contains(w)
            || f.id.to_lowercase().contains(w)
            || section.to_lowercase().contains(w)
    })
}

enum Line {
    Head(String),
    Row(usize, usize),
}

impl App {
    pub(crate) fn draw_editor(
        &mut self,
        ui: &mut Ui,
        (x0, y0, w, h): (i32, i32, i32, i32),
        running: bool,
    ) {
        if !self.selected().is_some_and(|g| g.bundle_id == SPICE) {
            ui.canvas.text(
                x0,
                y0,
                FONT,
                muted(),
                "The save editor only knows Spice Bandits saves.",
                false,
            );
            return;
        }
        if let Some(e) = &self.editor.error {
            let e = e.clone();
            ui.canvas.text(x0, y0, FONT, muted(), &e, false);
            return;
        }
        if self.editor.sections.is_empty() {
            return;
        }

        // Section tabs.
        let names: Vec<&str> = self
            .editor
            .sections
            .iter()
            .map(|s| short_name(&s.name))
            .collect();
        let query = ui.search_text(SEARCH_ID);
        let searching = !query.trim().is_empty();
        let cur = if searching {
            usize::MAX
        } else {
            self.editor.section
        };
        if let Some(i) = ui.segmented(TABS_ID, x0, y0 + 2, &names, cur) {
            self.editor.section = i;
            ui.set_search_text(SEARCH_ID, "");
        }

        // Search, quick actions, Apply and Revert.
        let ty = y0 + 38;
        let query = ui.search_field(
            SEARCH_ID,
            x0,
            ty + (ROW - SEARCH_H) / 2,
            230,
            "Search every value",
        );
        let searching = !query.trim().is_empty();
        let n = self.editor.pending.len();
        let (pw, ph) = (88, 32);
        let apply_x = x0 + w - pw;
        let revert_x = apply_x - 8 - pw;
        let py = ty + (ROW - ph) / 2;
        let mut apply = false;
        let mut revert = false;
        if n > 0 {
            apply = ui.pill(apply_x, py, pw, ph, "Apply", accent());
            revert = ui.pill(revert_x, py, pw, ph, "Revert", control_hi());
            let t = if n == 1 {
                "1 change".to_string()
            } else {
                format!("{n} changes")
            };
            let tw = ui.canvas.text_width(13.0, &t, true);
            ui.canvas
                .text(revert_x - 12 - tw, ty + 15, 13.0, accent(), &t, true);
        } else {
            let t = "No changes";
            let tw = ui.canvas.text_width(13.0, t, false);
            ui.canvas
                .text(x0 + w - tw - 4, ty + 15, 13.0, section_col(), t, false);
        }
        let mut bulk = None;
        if !searching {
            let s = &self.editor.sections[self.editor.section];
            if !s.bulk.is_empty() {
                let mut opts = vec!["Quick actions".to_string()];
                opts.extend(s.bulk.iter().cloned());
                let qx = x0 + 230 + 8;
                ui.canvas
                    .round_rect_a(qx, ty + 4, 210, ROW - 8, 7, field(), 0.9);
                ui.canvas
                    .round_border_a(qx, ty + 4, 210, ROW - 8, 7, line_col(), 0.8);
                // The drop-down (210 wide plus its 18 margin) sits right
                // after the search box.
                if let Some(i) = ui.combo(QUICK_ID, x0 + 230 + 8, ty, 228, &opts, 0) {
                    if i > 0 {
                        bulk = Some((s.name.clone(), opts[i].clone()));
                    }
                }
            }
        }

        // The list.
        let top = ty + ROW + 8;
        let lh = y0 + h - top;
        ui.canvas.glass_card(x0, top, w, lh, CARD_R);
        let mut lines = vec![];
        for (si, s) in self.editor.sections.iter().enumerate() {
            if searching {
                let hits: Vec<usize> = (0..s.fields.len())
                    .filter(|&fi| matches(&s.fields[fi], &s.name, &query))
                    .collect();
                if !hits.is_empty() {
                    lines.push(Line::Head(s.name.clone()));
                    lines.extend(hits.into_iter().map(|fi| Line::Row(si, fi)));
                }
            } else if si == self.editor.section {
                lines.extend((0..s.fields.len()).map(|fi| Line::Row(si, fi)));
            }
        }
        let content: i32 = lines
            .iter()
            .map(|l| {
                if matches!(l, Line::Head(_)) {
                    HEAD_H
                } else {
                    RH
                }
            })
            .sum::<i32>()
            + 8;
        let (lx, ly, lw) = (x0, top + 2, w);
        let off = ui.scroll_area(SCROLL_ID, lx, ly, lw, lh - 4, content);
        if lines.is_empty() {
            let t = if searching {
                "Nothing matches that search."
            } else {
                "This save has nothing in this section."
            };
            ui.canvas.text(lx + 18, ly + 16, 13.0, muted(), t, false);
        }
        let mut y = ly + 4 - off;
        let mut first = true;
        let mut prev_row = false;
        for line in &lines {
            let lh_ = if matches!(line, Line::Head(_)) {
                HEAD_H
            } else {
                RH
            };
            let visible = y + lh_ > ly && y < ly + lh - 4;
            match line {
                Line::Head(name) if visible => {
                    if !first {
                        ui.canvas.fill_rect(lx + 16, y + 2, lw - 32, 1, line_col());
                    }
                    ui.section(lx + 16, y + 12, name);
                }
                Line::Row(si, fi) if visible => {
                    // Hairline between rows (not under a heading).
                    if prev_row {
                        ui.canvas
                            .fill_rect_a(lx + 16, y, lw - 32, 1, line_col(), 0.7);
                    }
                    let f = self.editor.sections[*si].fields[*fi].clone();
                    self.draw_field(ui, &f, lx, y, lw, running);
                }
                _ => (),
            }
            first = false;
            prev_row = matches!(line, Line::Row(..));
            y += lh_;
        }
        ui.end_scroll_area();

        // Act on buttons after drawing.
        if revert {
            self.editor.drop_pending();
            self.set_status(true, "Changes dropped. The save was not touched.");
        }
        if apply {
            self.editor_apply();
        }
        if let Some((section, action)) = bulk {
            self.editor_bulk(&section, &action);
        }
    }

    fn draw_field(&mut self, ui: &mut Ui, f: &Field, x: i32, y: i32, w: i32, running: bool) {
        let value = self
            .editor
            .pending_value(&f.id)
            .cloned()
            .unwrap_or_else(|| f.kind.clone());
        let changed = self.editor.pending_value(&f.id).is_some();
        let enabled = !f.read_only && !running;
        let ry = y + (RH - ROW) / 2;
        ui.highlight(x + 6, y + 1, w - 12, RH - 2, 8, false);
        if changed {
            ui.canvas
                .circle((x + 12) as f32, y as f32 + RH as f32 / 2.0, 3.0, accent());
        }

        // Width the control on the right takes.
        let ctl = match &value {
            _ if f.read_only => 150,
            Kind::Toggle(_) => 38 + 18,
            Kind::Number(_) => 120 + 18 + 50,
            Kind::Text(_) => 160 + 18 + 50,
            Kind::Choice { options, .. } if options.len() <= 3 => {
                let o: Vec<&str> = options.iter().map(|s| s.as_str()).collect();
                ui.segmented_width(&o) + 18
            }
            Kind::Choice { .. } => 210 + 18,
        };
        let tx = x + 22;
        let avail = w - 22 - ctl - 16;
        // Medals: the tier becomes a coloured chip after the name.
        let tier = [("Gold", GOLD), ("Silver", SILVER), ("Bronze", BRONZE)]
            .into_iter()
            .find(|(t, _)| f.id.starts_with("medal:") && f.label.contains(&format!(" ({t})")));
        let name = match tier {
            Some((t, _)) => f.label.replacen(&format!(" ({t})"), "", 1),
            None => f.label.clone(),
        };
        let label = elide(&ui.canvas, 14.0, &name, true, avail - 70);
        let detail = elide(&ui.canvas, 11.5, &f.detail, false, avail);
        let lc = if f.read_only { muted() } else { text_col() };
        ui.canvas.text(tx, y + 9, 14.0, lc, &label, true);
        if let Some((t, col)) = tier {
            let lw = ui.canvas.text_width(14.0, &label, true);
            ui.small_tag(tx + lw + 8, y + 8, t, col);
        }
        ui.canvas
            .text(tx, y + 29, 11.5, section_col(), &detail, false);

        if f.read_only {
            let v = match &value {
                Kind::Toggle(b) => if *b { "On" } else { "Off" }.to_string(),
                Kind::Number(n) => fmt_num(*n),
                Kind::Text(t) => t.clone(),
                Kind::Choice { options, current } => {
                    options.get(*current).cloned().unwrap_or_default()
                }
            };
            let v = elide(&ui.canvas, 13.0, &v, false, 130);
            let vw = ui.canvas.text_width(13.0, &v, false);
            ui.canvas
                .text(x + w - 18 - vw, y + 10, 13.0, muted(), &v, false);
            let r = "read only";
            let rw = ui.canvas.text_width(11.0, r, false);
            ui.canvas
                .text(x + w - 18 - rw, y + 29, 11.0, dim(), r, false);
            return;
        }

        let new = match &value {
            Kind::Toggle(on) => {
                if ui.toggle(x, ry, w, *on) && enabled {
                    Some(Kind::Toggle(!*on))
                } else {
                    None
                }
            }
            Kind::Number(n) => {
                let s = fmt_num(*n);
                let id = widget_id(&f.id, 0);
                // Whole, non-negative numbers get the digits-only box.
                let typed = if n.fract() == 0.0 && *n >= 0.0 && s.len() <= 9 {
                    ui.number_field(id, x, ry, w, &s, enabled)
                } else {
                    ui.name_field(id, x, ry, w, &s, enabled)
                };
                match typed.map(|t| t.trim().parse::<f64>()) {
                    Some(Ok(v)) if v.is_finite() => Some(Kind::Number(v)),
                    Some(_) => {
                        self.set_status(false, "That is not a number.");
                        None
                    }
                    None => None,
                }
            }
            Kind::Text(t) => ui
                .name_field(widget_id(&f.id, 1), x, ry, w, t, enabled)
                .map(Kind::Text),
            Kind::Choice { options, current } if options.len() <= 3 => {
                let o: Vec<&str> = options.iter().map(|s| s.as_str()).collect();
                let sw = ui.segmented_width(&o);
                ui.segmented(
                    widget_id(&f.id, 2),
                    x + w - 18 - sw,
                    y + (RH - SEG_H) / 2,
                    &o,
                    *current,
                )
                .filter(|_| enabled)
                .map(|i| Kind::Choice {
                    options: options.clone(),
                    current: i,
                })
            }
            Kind::Choice { options, current } => ui
                .combo(widget_id(&f.id, 3), x, ry, w, options, *current)
                .filter(|_| enabled)
                .map(|i| Kind::Choice {
                    options: options.clone(),
                    current: i,
                }),
        };
        if let Some(v) = new {
            self.editor.change(f, v);
        } else if running && ui.clicked(x, y, w, RH) && !f.read_only {
            self.set_status(
                false,
                "Close the game first: it would write over these changes.",
            );
        }
    }

    pub(super) fn editor_apply(&mut self) {
        if self.child.is_some() {
            self.set_status(
                false,
                "Close the game first: it would write over these changes.",
            );
            return;
        }
        if self.editor.pending.iter().any(|(id, _)| id != "player:screenname")
            && self.needs_confirmation()
        {
            self.modification = Some(crate::Modification::Apply);
            return;
        }
        let edits = self.editor.pending.clone();
        let r = editor::apply_all(
            &self.sandbox(SPICE),
            &self.base.join("save-backups"),
            &edits,
        );
        match r {
            Ok((ok, last, failed)) => {
                self.editor
                    .pending
                    .retain(|(id, _)| failed.iter().any(|(f, _)| f == id));
                if let Some((_, e)) = failed.first() {
                    self.set_status(
                        false,
                        format!("Saved {ok} of {}; one failed: {e}", edits.len()),
                    );
                } else if ok == 1 {
                    self.set_status(true, format!("{last} A backup was made first."));
                } else {
                    self.set_status(
                        true,
                        format!("Saved {ok} changes. A backup was made first."),
                    );
                }
            }
            Err(e) => self.set_status(false, e),
        }
        self.refresh_save();
    }

    pub(super) fn editor_bulk(&mut self, section: &str, action: &str) {
        if self.child.is_some() {
            self.set_status(
                false,
                "Close the game first: it would write over these changes.",
            );
            return;
        }
        if self.needs_confirmation() {
            self.modification = Some(crate::Modification::Bulk(section.into(), action.into()));
            return;
        }
        match editor::bulk(
            &self.sandbox(SPICE),
            &self.base.join("save-backups"),
            section,
            action,
        ) {
            Ok(m) => self.set_status(true, format!("{m} A backup was made first.")),
            Err(e) => self.set_status(false, e),
        }
        self.refresh_save();
    }
}
