/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The "Extras" page: optional features, each with its own choice, and links
//! to the bigger ones' pages.
//!
//! To add a feature, add an [Extra]. Loading, saving, passing it to the game
//! and turning it off in Original mode then work by themselves.

use crate::ui::*;
use crate::{App, Tab};

const SCROLL_ID: u32 = 1960;
const COMBO_ID: u32 = 1970;
const NOTE_H: i32 = 20;

pub struct Extra {
    /// The name of its line in launcher_settings.txt. Never change it.
    pub key: &'static str,
    /// The heading it is under. Extras of one group stand together.
    pub group: &'static str,
    pub label: &'static str,
    /// One short line about it, or "".
    pub note: &'static str,
    /// Set to the choice's number for the game. "" for launcher-only extras.
    pub env: &'static str,
    /// Empty: an on/off switch (0 or 1). Otherwise what to choose from.
    pub choices: &'static [&'static str],
    pub default: u8,
    /// The choice in Original mode, or None to keep the player's own.
    pub original: Option<u8>,
}

pub const EXTRAS: &[Extra] = &[
    Extra {
        key: "wave_preview",
        group: "In a level",
        label: "Show what is in the next waves",
        note: "",
        env: "TOUCHHLE_WAVE_PREVIEW",
        choices: &[],
        default: 1,
        original: Some(0),
    },
    Extra {
        key: "replays",
        group: "In a level",
        label: "Record replays",
        note: "Watch your levels again on the Replays page.",
        env: "TOUCHHLE_REPLAYS",
        choices: &[],
        default: 0,
        original: Some(0),
    },
    Extra {
        key: "damage_numbers",
        group: "In a level",
        label: "Show damage numbers over enemies",
        note: "",
        env: "TOUCHHLE_DAMAGE_NUMBERS",
        choices: &[],
        default: 0,
        original: Some(0),
    },
    Extra {
        key: "tower_stats",
        group: "In a level",
        label: "Show what each tower has done",
        note: "Select a tower for its damage and kills. Pause for all towers.",
        env: "TOUCHHLE_TOWER_STATS",
        choices: &[],
        default: 0,
        original: Some(0),
    },
    Extra {
        key: "endless",
        group: "In a level",
        label: "Endless mode",
        note: "Single player. After you win, waves keep coming until you lose.",
        env: "TOUCHHLE_ENDLESS",
        choices: &[],
        default: 0,
        original: Some(0),
    },
    Extra {
        key: "workshop_online",
        group: "Launcher",
        label: "Online workshop catalogue",
        note: "Off: nothing is downloaded for the Workshop page.",
        env: "",
        choices: &[],
        default: 1,
        original: None,
    },
    Extra {
        key: "controller",
        group: "Controls",
        label: "Play with a controller",
        note: "Works here too. The buttons are on the Help page.",
        env: "TOUCHHLE_CONTROLLER",
        choices: &[],
        default: 1,
        original: Some(0),
    },
    Extra {
        key: "controller_speed",
        group: "Controls",
        label: "Controller cursor speed",
        note: "",
        env: "TOUCHHLE_CONTROLLER_SPEED",
        choices: &["Slow", "Normal", "Fast", "Very fast"],
        default: 1,
        original: None,
    },
    Extra {
        key: "controller_rumble",
        group: "Controls",
        label: "Vibrate when your base is hit",
        note: "",
        env: "TOUCHHLE_CONTROLLER_RUMBLE",
        choices: &[],
        default: 1,
        original: Some(0),
    },
    Extra {
        key: "spectators",
        group: "Multiplayer",
        label: "Let friends watch",
        note: "They can look at games you host, but not play.",
        env: "TOUCHHLE_SPECTATORS",
        choices: &[],
        default: 1,
        original: Some(0),
    },
    Extra {
        key: "colors",
        group: "Accessibility",
        label: "Game colours",
        note: "Easier to tell apart if you are colour blind.",
        env: "TOUCHHLE_COLORS",
        choices: &["Normal", "Deuteranopia", "Protanopia", "Tritanopia"],
        default: 0,
        original: None,
    },
    Extra {
        key: "text_size",
        group: "Accessibility",
        label: "Overlay text",
        note: "The text the launcher adds on top of the game.",
        env: "TOUCHHLE_TEXT_SIZE",
        choices: &["Normal", "Large", "Extra large"],
        default: 0,
        original: None,
    },
    Extra {
        key: "cursor",
        group: "Accessibility",
        label: "Mouse cursor",
        note: "In the game and here.",
        env: "TOUCHHLE_CURSOR",
        choices: &["Normal", "Large", "Extra large"],
        default: 0,
        original: None,
    },
    Extra {
        key: "high_contrast",
        group: "Accessibility",
        label: "High contrast launcher",
        note: "Stronger text and lines.",
        env: "",
        choices: &[],
        default: 0,
        original: None,
    },
    Extra {
        key: "less_motion",
        group: "Accessibility",
        label: "Less motion",
        note: "No launcher animations, and bases don't shake when hit.",
        env: "TOUCHHLE_LESS_MOTION",
        choices: &[],
        default: 0,
        original: Some(0),
    },
    Extra {
        key: "translate_game",
        group: "Language",
        label: "Translate the game",
        note: "Menus, towers and hints, in the launcher's language",
        env: touchHLE::lang::GAME_ENV,
        choices: &[],
        default: 0,
        original: Some(0),
    },
    Extra {
        key: "custom_looks",
        group: "Cosmetics and seasons",
        label: "Custom looks",
        note: "Yours, and the colours of others in multiplayer",
        env: "TOUCHHLE_LOOKS",
        choices: &[],
        default: 1,
        original: Some(0),
    },
    Extra {
        key: "ranked_seasons",
        group: "Cosmetics and seasons",
        label: "Ranked seasons",
        note: "A monthly ladder with your friends",
        env: "TOUCHHLE_SEASON",
        choices: &[],
        default: 1,
        original: Some(0),
    },
    Extra {
        key: "season_pass",
        group: "Cosmetics and seasons",
        label: "Season pass",
        note: "Free rewards for playing",
        env: "TOUCHHLE_PASS",
        choices: &[],
        default: 1,
        original: Some(0),
    },
];

/// Uses the choices that change the launcher itself. SDL must be running.
pub fn apply_here(c: &Choices) {
    set_high_contrast(c.get("high_contrast") == 1);
    set_less_motion(c.get("less_motion") == 1);
    static CURSOR: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
    let size = c.get("cursor");
    if CURSOR.swap(size, std::sync::atomic::Ordering::Relaxed) != size {
        touchHLE::access::set_cursor(size);
    }
}

/// Features with a page of their own: (name, page).
pub const PAGES: &[(&str, Tab)] = &[
    ("Workshop: themes and shared files", Tab::Workshop),
    ("Invite links", Tab::Links),
    ("Replays", Tab::Replays),
    ("Sync saves between computers", Tab::Sync),
    ("Custom levels", Tab::Levels),
    ("Cosmetics", Tab::Cosmetics),
    ("Season", Tab::Season),
];

/// The choice for every extra, in [EXTRAS] order.
#[derive(Clone, PartialEq, Debug)]
pub struct Choices(Vec<u8>);

impl Default for Choices {
    fn default() -> Self {
        Choices(EXTRAS.iter().map(|e| e.default).collect())
    }
}

impl Choices {
    pub fn get(&self, key: &str) -> u8 {
        self.0[EXTRAS.iter().position(|e| e.key == key).unwrap()]
    }

    pub fn set(&mut self, key: &str, v: u8) {
        self.0[EXTRAS.iter().position(|e| e.key == key).unwrap()] = v;
    }

    /// Reads a settings line; false if it is not an extra's.
    pub fn load_line(&mut self, key: &str, v: &str) -> bool {
        let Some(i) = EXTRAS.iter().position(|e| e.key == key) else {
            return false;
        };
        let most = EXTRAS[i].choices.len().max(2) as u8 - 1;
        self.0[i] = v.trim().parse().unwrap_or(EXTRAS[i].default).min(most);
        true
    }

    pub fn save_lines(&self) -> String {
        EXTRAS
            .iter()
            .zip(&self.0)
            .map(|(e, v)| format!("{}={v}\n", e.key))
            .collect()
    }

    pub fn for_original(&self) -> Self {
        Choices(
            EXTRAS
                .iter()
                .zip(&self.0)
                .map(|(e, &v)| e.original.unwrap_or(v))
                .collect(),
        )
    }

    /// What to set for the game.
    pub fn env(&self) -> impl Iterator<Item = (&'static str, String)> + '_ {
        EXTRAS
            .iter()
            .zip(&self.0)
            .filter(|(e, _)| !e.env.is_empty())
            .map(|(e, v)| (e.env, v.to_string()))
    }
}

impl App {
    pub(crate) fn draw_extras(&mut self, ui: &mut Ui, (x, y, w, h): (i32, i32, i32, i32)) {
        let gap = 12;
        let colw = if PAGES.is_empty() { w } else { (w - gap) / 2 };
        let row_h = |e: &Extra| ROW + if e.note.is_empty() { 0 } else { NOTE_H };
        let content: i32 = EXTRAS
            .iter()
            .enumerate()
            .map(|(i, e)| row_h(e) + if starts_group(i) { 18 + 4 + 20 } else { 0 })
            .sum();
        let off = ui.scroll_area(SCROLL_ID, x, y, colw + gap, h, content);
        let mut ry = y - off;
        let mut picked = None;
        for (i, e) in EXTRAS.iter().enumerate() {
            if starts_group(i) {
                ui.section(x, ry, e.group);
                let n = EXTRAS[i..].iter().take_while(|o| o.group == e.group);
                let tall: i32 = n.map(row_h).sum();
                ui.canvas.glass_card(x, ry + 18, colw, tall + 4, CARD_R);
                ry += 20;
            }
            ui.row(x, ry, colw, e.label, true);
            let v = self.settings.extras.0[i];
            if e.choices.is_empty() {
                if ui.toggle(x, ry, colw, v == 1) {
                    picked = Some((i, 1 - v));
                }
            } else {
                let options: Vec<String> = e.choices.iter().map(|c| c.to_string()).collect();
                let id = COMBO_ID + i as u32;
                if let Some(n) = ui.combo(id, x, ry, colw, &options, v as usize) {
                    picked = Some((i, n as u8));
                }
            }
            if !e.note.is_empty() {
                ui.canvas
                    .text(x + 18, ry + ROW - 6, 12.0, section_col(), e.note, false);
            }
            ry += row_h(e);
            if starts_group(i + 1) {
                ry += 22;
            }
        }
        ui.end_scroll_area();
        if let Some((i, v)) = picked {
            self.settings.extras.0[i] = v;
            apply_here(&self.settings.extras);
            self.settings.save(&self.base);
        }
        if !PAGES.is_empty() {
            let px = x + colw + gap;
            ui.section(px, y, "More");
            let r = ui.card(px, y + 18, colw, PAGES.len() as i32);
            for (i, (name, tab)) in PAGES.iter().enumerate() {
                if ui.action_row(px, r + i as i32 * ROW, colw, name, true) {
                    self.tab = *tab;
                }
            }
        }
    }
}

fn starts_group(i: usize) -> bool {
    i >= EXTRAS.len() || i == 0 || EXTRAS[i].group != EXTRAS[i - 1].group
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_survive_saving_and_original_mode() {
        let mut c = Choices::default();
        assert!(c.load_line("wave_preview", "1") && !c.load_line("volume", "1"));
        assert_eq!(c.for_original().get("wave_preview"), 0);
        for e in EXTRAS {
            let v = (e.choices.len().max(2) - 1) as u8;
            assert!(c.load_line(e.key, "200"), "{}", e.key);
            assert_eq!(c.get(e.key), v);
        }
        let mut back = Choices::default();
        for line in c.save_lines().lines() {
            let (k, v) = line.split_once('=').unwrap();
            assert!(back.load_line(k, v));
        }
        assert_eq!(back, c);
        let mut keys: Vec<_> = EXTRAS.iter().map(|e| e.key).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), EXTRAS.len());
    }
}
