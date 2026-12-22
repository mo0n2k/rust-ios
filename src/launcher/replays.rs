/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The "Replays" page: the levels the game recorded, to watch or delete.

use crate::multiplayer::Action;
use crate::save;
use crate::ui::*;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use touchHLE::p2p::replay::{self, Info};

const SCROLL_ID: u32 = 1980;
const RH: i32 = 48;
/// The game may add one while the page is open.
const LOOK_EVERY: Duration = Duration::from_secs(3);

#[derive(Default)]
pub struct Page {
    list: Vec<(PathBuf, Result<Info, String>)>,
    looked: Option<Instant>,
    /// The replay whose Delete was pressed once.
    asked: Option<PathBuf>,
}

/// What pressing something on the page leads to.
pub enum Did {
    Watch(Action),
    Say(bool, String),
    /// The switch was pressed.
    Record(bool),
}

/// "4:05", or "1:02:09" for a very long level.
fn length(ms: u64) -> String {
    let s = ms / 1000;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn describe(info: &Info) -> (String, String) {
    let name = if info.level.is_empty() {
        "Unknown level"
    } else {
        &info.level
    };
    let mut parts = vec![info.mode().to_string()];
    if info.players > 1 {
        parts.push(format!("{} players", info.players));
    }
    parts.push(save::local_date(info.date));
    parts.push(length(info.length_ms));
    (name.to_string(), parts.join(" \u{00b7} "))
}

impl Page {
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        (x, y, w, h): (i32, i32, i32, i32),
        base: &Path,
        recording: bool,
        can_watch: bool,
    ) -> Option<Did> {
        if self.looked.is_none_or(|t| t.elapsed() >= LOOK_EVERY) {
            self.looked = Some(Instant::now());
            self.list = replay::list(&base.join(replay::FOLDER));
        }
        let mut did = None;
        ui.section(x, y, "Recording");
        let r = ui.card(x, y + 18, w, 1);
        ui.row(x, r, w, "Record the levels I play", true);
        if ui.toggle(x, r, w, recording) {
            did = Some(Did::Record(!recording));
        }
        let top = y + 18 + ROW + 4 + 22;
        ui.section(x, top, "Replays");
        let top = top + 22;
        if self.list.is_empty() {
            let text = if recording {
                "Nothing yet. Levels you play from now on show up here."
            } else {
                "Nothing yet. Turn recording on, then play a level."
            };
            ui.canvas.text(x + 14, top + 8, 13.0, muted(), text, false);
            return did;
        }
        let list_h = h - (top - y) - 24;
        let content = self.list.len() as i32 * RH;
        let mut ry = top - ui.scroll_area(SCROLL_ID, x, top, w, list_h, content);
        let mut delete = None;
        for (path, info) in &self.list {
            if ry + RH >= top && ry <= top + list_h {
                ui.highlight(x, ry, w, RH - 4, 7, false);
                let (name, detail) = match info {
                    Ok(info) => describe(info),
                    Err(why) => ("Can't be played".into(), why.clone()),
                };
                let ok = info.is_ok();
                let name_col = if ok { text_col() } else { dim() };
                ui.canvas.text(x + 14, ry + 6, 13.0, name_col, &name, true);
                let detail_col = if ok { muted() } else { BAD };
                ui.canvas
                    .text(x + 14, ry + 24, 11.0, detail_col, &detail, false);
                let asked = self.asked.as_ref() == Some(path);
                let label = if asked { "Delete it?" } else { "Delete" };
                let mut bx = x + w - 14 - 88;
                if ui.pill(
                    bx,
                    ry + 9,
                    88,
                    26,
                    label,
                    if asked { BAD } else { control() },
                ) {
                    delete = Some(path.clone());
                }
                if let Ok(info) = info {
                    bx -= 78;
                    let col = if can_watch { accent() } else { control() };
                    if ui.pill(bx, ry + 9, 70, 26, "Watch", col) && can_watch {
                        did = Some(watch(path));
                    }
                    let result = info.outcome();
                    let col = match info.result {
                        2 => GOOD,
                        1 => BAD,
                        _ => muted(),
                    };
                    let tw = ui.canvas.text_width(12.0, result, false);
                    ui.canvas
                        .text(bx - 16 - tw, ry + 14, 12.0, col, result, false);
                }
            }
            ry += RH;
        }
        ui.end_scroll_area();
        let note = "The oldest replays are deleted when they take more than 200 MB.";
        ui.canvas
            .text(x + 14, y + h - 14, 12.0, section_col(), note, false);
        if let Some(path) = delete {
            if self.asked.take().as_ref() == Some(&path) {
                self.looked = None;
                did = Some(match std::fs::remove_file(&path) {
                    Ok(()) => Did::Say(true, "Replay deleted.".into()),
                    Err(e) => Did::Say(false, format!("Could not delete the replay: {e}")),
                });
            } else {
                self.asked = Some(path);
            }
        } else if ui.click.is_some() {
            // A click anywhere else takes the question back.
            self.asked = None;
        }
        did
    }
}

/// Reads all of it first, so that a damaged one is not found in the game.
fn watch(path: &Path) -> Did {
    match replay::read(path) {
        Ok(_) => {
            let file = path.to_string_lossy().into_owned();
            let env = vec![("TOUCHHLE_REPLAY", file)];
            Did::Watch(Action::Launch(env, "Opening the replay...".into()))
        }
        Err(e) => Did::Say(false, e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_of_the_list() {
        assert_eq!(length(245_900), "4:05");
        assert_eq!(length(3_729_000), "1:02:09");
        let (name, detail) = describe(&Info {
            gametype: 4,
            players: 3,
            length_ms: 61_000,
            date: 1_798_000_000,
            ..Default::default()
        });
        assert_eq!(name, "Unknown level");
        assert!(detail.starts_with("Cooperative \u{b7} 3 players \u{b7} "));
        assert!(detail.ends_with(" \u{b7} 1:01"));
    }
}
