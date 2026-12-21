/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The windows of the updater (`updater.rs`): the row on the Settings page,
//! the offer with its release notes, the progress and the "what changed" note.
//! Its settings and the time of the last check are in `launcher_update.txt`.

use crate::help::Notes;
use crate::ui::*;
use crate::updater::{prepare, recover, Fail, Install, Last, Offer, Ready, Source};
use crate::updater::{Version, VERSION};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const DAY: u64 = 24 * 60 * 60;
const ID_NOTES: u32 = 7401;
const W: i32 = 560;
const H: i32 = 470;

struct Config {
    /// Look for updates by itself, at most once a day.
    auto: bool,
    /// Offer betas while a full release is installed.
    betas: bool,
    /// When it last looked by itself (seconds since 1970).
    checked: u64,
}

impl Config {
    fn path(base: &Path) -> PathBuf {
        base.join("launcher_update.txt")
    }
    fn load(base: &Path) -> Config {
        let mut c = Config {
            auto: true,
            betas: false,
            checked: 0,
        };
        let text = fs::read_to_string(Self::path(base)).unwrap_or_default();
        for line in text.lines() {
            match line.split_once('=') {
                Some(("auto", v)) => c.auto = v.trim() != "0",
                Some(("betas", v)) => c.betas = v.trim() == "1",
                Some(("checked", v)) => c.checked = v.trim().parse().unwrap_or(0),
                _ => (),
            }
        }
        c
    }
    fn save(&self, base: &Path) {
        let text = format!(
            "# Update settings of the launcher\nauto={}\nbetas={}\nchecked={}\n",
            u8::from(self.auto),
            u8::from(self.betas),
            self.checked
        );
        let _ = fs::write(Self::path(base), text);
    }
    fn due(&self, now: u64) -> bool {
        // A last check in the future means the clock was changed.
        self.auto && (now < self.checked || now - self.checked >= DAY)
    }
}

/// What the background thread sends.
enum Msg {
    Checked(Result<Option<Offer>, String>),
    Step(&'static str, u64),
    Prepared(Result<Ready, Fail>),
}

enum View {
    None,
    Options,
    Offer(Offer),
    Working(Offer, &'static str, u64),
    /// Downloaded and checked, waiting for the game to be closed.
    Ready(Offer, Ready),
    Failed(Offer, String, bool),
    Updated(String),
}

pub struct Updater {
    base: PathBuf,
    config: Config,
    installed: Version,
    source: Source,
    install: Option<Install>,
    rx: Option<Receiver<Msg>>,
    cancel: Arc<AtomicBool>,
    /// The running check was asked for, so its result is always shown.
    asked: bool,
    view: View,
    status: Option<(bool, String)>,
    /// The text of the open window, laid out, and what it was made from.
    text: Option<(String, Notes)>,
    /// Set when the new files are in place.
    restart: Option<Install>,
}

impl Updater {
    /// Tidies up after the last update and starts the daily check.
    pub fn new(base: &Path) -> Updater {
        let installed = Version::parse(VERSION).expect("Cargo.toml has a normal version");
        let install = Install::find();
        let mut u = Updater {
            base: base.to_path_buf(),
            config: Config::load(base),
            source: Source::new(),
            rx: None,
            cancel: Default::default(),
            asked: false,
            view: View::None,
            status: None,
            text: None,
            restart: None,
            install,
            installed,
        };
        match u.install.as_ref().map(|i| recover(i, &u.installed)) {
            Some(Last::Updated(notes)) => u.view = View::Updated(notes),
            Some(Last::Undone) => {
                let t = "The last update didn't finish, so the old version was put back.";
                u.status = Some((false, t.into()));
            }
            Some(Last::Broken(e)) => {
                let t = format!("The last update couldn't be undone ({e}). See Help > Updates.");
                u.status = Some((false, t));
            }
            _ => (),
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.map_or(0, |d| d.as_secs());
        if u.config.due(now) {
            u.config.checked = now;
            u.config.save(base);
            u.check(false);
        }
        u
    }

    fn check(&mut self, asked: bool) {
        self.asked |= asked;
        if self.rx.is_some() {
            return;
        }
        let (tx, rx) = channel();
        self.rx = Some(rx);
        let (source, installed) = (self.source.clone(), self.installed.clone());
        let betas = self.config.betas || installed.is_beta();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Checked(source.check(&installed, betas)));
        });
    }

    fn start(&mut self, offer: Offer) {
        let (tx, rx) = channel();
        self.rx = Some(rx);
        self.cancel = Default::default();
        let (source, install) = (self.source.clone(), self.install.clone());
        let (from, cancel) = (self.installed.clone(), self.cancel.clone());
        let o = offer.clone();
        self.view = View::Working(offer, "Downloading", 0);
        std::thread::spawn(move || {
            let step = |s, n| {
                let _ = tx.send(Msg::Step(s, n));
            };
            let r = prepare(&source, install, &from, &o, &cancel, &step, true);
            let _ = tx.send(Msg::Prepared(r));
        });
    }

    /// Takes in what the background thread did. Returns a status line for the
    /// launcher, if there is one. Call once a frame.
    pub fn poll(&mut self) -> Option<(bool, String)> {
        while let Some(msg) = self.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            match msg {
                Msg::Checked(r) => {
                    self.rx = None;
                    let asked = std::mem::take(&mut self.asked);
                    match r {
                        Ok(Some(o)) if matches!(self.view, View::None) => {
                            self.view = View::Offer(o)
                        }
                        Ok(None) if asked => {
                            let t = format!("You have the newest version ({}).", self.installed);
                            self.status = Some((true, t));
                        }
                        // Being offline is no reason to bother anyone.
                        Err(e) if asked => self.status = Some((false, e)),
                        _ => (),
                    }
                }
                Msg::Step(s, n) => {
                    if let View::Working(_, step, done) = &mut self.view {
                        (*step, *done) = (s, n);
                    }
                }
                Msg::Prepared(r) => {
                    self.rx = None;
                    let View::Working(o, ..) = std::mem::replace(&mut self.view, View::None) else {
                        continue;
                    };
                    match r {
                        Ok(ready) => self.finish(o, ready),
                        Err(_) if self.cancel.load(Ordering::Relaxed) => {
                            self.status = Some((true, "The update was stopped.".into()))
                        }
                        Err(e) => self.fail(o, e),
                    }
                }
            }
        }
        self.status.take()
    }

    fn finish(&mut self, offer: Offer, ready: Ready) {
        match ready.install() {
            Ok(install) => self.restart = Some(install),
            Err(Fail::GameRunning) => self.view = View::Ready(offer, ready),
            Err(e) => self.fail(offer, e),
        }
    }

    fn fail(&mut self, offer: Offer, e: Fail) {
        self.view = match e {
            Fail::ByHand(t) => View::Failed(offer, t, true),
            Fail::Other(t) => View::Failed(offer, t, false),
            Fail::GameRunning => View::Failed(offer, "Close the game first.".into(), false),
        };
    }

    /// True once the new version is in place: save, call `restart` and exit.
    pub fn wants_restart(&self) -> bool {
        self.restart.is_some()
    }

    pub fn restart(&self) {
        if let Some(i) = &self.restart {
            i.restart();
        }
    }

    /// Whether a window is open. An offer waits until the game is closed.
    pub fn open(&self, game_running: bool) -> bool {
        match self.view {
            View::None => false,
            View::Offer(_) | View::Updated(_) => !game_running,
            _ => true,
        }
    }

    /// The row on the Settings page.
    pub fn draw_row(&mut self, ui: &mut Ui, x: i32, y: i32, w: i32) {
        ui.row(x, y, w, &format!("v{}", self.installed), true);
        let label = if self.rx.is_some() {
            "Checking..."
        } else {
            "Check for updates"
        };
        let pw = 156;
        if ui.pill(x + w - 14 - pw, y + 8, pw, 30, label, control()) {
            self.check(true);
        }
        if ui.dots_button(x + w - 14 - pw - 8, y, false) {
            self.view = View::Options;
        }
    }

    /// Draws the open window over the launcher (`w` x `h`). `busy`: why the
    /// launcher can't be restarted right now.
    pub fn draw(&mut self, ui: &mut Ui, (w, h): (i32, i32), radius: i32, busy: Option<&str>) {
        ui.canvas.glass_window(0, 0, w, h, radius, 0);
        let view = std::mem::replace(&mut self.view, View::None);
        let small = matches!(
            view,
            View::Options | View::Working(..) | View::Ready(..) | View::Failed(..)
        );
        let bh = if small { 250 } else { H };
        let (x, y) = ((w - W) / 2, (h - bh) / 2);
        ui.canvas.round_rect(x, y, W, bh, 14, popup_bg());
        let title = |ui: &mut Ui, t: &str, sub: &str| {
            ui.canvas.text(x + 24, y + 22, 18.0, text_col(), t, true);
            ui.canvas.text(x + 24, y + 50, 13.0, muted(), sub, false);
        };
        // Buttons along the bottom, from the right.
        let button = |ui: &mut Ui, i: i32, label: &str, color: u32| {
            let bw = 168;
            let bx = x + W - 24 - bw - i * (bw + 12);
            ui.pill(bx, y + bh - 24 - 34, bw, 34, label, color)
        };
        self.view = match view {
            View::None => View::None,
            View::Options => {
                title(ui, "Updates", "Updates are only installed when you say so.");
                let r = ui.card(x + 24, y + 78, W - 48, 2);
                let mut changed = false;
                ui.row(x + 24, r, W - 48, "Look for updates once a day", true);
                if ui.toggle(x + 24, r, W - 48, self.config.auto) {
                    self.config.auto = !self.config.auto;
                    changed = true;
                }
                // A beta always gets the next beta.
                let beta = self.installed.is_beta();
                ui.row(x + 24, r + ROW, W - 48, "Offer betas", !beta);
                if beta {
                    let t = "On while you use a beta";
                    let tw = ui.canvas.text_width(FONT, t, false);
                    ui.canvas
                        .row_text(x + W - 42 - tw, r + ROW, ROW, muted(), t, false);
                } else if ui.toggle(x + 24, r + ROW, W - 48, self.config.betas) {
                    self.config.betas = !self.config.betas;
                    changed = true;
                }
                if changed {
                    self.config.save(&self.base);
                }
                if ui.escape || button(ui, 0, "Close", control()) {
                    View::None
                } else {
                    View::Options
                }
            }
            View::Offer(o) => {
                let by_hand = o.target.is_none();
                let size = if by_hand {
                    String::new()
                } else {
                    format!("  \u{00b7}  {} download", mb(o.size))
                };
                title(
                    ui,
                    &format!("Version {} is available", o.version),
                    &format!("You have {}{size}", self.installed),
                );
                self.text(ui, &o.notes, (x + 24, y + 80, W - 48, bh - 80 - 118));
                let note = busy.unwrap_or(if by_hand {
                    "There is no download for this system."
                } else {
                    "The launcher restarts. Multiplayer needs the same version on every computer."
                });
                let col = if busy.is_some() { BAD } else { muted() };
                ui.canvas.text(x + 24, y + bh - 92, 12.0, col, note, false);
                if ui.escape || button(ui, 1, "Later", control()) {
                    View::None
                } else if by_hand {
                    if button(ui, 0, "Open download page", accent()) {
                        crate::assets::open_url(&o.page());
                    }
                    View::Offer(o)
                } else if button(ui, 0, "Update", accent()) && busy.is_none() {
                    self.start(o);
                    std::mem::replace(&mut self.view, View::None)
                } else {
                    View::Offer(o)
                }
            }
            View::Working(o, step, done) => {
                title(
                    ui,
                    &format!("Updating to {}", o.version),
                    &format!("{step}: {} of {}", mb(done), mb(o.size)),
                );
                let (bx, by, bw) = (x + 24, y + 90, W - 48);
                ui.canvas.round_rect_a(bx, by, bw, 8, 4, field(), 0.95);
                let fw = (bw as f64 * done as f64 / o.size.max(1) as f64) as i32;
                if fw > 0 {
                    ui.canvas
                        .round_rect(bx, by, fw.clamp(8, bw), 8, 4, accent());
                }
                let t = "The version you have stays in place until the new one is checked.";
                ui.canvas.text(bx, by + 26, 13.0, muted(), t, false);
                if button(ui, 0, "Cancel", control()) {
                    self.cancel.store(true, Ordering::Relaxed);
                }
                View::Working(o, step, done)
            }
            View::Ready(o, ready) => {
                title(
                    ui,
                    &format!("Version {} is ready", o.version),
                    "Close the game, then choose Install.",
                );
                if ui.escape || button(ui, 1, "Later", control()) {
                    View::None
                } else if button(ui, 0, "Install", accent()) {
                    self.finish(o, ready);
                    std::mem::replace(&mut self.view, View::None)
                } else {
                    View::Ready(o, ready)
                }
            }
            View::Failed(o, why, by_hand) => {
                title(ui, "The update wasn't installed", "");
                let text = if by_hand {
                    format!("{why}\n\n{}", how_by_hand(cfg!(target_os = "macos")))
                } else {
                    why.clone()
                };
                self.text(ui, &text, (x + 24, y + 56, W - 48, bh - 56 - 76));
                if ui.escape || button(ui, 1, "Close", control()) {
                    View::None
                } else if by_hand {
                    if button(ui, 0, "Open download page", accent()) {
                        crate::assets::open_url(&o.page());
                    }
                    View::Failed(o, why, by_hand)
                } else if button(ui, 0, "Try again", accent()) {
                    // Back to the offer, which checks that it can restart.
                    View::Offer(o)
                } else {
                    View::Failed(o, why, by_hand)
                }
            }
            View::Updated(notes) => {
                title(
                    ui,
                    &format!("Updated to {}", self.installed),
                    "What changed",
                );
                self.text(ui, &notes, (x + 24, y + 80, W - 48, bh - 80 - 80));
                if ui.escape || button(ui, 0, "Close", accent()) {
                    View::None
                } else {
                    View::Updated(notes)
                }
            }
        };
    }

    /// Scrollable text with simple Markdown.
    fn text(&mut self, ui: &mut Ui, md: &str, (x, y, w, h): (i32, i32, i32, i32)) {
        if self.text.as_ref().is_none_or(|(t, _)| t != md) {
            self.text = Some((md.to_string(), Notes::new(&ui.canvas, md, w - 18)));
        }
        let notes = &self.text.as_ref().unwrap().1;
        let off = ui.scroll_area(ID_NOTES, x, y, w, h, notes.height());
        notes.draw(&mut ui.canvas, x + 4, y - off, (y, y + h));
        ui.end_scroll_area();
    }
}

fn how_by_hand(mac: bool) -> &'static str {
    if mac {
        "Move Spice Launcher to your Applications folder and try again. Or download the new \
         version and replace the app yourself. Your saves and settings are kept somewhere else, \
         so they stay."
    } else {
        "To update by hand, download the new version, unpack it, close the launcher and copy the \
         new files over the old ones. Your saves and settings aren't in the download, so they stay."
    }
}

fn mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_048_576.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_once_a_day_unless_switched_off() {
        let mut c = Config {
            auto: true,
            betas: false,
            checked: 5 * DAY,
        };
        assert!(!c.due(5 * DAY));
        assert!(!c.due(6 * DAY - 1));
        assert!(c.due(6 * DAY));
        assert!(c.due(4 * DAY)); // the clock was set back
        c.auto = false;
        assert!(!c.due(60 * DAY));
    }

    #[test]
    fn settings_are_kept() {
        let dir = std::env::temp_dir().join(format!("updater-config-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let c = Config::load(&dir);
        assert!(c.auto && !c.betas && c.checked == 0);
        Config {
            auto: false,
            betas: true,
            checked: 77,
        }
        .save(&dir);
        let c = Config::load(&dir);
        assert!(!c.auto && c.betas && c.checked == 77);
        fs::remove_dir_all(&dir).unwrap();
    }
}
