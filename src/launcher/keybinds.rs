/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The "Hotkeys" page: every in-game keyboard shortcut with what it does, its
//! key (click it, then press a key to change it) and its default.
//!
//! The actions and defaults come from `touchHLE::hotkey_actions`, shared with
//! the game. The keys are saved as `key_<action>=<key>` lines in
//! launcher_settings.txt and passed to the game as TOUCHHLE_KEYBINDS.

use crate::ui::*;
use touchHLE::hotkey_actions::{self, ACTIONS};

const SCROLL_ID: u32 = 960;
/// Height of one shortcut row, and of a group heading.
const RH: i32 = 50;
const HEAD_H: i32 = 30;

/// The groups the page shows, by the start of the action ids they hold.
const GROUPS: &[(&str, &[&str])] = &[
    ("Building", &["tower_", "keep_placing", "prev_tower", "next_tower"]),
    ("Selected tower", &["upgrade", "sell", "target"]),
    ("Game", &["speed", "next_wave", "pause", "cancel"]),
    ("Magic", &["magic", "spell_"]),
    ("Overlays (every game)", &["perf_overlay", "net_stats"]),
];

/// The key of every action, in [ACTIONS] order ("" = none).
#[derive(Clone, PartialEq)]
pub struct Keys(pub Vec<String>);

impl Default for Keys {
    fn default() -> Self {
        Keys(ACTIONS.iter().map(|a| a.1.to_string()).collect())
    }
}

impl Keys {
    /// Reads a `key_<action>` settings line; false if it is not one.
    pub fn load_line(&mut self, k: &str, v: &str) -> bool {
        let Some(id) = k.strip_prefix("key_") else {
            return false;
        };
        if let Some(i) = ACTIONS.iter().position(|a| a.0 == id) {
            self.0[i] = hotkey_actions::key_name(v.trim()).to_string();
        }
        true
    }

    /// The `key_<action>=<key>` settings lines.
    pub fn save_lines(&self) -> String {
        ACTIONS
            .iter()
            .zip(&self.0)
            .map(|(a, k)| format!("key_{}={}\n", a.0, k))
            .collect()
    }

    /// The TOUCHHLE_KEYBINDS value: only the keys changed from the default.
    pub fn env(&self) -> Option<String> {
        let changed: Vec<(String, String)> = ACTIONS
            .iter()
            .zip(&self.0)
            .filter(|(a, k)| a.1 != k.as_str())
            .map(|(a, k)| (a.0.to_string(), k.clone()))
            .collect();
        (!changed.is_empty()).then(|| hotkey_actions::format(&changed))
    }
}

/// How a key is written on its chip.
fn key_label(k: &str) -> String {
    match k {
        "" => "None".into(),
        "," => "Comma ,".into(),
        "." => "Period .".into(),
        "/" => "Slash /".into(),
        ";" => "Semicolon ;".into(),
        "'" => "Quote '".into(),
        "-" => "Minus -".into(),
        "=" => "Equals =".into(),
        "`" => "Backquote `".into(),
        "\\" => "Backslash \\".into(),
        "[" => "Bracket [".into(),
        "]" => "Bracket ]".into(),
        "Return" => "Enter".into(),
        _ => k.to_string(),
    }
}

#[derive(Default)]
pub struct Page {
    /// The row waiting for a key press.
    listening: Option<usize>,
    /// The last change's note (a key taken from another action).
    note: Option<(String, bool)>,
}

impl Page {
    /// Whether a row waits for a key.
    pub fn listening(&self) -> bool {
        self.listening.is_some()
    }

    /// Draws the page. `pressed` is the SDL name of a key pressed this
    /// frame. Returns true when a key changed (save the settings).
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        (x0, top, w, h): (i32, i32, i32, i32),
        keys: &mut Keys,
        pressed: Option<&str>,
    ) -> bool {
        let mut changed = false;

        // A key for the row that is listening. Esc cancels.
        if let Some(i) = self.listening {
            if ui.escape {
                ui.escape = false;
                self.listening = None;
            } else if let Some(k) = pressed {
                self.listening = None;
                changed |= self.assign(keys, i, k);
            }
        }

        // Header: what the page is, and Reset to defaults.
        ui.canvas.text(
            x0 + 2,
            top,
            13.0,
            muted(),
            "Shortcuts work while a level is being played. Click a key, then press the new one.",
            false,
        );
        ui.canvas.text(
            x0 + 2,
            top + 20,
            12.0,
            section_col(),
            "Esc cancels \u{00b7} right-click a key to clear it \u{00b7} changed keys are highlighted",
            false,
        );
        let all_default = *keys == Keys::default();
        let (bw, bh) = (150, 32);
        let bx = x0 + w - 14 - bw;
        if all_default {
            ui.canvas
                .round_rect_a(bx, top - 2, bw, bh, 7, control(), 0.5);
            let tw = ui.canvas.text_width(13.0, "Reset to defaults", true);
            ui.canvas.text(
                bx + (bw - tw) / 2,
                top + 7,
                13.0,
                dim(),
                "Reset to defaults",
                true,
            );
        } else if ui.pill(bx, top - 2, bw, bh, "Reset to defaults", control()) {
            *keys = Keys::default();
            self.listening = None;
            self.note = Some(("All keys are back to their defaults.".into(), true));
            changed = true;
        }
        // Room for one note line is always kept, so the list never jumps.
        let list_top = top + 66;
        if let Some((note, ok)) = &self.note {
            ui.canvas.circle(
                x0 as f32 + 6.0,
                top as f32 + 51.0,
                3.5,
                if *ok { GOOD } else { BAD },
            );
            ui.canvas
                .text(x0 + 16, top + 44, 12.0, muted(), note, false);
        } else {
            // The fixed quit key, in that line when there is no note.
            let quit = if cfg!(target_os = "macos") {
                "Cmd+Q quits the game, like closing its window. In a level it asks first."
            } else {
                "Ctrl+Q (or Alt+F4) quits the game, like closing its window. In a level it asks first."
            };
            ui.canvas
                .text(x0 + 2, top + 44, 12.0, section_col(), quit, false);
        }

        // The rows, by group.
        let groups: Vec<(&str, Vec<usize>)> = GROUPS
            .iter()
            .map(|(name, prefixes)| {
                let rows = (0..ACTIONS.len())
                    .filter(|&i| prefixes.iter().any(|p| ACTIONS[i].0.starts_with(p)))
                    .collect();
                (*name, rows)
            })
            .collect();
        let content_h: i32 = groups
            .iter()
            .map(|(_, rows)| HEAD_H + rows.len() as i32 * RH + 16)
            .sum();
        let list_h = top + h - list_top;
        let off = ui.scroll_area(SCROLL_ID, x0, list_top, w, list_h, content_h);
        let mut y = list_top - off;
        let key_w = 132;
        let def_w = 96;
        for (name, rows) in &groups {
            ui.section(x0, y + 8, name);
            y += HEAD_H;
            let card_h = rows.len() as i32 * RH;
            if y + card_h >= list_top && y < list_top + list_h {
                ui.canvas.glass_card(x0, y, w - 14, card_h, CARD_R);
            }
            for (n, &i) in rows.iter().enumerate() {
                let ry = y + n as i32 * RH;
                if ry + RH < list_top || ry > list_top + list_h {
                    continue;
                }
                let (id, default, label, about) = ACTIONS[i];
                let cur = keys.0[i].as_str();
                let is_changed = cur != default;
                let rw = w - 14;
                if n > 0 {
                    ui.canvas
                        .fill_rect_a(x0 + 14, ry, rw - 28, 1, line_col(), 0.7);
                }
                if is_changed {
                    ui.canvas
                        .round_rect_a(x0 + 3, ry + 3, rw - 6, RH - 6, 7, accent(), 0.10);
                    ui.canvas.fill_rect(x0 + 3, ry + 10, 3, RH - 20, accent());
                }
                ui.canvas
                    .text(x0 + 18, ry + 8, 14.0, text_col(), label, true);
                ui.canvas
                    .text(x0 + 18, ry + 28, 12.0, muted(), about, false);

                // The key chip: click to listen, right-click to clear.
                let kx = x0 + rw - 18 - key_w - 34;
                let (ky, kh) = (ry + 9, RH - 18);
                let listening = self.listening == Some(i);
                let t = ui.hover_t(kx, ky, key_w, kh);
                let fill = if listening {
                    mix(field(), accent(), 0.25)
                } else {
                    mix(field(), control_hi(), 0.5 * t)
                };
                ui.canvas.round_rect(kx, ky, key_w, kh, 7, fill);
                let edge_col = if listening || is_changed {
                    accent()
                } else {
                    control()
                };
                ui.canvas.border_impl(
                    kx,
                    ky,
                    key_w,
                    kh,
                    7,
                    if listening { 0.9 } else { 0.5 },
                    |_| edge_col,
                );
                let text = if listening {
                    "Press a key...".to_string()
                } else {
                    key_label(cur)
                };
                let col = if listening {
                    accent()
                } else if cur.is_empty() {
                    dim()
                } else {
                    text_col()
                };
                let tw = ui.canvas.text_width(13.0, &text, true);
                ui.canvas.text(
                    kx + (key_w - tw) / 2,
                    ky + (kh - 13) / 2 - 1,
                    13.0,
                    col,
                    &text,
                    true,
                );
                if ui.clicked(kx, ky, key_w, kh) {
                    self.listening = if listening { None } else { Some(i) };
                }
                if ui.right_clicked(kx, ky, key_w, kh) && !cur.is_empty() {
                    keys.0[i].clear();
                    self.listening = None;
                    self.note = Some((format!("{label} has no key now."), true));
                    changed = true;
                }

                // The default, greyed, and a reset button when changed.
                let dx = kx - 12 - def_w;
                let def = format!("Default: {}", key_label(default));
                let dw = ui.canvas.text_width(12.0, &def, false);
                ui.canvas.text(
                    dx + def_w - dw,
                    ry + (RH - 12) / 2 - 1,
                    12.0,
                    dim(),
                    &def,
                    false,
                );
                let (rx, rcy) = (kx + key_w + 17, ry + RH / 2);
                if is_changed {
                    let t = ui.hover_t(rx - 13, rcy - 13, 26, 26);
                    if t > 0.0 {
                        ui.canvas
                            .circle_a(rx as f32, rcy as f32, 13.0, control(), t);
                    }
                    draw_reset_icon(
                        &mut ui.canvas,
                        rx as f32,
                        rcy as f32,
                        mix(muted(), text_col(), t),
                    );
                    if ui.clicked(rx - 13, rcy - 13, 26, 26) {
                        changed |= self.assign(keys, i, default);
                    }
                }
                let _ = id;
            }
            y += card_h + 16;
        }
        ui.end_scroll_area();
        changed
    }

    /// Gives action `i` the key `k`, taking it from any action that had it.
    fn assign(&mut self, keys: &mut Keys, i: usize, k: &str) -> bool {
        if keys.0[i] == k {
            return false;
        }
        let label = ACTIONS[i].2;
        self.note = Some((format!("{label}: {}.", key_label(k)), true));
        if !k.is_empty() {
            for j in 0..keys.0.len() {
                if j != i && keys.0[j].eq_ignore_ascii_case(k) {
                    keys.0[j].clear();
                    self.note = Some((
                        format!(
                            "{} was already used by {}, which now has no key.",
                            key_label(k),
                            ACTIONS[j].2
                        ),
                        false,
                    ));
                }
            }
        }
        keys.0[i] = k.to_string();
        true
    }
}

/// A circular arrow (reset to default).
fn draw_reset_icon(c: &mut Canvas, cx: f32, cy: f32, col: u32) {
    let r = 5.5;
    let steps = 14;
    let (a0, a1) = (0.6f32, 0.6 + 1.6 * std::f32::consts::PI);
    for s in 0..steps {
        let t0 = a0 + (a1 - a0) * s as f32 / steps as f32;
        let t1 = a0 + (a1 - a0) * (s + 1) as f32 / steps as f32;
        c.line(
            cx + r * t0.cos(),
            cy + r * t0.sin(),
            cx + r * t1.cos(),
            cy + r * t1.sin(),
            1.6,
            col,
        );
    }
    // Arrow head at the start of the arc.
    let (hx, hy) = (cx + r * a0.cos(), cy + r * a0.sin());
    c.line(hx, hy, hx + 3.5, hy - 0.5, 1.6, col);
    c.line(hx, hy, hx + 0.5, hy - 3.5, 1.6, col);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip() {
        let mut k = Keys::default();
        assert_eq!(k.env(), None);
        k.0[0] = ";".into();
        k.0[1].clear();
        let mut back = Keys::default();
        for line in k.save_lines().lines() {
            let (a, b) = line.split_once('=').unwrap();
            assert!(back.load_line(a, b));
        }
        assert!(back == k);
        let env = k.env().unwrap();
        let parsed = hotkey_actions::parse(&env);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0], (ACTIONS[0].0.to_string(), ";".to_string()));
        assert_eq!(parsed[1], (ACTIONS[1].0.to_string(), String::new()));
    }

    #[test]
    fn modifier_alone() {
        let mut k = Keys::default();
        let at = |id| ACTIONS.iter().position(|a| a.0 == id).unwrap();
        // Either Shift key is "Shift", also in settings from older versions.
        assert!(k.load_line("key_keep_placing", "Right Shift"));
        assert!(k == Keys::default());
        // Giving it to another action takes it from "Keep placing".
        let mut page = Page::default();
        let pressed = hotkey_actions::key_name("Left Shift");
        assert!(page.assign(&mut k, at("speed"), pressed));
        assert_eq!(k.0[at("speed")], "Shift");
        assert_eq!(k.0[at("keep_placing")], "");
        assert!(page.assign(&mut k, at("keep_placing"), hotkey_actions::key_name("Left Ctrl")));
        assert_eq!(k.env().unwrap(), "keep_placing=Ctrl;speed=Shift");
    }

    #[test]
    fn every_action_is_on_the_page() {
        for a in ACTIONS {
            let n = GROUPS
                .iter()
                .flat_map(|g| g.1)
                .filter(|p| a.0.starts_with(**p))
                .count();
            assert_eq!(n, 1, "{}", a.0);
        }
    }
}
