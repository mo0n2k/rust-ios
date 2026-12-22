/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The "Achievements" page: medals with their progress, best results per
//! level, and score cards compared with friends. It only reads the save.

use crate::scorecard::{self, Card};
use crate::stats::Stats;
use crate::ui::*;
use std::path::Path;

/// Height of a row in the medal and record lists, and in the comparison.
const RH: i32 = 52;
const TABLE_RH: i32 = 34;
const SCROLL_ID: u32 = 920;
const TABS_ID: u32 = 923;
const FILTER_ID: u32 = 924;
/// Friends' columns shown at once.
const COLUMNS: usize = 3;

const PROFILE: usize = 0;
const MEDALS: usize = 1;
const RECORDS: usize = 2;
const FRIENDS: usize = 3;

#[derive(Default)]
pub struct Page {
    /// The Profile tab.
    profile: crate::profile::View,
    stats: Option<Result<Stats, String>>,
    cards: Vec<Card>,
    refused: Vec<(String, &'static str)>,
    tab: usize,
    /// Medals: 0 all, 1 earned, 2 not yet.
    filter: usize,
    /// First friend shown in the comparison.
    first: usize,
}

impl Page {
    /// Reads the save and the friends' cards again the next time it is drawn.
    pub fn refresh(&mut self) {
        self.stats = None;
        self.profile.refresh();
    }

    /// Returns a message for the status line: (worked, text). `game` is the
    /// Spice Bandits .ipa or .app, for the rank badges.
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        (x, y, w, h): (i32, i32, i32, i32),
        base: &Path,
        sandbox: &Path,
        game: Option<&Path>,
    ) -> Option<(bool, String)> {
        if self.stats.is_none() {
            self.stats = Some(Stats::read(sandbox));
            (self.cards, self.refused) = scorecard::friends(base);
        }
        if let Some(i) = ui.segmented(
            TABS_ID,
            x,
            y + 2,
            &["Profile", "Medals", "Records", "Friends"],
            self.tab,
        ) {
            self.tab = i;
        }
        // Every save and card, so it works without a save being played.
        if self.tab == PROFILE {
            let playing = self.stats.as_ref().and_then(|s| s.as_ref().ok());
            let area = (x, y + 38, w, h - 38);
            let data = (self.cards.as_slice(), playing);
            self.profile.draw(ui, area, base, sandbox, game, data);
            return None;
        }
        let stats = match self.stats.clone()? {
            Ok(s) => s,
            Err(e) => {
                ui.canvas.text(x, y + 40, FONT, muted(), &e, false);
                return None;
            }
        };
        let summary = match self.tab {
            MEDALS => format!("{} of {} medals", stats.medals_earned(), stats.medals.len()),
            RECORDS => format!(
                "{} of {} levels beaten, {} {}",
                stats.levels.iter().filter(|l| l.beaten).count(),
                stats.levels.len(),
                stats.stars(),
                if stats.stars() == 1 { "star" } else { "stars" }
            ),
            _ => String::new(),
        };
        right_text(ui, x + w - 4, y + 7, 13.0, muted(), &summary, true);

        let mut top = y + 38;
        let mut note = |ui: &mut Ui, col: u32, text: &str| {
            ui.canvas.circle(x as f32 + 5.0, top as f32 + 9.0, 3.5, col);
            ui.canvas
                .text(x + 16, top + 1, 12.5, text_col(), text, false);
            top += 24;
        };
        if stats.modified {
            note(
                ui,
                BAD,
                "Modified save: it can't record new results or export a score card.",
            );
        }
        if stats.records_damaged {
            note(ui, BAD, "The records file was changed by hand, so it isn't used. New results start a new one.");
        }
        let mut said = None;
        let mut content = (x, top, w, y + h - top);
        match self.tab {
            MEDALS => {
                if let Some(i) = ui.segmented(
                    FILTER_ID,
                    x,
                    top + 2,
                    &["All", "Earned", "Not yet"],
                    self.filter,
                ) {
                    self.filter = i;
                }
                content = (x, top + 38, w, content.3 - 38);
                self.draw_medals(ui, content, &stats);
            }
            RECORDS => draw_records(ui, content, &stats),
            FRIENDS => said = self.draw_friends(ui, content, base, &stats),
            _ => (),
        }
        said
    }

    fn draw_medals(&self, ui: &mut Ui, (x, y, w, h): (i32, i32, i32, i32), s: &Stats) {
        let list: Vec<_> = s
            .medals
            .iter()
            .filter(|m| self.filter == 0 || (m.times > 0) == (self.filter == 1))
            .collect();
        let empty = if self.filter == 1 {
            "No medals yet."
        } else {
            "Every medal is earned."
        };
        rows(
            ui,
            (x, y, w, h),
            SCROLL_ID,
            list.len(),
            RH,
            empty,
            |ui, i, y| {
                let m = list[i];
                let col = if m.times > 0 { text_col() } else { muted() };
                ui.canvas.text(x + 22, y + 9, 14.0, col, &m.name, true);
                let tier = match m.grade {
                    3 => ("Bronze", BRONZE),
                    2 => ("Silver", SILVER),
                    1 => ("Gold", GOLD),
                    _ => ("Special", accent()),
                };
                let nw = ui.canvas.text_width(14.0, &m.name, true);
                ui.small_tag(x + 30 + nw, y + 8, tier.0, tier.1);
                ui.canvas
                    .text(x + 22, y + 29, 11.5, section_col(), &m.description, false);
                let r = x + w - 20;
                if m.times > 0 {
                    let text = match m.earned_at {
                        Some(at) => format!("Earned {}", crate::save::local_date(at)),
                        None => "Earned".into(),
                    };
                    right_text(ui, r, y + 9, 13.0, GOOD, &text, true);
                    if m.times > 1 {
                        let t = format!("{} times", m.times);
                        right_text(ui, r, y + 29, 11.5, section_col(), &t, false);
                    }
                } else if let Some((have, need)) = m.progress {
                    let t = format!("{} of {need}", have.min(need));
                    right_text(ui, r, y + 9, 13.0, text_col(), &t, true);
                    let (bw, part) = (120, (have as f32 / need as f32).min(1.0));
                    ui.canvas.round_rect(r - bw, y + 32, bw, 6, 3, control());
                    if part > 0.0 {
                        let fill = ((bw as f32 * part) as i32).max(6);
                        ui.canvas.round_rect(r - bw, y + 32, fill, 6, 3, accent());
                    }
                } else {
                    right_text(ui, r, y + 18, 13.0, dim(), "Not yet", false);
                }
            },
        );
    }

    /// Your card next to the friends' cards.
    fn draw_friends(
        &mut self,
        ui: &mut Ui,
        (x, y, w, h): (i32, i32, i32, i32),
        base: &Path,
        s: &Stats,
    ) -> Option<(bool, String)> {
        let mut said = None;
        let can_export = !s.modified && !s.records_damaged;
        let color = if can_export { accent() } else { control() };
        if ui.pill(x, y + 2, 136, 32, "Export my card", color) {
            said = Some(match scorecard::export(base, s) {
                Ok(dir) => {
                    crate::save::open(&dir);
                    (
                        true,
                        "Your score card is in the folder that just opened. Send it to a friend."
                            .into(),
                    )
                }
                Err(e) => (false, e),
            });
        }
        if ui.pill(x + 144, y + 2, 156, 32, "Friends' cards folder", control()) {
            crate::save::open(&scorecard::folder(base));
        }
        if ui.pill(x + 308, y + 2, 84, 32, "Refresh", control()) {
            self.refresh();
            said = Some((true, "Read the friends' score cards again.".into()));
        }
        let last = self.cards.len().saturating_sub(COLUMNS);
        self.first = self.first.min(last);
        if last > 0 {
            if ui.pill(x + w - 76, y + 2, 34, 32, "<", control()) {
                self.first = self.first.saturating_sub(1);
            }
            if ui.pill(x + w - 36, y + 2, 34, 32, ">", control()) {
                self.first = (self.first + 1).min(last);
            }
        }
        ui.canvas.text(
            x,
            y + 43,
            12.0,
            muted(),
            "Put friends' cards in the folder, then press Refresh. Cards are unverified: anyone determined can fake one.",
            false,
        );
        // A modified save sees its friends' cards, but isn't compared.
        let mine = can_export.then(|| Card::of(s));
        let all: Vec<&Card> = mine.iter().chain(&self.cards).collect();
        let shown: Vec<&Card> = mine
            .iter()
            .chain(self.cards.iter().skip(self.first).take(COLUMNS))
            .collect();
        // Rows: totals, then every level someone has a score on.
        let mut table: Vec<(String, Vec<Option<u64>>, u64)> = vec![];
        for (i, (_, label)) in scorecard::TOTALS.iter().enumerate() {
            let best = all.iter().map(|c| c.totals[i]).max().unwrap_or(0);
            table.push((
                label.to_string(),
                shown.iter().map(|c| Some(c.totals[i])).collect(),
                best,
            ));
        }
        for l in &s.levels {
            if let Some(best) = all.iter().filter_map(|c| c.levels.get(&l.id)).max() {
                table.push((
                    format!("{} ({})", l.place, l.mode),
                    shown.iter().map(|c| c.levels.get(&l.id).copied()).collect(),
                    *best,
                ));
            }
        }
        let (label_w, col_w) = (290, (w - 290 - 14) / (COLUMNS as i32 + 1));
        let top = y + 68;
        let head = 30;
        let mut open = None;
        for (i, c) in shown.iter().enumerate() {
            let me = mine.is_some() && i == 0;
            let name = if me { "You" } else { c.name.as_str() };
            let name = fit(&ui.canvas, 13.0, name, true, col_w - 12);
            let col = if me { accent() } else { text_col() };
            let right = x + label_w + (i as i32 + 1) * col_w;
            right_text(ui, right, top + 7, 13.0, col, &name, true);
            // A friend's name opens their profile.
            if !me && ui.clicked(right - col_w + 12, top, col_w - 12, 28) {
                open = Some(c.name.clone());
            }
        }
        if let Some(name) = open {
            self.profile.show_card(&name);
            self.tab = PROFILE;
        }
        let n = if shown.is_empty() { 0 } else { table.len() };
        let count = n + self.refused.len();
        let empty = "No friends' cards yet.";
        let area = (x, top + head, w, h - 68 - head);
        rows(
            ui,
            area,
            SCROLL_ID + 2,
            count,
            TABLE_RH,
            empty,
            |ui, i, y| {
                if i >= n {
                    let (file, why) = &self.refused[i - n];
                    let t = format!("Not used: {file} ({why})");
                    let t = fit(&ui.canvas, 12.0, &t, false, w - 40);
                    ui.canvas.text(x + 18, y + 10, 12.0, BAD, &t, false);
                    return;
                }
                let (label, values, best) = &table[i];
                let label = fit(&ui.canvas, 13.0, label, i < 3, label_w - 24);
                ui.canvas
                    .text(x + 18, y + 9, 13.0, text_col(), &label, i < 3);
                for (k, v) in values.iter().enumerate() {
                    let r = x + label_w + (k as i32 + 1) * col_w;
                    let top_score = *best > 0 && *v == Some(*best) && all.len() > 1;
                    let t = v.map_or("-".into(), |v| v.to_string());
                    let col = if top_score {
                        GOOD
                    } else if v.is_some() {
                        text_col()
                    } else {
                        dim()
                    };
                    right_text(ui, r, y + 9, 13.0, col, &t, top_score);
                }
            },
        );
        said
    }
}

fn draw_records(ui: &mut Ui, area: (i32, i32, i32, i32), s: &Stats) {
    let (x, _, w, _) = area;
    let list: Vec<_> = s
        .levels
        .iter()
        .filter(|l| l.beaten || l.star || l.best.is_some())
        .collect();
    let empty = "Win a level and it shows up here.";
    rows(
        ui,
        area,
        SCROLL_ID + 1,
        list.len(),
        RH,
        empty,
        |ui, i, y| {
            let l = list[i];
            ui.canvas
                .text(x + 22, y + 9, 14.0, text_col(), &l.place, true);
            if l.star {
                let nw = ui.canvas.text_width(14.0, &l.place, true);
                ui.small_tag(x + 30 + nw, y + 8, "Star", GOLD);
            }
            ui.canvas
                .text(x + 22, y + 29, 11.5, section_col(), &l.mode, false);
            let r = x + w - 20;
            match l.best {
                Some(b) => {
                    right_text(
                        ui,
                        r,
                        y + 9,
                        13.0,
                        text_col(),
                        &format!("Best score {}", b.score),
                        true,
                    );
                    let wins = if b.wins == 1 {
                        "1 win"
                    } else {
                        &format!("{} wins", b.wins)
                    };
                    let t = format!("{}, {wins} recorded", crate::save::local_date(b.at));
                    right_text(ui, r, y + 29, 11.5, section_col(), &t, false);
                }
                None => right_text(
                    ui,
                    r,
                    y + 18,
                    13.0,
                    dim(),
                    "Beaten, no score recorded",
                    false,
                ),
            }
        },
    );
}

/// A scrolling card with `n` rows of height `rh`; `draw(ui, row, y)` draws one.
fn rows(
    ui: &mut Ui,
    (x, y, w, h): (i32, i32, i32, i32),
    id: u32,
    n: usize,
    rh: i32,
    empty: &str,
    mut draw: impl FnMut(&mut Ui, usize, i32),
) {
    ui.canvas.glass_card(x, y, w, h, CARD_R);
    let off = ui.scroll_area(id, x, y + 2, w, h - 4, n as i32 * rh + 8);
    if n == 0 {
        ui.canvas.text(x + 18, y + 18, 13.0, muted(), empty, false);
    }
    for i in 0..n {
        let ry = y + 6 - off + i as i32 * rh;
        if ry + rh > y && ry < y + h {
            if i > 0 {
                ui.canvas
                    .fill_rect_a(x + 16, ry, w - 32, 1, line_col(), 0.7);
            }
            draw(ui, i, ry);
        }
    }
    ui.end_scroll_area();
}

fn right_text(ui: &mut Ui, right: i32, y: i32, size: f32, col: u32, text: &str, bold: bool) {
    let w = ui.canvas.text_width(size, text, bold);
    ui.canvas.text(right - w, y, size, col, text, bold);
}

/// Shortens text to `max` pixels.
fn fit(c: &Canvas, size: f32, s: &str, bold: bool, max: i32) -> String {
    let mut t = s.to_string();
    while c.text_width(size, &t, bold) > max && t.pop().is_some() {
        if c.text_width(size, &format!("{t}..."), bold) <= max {
            return format!("{}...", t.trim_end());
        }
    }
    t
}
