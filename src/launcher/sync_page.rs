/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Extras > Sync saves between computers: the page, the questions, and when
//! a sync happens. The rules are in `sync.rs`.
//!
//! The folder is only read and written on threads, as the sync app may have to
//! download a file first. The save itself only changes here, between frames,
//! so a slow folder can never change it behind the player's back.

use crate::editor_page::elide;
use crate::sync::{self, Scan, State, Step, Summary, Versions};
use crate::ui::*;
use crate::{picker, profiles, save, App, H, PANEL_R, SPICE, W};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::thread::{spawn, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use touchHLE::lang::raw;

const ID_FOLDER: u32 = 2060;
/// How long "Play" waits for the folder before it says so.
const QUICK: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Why {
    /// The game starts when this is done.
    Play,
    /// The player asked for it on the page.
    Button,
    /// The launcher started: only finish what a closed launcher left.
    Start,
    AfterGame,
}

enum Reply {
    Scan(Scan),
    Sent(Result<sync::Known, String>),
}

struct Job {
    rx: Receiver<Reply>,
    why: Why,
    profile: String,
    since: Instant,
}

enum Ask {
    /// Both saves changed: this one from the folder, or the one here.
    Pick {
        scan: Scan,
        which: usize,
        versions: Versions,
        here: Summary,
        why: Why,
    },
    /// Something is in the way.
    Stop { text: String, why: Why },
}

pub struct Page {
    state: State,
    work: PathBuf,
    job: Option<Job>,
    /// Another sync to do after the one that is going on.
    next: Option<Why>,
    ask: Option<Ask>,
    /// The save was checked for a launch at this time.
    ready: Option<Instant>,
    /// Play was pressed, and the check took longer than a moment.
    launch: bool,
    note: Option<(bool, String)>,
    /// The saves in the folder when it was last read.
    seen: Vec<(String, Summary)>,
    /// The save profile the running game plays, and when that was last told
    /// to the other computers.
    playing: Option<(String, Instant)>,
    marker: Option<JoinHandle<()>>,
    /// The game closed: say so once its save is in the folder.
    closed: Option<String>,
    places: Vec<(String, PathBuf)>,
    looking: Option<Receiver<Vec<(String, PathBuf)>>>,
}

impl Page {
    pub fn new(base: &Path) -> Page {
        let work = base.join("save-sync");
        Page {
            state: State::load(&work, sync::computer_name()),
            work,
            job: None,
            next: None,
            ask: None,
            ready: None,
            launch: false,
            note: None,
            seen: Vec::new(),
            playing: None,
            marker: None,
            closed: None,
            places: Vec::new(),
            looking: None,
        }
    }

    /// Whether a question or a wait covers the window.
    pub fn modal(&self) -> bool {
        self.ask.is_some() || self.job.as_ref().is_some_and(|j| j.why == Why::Play)
    }

    fn folder(&self) -> PathBuf {
        PathBuf::from(&self.state.folder)
    }

    /// The game was started: say so in the folder, and have it hold the lock.
    pub fn starting(&mut self, cmd: &mut std::process::Command) {
        if self.state.on && std::fs::create_dir_all(&self.work).is_ok() {
            cmd.env("TOUCHHLE_SAVE_LOCK", sync::lock_file(&self.work));
        }
    }
    pub fn started(&mut self, profile: String) {
        if self.state.on {
            self.mark(profile.clone(), true);
            self.playing = Some((profile, Instant::now()));
        }
    }

    fn mark(&mut self, profile: String, open: bool) {
        let before = self.marker.take();
        let (folder, me) = (self.folder(), self.me());
        self.marker = Some(spawn(move || {
            // In order, so that "closed" is the last word.
            if let Some(b) = before {
                let _ = b.join();
            }
            sync::mark_playing(&folder, &profile, (&me.0, &me.1), open);
        }));
    }

    fn me(&self) -> (String, String) {
        (self.state.device.clone(), self.state.computer.clone())
    }

    fn remember(&mut self, profile: &str, known: sync::Known) {
        self.state.saves.insert(profile.to_string(), known);
        self.store();
    }

    fn store(&mut self) {
        if let Err(e) = self.state.save(&self.work) {
            self.note = Some((false, e));
        }
    }

    fn start_scan(&mut self, why: Why, profile: String) {
        let (tx, rx) = channel();
        let (folder, me, name) = (self.folder(), self.state.device.clone(), profile.clone());
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        spawn(move || {
            let _ = tx.send(Reply::Scan(sync::scan(&folder, &name, &me, now)));
        });
        self.job = Some(Job {
            rx,
            why,
            profile,
            since: Instant::now(),
        });
    }

    fn start_send(&mut self, why: Why, profile: &str, local: sync::Local, versions: Versions) {
        self.seen = vec![(self.state.computer.clone(), local.summary.clone())];
        let (tx, rx) = channel();
        let (folder, me, name) = (self.folder(), self.me(), profile.to_string());
        spawn(move || {
            let me = (me.0.as_str(), me.1.as_str());
            let _ = tx.send(Reply::Sent(sync::send(&folder, &name, me, local, versions)));
        });
        self.job = Some(Job {
            rx,
            why,
            profile: profile.to_string(),
            since: Instant::now(),
        });
    }
}

impl App {
    fn sync_profile(&self) -> String {
        profiles::Profiles::new(&self.base, SPICE, self.sandbox(SPICE)).active()
    }

    fn sync_start(&mut self, why: Why) {
        if !self.sync.state.on {
            return;
        }
        if self.sync.job.is_some() {
            if self.sync.next != Some(Why::Play) {
                self.sync.next = Some(why);
            }
            return;
        }
        let profile = self.sync_profile();
        self.sync.start_scan(why, profile);
    }

    /// Sends what is still only here, when the launcher opens.
    pub(crate) fn sync_at_start(&mut self) {
        self.sync_start(Why::Start);
    }

    pub(crate) fn sync_after_game(&mut self) {
        if let Some((profile, _)) = self.sync.playing.take() {
            if self.sync.state.on {
                self.sync.closed = Some(profile);
                self.sync_start(Why::AfterGame);
            } else {
                self.sync.mark(profile, false);
            }
        }
    }

    /// Before the game starts. False: not yet, it starts by itself once the
    /// save is in order (or the player stops it).
    pub(crate) fn sync_before_play(&mut self) -> bool {
        if !self.sync.state.on {
            return true;
        }
        let fresh = |t: Instant| t.elapsed() < Duration::from_secs(60);
        if self.sync.ready.take().is_some_and(fresh) {
            return true;
        }
        if sync::game_is_open(&self.sync.work) {
            self.mp_env.clear();
            self.set_status(false, "The game is already open.");
            return false;
        }
        self.sync_start(Why::Play);
        let since = Instant::now();
        while since.elapsed() < QUICK && self.sync.ready.is_none() && self.sync.ask.is_none() {
            self.sync_poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        self.sync.launch = false;
        if self.sync.ready.take().is_some() {
            return true;
        }
        false
    }

    /// Every frame.
    pub(crate) fn sync_tick(&mut self, running: bool) {
        let due = |p: &(String, Instant)| running && p.1.elapsed() > sync::BEAT;
        if let Some((profile, _)) = self.sync.playing.clone().filter(due) {
            self.sync.started(profile);
        }
        self.sync_poll();
        if std::mem::take(&mut self.sync.launch) {
            self.launch();
        }
    }

    fn sync_poll(&mut self) {
        let Some(job) = &self.sync.job else { return };
        let reply = match job.rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            r => r.ok(),
        };
        let job = self.sync.job.take().unwrap();
        match reply {
            Some(Reply::Scan(scan)) => self.sync_scanned(scan, job.why, &job.profile),
            Some(Reply::Sent(Ok(known))) => {
                self.sync.remember(&job.profile, known);
                self.sync_done(job.why);
            }
            Some(Reply::Sent(Err(e))) => self.sync_stopped(e, job.why),
            None => self.sync_stopped("Could not read the sync folder.".into(), job.why),
        }
        if self.sync.job.is_none() && self.sync.ask.is_none() {
            if let Some(why) = self.sync.next.take() {
                self.sync_start(why);
            }
        }
        if self.sync.job.is_none() {
            if let Some(profile) = self.sync.closed.take() {
                self.sync.mark(profile, false);
            }
        }
    }

    fn sync_done(&mut self, why: Why) {
        self.sync.note = Some((true, "Your save is up to date in the folder.".into()));
        if why == Why::Play {
            self.sync.ready = Some(Instant::now());
            self.sync.launch = true;
        }
    }

    fn sync_stopped(&mut self, text: String, why: Why) {
        match why {
            Why::Play => self.sync.ask = Some(Ask::Stop { text, why }),
            Why::AfterGame => {
                self.set_status(
                    false,
                    format!("Your save is not in the sync folder yet. {text}"),
                );
                self.sync.note = Some((false, text));
            }
            Why::Button | Why::Start => self.sync.note = Some((false, text)),
        }
    }

    fn sync_scanned(&mut self, scan: Scan, why: Why, profile: &str) {
        self.sync.seen = scan
            .found
            .iter()
            .map(|s| (s.computer.clone(), s.save.summary.clone()))
            .collect();
        // The save may have been switched while the folder was read.
        if self.child.is_some()
            || sync::game_is_open(&self.sync.work)
            || self.sync_profile() != profile
        {
            if why == Why::Play {
                self.mp_env.clear();
                self.set_status(false, "The game is already open.");
            }
            return;
        }
        let asking = matches!(why, Why::Play | Why::Button);
        if asking {
            if let Some(text) = scan.problem {
                return self.sync_stopped(text, why);
            }
            if let Some(who) = scan.playing.as_ref().filter(|_| why == Why::Play) {
                let text = format!(
                    "The game seems to be open on {who}. Close it there first, and give the folder a moment to sync."
                );
                return self.sync_stopped(text, why);
            }
        }
        let sandbox = self.sandbox(SPICE);
        // A taken save is looked at again, until there is nothing left to do.
        for _ in 0..=scan.found.len() {
            let local = match sync::read_local(&sandbox) {
                Ok(l) => l,
                Err(e) => return self.sync_stopped(e, why),
            };
            let known = self.sync.state.known(profile);
            let (step, versions) = sync::decide(local.as_ref(), &known, &scan.found);
            match (step, local) {
                (Step::Take(i), _) if asking => {
                    if let Err(e) = self.sync_take(&scan, i, versions, profile) {
                        return self.sync_stopped(e, why);
                    }
                }
                (Step::Ask(which), Some(local)) if asking => {
                    self.sync.ask = Some(Ask::Pick {
                        here: local.summary,
                        scan,
                        which,
                        versions,
                        why,
                    });
                    return;
                }
                // After the game its save goes in the folder in any case.
                // Next to the others: the question comes before the next game.
                (Step::Send | Step::Ask(_), Some(local))
                    if why != Why::Play && (step == Step::Send || local.hash != known.hash) =>
                {
                    self.sync
                        .state
                        .check_device(profile, &versions, &scan.found);
                    self.sync.start_send(why, profile, local, versions);
                    return;
                }
                (Step::Same, Some(local)) => {
                    let hash = local.hash;
                    self.sync.remember(profile, sync::Known { versions, hash });
                    return self.sync_done(why);
                }
                (Step::Nothing, _) => {
                    self.sync_done(why);
                    self.sync.note = Some((true, "There is no save to sync yet.".into()));
                    return;
                }
                // Before a game: what is only here is sent after it.
                (Step::Send, _) => return self.sync_done(why),
                _ => return,
            }
        }
        self.sync_stopped("The saves could not be put in order.".into(), why);
    }

    /// Makes a save from the folder the one here.
    fn sync_take(
        &mut self,
        scan: &Scan,
        i: usize,
        versions: Versions,
        profile: &str,
    ) -> Result<(), String> {
        let s = &scan.found[i];
        let backups = self.base.join("save-backups");
        sync::take(s, &self.sandbox(SPICE), &backups, &self.sync.work)?;
        self.sync.remember(profile, sync::settled(versions, s));
        self.set_status(true, format!("Took your save from {}.", s.computer));
        // Unapplied editor changes belonged to the save that was here.
        self.editor.drop_pending();
        self.refresh_save();
        Ok(())
    }

    /// The window closes: finish the sync first. With the game still open,
    /// this waits for it (without a window) to sync what it saves.
    pub(crate) fn sync_finish(&mut self) {
        if !self.sync.state.on {
            return;
        }
        // The friends list is offline once the window is gone.
        self.mp = Default::default();
        while self.sync.playing.is_some() && self.running() {
            self.sync_tick(true);
            std::thread::sleep(Duration::from_millis(500));
        }
        let since = Instant::now();
        while self.sync.job.as_ref().is_some_and(|j| j.why != Why::Play)
            && since.elapsed() < Duration::from_secs(60)
        {
            self.sync_poll();
            std::thread::sleep(Duration::from_millis(20));
        }
        while self.sync.marker.as_ref().is_some_and(|m| !m.is_finished())
            && since.elapsed() < Duration::from_secs(60)
        {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    // ---------- drawing ----------

    fn sync_cancel(&mut self) {
        self.sync.ask = None;
        self.sync.next = None;
        if self.sync.job.as_ref().is_some_and(|j| j.why == Why::Play) {
            self.sync.job = None;
        }
        self.mp_env.clear();
    }

    fn sync_play_anyway(&mut self) {
        self.sync.ask = None;
        self.sync.job = None;
        self.sync.ready = Some(Instant::now());
        self.sync.launch = true;
    }

    /// The window while a question is open or the folder is read before a game.
    pub(crate) fn draw_sync_modal(&mut self, ui: &mut Ui) {
        let (w, h) = (W as i32, H as i32);
        ui.canvas.glass_window(0, 0, w, h, PANEL_R, 0);
        match self.sync.ask.take() {
            None => {
                let slow = self
                    .sync
                    .job
                    .as_ref()
                    .is_some_and(|j| j.since.elapsed() > Duration::from_secs(5));
                let text = if slow {
                    "This takes long. Your sync app may still be downloading your save."
                } else {
                    "The game starts in a moment."
                };
                match stop_box(ui, "Looking for a newer save", text, false, slow) {
                    Some(Press::Anyway) => self.sync_play_anyway(),
                    Some(_) => self.sync_cancel(),
                    None => {}
                }
            }
            Some(Ask::Stop { text, why }) => {
                let title = "Your save was not synced";
                match stop_box(ui, title, &text, true, why == Why::Play) {
                    Some(Press::Again) => self.sync_start(why),
                    Some(Press::Anyway) => self.sync_play_anyway(),
                    Some(Press::Cancel) => self.sync_cancel(),
                    None => self.sync.ask = Some(Ask::Stop { text, why }),
                }
            }
            Some(Ask::Pick {
                scan,
                which,
                versions,
                here,
                why,
            }) => {
                let s = &scan.found[which];
                match pick_box(ui, &here, &s.computer, &s.save.summary) {
                    Some(Some(keep_here)) => {
                        let profile = self.sync_profile();
                        let r = if keep_here {
                            let backups = self.base.join("save-backups");
                            sync::keep_other(s, &backups, &profile).map(|()| {
                                self.sync.remember(&profile, sync::settled(versions, s));
                                self.refresh_save();
                            })
                        } else {
                            self.sync_take(&scan, which, versions, &profile)
                        };
                        match r {
                            Ok(()) => self.sync_scanned(scan, why, &profile),
                            Err(text) => self.sync.ask = Some(Ask::Stop { text, why }),
                        }
                    }
                    Some(None) => self.sync_cancel(),
                    None => {
                        self.sync.ask = Some(Ask::Pick {
                            scan,
                            which,
                            versions,
                            here,
                            why,
                        })
                    }
                }
            }
        }
    }

    fn sync_use_folder(&mut self, folder: String) {
        self.sync.state.folder = folder;
        self.sync.state.on = true;
        self.sync.seen.clear();
        self.sync.note = None;
        self.sync.store();
        self.sync_start(Why::Button);
    }

    pub(crate) fn draw_sync(
        &mut self,
        ui: &mut Ui,
        (x, y, w, _h): (i32, i32, i32, i32),
        running: bool,
    ) {
        let gap = 12;
        let colw = (w - gap) / 2;
        let on = self.sync.state.on;
        let folder = self.sync.state.folder.clone();

        // Left: the switch and the folder.
        ui.section(x, y, "Sync");
        let r = ui.card(x, y + 18, colw, 2);
        ui.row(x, r, colw, "Sync my save", !running && !folder.is_empty());
        if ui.toggle(x, r, colw, on) && !running {
            if folder.is_empty() {
                self.sync.note = Some((false, "Choose a folder first.".into()));
            } else if on {
                self.sync.state.on = false;
                self.sync.note = None;
                self.sync.store();
            } else {
                self.sync_use_folder(folder.clone());
            }
        }
        let label = if folder.is_empty() {
            "Choose a folder...".to_string()
        } else {
            elide(&ui.canvas, FONT, &raw(&folder), false, colw - 60)
        };
        if ui.action_row(x, r + ROW, colw, &label, !running) {
            ui.open_picker(ID_FOLDER, picker::Kind::SaveFolder);
        }
        if let Some(p) = ui.picked(ID_FOLDER).filter(|_| !running) {
            self.sync_use_folder(p);
        }

        // Folders of sync apps, looked for once, on a thread.
        match &self.sync.looking {
            None => {
                let (tx, rx) = channel();
                spawn(move || {
                    let _ = tx.send(sync::suggestions());
                });
                self.sync.looking = Some(rx);
            }
            Some(rx) => {
                if let Ok(p) = rx.try_recv() {
                    self.sync.places = p;
                }
            }
        }
        let places: Vec<(String, PathBuf)> = self
            .sync
            .places
            .iter()
            .filter(|(_, p)| p.to_string_lossy() != folder)
            .take(6)
            .cloned()
            .collect();
        let mut ly = y + 18 + 2 * ROW + 4 + 22;
        if !places.is_empty() {
            ui.section(x, ly, "Found on this computer");
            let r = ui.card(x, ly + 18, colw, places.len() as i32);
            for (i, (name, path)) in places.iter().enumerate() {
                let ry = r + i as i32 * ROW;
                if ui.action_row(x, ry, colw, name, !running) {
                    self.sync_use_folder(path.to_string_lossy().into_owned());
                }
                let nw = ui.canvas.text_width(FONT, name, false);
                let path = raw(&path.to_string_lossy());
                let path = elide(&ui.canvas, 12.0, &path, false, colw - nw - 74);
                let tx = x + 18 + nw + 14;
                ui.canvas.text(tx, ry + 17, 12.0, muted(), &path, false);
            }
            ly += 18 + places.len() as i32 * ROW + 4 + 22;
        }
        for line in [
            "Choose the same synced folder on each computer, such as one in OneDrive, iCloud Drive or Dropbox.",
            "A newer save is taken from the folder before the game starts, and yours is put there after it closes.",
            "Only the save you are playing is synced. Give it the same name on each computer.",
        ] {
            ly += ui.canvas.text_wrapped(x + 2, ly, colw - 8, 12.0, muted(), line, 17) + 8;
        }

        // Right: the saves.
        let px = x + colw + gap;
        ui.section(px, y, "Your save");
        let mut rows = Vec::new();
        if let Some(i) = &self.save_info {
            rows.push(("This computer".to_string(), i.level, i.xp, 0));
        }
        for (name, s) in self.sync.seen.iter().take(6) {
            let name = format!("Folder, from {name}");
            rows.push((name, s.level, s.xp, s.played));
        }
        if rows.is_empty() {
            rows.push(("No save yet".into(), 0, 0.0, 0));
        }
        let r = ui.card(px, y + 18, colw, rows.len() as i32);
        for (i, (name, level, xp, played)) in rows.iter().enumerate() {
            let ry = r + i as i32 * ROW;
            if *level == 0 {
                ui.row(px, ry, colw, name, false);
                continue;
            }
            let name = elide(&ui.canvas, 14.0, name, false, colw - 36);
            ui.canvas
                .text(px + 18, ry + 7, 14.0, text_col(), &name, false);
            let mut about = format!("Level {level}, {xp:.0} XP");
            if *played > 0 {
                about += &format!(", {}", when(*played));
            }
            ui.canvas
                .text(px + 18, ry + 26, 12.0, muted(), &about, false);
        }
        let mut ry = y + 18 + rows.len() as i32 * ROW + 4 + 14;
        let busy = self.sync.job.is_some();
        if on && !running && !busy && ui.pill(px, ry, 120, 32, "Sync now", accent()) {
            self.sync.note = None;
            self.sync_start(Why::Button);
        }
        if on && !running {
            ry += 44;
        }
        let note = if busy {
            Some((true, "Looking at the folder...".to_string()))
        } else if running && on {
            Some((true, "Your save is synced when the game closes.".into()))
        } else {
            self.sync.note.clone()
        };
        if let Some((ok, text)) = note {
            let col = if ok { muted() } else { BAD };
            ui.canvas
                .text_wrapped(px + 2, ry, colw - 8, 13.0, col, &text, 18);
        }
    }
}

/// "21 Dec 2026, 10:00", in local time.
fn when(unix: u64) -> String {
    let t = save::local_time(unix);
    format!("{}, {}:{}", save::local_date(unix), &t[..2], &t[2..4])
}

enum Press {
    Again,
    Anyway,
    Cancel,
}

fn stop_box(ui: &mut Ui, title: &str, text: &str, again: bool, anyway: bool) -> Option<Press> {
    let (w, h) = (W as i32, H as i32);
    let (x, y) = (w / 2 - 250, h / 2 - 95);
    let c = &mut ui.canvas;
    c.round_rect(x, y, 500, 190, 14, popup_bg());
    c.text(x + 24, y + 22, 18.0, text_col(), title, true);
    c.text_wrapped(x + 24, y + 58, 452, 14.0, muted(), text, 20);
    let by = y + 136;
    let mut right = x + 476;
    let mut press = ui.escape.then_some(Press::Cancel);
    if again {
        right -= 112;
        if ui.pill(right, by, 112, 34, "Try again", accent()) {
            press = Some(Press::Again);
        }
        right -= 12;
    }
    if anyway {
        right -= 124;
        if ui.pill(right, by, 124, 34, "Play anyway", control()) {
            press = Some(Press::Anyway);
        }
        right -= 12;
    }
    if ui.pill(right - 100, by, 100, 34, "Cancel", control()) {
        press = Some(Press::Cancel);
    }
    press
}

/// Some(Some(true)): the save here, Some(Some(false)): the other one,
/// Some(None): neither.
fn pick_box(ui: &mut Ui, here: &Summary, computer: &str, there: &Summary) -> Option<Option<bool>> {
    let (w, h) = (W as i32, H as i32);
    let (bw, bh) = (620, 330);
    let (x, y) = ((w - bw) / 2, (h - bh) / 2);
    let c = &mut ui.canvas;
    c.round_rect(x, y, bw, bh, 14, popup_bg());
    c.text(
        x + 24,
        y + 22,
        18.0,
        text_col(),
        "Which save do you want to keep?",
        true,
    );
    c.text(
        x + 24,
        y + 52,
        14.0,
        muted(),
        "They are not the same. The other one goes to your backups.",
        false,
    );
    let mut out = None;
    let cw = (bw - 48 - 16) / 2;
    let from = format!("From {computer}");
    for (i, (name, s)) in [("This computer", here), (from.as_str(), there)]
        .into_iter()
        .enumerate()
    {
        let cx = x + 24 + i as i32 * (cw + 16);
        let cy = y + 86;
        ui.canvas.glass_card(cx, cy, cw, 178, CARD_R);
        let name = elide(&ui.canvas, 15.0, name, true, cw - 32);
        ui.canvas
            .text(cx + 16, cy + 14, 15.0, text_col(), &name, true);
        let mut lines = vec![
            format!("Level {}", s.level),
            format!("{:.0} XP", s.xp),
            format!("Played {}", when(s.played)),
        ];
        if !s.player.is_empty() {
            lines.insert(0, raw(&s.player));
        }
        for (k, line) in lines.iter().enumerate() {
            let line = elide(&ui.canvas, 14.0, line, false, cw - 32);
            let ly = cy + 42 + k as i32 * 20;
            ui.canvas.text(cx + 16, ly, 14.0, muted(), &line, false);
        }
        let col = if s.xp >= if i == 0 { there.xp } else { here.xp } {
            accent()
        } else {
            control()
        };
        if ui.pill(cx + 16, cy + 130, cw - 32, 34, "Keep this one", col) {
            out = Some(Some(i == 0));
        }
    }
    if ui.escape || ui.pill(x + bw - 124, y + bh - 50, 100, 34, "Cancel", control()) {
        out = Some(None);
    }
    out
}
