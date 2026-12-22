/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The "Invite links" page (Extras), and the question asked before joining a
//! game from a link. The links themselves are in `links.rs`.

use crate::links::{self, Config, Door};
use crate::ui::*;
use std::path::Path;
use std::time::{Duration, Instant};

const F_ADDRESS: u32 = 1980;
const F_LINK: u32 = 1981;
/// The question: x, y, width, height.
const ASK: (i32, i32, i32, i32) = (270, 226, 440, 176);
/// A click this soon after it appears was meant for something else.
const SETTLE: Duration = Duration::from_millis(700);
const LINE: i32 = 17;

pub struct Around<'a> {
    pub base: &'a Path,
    pub lan_ip: Option<&'a str>,
    /// The port games are hosted on.
    pub port: u16,
}

pub struct Page {
    door: Door,
    config: Option<Config>,
    /// The system opens links with this launcher (asked once per visit).
    registered: Option<bool>,
    filled: bool,
    note: Option<(bool, String)>,
    /// The address being asked about, and since when.
    asked: Option<(String, Instant)>,
    held: Option<(i32, i32)>,
    alert: bool,
}

impl Page {
    pub fn new(door: Door) -> Page {
        Page {
            door,
            config: None,
            registered: None,
            filled: false,
            note: None,
            asked: None,
            held: None,
            alert: false,
        }
    }

    fn config(&mut self, base: &Path) -> &mut Config {
        self.config.get_or_insert_with(|| Config::load(base))
    }

    /// A link the system sent, at the start or while the launcher is open.
    /// Returns what to tell the player if there is nothing to ask.
    pub fn opened(&mut self, base: &Path, link: &str) -> Option<&'static str> {
        self.alert = true;
        if !self.config(base).open {
            return Some("Opening links is off. Turn it on under Extras > Invite links.");
        }
        self.ask(link).err()
    }

    /// Asks whether to join the game in a link. A newer link takes the place
    /// of the one being asked about.
    pub fn ask(&mut self, link: &str) -> Result<(), &'static str> {
        let address = links::read(link)?;
        self.asked = Some((address, Instant::now()));
        Ok(())
    }

    /// Once a frame: links from other launcher starts.
    pub fn tick(&mut self, base: &Path) -> Option<&'static str> {
        let link = self.door.take()?;
        self.opened(base, &link)
    }

    /// True once for each link that came in, to bring up the window.
    pub fn take_alert(&mut self) -> bool {
        std::mem::take(&mut self.alert)
    }

    /// The page was left: look at the system again next time.
    pub fn left(&mut self) {
        self.registered = None;
        self.note = None;
    }

    pub fn draw(&mut self, ui: &mut Ui, (x, y0, w, _): (i32, i32, i32, i32), a: &Around) {
        let colw = (w - 12) / 2;
        let c = self.config(a.base).clone();
        if !self.filled {
            self.filled = true;
            ui.set_search_text(F_ADDRESS, &c.address);
        }

        // ---- the player's own link ----
        ui.section(x, y0, "Invite with a link");
        let r = ui.card(x, y0 + 18, colw, 2);
        ui.canvas
            .row_text(x + 18, r, ROW, text_col(), "Your address", false);
        let home = a.lan_ip.unwrap_or("");
        let hint = if home.is_empty() { "IP or name" } else { home };
        let fx = x + 118;
        let (typed, _) = ui.path_field(F_ADDRESS, fx, r + 8, x + colw - 18 - fx, hint);
        let typed = typed.trim().to_string();
        if typed != c.address {
            let new = Config {
                address: typed.clone(),
                ..c.clone()
            };
            self.note = new.save(a.base).err().map(|e| (false, e));
            self.config = Some(new);
        }
        let from = if typed.is_empty() { home } else { &typed };
        let link = links::make(from, a.port);
        let ly = r + ROW;
        let shown = link.as_deref().unwrap_or("Type your address first");
        let cw = colw - 36 - 76;
        ui.canvas
            .round_rect_a(x + 18, ly + 8, cw, 30, 7, field(), 0.95);
        ui.canvas.push_clip(x + 26, ly + 8, cw - 16, 30);
        ui.canvas.text(x + 28, ly + 17, 12.0, muted(), shown, false);
        ui.canvas.pop_clip();
        let col = if link.is_ok() { accent() } else { control() };
        if ui.pill(x + colw - 18 - 66, ly + 8, 66, 30, "Copy", col) {
            if let Ok(l) = &link {
                ui.copy = Some(l.clone());
                self.note = Some((
                    true,
                    "Copied. Send it to the people you want to play with.".into(),
                ));
            }
        }
        let mut y = r + 2 * ROW + 12;
        let mut lines: Vec<(u32, String)> = vec![];
        match &link {
            Err(e) if !from.is_empty() => lines.push((BAD, e.to_string())),
            _ => {}
        }
        if typed.is_empty() {
            lines.push((muted(), "This link works on your home network. To invite someone over the Internet, type your public IP or name.".into()));
        } else {
            lines.push((muted(), format!("Over the Internet, your router must forward TCP port {} to this PC, the same as for hosting without a link.", a.port)));
        }
        lines.push((
            muted(),
            "Host a game on the Multiplayer page first. The link works while your game is open."
                .into(),
        ));
        lines.push((
            GOLD,
            "Everyone who gets the link can see the address in it.".into(),
        ));
        for (col, t) in &lines {
            y += ui
                .canvas
                .text_wrapped(x + 4, y, colw - 8, 12.0, *col, t, LINE)
                + 6;
        }

        // ---- someone else's ----
        let x = x + colw + 12;
        ui.section(x, y0, "Join with a link");
        let r = ui.card(x, y0 + 18, colw, 1);
        let hint = format!("rust-ios://join/..., {} pastes", shortcut("V"));
        let (text, enter) = ui.path_field(F_LINK, x + 18, r + 8, colw - 36 - 76, &hint);
        let ready = !text.trim().is_empty();
        let col = if ready { accent() } else { control() };
        let pressed = ui.pill(x + colw - 18 - 66, r + 8, 66, 30, "Join", col);
        if ready && (pressed || enter) {
            self.note = self.ask(&text).err().map(|e| (false, e.to_string()));
            if self.note.is_none() {
                ui.set_search_text(F_LINK, "");
            }
        }

        // ---- the system ----
        let y = r + ROW + 24;
        ui.section(x, y, "Click to join");
        let r = ui.card(x, y + 18, colw, 1);
        let registered = *self.registered.get_or_insert_with(links::registered);
        let on = c.open && registered;
        ui.row(x, r, colw, "Open invite links with this launcher", true);
        if ui.toggle(x, r, colw, on) {
            let done = links::register(!on).and_then(|()| {
                let new = Config {
                    open: !on,
                    ..self.config(a.base).clone()
                };
                new.save(a.base)?;
                self.config = Some(new);
                Ok(())
            });
            self.registered = None;
            self.note = done.err().map(|e| (false, e));
        }
        let about = if cfg!(target_os = "macos") {
            "With this on, clicking an invite link opens the launcher and asks if you want to join. With it off, links do nothing."
        } else {
            "With this on, clicking an invite link opens the launcher and asks if you want to join. It is set for your account only, and turning it off removes it again. Turn it off before you delete the launcher."
        };
        let mut y = r + ROW + 12;
        y += ui
            .canvas
            .text_wrapped(x + 4, y, colw - 8, 12.0, muted(), about, LINE)
            + 6;
        y += ui.canvas.text_wrapped(
            x + 4,
            y,
            colw - 8,
            12.0,
            muted(),
            "You are always asked first. A link never starts a game by itself.",
            LINE,
        );
        if let Some((ok, n)) = &self.note {
            let col = if *ok { GOOD } else { BAD };
            let y = y + 14;
            ui.canvas.circle(x as f32 + 6.0, (y + 7) as f32, 3.5, col);
            ui.canvas
                .text_wrapped(x + 16, y, colw - 16, 12.0, muted(), n, LINE);
        }
    }

    // ---- the question, over any page ----

    /// Call before anything else looks at the mouse (see
    /// `real_friends_page::Page::hold_click`).
    pub fn hold_click(&mut self, ui: &mut Ui) {
        let (px, py, pw, ph) = ASK;
        let on = |(x, y): (i32, i32)| x >= px && y >= py && x < px + pw && y < py + ph;
        self.held = None;
        if self.asked.is_some() && ui.click.is_some_and(on) {
            self.held = ui.click.take();
        }
    }

    /// Draws the question. Returns the address once the player says yes.
    pub fn draw_ask(&mut self, ui: &mut Ui, has_game: bool, running: bool) -> Option<String> {
        let (address, since) = self.asked.clone()?;
        let (x, y, w, h) = ASK;
        let ours = std::mem::replace(
            &mut ui.click,
            self.held.take().filter(|_| since.elapsed() >= SETTLE),
        );
        ui.canvas.frost(x, y, w, h, 14);
        ui.canvas
            .text(x + 18, y + 14, 15.0, text_col(), "Join this game?", true);
        ui.canvas
            .text(x + 18, y + 40, 11.0, text_col(), &address, true);
        let blocked = if !has_game {
            Some("Add Spice Bandits to the library first.")
        } else if running {
            Some("Close your game first.")
        } else {
            None
        };
        let (col, text) = match blocked {
            Some(why) => (GOLD, why),
            None => (muted(), "This comes from an invite link. Only join people you know: they will see your IP address."),
        };
        ui.canvas
            .text_wrapped(x + 18, y + 64, w - 36, 12.0, col, text, LINE);
        let by = y + h - 48;
        let mut join = None;
        let col = if blocked.is_none() {
            accent()
        } else {
            control()
        };
        if ui.pill(x + 18, by, 100, 32, "Join", col) && blocked.is_none() {
            join = Some(address);
            self.asked = None;
        }
        if ui.pill(x + 128, by, 100, 32, "Cancel", control()) {
            self.asked = None;
        }
        ui.click = ours;
        join
    }
}
