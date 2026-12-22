/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! First-time setup: a guided walk through adding the game, checking it is
//! the stock 1.14 IPA, getting the server files, basic settings and the
//! first save. Shown when the launcher starts without a settings file (or
//! with `setup_done=0` in it), skippable, and started again from Settings.

use crate::ui::*;
use crate::{draw_icon, scan_games, App, Tab, PRESETS, RESOLUTIONS, SPICE};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// SHA-1 of the stock, unmodified Spice Bandits 1.14 IPA.
pub const STOCK_SHA1: &str = "d9cb9ec934ca04db541ccf8d35927f7ed7013611";

const STEPS: [&str; 7] = [
    "Welcome",
    "Your game",
    "Server files",
    "Basic settings",
    "Game tweaks",
    "Your save",
    "All set",
];

const ID_IPA: u32 = 7301;
const ID_ASSETS: u32 = 7302;
const ID_SAVE: u32 = 7303;

/// Whether the launcher should open the setup guide at startup.
pub fn first_run(settings_file: &Path) -> bool {
    match fs::read_to_string(settings_file) {
        Err(_) => true,
        Ok(t) => t.lines().any(|l| l.trim() == "setup_done=0"),
    }
}

/// Lowercase hex SHA-1 of a file.
pub fn sha1_file(path: &Path) -> Result<String, String> {
    use sha1::{Digest, Sha1};
    let mut f = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut h = Sha1::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Result of a background job: None while it runs.
type Slot<T> = Arc<Mutex<Option<Result<T, String>>>>;

fn spawn<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Slot<T> {
    let slot: Slot<T> = Arc::new(Mutex::new(None));
    let s2 = slot.clone();
    std::thread::spawn(move || {
        let r = f();
        *s2.lock().unwrap() = Some(r);
    });
    slot
}

#[derive(Default)]
pub struct Setup {
    step: usize,
    /// SHA-1 of `hash_for`, computed in the background.
    hash: Option<Slot<String>>,
    hash_for: Option<PathBuf>,
    /// Copying an IPA into the games folder.
    copy: Option<Slot<PathBuf>>,
    /// Message under the current step: (good, text).
    msg: Option<(bool, String)>,
    /// The save name field was filled for this step.
    save_filled: bool,
}

impl Setup {
    /// A save was made from the menu: show its name in the name box, and
    /// the result under the step.
    pub(crate) fn saved_name(&mut self, msg: String) {
        self.save_filled = false;
        self.msg = Some((true, msg));
    }
}

impl App {
    /// The Spice Bandits copy setup works with: the selected game if it is
    /// Spice Bandits, else the first copy in the library.
    fn setup_game(&self) -> Option<&crate::Game> {
        self.selected()
            .filter(|g| g.bundle_id == SPICE)
            .or_else(|| self.games.iter().find(|g| g.bundle_id == SPICE))
    }

    /// Draws the setup guide over the whole window (instead of the pages).
    pub(crate) fn draw_setup(&mut self, ui: &mut Ui) {
        let (w, h) = (crate::W as i32, crate::H as i32);
        let side = 200;
        let Some(mut st) = self.setup.take() else {
            return;
        };
        let mut close = false;

        // Sidebar: the steps.
        ui.section(20, 88, "First-time setup");
        for (i, name) in STEPS.iter().enumerate() {
            let y = 108 + i as i32 * 46;
            let active = i == st.step;
            let clicked = ui.nav_item(12, y, side - 24, 38, name, active);
            let (cx, cy) = (33.0, y as f32 + 19.0);
            if i < st.step {
                ui.canvas.circle(cx, cy, 8.0, accent());
                let c = on_color(accent());
                ui.canvas.line(cx - 3.5, cy, cx - 1.0, cy + 3.0, 1.8, c);
                ui.canvas
                    .line(cx - 1.0, cy + 3.0, cx + 4.0, cy - 3.0, 1.8, c);
            } else {
                ui.canvas
                    .ring(cx, cy, 8.0, 1.6, if active { accent() } else { muted() });
                ui.canvas.text_centered(
                    cx as i32,
                    cy as i32 - 6,
                    11.0,
                    if active { accent() } else { muted() },
                    &(i + 1).to_string(),
                    true,
                );
            }
            // Earlier steps can be revisited.
            if clicked && i < st.step {
                st.step = i;
                st.msg = None;
            }
        }

        // Top bar.
        let x0 = side + 14;
        let cw = w - x0 - 14;
        ui.canvas
            .text(x0, 28, 17.0, text_col(), STEPS[st.step], true);
        let tw = ui.canvas.text_width(17.0, STEPS[st.step], true);
        let sub = format!("Step {} of {}", st.step + 1, STEPS.len());
        ui.canvas
            .text(x0 + tw + 12, 32, 12.0, section_col(), &sub, false);
        if st.step + 1 < STEPS.len() && ui.pill(w - 14 - 120, 22, 120, 32, "Skip setup", control())
        {
            close = true;
        }
        ui.canvas
            .fill_rect(side + 1, 70, w - side - 2, 1, line_col());

        let area = (x0, 92, cw, h - 92 - 70);
        let mut next_ok = true;
        match st.step {
            0 => self.setup_welcome(ui, area),
            1 => next_ok = self.setup_game_step(ui, area, &mut st),
            2 => self.setup_assets(ui, area, &mut st),
            3 => self.setup_settings(ui, area),
            4 => self.setup_tweaks(ui, area),
            5 => self.setup_save(ui, area, &mut st),
            _ => self.setup_done(ui, area),
        }

        // Message and the Back / Next buttons.
        if let Some((ok, m)) = &st.msg {
            let col = if *ok { GOOD } else { BAD };
            ui.canvas.circle(x0 as f32 + 4.0, (h - 31) as f32, 3.5, col);
            ui.canvas.push_clip(x0, h - 50, cw - 260, 40);
            ui.canvas.text(x0 + 14, h - 39, 13.0, muted(), m, false);
            ui.canvas.pop_clip();
        }
        let by = h - 52;
        let last = st.step + 1 == STEPS.len();
        let next = match st.step {
            0 => "Start",
            _ if last => "Finish",
            _ => "Next",
        };
        if ui.pill(
            w - 14 - 120,
            by,
            120,
            36,
            next,
            if next_ok { accent() } else { control() },
        ) {
            if last {
                close = true;
                self.set_status(true, "Setup done. Press Play to start the game.");
            } else {
                st.step += 1;
                st.msg = None;
            }
        }
        if st.step > 0 && ui.pill(w - 14 - 120 - 12 - 100, by, 100, 36, "Back", control()) {
            st.step -= 1;
            st.msg = None;
        }

        if close {
            // Writing the settings file marks setup as done.
            self.settings.save(&self.base);
            ui.escape = true;
        } else {
            self.setup = Some(st);
        }
    }

    fn setup_welcome(&mut self, ui: &mut Ui, (x0, y0, w, _h): (i32, i32, i32, i32)) {
        ui.canvas.glass_card(x0, y0, w, 330, CARD_R);
        if let Some(logo) = &self.logo {
            ui.canvas.blit(logo, x0 + 28, y0 + 28, 64, 64);
        }
        ui.canvas.text(
            x0 + 110,
            y0 + 34,
            22.0,
            text_col(),
            "Welcome to Rust iOS",
            true,
        );
        ui.canvas.text(
            x0 + 110,
            y0 + 66,
            13.0,
            muted(),
            "This launcher runs Spice Bandits 1.14 with touchHLE.",
            false,
        );
        let lines = [
            (
                "1",
                "Add your own copy of the game and check it is the stock 1.14.",
            ),
            (
                "2",
                "Get the level and costume files the game used to download.",
            ),
            ("3", "Pick a window size, volume and colours."),
            ("4", "Name your first save."),
        ];
        for (i, (n, l)) in lines.iter().enumerate() {
            let y = y0 + 124 + i as i32 * 40;
            ui.canvas
                .circle((x0 + 42) as f32, y as f32 + 9.0, 12.0, control());
            ui.canvas
                .text_centered(x0 + 42, y + 2, 12.0, accent(), n, true);
            ui.canvas.text(x0 + 66, y + 2, 14.0, text_col(), l, false);
        }
        ui.canvas.text(
            x0 + 28,
            y0 + 296,
            12.0,
            section_col(),
            "It takes about two minutes. You can skip it and change everything later.",
            false,
        );
        self.draw_language(ui, x0, y0 + 330 + 22, w);
    }

    /// Returns whether a game is ready (Next is highlighted).
    fn setup_game_step(
        &mut self,
        ui: &mut Ui,
        (x0, y0, w, _h): (i32, i32, i32, i32),
        st: &mut Setup,
    ) -> bool {
        // A finished copy: rescan and select the new game.
        let copied = st.copy.as_ref().and_then(|c| c.lock().unwrap().take());
        if let Some(r) = copied {
            st.copy = None;
            match r {
                Ok(path) => {
                    self.games = scan_games(&self.base, &self.settings.apps_dir);
                    self.backdrop_for = None;
                    let found = self
                        .games
                        .iter()
                        .find(|g| g.path == path)
                        .map(|g| g.bundle_id.clone());
                    match found {
                        Some(id) if id == SPICE => {
                            self.settings.selected = path.to_string_lossy().into();
                            st.msg = Some((true, "Added to the library.".into()));
                        }
                        Some(_) => st.msg = Some((false, "That game is not Spice Bandits.".into())),
                        None => st.msg = Some((false, "That file is not a readable .ipa.".into())),
                    }
                    self.refresh_profiles();
                    self.refresh_save();
                }
                Err(e) => st.msg = Some((false, e)),
            }
        }

        let colw = w;
        ui.section(x0, y0, "Spice Bandits in your library");
        let spice: Vec<(PathBuf, String, String)> = self
            .games
            .iter()
            .filter(|g| g.bundle_id == SPICE)
            .map(|g| (g.path.clone(), g.name.clone(), g.version.clone()))
            .collect();
        let chosen = self.setup_game().map(|g| g.path.clone());
        let rows = spice.len().clamp(1, 3) as i32;
        let top = y0 + 18;
        ui.canvas.glass_card(x0, top, colw, rows * 56 + 12, 9);
        if spice.is_empty() {
            ui.canvas.row_text(
                x0 + 18,
                top + 16,
                30,
                muted(),
                "Not found yet. Add your .ipa below.",
                false,
            );
        }
        let mut pick = None;
        for (i, (path, name, ver)) in spice.iter().take(3).enumerate() {
            let ry = top + 6 + i as i32 * 56;
            let sel = chosen.as_ref() == Some(path);
            ui.highlight(x0 + 6, ry, colw - 12, 52, 8, sel);
            if let Some(img) = self
                .games
                .iter()
                .find(|g| &g.path == path)
                .and_then(|g| g.icon.as_ref())
            {
                ui.canvas.blit(img, x0 + 16, ry + 8, 36, 36);
            }
            ui.canvas.text(
                x0 + 64,
                ry + 9,
                14.0,
                text_col(),
                &format!("{name} {ver}"),
                true,
            );
            let file = path.file_name().unwrap_or_default().to_string_lossy();
            ui.canvas
                .text(x0 + 64, ry + 28, 12.0, muted(), &file, false);
            if sel {
                ui.canvas
                    .circle((x0 + colw - 24) as f32, ry as f32 + 26.0, 4.0, accent());
            }
            if ui.clicked(x0 + 6, ry, colw - 12, 52) {
                pick = Some(path.clone());
            }
        }
        if let Some(p) = pick {
            self.settings.selected = p.to_string_lossy().into();
            self.settings.save(&self.base);
            self.refresh_profiles();
            self.refresh_save();
        }

        // The stock check.
        let cy = top + rows * 56 + 12 + 24;
        ui.section(x0, cy, "Stock 1.14 check (SHA-1)");
        ui.canvas.glass_card(x0, cy + 18, colw, 92, 9);
        let chosen = self
            .setup_game()
            .map(|g| (g.path.clone(), g.version.clone()));
        if chosen.as_ref().map(|c| &c.0) != st.hash_for.as_ref() {
            st.hash_for = chosen.as_ref().map(|c| c.0.clone());
            st.hash = chosen.as_ref().and_then(|(p, _)| {
                let is_ipa = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ipa"));
                let p = p.clone();
                is_ipa.then(|| spawn(move || sha1_file(&p)))
            });
        }
        let (line1, line2, col) = match (&chosen, &st.hash) {
            (None, _) => ("No game chosen yet.".to_string(), String::new(), muted()),
            (Some(_), None) => (
                "A folder (.app) can't be checked.".to_string(),
                "The check needs the original .ipa file.".to_string(),
                muted(),
            ),
            (Some((_, ver)), Some(h)) => match &*h.lock().unwrap() {
                None => (
                    "Checking...".to_string(),
                    "Reading the whole file.".to_string(),
                    muted(),
                ),
                Some(Ok(sum)) if sum == STOCK_SHA1 => (
                    "Matches the stock Spice Bandits 1.14 IPA.".to_string(),
                    sum.clone(),
                    GOOD,
                ),
                Some(Ok(sum)) => (
                    format!(
                        "Not the stock 1.14 IPA{}. It may still run.",
                        if ver.is_empty() {
                            String::new()
                        } else {
                            format!(" (this is {ver})")
                        }
                    ),
                    format!("{sum} (expected {STOCK_SHA1})"),
                    BAD,
                ),
                Some(Err(e)) => (format!("Could not read it: {e}"), String::new(), BAD),
            },
        };
        ui.canvas
            .circle((x0 + 26) as f32, (cy + 18 + 28) as f32, 5.0, col);
        ui.canvas
            .text(x0 + 42, cy + 18 + 19, 14.0, text_col(), &line1, true);
        ui.canvas.push_clip(x0 + 14, cy + 18, colw - 28, 92);
        ui.canvas
            .text(x0 + 42, cy + 18 + 44, 11.5, muted(), &line2, false);
        ui.canvas.pop_clip();
        ui.canvas.text(
            x0 + 42,
            cy + 18 + 64,
            11.5,
            section_col(),
            "Fixes are made in memory, so your IPA is never changed.",
            false,
        );

        // Adding an IPA.
        let ay = cy + 18 + 92 + 24;
        ui.section(x0, ay, "Add an .ipa");
        ui.canvas.glass_card(x0, ay + 18, colw, 100, 9);
        let busy = st.copy.is_some();
        let (path, entered) = ui.path_field(
            ID_IPA,
            x0 + 14,
            ay + 32,
            colw - 28 - 140 - 96,
            "Path to Spice Bandits 1.14.ipa",
        );
        // Browse picks the file and adds it straight away.
        let picked = ui.browse(
            ID_IPA,
            x0 + colw - 14 - 128 - 96,
            ay + 31,
            88,
            32,
            "Browse...",
            crate::picker::Kind::Ipa,
        );
        let add = ui.pill(
            x0 + colw - 14 - 128,
            ay + 31,
            128,
            32,
            if busy { "Copying..." } else { "Add to library" },
            if busy { control() } else { accent() },
        );
        ui.canvas.text(
            x0 + 18,
            ay + 72,
            12.0,
            section_col(),
            crate::picker::path_hint(),
            false,
        );
        ui.canvas.text(
            x0 + 18,
            ay + 90,
            12.0,
            section_col(),
            "It is copied into the games folder. You can also drop the .ipa on this window.",
            false,
        );
        let ui_picked = picked.is_some();
        // A file dropped on the window counts as Add to library.
        let dropped = if busy { None } else { ui.dropped.take() };
        let path = dropped.clone().or(picked).unwrap_or(path);
        let go = add || entered || ui_picked || dropped.is_some();
        if go && !busy && !path.trim().is_empty() {
            let dir = self.base.join(&self.settings.apps_dir);
            match crate::add_ipa::check(&path) {
                Err(e) => st.msg = Some((false, e)),
                Ok(src) => {
                    st.msg = Some((true, "Copying the game...".into()));
                    ui.set_search_text(ID_IPA, "");
                    st.copy = Some(spawn(move || crate::add_ipa::copy_into(&src, &dir)));
                }
            }
        }
        chosen.is_some()
    }

    fn setup_assets(&mut self, ui: &mut Ui, (x0, y0, w, _h): (i32, i32, i32, i32), st: &mut Setup) {
        let game = self.setup_game().map(|g| g.path.clone());
        // "Downloading..." is done once the job ends (its card has the result).
        if !self.assets.busy()
            && st
                .msg
                .as_ref()
                .is_some_and(|(ok, m)| *ok && m.ends_with("..."))
        {
            st.msg = None;
        }
        ui.canvas.text(
            x0 + 2,
            y0,
            13.0,
            muted(),
            "The game downloads levels and costumes from servers that no longer run.",
            false,
        );
        ui.canvas.text(
            x0 + 2,
            y0 + 19,
            13.0,
            muted(),
            "The launcher keeps them in a folder and serves them to the game instead.",
            false,
        );
        let (count, bytes) = self.assets.present(&self.base);
        let have = self.assets.have(&self.base, game.as_deref());
        let busy = self.assets.busy();
        let sy = y0 + 52;
        ui.section(x0, sy, "Server files");
        let ch = 96;
        let cy = sy + 18;
        ui.canvas.glass_card(x0, cy, w, ch, CARD_R);
        crate::assets::have_mark(ui, (x0 + 40) as f32, (cy + ch / 2) as f32, 16.0, have);
        let (title, col) = match self.assets.job_fraction() {
            Some(_) => ("Downloading the server files...".to_string(), text_col()),
            None => have.line(),
        };
        let sub = if busy {
            "Keep the launcher open until it finishes. The progress is below."
        } else if have.all() {
            "Every level, map and costume the game uses is here and whole."
        } else if have == crate::assets::Have::NoList {
            "Go back a step and add Spice Bandits."
        } else {
            "Without them, most levels, maps and costumes are missing in the game."
        };
        let folder = if count == 0 {
            "The folder is empty.".to_string()
        } else {
            format!("In the folder: {count} files, {:.1} MB.", bytes as f64 / 1_048_576.0)
        };
        let bw = if have.all() { 0 } else { 236 };
        ui.canvas.push_clip(x0 + 64, cy, w - 64 - bw - 24, ch);
        ui.canvas.text(x0 + 70, cy + 18, 15.0, col, &title, true);
        ui.canvas.text(x0 + 70, cy + 44, 12.5, text_col(), sub, false);
        ui.canvas.text(x0 + 70, cy + 66, 12.0, muted(), &folder, false);
        ui.canvas.pop_clip();
        if !have.all() {
            let label = match self.assets.job_fraction() {
                Some(f) => format!("Downloading... {}%", (f * 100.0) as u32),
                None if count == 0 => "Download (about 120 MB)".to_string(),
                None => "Download the rest".to_string(),
            };
            let (bx, by) = (x0 + w - 18 - bw, cy + (ch - 46) / 2);
            let go = ui.pill(bx, by, bw, 46, &label, if busy { control() } else { accent() });
            if go && !busy {
                st.msg = Some(self.assets.download(&self.base, game.as_deref()));
            }
        }
        let py = cy + ch + 24;
        ui.section(x0, py, "Progress");
        self.assets.draw_job(ui, x0, py + 18, w);

        let ly = py + 18 + crate::assets::JOB_H + 24;
        ui.section(x0, ly, "Or use a local folder or zip");
        ui.canvas.glass_card(x0, ly + 18, w, 62, 9);
        let (path, entered) = ui.path_field(
            ID_ASSETS,
            x0 + 14,
            ly + 34,
            w - 28 - 104 - 176,
            "Folder or .zip with tditems and tdlevels",
        );
        // Browse for a zip or a folder; the pick is imported straight away.
        let bx = x0 + w - 14 - 92 - 176;
        let zip = ui.browse(ID_ASSETS, bx, ly + 33, 84, 32, "Zip...", crate::picker::Kind::Zip);
        let dir = ui.browse(ID_ASSETS, bx + 88, ly + 33, 84, 32, "Folder...", crate::picker::Kind::Folder);
        let picked = zip.is_some() || dir.is_some();
        let path = crate::picker::clean_path(&zip.or(dir).unwrap_or(path));
        let can = !busy && !path.is_empty();
        let go = ui.pill(
            x0 + w - 14 - 92,
            ly + 33,
            92,
            32,
            "Import",
            if can { accent() } else { control() },
        );
        if (go || entered || picked) && can {
            st.msg = Some(self.assets.import(&self.base, &path, game.as_deref()));
        }
        ui.canvas.text(
            x0 + 2,
            ly + 18 + 62 + 14,
            12.0,
            section_col(),
            "You can skip this: the game runs without them, and the Server files page can get them later.",
            false,
        );
    }

    /// The quality-of-life patches, already on for a new install.
    fn setup_tweaks(&mut self, ui: &mut Ui, (x0, y0, w, _h): (i32, i32, i32, i32)) {
        ui.canvas.text(
            x0 + 2,
            y0,
            13.0,
            muted(),
            "These quality-of-life fixes are on already. They are what we recommend; change any later in Debug > Game patches.",
            false,
        );
        let tweaks: [(&str, &str); 4] = [
            ("No ads", "Removes the game's ad banners and pop-up offers."),
            (
                "Skip intro movies",
                "The intro movie plays a bit glitchy in the emulator, so it is skipped by default.",
            ),
            (
                "Offline fix (shops, fitting room)",
                "Shops, the fitting room, lobbies and recovered levels work without the old servers.",
            ),
            (
                "Offline levelling",
                "XP, levels, ranks, stars and upgrade points work offline.",
            ),
        ];
        let card_y = y0 + 26;
        let r = ui.card(x0, card_y, w, 8);
        let mut changed = false;
        for (i, (label, about)) in tweaks.iter().enumerate() {
            let ry = r + i as i32 * 2 * ROW;
            ui.row(x0, ry, w, label, true);
            let s = &mut self.settings;
            let val = match i {
                0 => &mut s.no_ads,
                1 => &mut s.skip_intro,
                2 => &mut s.offline_fix,
                _ => &mut s.local_server,
            };
            if ui.toggle(x0, ry, w, *val) {
                *val = !*val;
                changed = true;
                if i == 1 && !*val {
                    self.set_status(false, crate::INTRO_WARNING);
                }
            }
            ui.canvas.text(x0 + 18, ry + ROW + 4, 12.0, muted(), about, false);
        }
        ui.canvas.text(
            x0 + 2,
            card_y + 8 * ROW + 20,
            12.0,
            section_col(),
            "Cheats such as Unlimited money, Unlimited spells and Infinite tower range stay off. Find them in Debug > Game patches.",
            false,
        );
        if changed {
            self.settings.save(&self.base);
        }
    }

    fn setup_settings(&mut self, ui: &mut Ui, (x0, y0, w, _h): (i32, i32, i32, i32)) {
        let mut changed = false;
        ui.section(x0, y0, "Game window");
        let r = ui.card(x0, y0 + 18, w, 4);
        {
            let s = &mut self.settings;
            ui.row(x0, r, w, "HD rendering (sharper 3D and text)", true);
            let label = format!("{}x", s.render_scale);
            if let Some(v) = ui.slider(7311, x0, r, w, 4, s.render_scale as usize - 1, &label) {
                s.render_scale = v as u32 + 1;
                changed = true;
            }
            // Same choice as Settings > Window > Display, spelled out.
            ui.row(x0, r + ROW, w, "Display", true);
            let opts = [
                "Full screen (stretched)",
                "Full screen (letterboxed)",
                "Window",
            ];
            let sw = ui.segmented_width(&opts);
            if let Some(v) = ui.segmented(
                7314,
                x0 + w - 18 - sw,
                r + ROW + (ROW - SEG_H) / 2,
                &opts,
                s.display_mode(),
            ) {
                s.set_display_mode(v);
                changed = true;
            }
            ui.row(x0, r + 2 * ROW, w, "Window size", !s.fullscreen);
            let cur = RESOLUTIONS
                .iter()
                .position(|(v, _)| *v == s.resolution)
                .unwrap_or(0);
            let labels: Vec<String> = RESOLUTIONS.iter().map(|(_, l)| l.to_string()).collect();
            if let Some(v) = ui.combo(7312, x0 + w - 280, r + 2 * ROW, 280, &labels, cur) {
                s.resolution = RESOLUTIONS[v].0.into();
                changed = true;
            }
            ui.row(x0, r + 3 * ROW, w, "Game volume", true);
            let v = s.volume[0];
            if let Some(n) = ui.slider(
                7313,
                x0,
                r + 3 * ROW,
                w,
                21,
                (v / 5) as usize,
                &format!("{v}%"),
            ) {
                s.volume[0] = n as u32 * 5;
                changed = true;
            }
        }
        let cy = y0 + 18 + 4 * ROW + 4 + 24;
        ui.section(x0, cy, "Launcher colours");
        let r = ui.card(x0, cy + 18, w, 2);
        let size = 34;
        let gap = (w - 36 - PRESETS.len() as i32 * size) / (PRESETS.len() as i32 - 1);
        let mut name = "";
        for (i, (n, cols)) in PRESETS.iter().enumerate() {
            let sx = x0 + 18 + i as i32 * (size + gap);
            let sel = self.settings.theme == *cols;
            if sel {
                name = n;
            }
            // Panel colour with the accent as a dot.
            if ui.swatch(sx, r + 12, size, cols[1], sel) {
                for (k, c) in cols.iter().enumerate() {
                    set_theme_color(k, *c);
                }
                self.settings.theme = *cols;
                self.edit_hsv = rgb_to_hsv(cols[self.edit_color]);
                changed = true;
            }
            ui.canvas.circle(
                (sx + size / 2) as f32,
                (r + 12 + size / 2) as f32,
                7.0,
                cols[0],
            );
        }
        let label = if name.is_empty() {
            "Custom".to_string()
        } else {
            name.to_string()
        };
        ui.canvas.text(
            x0 + 18,
            r + ROW + 20,
            13.0,
            muted(),
            &format!("{label}. More in the Customise page."),
            false,
        );
        ui.canvas.text(
            x0 + 2,
            cy + 18 + 2 * ROW + 4 + 16,
            12.0,
            section_col(),
            "Monitor, frame rate and the rest are in Settings.",
            false,
        );
        if changed {
            self.settings.save(&self.base);
        }
    }

    fn setup_save(&mut self, ui: &mut Ui, (x0, y0, w, _h): (i32, i32, i32, i32), st: &mut Setup) {
        let Some(p) = self.profiles() else {
            ui.canvas.glass_card(x0, y0, w, 80, CARD_R);
            ui.canvas.text(
                x0 + 18,
                y0 + 20,
                14.0,
                text_col(),
                "Add the game first.",
                true,
            );
            ui.canvas.text(
                x0 + 18,
                y0 + 44,
                12.5,
                muted(),
                "Saves belong to a game. Go back a step, or name saves later from the bottom-left corner.",
                false,
            );
            return;
        };
        let names = p.list();
        let active = p.active();
        if !st.save_filled {
            st.save_filled = true;
            ui.set_search_text(ID_SAVE, &active);
        }
        ui.canvas.text(
            x0 + 2,
            y0,
            13.0,
            muted(),
            "Each save is a separate game: progress, coins and unlocks. You can have several.",
            false,
        );
        ui.canvas.text(
            x0 + 2,
            y0 + 19,
            13.0,
            muted(),
            "To skip the tutorial, pick Pre-made saves, then Tutorial skipped.",
            false,
        );
        let ly = y0 + 50;
        ui.section(x0, ly, "Your saves");
        let rows = names.len().clamp(1, 4) as i32;
        ui.canvas.glass_card(x0, ly + 18, w, rows * 34 + 12, 9);
        for (i, n) in names.iter().take(4).enumerate() {
            let ry = ly + 24 + i as i32 * 34;
            let on = *n == active;
            ui.highlight(x0 + 6, ry, w - 12, 32, 8, on);
            if on {
                ui.canvas
                    .circle((x0 + 22) as f32, ry as f32 + 16.0, 4.0, accent());
            }
            ui.canvas.row_text(
                x0 + 36,
                ry,
                32,
                if on { text_col() } else { muted() },
                n,
                on,
            );
            if on {
                let t = "Playing";
                let tw = ui.canvas.text_width(11.0, t, false);
                ui.canvas
                    .text(x0 + w - 18 - tw, ry + 10, 11.0, section_col(), t, false);
            }
        }
        // New saves: an empty one, or a ready-made one.
        let ay = ly + 18 + rows * 34 + 12 + 10;
        if ui.pill(x0, ay, 150, 30, "Add new save", control()) {
            self.premade = Some(crate::premade::Menu::new_save());
        }
        if ui.pill(x0 + 162, ay, 170, 30, "Pre-made saves...", control()) {
            self.premade = Some(crate::premade::Menu::premade());
        }
        let ny = ay + 30 + 24;
        ui.section(x0, ny, "Name the save you play on");
        ui.canvas.glass_card(x0, ny + 18, w, 62, 9);
        let (name, entered) = ui.path_field(ID_SAVE, x0 + 14, ny + 34, w - 28 - 104, "e.g. Story");
        let go = ui.pill(x0 + w - 14 - 92, ny + 33, 92, 32, "Save", accent());
        if (go || entered) && !name.trim().is_empty() {
            if self.child.is_some() {
                st.msg = Some((false, "Close the game first.".into()));
            } else if name.trim() == active {
                st.msg = Some((true, format!("You play on \"{active}\".")));
            } else {
                let r = p.rename(&active, name.trim());
                st.msg = Some(match &r {
                    Ok(m) => (true, m.clone()),
                    Err(e) => (false, e.clone()),
                });
                self.refresh_profiles();
                let now = p.active();
                ui.set_search_text(ID_SAVE, &now);
            }
        }
        ui.canvas.text(
            x0 + 2,
            ny + 18 + 62 + 14,
            12.0,
            section_col(),
            "Later: the game at the bottom left switches, copies and renames saves. Backups are kept.",
            false,
        );
    }

    fn setup_done(&mut self, ui: &mut Ui, (x0, y0, w, _h): (i32, i32, i32, i32)) {
        ui.canvas.text(
            x0 + 2,
            y0,
            13.0,
            muted(),
            "You're ready. Press Play at the top right to start the game. Here is where things are:",
            false,
        );
        let tour = [
            (
                Tab::Library,
                "Library",
                "Your games. Double-click one to play it.",
            ),
            (
                Tab::Settings,
                "Settings",
                "HD rendering, window size, frame rate, sound.",
            ),
            (
                Tab::Customise,
                "Customise",
                "The launcher's colours, with presets.",
            ),
            (
                Tab::Debug,
                "Debug",
                "Patches (no ads, skip intro...) and quick save changes.",
            ),
            (
                Tab::Editor,
                "Save editor",
                "Every value in the save, with Apply and Revert.",
            ),
            (
                Tab::Assets,
                "Server files",
                "Level and costume files, and sharing them with friends.",
            ),
        ];
        let r = ui.card(x0, y0 + 30, w, tour.len() as i32);
        for (i, (tab, name, what)) in tour.iter().enumerate() {
            let y = r + i as i32 * ROW;
            draw_icon(
                &mut ui.canvas,
                *tab,
                (x0 + 28) as f32,
                y as f32 + ROW as f32 / 2.0,
                accent(),
            );
            ui.canvas.row_text(x0 + 52, y, ROW, text_col(), name, true);
            ui.canvas.row_text(x0 + 180, y, ROW, muted(), what, false);
        }
        ui.canvas.text(
            x0 + 2,
            y0 + 30 + tour.len() as i32 * ROW + 4 + 18,
            12.0,
            section_col(),
            "Run this guide again from Settings > Launcher > Run setup again.",
            false,
        );
        ui.canvas.text(
            x0 + 2,
            y0 + 30 + tour.len() as i32 * ROW + 4 + 40,
            12.0,
            section_col(),
            "The first time you host a multiplayer game, your firewall may ask about it: allow it, or friends can't join.",
            false,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_of_a_file() {
        let p = std::env::temp_dir().join(format!("thle-sha1-{}", std::process::id()));
        fs::write(&p, b"abc").unwrap();
        assert_eq!(
            sha1_file(&p).unwrap(),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn first_run_flag() {
        let dir = std::env::temp_dir().join(format!("thle-setup-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("launcher_settings.txt");
        let _ = fs::remove_file(&f);
        assert!(first_run(&f));
        fs::write(&f, "theme=1\n").unwrap();
        assert!(!first_run(&f));
        fs::write(&f, "theme=1\nsetup_done=0\n").unwrap();
        assert!(first_run(&f));
        let _ = fs::remove_dir_all(&dir);
    }
}
