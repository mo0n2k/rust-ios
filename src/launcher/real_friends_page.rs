/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The Friends side of the Multiplayer page and the invite pop-up. What
//! happens on the network is in `real_friends.rs`.

use crate::real_friends::{
    clean_address, clean_name, read_code, Config, Friend, Hosted, Invite, Key, Presence, Service,
    Share, View, PORT,
};
use crate::ui::*;
use std::net::SocketAddr;
use std::path::Path;
use std::time::{Duration, Instant};

const F_CODE: u32 = 980;
const F_NAME: u32 = 981;
const F_ADDRESS: u32 = 982;
const F_PORT: u32 = 983;
const F_RENAME: u32 = 984;
const SCROLL: u32 = 985;
const SEG_SHARE: u32 = 986;

const WARN: u32 = GOLD;
const LINE: i32 = 17;
/// The invite pop-up: x, y, width, height.
const POPUP: (i32, i32, i32, i32) = (600, 80, 344, 128);
/// A click this soon after the pop-up appears was meant for something else.
const SETTLE: Duration = Duration::from_millis(700);

/// What the page needs to know about the rest of the launcher.
pub struct Around<'a> {
    pub base: &'a Path,
    /// A game is open, so none can be started.
    pub running: bool,
    /// Spice Bandits is in the library.
    pub has_game: bool,
    pub my_legit: bool,
    pub lan_ip: Option<&'a str>,
    pub game_port: u16,
}

#[derive(Default)]
pub struct Page {
    loaded: bool,
    service: Option<Service>,
    /// The settings while the list is off.
    off: Config,
    note: Option<(bool, String)>,
    selected: Option<Key>,
    renaming: bool,
    removing: bool,
    address_shown: bool,
    /// The invite on screen and since when, and a click meant for it.
    shown: Option<(Key, Instant)>,
    held: Option<(i32, i32)>,
    alert: bool,
}

/// Why a friend's game can't be joined, if it can't.
fn why_not(h: &Hosted, my_legit: bool) -> Option<&'static str> {
    if !h.same_build {
        Some("Different version: update both launchers")
    } else if h.playing {
        Some("Match in progress")
    } else if h.max > 0 && h.players >= h.max {
        Some("Lobby is full")
    } else if h.legit_only && !my_legit {
        Some("Only legit players; your save is modified")
    } else {
        None
    }
}

fn describe(h: &Hosted) -> String {
    match h.mode {
        Some(m) => format!(
            "Hosting {m} \u{00b7} {}/{} players",
            h.players,
            h.max.max(h.players)
        ),
        // The game counts its own player, so 0 means it couldn't be asked.
        None if h.players == 0 => "Hosting a game".into(),
        None => "Hosting, lobby not open yet".into(),
    }
}

/// The line under a friend's name, and its dot.
fn status(v: &View, blocked: bool) -> (u32, String) {
    if blocked {
        return (BAD, "Blocked".into());
    }
    let (dot, mut text) = match v.presence {
        Presence::Checking => (dim(), "Looking for them...".to_string()),
        Presence::NoAnswer => (dim(), "Can't be reached right now".to_string()),
        Presence::Online => (GOOD, "Launcher open".to_string()),
        Presence::OneWay => (
            WARN,
            "Launcher open, but this PC can't reach theirs".to_string(),
        ),
    };
    if let Some(h) = &v.hosted {
        text = describe(h);
        if v.presence == Presence::OneWay {
            text += ", may be out of reach";
        }
    }
    match v.invited {
        Some(true) => text = "Invite delivered".into(),
        Some(false) => text = "Invite waiting for their launcher...".into(),
        None => {}
    }
    (dot, text)
}

/// Text in lines that fit `w`. Returns the y below it.
fn para(ui: &mut Ui, x: i32, mut y: i32, w: i32, col: u32, text: &str) -> i32 {
    let mut line = String::new();
    for word in text.split(' ') {
        let longer = if line.is_empty() {
            word.to_string()
        } else {
            format!("{line} {word}")
        };
        if ui.canvas.text_width(12.0, &longer, false) > w && !line.is_empty() {
            ui.canvas.text(x, y, 12.0, col, &line, false);
            y += LINE;
            line = word.to_string();
        } else {
            line = longer;
        }
    }
    ui.canvas.text(x, y, 12.0, col, &line, false);
    y + LINE
}

impl Page {
    /// Once a frame, on every page.
    pub fn tick(&mut self, base: &Path, running: bool) {
        if !self.loaded {
            self.loaded = true;
            self.off = Config::load(base);
            if self.off.on {
                self.turn_on(base);
            }
        }
        if let Some(s) = &self.service {
            if !running {
                s.set_host(None);
            }
            let now = s.pending().map(|i| i.key);
            if now != self.shown.map(|s| s.0) {
                self.alert |= now.is_some();
                self.shown = now.map(|k| (k, Instant::now()));
            }
        } else {
            self.shown = None;
        }
    }

    /// The game was started with these variables.
    pub fn launched(&self, env: &[(&'static str, String)]) {
        let host = env.iter().find(|(k, _)| *k == "TOUCHHLE_MP_HOST");
        if let Some(s) = &self.service {
            s.set_host(host.and_then(|(_, port)| port.parse().ok()));
        }
    }

    /// True once for each new invite, to flash the taskbar button.
    pub fn take_alert(&mut self) -> bool {
        std::mem::take(&mut self.alert)
    }

    /// How many friends are around, for the page switch.
    pub fn around(&self) -> usize {
        let Some(s) = &self.service else { return 0 };
        let here = |f: &&Friend| {
            !f.blocked && matches!(s.view(&f.key).presence, Presence::Online | Presence::OneWay)
        };
        s.config().friends.iter().filter(here).count()
    }

    fn turn_on(&mut self, base: &Path) {
        self.note = None;
        self.address_shown = false;
        let mut c = self.off.clone();
        c.on = true;
        match Service::start(base, c).and_then(|s| s.edit(|_| Ok(())).map(|_| s)) {
            Ok(s) => self.service = Some(s),
            Err(e) => self.note = Some((false, e)),
        }
    }

    fn turn_off(&mut self, base: &Path) {
        if let Some(s) = self.service.take() {
            self.off = s.config();
        }
        self.off.on = false;
        self.note = self.off.save(base).err().map(|e| (false, e));
    }

    /// Draws the page. Returns the address of a game to join.
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        (x0, y0, w, h): (i32, i32, i32, i32),
        a: &Around,
    ) -> Option<String> {
        if self.service.is_none() {
            self.draw_intro(ui, (x0, y0, w), a);
            return None;
        }
        let colw = (w - 12) / 2;
        let join = self.draw_list(ui, (x0, y0, colw, h), a);
        self.draw_side(ui, (x0 + colw + 12, y0, colw), a);
        join
    }

    fn draw_note(&self, ui: &mut Ui, x: i32, y: i32, w: i32) {
        if let Some((ok, n)) = &self.note {
            ui.canvas.circle(
                x as f32 + 6.0,
                (y + 7) as f32,
                3.5,
                if *ok { GOOD } else { BAD },
            );
            para(ui, x + 16, y, w - 16, muted(), n);
        }
    }

    /// Shown while the list is off.
    fn draw_intro(&mut self, ui: &mut Ui, (x0, y0, w): (i32, i32, i32), a: &Around) {
        ui.section(x0, y0, "Friends");
        let port = self.off.port;
        let text = [
            (text_col(), "Add people you know, see who is around and invite them to your games.".to_string()),
            (muted(), "There is no server and no account: your launcher talks straight to theirs. These are real people, apart from the game's fake friends on the Debug page.".into()),
            (text_col(), "Before you turn it on:".into()),
            (WARN, "Your friends can see your IP address, because your PCs connect to each other. A friend code can contain your address too, if you choose to put it in; then everyone who gets the code can see it.".into()),
            (muted(), format!("While it is on, the launcher listens on port {port} (TCP, and UDP {PORT} to find friends at home), and your system's firewall may ask about it. The launcher never changes your firewall or router.")),
            (muted(), "Only people you added are told anything about you. Strangers and people you block get no answer, though others on your network could tell that a launcher is running.".into()),
            (muted(), "What friends' launchers tell each other is encrypted. Others on your network can see that two PCs connect, but not who you talk to or what you host. The game itself isn't encrypted once you play.".into()),
            (muted(), "A friend can show you an invite and nothing else. Nothing starts unless you press Join.".into()),
        ];
        let top = y0 + 18;
        let card_h = 380;
        ui.canvas.glass_card(x0, top, w, card_h, CARD_R);
        let mut y = top + 18;
        for (col, t) in &text {
            y = para(ui, x0 + 18, y, w - 36, *col, t) + 10;
        }
        let by = top + card_h - 50;
        if ui.pill(x0 + 18, by, 130, 32, "Turn on", accent()) {
            self.turn_on(a.base);
        }
        ui.canvas
            .text(x0 + w - 18 - 110 - 40, by + 9, 13.0, muted(), "Port", false);
        if let Some(p) = Page::port_field(ui, x0 + w - 18 - 110, by + 1, port) {
            match p {
                Ok(p) => {
                    self.off.port = p;
                    self.note = self.off.save(a.base).err().map(|e| (false, e));
                }
                Err(e) => self.note = Some((false, e)),
            }
        }
        self.draw_note(ui, x0, top + card_h + 14, w);
    }

    fn port_field(ui: &mut Ui, x: i32, y: i32, port: u16) -> Option<Result<u16, String>> {
        let label = port.to_string();
        if ui.clicked(x, y, 110, 30) && !ui.typing() {
            ui.focus_text(F_PORT, &label);
        }
        let t = ui.text_field(F_PORT, x, y, 110, &label)?;
        // 8518 and 8519 are the game's.
        Some(match t.parse::<u16>() {
            Ok(p) if p >= 1024 && p != 8518 && p != 8519 => Ok(p),
            _ => Err("Pick a port from 1024 to 65535, but not 8518 or 8519.".into()),
        })
    }

    fn draw_list(
        &mut self,
        ui: &mut Ui,
        (x0, y0, w, h): (i32, i32, i32, i32),
        a: &Around,
    ) -> Option<String> {
        let s = self.service.as_ref()?;
        let config = s.config();
        let hosting = s.hosting();
        let mut join = None;
        ui.section(x0, y0, "Your friends");

        // The limits, below the list.
        let foot = 5 * LINE + 6;
        let list_y = y0 + 22;
        let list_h = h - 22 - foot - 8;
        let mut rows: Vec<(Friend, View)> = config
            .friends
            .iter()
            .map(|f| (f.clone(), s.view(&f.key)))
            .collect();
        rows.sort_by_key(|(f, v)| {
            let rank = match (f.blocked, v.presence) {
                (true, _) => 4,
                (_, Presence::Online) => {
                    if v.hosted.is_some() {
                        0
                    } else {
                        1
                    }
                }
                (_, Presence::OneWay) => 2,
                _ => 3,
            };
            (rank, f.name.to_lowercase())
        });
        const ROW_H: i32 = 44;
        const OPEN_H: i32 = 40;
        let more = |v: &View, blocked: bool| {
            if !blocked && v.presence == Presence::NoAnswer {
                2 * LINE + 8
            } else {
                0
            }
        };
        let height = |f: &Friend, v: &View| {
            let open = self.selected == Some(f.key);
            ROW_H + if open { OPEN_H + more(v, f.blocked) } else { 0 }
        };
        let content = rows.iter().map(|(f, v)| height(f, v)).sum::<i32>().max(1);
        let mut y = list_y - ui.scroll_area(SCROLL, x0, list_y, w, list_h, content);
        if rows.is_empty() {
            para(ui, x0 + 4, y + 8, w - 8, muted(), "Nobody yet. Send a friend your code, and add theirs. You both have to add each other.");
        }
        let (mut select, mut rename, mut block, mut remove) = (None, None, None, None);
        for (f, v) in &rows {
            let rh = height(f, v);
            let open = self.selected == Some(f.key);
            ui.highlight(x0, y, w, rh - 4, 7, open);
            let (dot, text) = status(v, f.blocked);
            let cy = (y + 20) as f32;
            if dot == dim() {
                ui.canvas.ring(x0 as f32 + 14.0, cy, 4.0, 1.4, dot);
            } else {
                ui.canvas.circle(x0 as f32 + 14.0, cy, 4.0, dot);
            }
            let mut right = x0 + w - 12;
            let mut on_button = false;
            let mut detail = (muted(), text);
            if let (Some(hosted), Some(ip), false) = (&v.hosted, v.ip, f.blocked) {
                match why_not(hosted, a.my_legit) {
                    Some(why) => detail = (BAD, why.to_string()),
                    None if a.has_game && !a.running => {
                        right -= 60;
                        on_button |= ui.clicked(right, y + 7, 60, 26);
                        if ui.pill(right, y + 7, 60, 26, "Join", accent()) {
                            join = Some(SocketAddr::new(ip, hosted.port).to_string());
                        }
                        right -= 8;
                    }
                    None => {}
                }
            }
            let here = matches!(v.presence, Presence::Online | Presence::OneWay);
            if hosting && here && !f.blocked && v.invited.is_none() {
                right -= 66;
                on_button |= ui.clicked(right, y + 7, 66, 26);
                if ui.pill(right, y + 7, 66, 26, "Invite", accent()) {
                    s.invite(&f.key);
                }
                right -= 8;
            }
            ui.canvas.push_clip(x0, y, right - x0, rh);
            let col = if f.blocked { dim() } else { text_col() };
            ui.canvas.text_raw(x0 + 28, y + 5, 13.0, col, &f.name, true);
            ui.canvas
                .text(x0 + 28, y + 22, 11.0, detail.0, &detail.1, false);
            ui.canvas.pop_clip();
            if !on_button && ui.clicked(x0, y, w, ROW_H - 4) {
                select = Some((!open).then_some(f.key));
            }
            if open {
                let mut by = y + ROW_H - 4;
                if more(v, f.blocked) > 0 {
                    para(ui, x0 + 28, by, w - 44, muted(), "Their launcher may be closed or its friends list off, they may not have added your code, or a router or firewall is in the way.");
                    by += more(v, f.blocked);
                }
                if self.renaming {
                    if let Some(t) = ui.text_field(F_RENAME, x0 + 28, by, w - 44, &f.name) {
                        rename = Some((f.key, clean_name(&t)));
                    } else if !ui.typing() {
                        rename = Some((f.key, f.name.clone()));
                    }
                } else if self.removing {
                    ui.canvas
                        .text(x0 + 28, by + 8, 12.0, text_col(), "Remove them?", false);
                    if ui.pill(x0 + w - 12 - 80, by, 80, 28, "Remove", BAD) {
                        remove = Some(true);
                    }
                    if ui.pill(x0 + w - 12 - 156, by, 70, 28, "Keep", control()) {
                        remove = Some(false);
                    }
                } else {
                    if ui.pill(x0 + 28, by, 84, 28, "Rename", control()) {
                        ui.focus_text(F_RENAME, &f.name);
                        self.renaming = true;
                    }
                    let label = if f.blocked { "Unblock" } else { "Block" };
                    if ui.pill(x0 + 120, by, 84, 28, label, control()) {
                        block = Some((f.key, !f.blocked));
                    }
                    if ui.pill(x0 + 212, by, 84, 28, "Remove", control()) {
                        self.removing = true;
                    }
                }
            }
            y += rh;
        }
        ui.end_scroll_area();

        let fy = y0 + h - foot;
        let host_tip = if hosting {
            "Your game is up: press Invite next to a friend."
        } else {
            "To invite friends, host a game on the Games side first."
        };
        let ny = para(ui, x0 + 4, fy, w - 8, text_col(), host_tip) + 4;
        para(ui, x0 + 4, ny, w - 8, muted(), "On one network friends find each other. Over the Internet, two players who are both behind home routers can't reach each other unless one of them has forwarded a port, the same as for joining a game.");

        if let Some(k) = select {
            self.selected = k;
            (self.renaming, self.removing) = (false, false);
        }
        if let Some((key, name)) = rename {
            self.renaming = false;
            let done = s.edit(|c| {
                if name.is_empty() {
                    return Err("A friend needs a name.".into());
                }
                c.name_free(&name, Some(&key))?;
                if let Some(f) = c.friends.iter_mut().find(|f| f.key == key) {
                    f.name = name;
                }
                Ok(())
            });
            self.note = done.err().map(|e| (false, e));
        }
        if let Some((key, on)) = block {
            let done = s.edit(|c| {
                for f in c.friends.iter_mut().filter(|f| f.key == key) {
                    f.blocked = on;
                }
                Ok(())
            });
            self.note = done.err().map(|e| (false, e));
        }
        if let Some(yes) = remove {
            self.removing = false;
            if let Some(key) = self.selected.filter(|_| yes) {
                let done = s.edit(|c| {
                    c.friends.retain(|f| f.key != key);
                    Ok(())
                });
                self.note = done.err().map(|e| (false, e));
                self.selected = None;
            }
        }
        join
    }

    fn draw_side(&mut self, ui: &mut Ui, (x, y0, w): (i32, i32, i32), a: &Around) {
        let Some(s) = self.service.as_ref() else {
            return;
        };
        let config = s.config();
        if !self.address_shown {
            self.address_shown = true;
            ui.set_search_text(F_ADDRESS, &config.address);
        }

        // ---- your code ----
        ui.section(x, y0, "Your friend code");
        let typed = config.share == Share::Typed;
        let r = ui.card(x, y0 + 18, w, if typed { 3 } else { 2 });
        let lan = a.lan_ip.unwrap_or("this PC's address");
        let address = match config.share {
            Share::Nothing => String::new(),
            Share::Home => a
                .lan_ip
                .map(|ip| format!("{ip}:{}", config.port))
                .unwrap_or_default(),
            Share::Typed => config.address.clone(),
        };
        let code = s.code(&address);
        let (cx, cw) = (x + 18, w - 36 - 76);
        ui.canvas.round_rect_a(cx, r + 8, cw, 30, 7, field(), 0.95);
        ui.canvas.push_clip(cx + 8, r + 8, cw - 16, 30);
        ui.canvas.text(cx + 10, r + 17, 12.0, muted(), &code, false);
        ui.canvas.pop_clip();
        if ui.pill(x + w - 18 - 66, r + 8, 66, 30, "Copy", accent()) {
            ui.copy = Some(code);
            self.note = Some((true, "Copied. Send it only to people you trust.".into()));
        }
        ui.canvas
            .row_text(x + 18, r + ROW, ROW, text_col(), "Address in it", false);
        let opts = ["None", "Home", "Other"];
        let sw = ui.segmented_width(&opts);
        let now = config.share as usize;
        if let Some(i) = ui.segmented(
            SEG_SHARE,
            x + w - 18 - sw,
            r + ROW + (ROW - SEG_H) / 2,
            &opts,
            now,
        ) {
            let share = [Share::Nothing, Share::Home, Share::Typed][i];
            let done = s.edit(|c| {
                c.share = share;
                Ok(())
            });
            self.note = done.err().map(|e| (false, e));
        }
        let mut y = r + 2 * ROW;
        let mut saved_address = None;
        if typed {
            let (t, _) = ui.path_field(F_ADDRESS, x + 18, y + 8, w - 36, "Your public IP or name");
            if t.trim() != config.address {
                saved_address = Some(t);
            }
            y += ROW;
        }
        y += 10;
        let port = config.port;
        let mut lines: Vec<(u32, String)> = Vec::new();
        match config.share {
            Share::Nothing => lines.push((
                muted(),
                "Friends on your home network find you by themselves.".into(),
            )),
            Share::Home => lines.push((
                muted(),
                format!("Holds {address}, for friends on your home network."),
            )),
            Share::Typed => {
                lines.push((
                    WARN,
                    "Everyone who gets this code can see the address.".into(),
                ));
                lines.push((muted(), format!("On your router, forward TCP port {port} to {lan}, and port {} to host games.", a.game_port)));
            }
        }
        if let Some(t) = saved_address {
            let t = t.trim().to_string();
            let good = if t.is_empty() {
                Ok(t)
            } else {
                clean_address(&t)
            };
            match good {
                Ok(t) => {
                    let done = s.edit(|c| {
                        c.address = t;
                        Ok(())
                    });
                    self.note = done.err().map(|e| (false, e));
                }
                // Not in the code until it is right.
                Err(e) => lines[0] = (BAD, format!("Not in the code yet. {e}")),
            }
        }
        for (col, l) in &lines {
            y = para(ui, x + 4, y, w - 8, *col, l);
        }

        // ---- add a friend ----
        y += 16;
        ui.section(x, y, "Add a friend");
        let r = ui.card(x, y + 18, w, 2);
        let (code, _) = ui.path_field(
            F_CODE,
            x + 18,
            r + 8,
            w - 36,
            &format!("Their code, {} pastes", crate::ui::shortcut("V")),
        );
        // Pasting a second code replaces the first.
        let code = match code.to_ascii_uppercase().rfind("SPICE-") {
            Some(i) if i > 0 => {
                ui.set_search_text(F_CODE, &code[i..]);
                code[i..].to_string()
            }
            _ => code,
        };
        let (name, enter) = ui.path_field(
            F_NAME,
            x + 18,
            r + ROW + 8,
            w - 36 - 76,
            "Your name for them",
        );
        let ready = !code.trim().is_empty();
        let pressed = ui.pill(
            x + w - 18 - 66,
            r + ROW + 8,
            66,
            30,
            "Add",
            if ready { accent() } else { control() },
        );
        let mut y = r + 2 * ROW + 12;
        if ready && (pressed || enter) {
            let me = s.me();
            match s.edit(|c| c.add(&me, &code, &name)) {
                Ok(done) => {
                    self.note = Some((true, done));
                    ui.set_search_text(F_CODE, "");
                    ui.set_search_text(F_NAME, "");
                    s.check_now();
                }
                Err(e) => self.note = Some((false, e)),
            }
        } else if ready {
            // Say what is in the code before it is used.
            let (col, text) = match read_code(&code) {
                Ok((_, at)) if at.is_empty() => {
                    (muted(), "A good code, with no address in it.".to_string())
                }
                Ok((_, at)) => (
                    muted(),
                    format!("A good code. Your launcher will connect to {at}"),
                ),
                Err(e) => (BAD, e.to_string()),
            };
            y = para(ui, x + 4, y, w - 8, col, &text);
        } else {
            y = para(
                ui,
                x + 4,
                y,
                w - 8,
                muted(),
                "Get the code from them directly. It is how your launcher knows it is really them.",
            );
        }

        // ---- switch ----
        y += 14;
        ui.section(x, y, "Friends list");
        let r = ui.card(x, y + 18, w, 2);
        ui.canvas
            .row_text(x + 18, r, ROW, text_col(), "Port (TCP)", false);
        match Page::port_field(ui, x + w - 18 - 110, r + 8, port) {
            Some(Ok(p)) if p != port => {
                self.off = config;
                self.off.port = p;
                self.service = None;
                self.turn_on(a.base);
                return;
            }
            Some(Err(e)) => self.note = Some((false, e)),
            _ => {}
        }
        ui.row(x, r + ROW, w, "Friends list on", true);
        if ui.toggle(x, r + ROW, w, true) {
            self.turn_off(a.base);
        }
        self.draw_note(ui, x, r + 2 * ROW + 14, w);
    }

    // ---- the invite pop-up, over any page ----

    /// Call before anything else looks at the mouse: a click on the pop-up
    /// must not reach the page under it.
    pub fn hold_click(&mut self, ui: &mut Ui) {
        let (px, py, pw, ph) = POPUP;
        let on = |(x, y): (i32, i32)| x >= px && y >= py && x < px + pw && y < py + ph;
        self.held = None;
        if self.shown.is_some() && ui.click.is_some_and(on) {
            self.held = ui.click.take();
        }
    }

    pub fn has_invite(&self) -> bool {
        self.shown.is_some()
    }

    /// Draws a waiting invite. Returns the address to join when accepted.
    pub fn draw_invite(&mut self, ui: &mut Ui, a: &Around) -> Option<String> {
        let (key, since) = self.shown?;
        let s = self.service.as_ref()?;
        let i: Invite = s.pending().filter(|i| i.key == key)?;
        let (x, y, w, h) = POPUP;
        let ours = std::mem::replace(
            &mut ui.click,
            self.held.take().filter(|_| since.elapsed() >= SETTLE),
        );
        ui.canvas.frost(x, y, w, h, 14);
        ui.canvas.push_clip(x + 18, y, w - 36, h);
        ui.canvas.text(
            x + 18,
            y + 14,
            15.0,
            text_col(),
            &format!("{} invites you", i.name),
            true,
        );
        let blocked = if !a.has_game {
            Some("Add Spice Bandits to the library first")
        } else {
            why_not(&i.hosted, a.my_legit).or(a.running.then_some("Close your game to join"))
        };
        let (col, text) = match blocked {
            Some(why) => (WARN, why.to_string()),
            None => (muted(), describe(&i.hosted)),
        };
        ui.canvas.text(x + 18, y + 42, 12.0, col, &text, false);
        ui.canvas.pop_clip();
        let by = y + h - 48;
        let mut join = None;
        if ui.pill(
            x + 18,
            by,
            100,
            32,
            "Join",
            if blocked.is_none() {
                accent()
            } else {
                control()
            },
        ) && blocked.is_none()
        {
            join = Some(SocketAddr::new(i.ip, i.hosted.port).to_string());
            s.close_invite(&key, false);
        }
        if ui.pill(x + 128, by, 100, 32, "Not now", control()) {
            s.close_invite(&key, true);
        }
        ui.click = ours;
        join
    }
}
