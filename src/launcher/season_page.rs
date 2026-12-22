/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The Season page: the monthly ladder among real friends, and the free
//! season pass. The game counts the results (`touchHLE::season`).
//!
//! There is no server. Friends' launchers tell each other their points along
//! with what they already exchange, so a friend's points are what their
//! launcher says; [heard] only refuses impossible ones.
//!
//! Pass rewards are made by code from the month and level, so there is
//! nothing to store but the level reached: colours for the character, badges
//! and accents for the profile.

use crate::real_friends::{Config, Key};
use crate::ui::*;
use crate::{App, Tab, SPICE};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use touchHLE::looks::{self, Colour, Look};
use touchHLE::season::{self, Month, Season, Seasons};

const FRIENDS_FILE: &str = "friend_seasons.json";
const CHOICES_FILE: &str = "season_choices.txt";
const LADDER_ID: u32 = 7501;
const REFRESH: Duration = Duration::from_secs(5);

const TIERS: [(u32, &str, u32); 5] = [
    (0, "Bronze", BRONZE),
    (100, "Silver", SILVER),
    (250, "Gold", GOLD),
    (500, "Platinum", GOOD),
    (1000, "Legend", BAD),
];

/// The tier for some points, and the points the next one needs.
fn tier(points: u32) -> ((&'static str, u32), Option<u32>) {
    let i = TIERS.iter().rposition(|t| points >= t.0).unwrap_or(0);
    ((TIERS[i].1, TIERS[i].2), TIERS.get(i + 1).map(|t| t.0))
}

/// What a friend's launcher said: their season, and the one before.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Heard {
    season: Season,
    now: Month,
    last: Month,
}

impl Heard {
    fn read(v: &Value, current: Season) -> Option<Heard> {
        let a = v.as_array().filter(|a| a.len() == 7)?;
        let n = |i: usize| a[i].as_u64().filter(|n| *n <= 100_000).map(|n| n as u32);
        let month = |i: usize| {
            let m = Month {
                points: n(i)?,
                wins: n(i + 1)?,
                losses: n(i + 2)?,
                pass_xp: 0,
            };
            (m.points <= m.wins * season::WIN).then_some(m)
        };
        let season = n(0)?;
        // Clocks may differ around the end of a month.
        (season <= current + 1).then_some(())?;
        Some(Heard {
            season,
            now: month(1)?,
            last: month(4)?,
        })
    }

    fn write(&self) -> Value {
        let (n, l) = (self.now, self.last);
        json!([
            self.season,
            n.points,
            n.wins,
            n.losses,
            l.points,
            l.wins,
            l.losses
        ])
    }

    /// Their results in a season, as far as they said.
    fn month(&self, s: Season) -> Month {
        match () {
            _ if s == self.season => self.now,
            _ if s + 1 == self.season => self.last,
            _ => Month::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Rung {
    name: String,
    month: Month,
    me: bool,
}

/// Everyone who played in a season, best first.
fn ladder(mine: Month, friends: &[(String, Option<Heard>)], s: Season) -> Vec<Rung> {
    let mut all = vec![Rung {
        name: "You".into(),
        month: mine,
        me: true,
    }];
    all.extend(friends.iter().filter_map(|(name, h)| {
        Some(Rung {
            name: name.clone(),
            month: (*h)?.month(s),
            me: false,
        })
    }));
    all.retain(|r| r.month.played());
    all.sort_by_key(|r| {
        (
            std::cmp::Reverse((r.month.points, r.month.wins)),
            r.name.clone(),
        )
    });
    all
}

/// The player's place, counting equal points as the same place.
fn place(ladder: &[Rung]) -> Option<usize> {
    let me = ladder.iter().find(|r| r.me)?;
    let better = |r: &&Rung| r.month.points > me.month.points;
    Some(ladder.iter().filter(better).count() + 1)
}

fn ordinal(n: usize) -> String {
    let end = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{end}")
}

// ---- rewards ----

#[derive(Clone, Copy, Debug, PartialEq)]
struct Badge {
    shape: u8,
    main: u32,
    second: u32,
}

#[derive(Clone, Debug, PartialEq)]
enum Reward {
    Colours(Look),
    Accent(u32),
    Badge(Badge),
}

/// What a pass level gives. The same for everyone, new every month.
fn reward(s: Season, level: u32) -> Reward {
    let mut seed = ((s as u64) << 32 | level as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let mut below = |n: u64| {
        // SplitMix64.
        seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (seed ^ (seed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (z ^ (z >> 31)) % n
    };
    match level % 5 {
        1 | 3 => {
            let mut colours = BTreeMap::new();
            // Everything, then the coat and hat in colours of their own.
            for part in [looks::WHOLE, 6, 10] {
                let c = Colour {
                    hue: below(72) as i16 * 5 - 180,
                    saturation: 90 + below(12) as u8 * 5,
                    brightness: 90 + below(6) as u8 * 5,
                    paint: part != looks::WHOLE && below(2) == 0,
                };
                colours.insert(part, c);
            }
            // Skin and eyes keep their colours.
            colours.insert(1, Colour::default());
            colours.insert(2, Colour::default());
            Reward::Colours(Look {
                name: format!("{}, level {level}", season::name(s)),
                colours,
                ..Default::default()
            })
        }
        2 | 0 if level % 10 != 0 => Reward::Accent(hsv_to_rgb(below(36) as f32 * 10.0, 0.7, 0.95)),
        _ => {
            let hue = below(36) as f32 * 10.0;
            Reward::Badge(Badge {
                shape: below(SHAPES) as u8,
                main: hsv_to_rgb(hue, 0.65, 0.55),
                second: hsv_to_rgb((hue + 40.0 + below(20) as f32 * 10.0) % 360.0, 0.5, 1.0),
            })
        }
    }
}

const SHAPES: u64 = 6;

fn draw_badge(c: &mut Canvas, (cx, cy): (f32, f32), r: f32, b: Badge) {
    c.circle(cx, cy, r, b.main);
    c.ring(cx, cy, r - 1.0, r * 0.16, b.second);
    let at = |turn: f32, far: f32| {
        let a = (turn - 0.25) * std::f32::consts::TAU;
        (cx + a.cos() * r * far, cy + a.sin() * r * far)
    };
    let thick = (r * 0.2).max(1.5);
    let mut line = |a: (f32, f32), b2: (f32, f32)| c.line(a.0, a.1, b2.0, b2.1, thick, b.second);
    match b.shape {
        // A star.
        0 => (0..5).for_each(|i| line((cx, cy), at(i as f32 / 5.0, 0.6))),
        // Crossed swords.
        1 => {
            line(at(0.125, 0.6), at(0.625, 0.6));
            line(at(0.375, 0.6), at(0.875, 0.6));
        }
        // A gem.
        2 => (0..4).for_each(|i| line(at(i as f32 / 4.0, 0.55), at((i + 1) as f32 / 4.0, 0.55))),
        // Two stripes, like a sergeant's.
        3 => {
            for dy in [-0.22, 0.2] {
                let (top, side) = (cy + r * (dy - 0.15), cy + r * (dy + 0.15));
                line((cx - r * 0.42, side), (cx, top));
                line((cx, top), (cx + r * 0.42, side));
            }
        }
        // Three dots.
        4 => {
            for i in 0..3 {
                let p = at(i as f32 / 3.0, 0.4);
                c.circle(p.0, p.1, r * 0.17, b.second);
            }
        }
        // A target.
        _ => {
            c.ring(cx, cy, r * 0.5, thick, b.second);
            c.circle(cx, cy, r * 0.16, b.second);
        }
    }
}

// ---- shared with the friends' connections, which run on other threads ----

/// What the profile card shows.
#[derive(Clone, Default)]
struct Card {
    /// Last season's place.
    tag: Option<(String, u32)>,
    accent: Option<u32>,
    badge: Option<Badge>,
}

struct Shared {
    base: PathBuf,
    seasons_on: bool,
    public: Option<Value>,
    heard: BTreeMap<String, Heard>,
    card: Card,
}

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);

fn shared<T>(f: impl FnOnce(&mut Shared) -> T) -> Option<T> {
    SHARED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_mut()
        .map(f)
}

fn hex(key: &Key) -> String {
    key.iter().map(|b| format!("{b:02x}")).collect()
}

/// The player's results, for their friends. None when seasons are off or
/// the save is modified.
pub fn public() -> Option<Value> {
    shared(|s| s.public.clone()).flatten()
}

/// A friend's proven message came in.
pub fn heard(from: &Key, body: &str) {
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    let Some(h) = Heard::read(&v["season"], season::current()) else {
        return;
    };
    shared(|s| {
        if !s.seasons_on || s.heard.insert(hex(from), h) == Some(h) {
            return;
        }
        let all: serde_json::Map<_, _> = s
            .heard
            .iter()
            .map(|(k, h)| (k.clone(), h.write()))
            .collect();
        let _ = std::fs::write(s.base.join(FRIENDS_FILE), Value::Object(all).to_string());
    });
}

fn read_heard(base: &Path) -> BTreeMap<String, Heard> {
    let text = std::fs::read_to_string(base.join(FRIENDS_FILE)).unwrap_or_default();
    let v: Value = serde_json::from_str(&text).unwrap_or_default();
    let now = season::current();
    v.as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.clone(), Heard::read(v, now)?)))
        .collect()
}

/// Last season's label for the profile.
pub fn tag() -> Option<(String, u32)> {
    shared(|s| s.card.tag.clone()).flatten()
}

/// The badge and accent on the profile picture, 60 pixels wide at (x, y).
pub fn decorate(ui: &mut Ui, x: i32, y: i32) {
    let Some(card) = shared(|s| s.card.clone()) else {
        return;
    };
    if let Some(a) = card.accent {
        ui.canvas
            .ring(x as f32 + 30.0, y as f32 + 30.0, 33.0, 3.0, a);
    }
    if let Some(b) = card.badge {
        draw_badge(&mut ui.canvas, (x as f32 + 52.0, y as f32 + 52.0), 12.0, b);
    }
}

// ---- the page ----

/// A reward by the season and level it is from.
type Pick = (Season, u32);

#[derive(Default)]
pub struct Page {
    read_at: Option<Instant>,
    seasons_on: bool,
    pass_on: bool,
    /// The save is marked as modified.
    modified: bool,
    mine: Seasons,
    friends: Vec<(String, Option<Heard>)>,
    accent: Option<Pick>,
    badge: Option<Pick>,
    /// The season whose pass is shown, if not this one.
    view: Option<Season>,
}

impl Page {
    fn earned(&self, (s, level): Pick) -> bool {
        (1..=self.mine.month(s).pass_level()).contains(&level)
    }

    fn read_choices(&mut self, base: &Path) {
        (self.accent, self.badge) = (None, None);
        let text = std::fs::read_to_string(base.join(CHOICES_FILE)).unwrap_or_default();
        for line in text.lines() {
            let pick = |v: &str| {
                let (s, l) = v.split_once(':')?;
                Some((s.parse().ok()?, l.parse().ok()?)).filter(|p| self.earned(*p))
            };
            match line.split_once('=') {
                Some(("accent", v)) => self.accent = pick(v),
                Some(("badge", v)) => self.badge = pick(v),
                _ => (),
            }
        }
    }

    fn save_choices(&self, base: &Path) -> std::io::Result<()> {
        let line = |name: &str, p: Option<Pick>| {
            p.map_or(String::new(), |(s, l)| format!("{name}={s}:{l}\n"))
        };
        let text = line("accent", self.accent) + &line("badge", self.badge);
        std::fs::write(base.join(CHOICES_FILE), text)
    }

    fn card(&self) -> Card {
        let mut card = Card::default();
        if self.seasons_on && !self.modified {
            let last = season::current() - 1;
            let l = ladder(self.mine.month(last), &self.friends, last);
            if let Some(n) = place(&l) {
                let (name, col) = tier(self.mine.month(last).points).0;
                let text = match l.len() {
                    1 => format!("{name} last season"),
                    all => format!("{name}, {} of {all} last season", ordinal(n)),
                };
                card.tag = Some((text, col));
            }
        }
        if self.pass_on {
            let get = |p: Option<Pick>| p.map(|(s, l)| reward(s, l));
            if let Some(Reward::Accent(c)) = get(self.accent) {
                card.accent = Some(c);
            }
            if let Some(Reward::Badge(b)) = get(self.badge) {
                card.badge = Some(b);
            }
        }
        card
    }
}

impl App {
    /// Keeps the results up to date, for the page, the profile and friends.
    pub(crate) fn season_tick(&mut self) {
        let extras = self.settings.for_play().extras;
        let on = (
            extras.get("ranked_seasons") == 1,
            extras.get("season_pass") == 1,
        );
        let p = &mut self.season;
        if self.tab != Tab::Cosmetics && !self.cosmetics.dirty {
            // The outfit may be another one when the page opens again.
            self.cosmetics.read = false;
        }
        let same = (p.seasons_on, p.pass_on) == on;
        if same && p.read_at.is_some_and(|t| t.elapsed() < REFRESH) {
            return;
        }
        p.read_at = Some(Instant::now());
        (p.seasons_on, p.pass_on) = on;
        let modified = touchHLE::p2p::legit::is_marked(&self.sandbox(SPICE));
        let (base, p) = (&self.base, &mut self.season);
        p.modified = modified;
        p.mine = if on.0 || on.1 {
            season::load(base)
        } else {
            Seasons::default()
        };
        let c = season::current();
        let me = Heard {
            season: c,
            now: p.mine.month(c),
            last: p.mine.month(c - 1),
        };
        let mut all = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        let s = all.get_or_insert_with(|| Shared {
            base: base.clone(),
            seasons_on: false,
            public: None,
            heard: read_heard(base),
            card: Card::default(),
        });
        s.seasons_on = on.0;
        s.public = (on.0 && !p.modified).then(|| me.write());
        p.friends = if on.0 {
            Config::load(base)
                .friends
                .into_iter()
                .filter(|f| !f.blocked)
                .map(|f| (f.name, s.heard.get(&hex(&f.key)).copied()))
                .collect()
        } else {
            vec![]
        };
        p.read_choices(base);
        s.card = p.card();
    }

    pub(crate) fn draw_season(&mut self, ui: &mut Ui, (x, y, w, h): (i32, i32, i32, i32)) {
        let gap = 12;
        let colw = (w - gap) / 2;
        let (seasons, pass) = (self.season.seasons_on, self.season.pass_on);
        if seasons {
            self.draw_ladder(ui, (x, y, colw, h));
        }
        if pass {
            let px = if seasons { x + colw + gap } else { x };
            self.draw_pass(ui, (px, y, colw, h));
        }
        if !seasons && !pass {
            ui.card(x, y, w, 2);
            let t = "Seasons and the season pass are off. Turn them on in Extras.";
            ui.canvas.text(x + 18, y + 24, 14.0, text_col(), t, true);
            let t = "In Original mode they are always off.";
            ui.canvas.text(x + 18, y + 52, 12.5, muted(), t, false);
        }
    }

    fn draw_ladder(&mut self, ui: &mut Ui, (x, y, w, h): (i32, i32, i32, i32)) {
        let p = &self.season;
        let c = season::current();
        let m = p.mine.month(c);
        ui.section(x, y, "Ranked");
        ui.canvas.glass_card(x, y + 18, w, 190, CARD_R);
        let (tx, tw) = (x + 18, w - 36);
        let mut ty = y + 32;
        ui.canvas
            .text(tx, ty, 16.0, text_col(), &season::name(c), true);
        let left = match season::days_left() {
            1 => "Last day".to_string(),
            n => format!("{n} days left"),
        };
        let lw = ui.canvas.text_width(12.0, &left, false);
        ui.canvas
            .text(tx + tw - lw, ty + 4, 12.0, section_col(), &left, false);
        ty += 34;
        let ((name, col), next) = tier(m.points);
        let gx = ui.small_tag(tx, ty, name, col);
        let t = format!("{} points", m.points);
        ui.canvas
            .text(tx + gx + 10, ty - 1, 14.0, text_col(), &t, true);
        ty += 28;
        ui.canvas.round_rect(tx, ty, tw, 7, 3, control());
        let part = next.map_or(1.0, |n| m.points as f32 / n as f32);
        let fill = (tw as f32 * part.clamp(0.0, 1.0)) as i32;
        if fill > 0 {
            ui.canvas.round_rect(tx, ty, fill.max(7), 7, 3, accent());
        }
        ty += 16;
        let t = match next {
            Some(n) => format!("{} points to {}", n - m.points, tier(n).0 .0),
            None => "The highest tier".into(),
        };
        ui.canvas.text(tx, ty, 12.0, section_col(), &t, false);
        ty += 22;
        let t = if p.modified {
            "This save is marked as modified, so its games don't count.".to_string()
        } else if p.mine.damaged {
            "The season file was changed. It starts again with your next game.".to_string()
        } else {
            format!("{} won, {} lost", m.wins, m.losses)
        };
        ui.canvas.text_wrapped(tx, ty, tw, 12.5, muted(), &t, 17);
        ty += 36;
        let t = format!(
            "Multiplayer only: {} points for a win, {} off for a loss.",
            season::WIN,
            season::LOSS
        );
        ui.canvas.text(tx, ty, 11.5, dim(), &t, false);

        let top = y + 226;
        ui.section(x, top, "You and your friends");
        let list = ladder(m, &p.friends, c);
        let lh = h - 226 - 18;
        ui.canvas.glass_card(x, top + 18, w, lh, CARD_R);
        if list.is_empty() {
            let t = "Nobody has played this month. Win a multiplayer game to get on the board. Friends show up once your launchers have been connected.";
            ui.canvas
                .text_wrapped(tx, top + 34, tw, 13.0, muted(), t, 19);
            return;
        }
        let off = ui.scroll_area(LADDER_ID, x, top + 22, w, lh - 8, list.len() as i32 * 36);
        for (i, r) in list.iter().enumerate() {
            let ry = top + 22 + i as i32 * 36 - off;
            let n = list
                .iter()
                .filter(|o| o.month.points > r.month.points)
                .count()
                + 1;
            let col = if r.me { accent() } else { text_col() };
            ui.canvas
                .text(tx, ry + 9, 13.0, section_col(), &n.to_string(), true);
            let name = if r.me {
                r.name.clone()
            } else {
                touchHLE::lang::raw(&r.name)
            };
            let name = crate::editor_page::elide(&ui.canvas, 13.5, &name, true, tw - 170);
            ui.canvas.text(tx + 28, ry + 9, 13.5, col, &name, true);
            let pts = r.month.points.to_string();
            let pw = ui.canvas.text_width(13.5, &pts, true);
            ui.canvas.text(tx + tw - pw, ry + 9, 13.5, col, &pts, true);
            let (name, col) = tier(r.month.points).0;
            ui.small_tag(tx + tw - 120, ry + 9, name, col);
        }
        ui.end_scroll_area();
    }

    fn draw_pass(&mut self, ui: &mut Ui, (x, y, w, h): (i32, i32, i32, i32)) {
        let now = season::current();
        let p = &self.season;
        let view = p.view.filter(|v| *v <= now).unwrap_or(now);
        let m = p.mine.month(view);
        let level = m.pass_level();
        ui.section(x, y, "Season pass");
        ui.canvas.glass_card(x, y + 18, w, h - 18, CARD_R);
        let (tx, tw) = (x + 18, w - 36);
        let mut ty = y + 32;
        ui.canvas
            .text(tx, ty, 16.0, text_col(), &season::name(view), true);
        // Earlier seasons the player earned something in.
        let has = |s: &Season| p.mine.month(*s).pass_level() > 0 || *s == now;
        let before = p
            .mine
            .months
            .keys()
            .rev()
            .copied()
            .find(|s| *s < view && has(s));
        let after = (view + 1..=now).find(has);
        let mut go = None;
        if before.is_some() && ui.pill(tx + tw - 132, ty - 4, 62, 26, "Earlier", control()) {
            go = before;
        }
        if after.is_some() && ui.pill(tx + tw - 62, ty - 4, 62, 26, "Later", control()) {
            go = after;
        }
        ty += 34;
        let t = format!("Level {level} of {}", season::PASS_LEVELS);
        ui.canvas.text(tx, ty, 14.0, text_col(), &t, true);
        ty += 26;
        ui.canvas.round_rect(tx, ty, tw, 7, 3, control());
        let full = level >= season::PASS_LEVELS;
        let into = m.pass_xp % season::PASS_LEVEL_XP;
        let part = if full {
            1.0
        } else {
            into as f32 / season::PASS_LEVEL_XP as f32
        };
        let fill = (tw as f32 * part) as i32;
        if fill > 0 {
            ui.canvas.round_rect(tx, ty, fill.max(7), 7, 3, accent());
        }
        ty += 15;
        let t = match (full, view == now) {
            (true, _) => "All done".into(),
            (_, true) => format!("{} XP to the next level", season::PASS_LEVEL_XP - into),
            _ => "This season is over. You keep what you earned.".into(),
        };
        ui.canvas.text(tx, ty, 12.0, section_col(), &t, false);
        ty += 26;

        // Four rows of five.
        let (per, gap) = (5, 8);
        let cell = (tw - (per - 1) * gap) / per;
        let tall = 72;
        let mut take = None;
        for i in 0..season::PASS_LEVELS as i32 {
            let n = i as u32 + 1;
            let (cx, cy) = (tx + i % per * (cell + gap), ty + i / per * (tall + gap));
            let open = n <= level;
            let r = reward(view, n);
            let worn = p.accent == Some((view, n)) || p.badge == Some((view, n));
            let hov = open && ui.hover(cx, cy, cell, tall);
            let back = if hov { control_hi() } else { control() };
            let a = if open { 0.7 } else { 0.25 };
            ui.canvas.round_rect_a(cx, cy, cell, tall, 8, back, a);
            if worn {
                ui.canvas.round_border(cx, cy, cell, tall, 8, accent());
            }
            let mid = (cx as f32 + cell as f32 / 2.0, cy as f32 + 25.0);
            let kind = match &r {
                Reward::Colours(look) => {
                    for (k, part) in [(-1.0, 0), (0.0, 6), (1.0, 10)] {
                        // The colour turned from red, as a taste of it.
                        let h = (look.colour(part).hue as f32).rem_euclid(360.0);
                        let c = hsv_to_rgb(h, 0.7, 0.9);
                        ui.canvas.circle(mid.0 + k * 11.0, mid.1, 8.0, c);
                    }
                    "Colours"
                }
                Reward::Accent(c) => {
                    ui.canvas.ring(mid.0, mid.1, 13.0, 3.5, *c);
                    "Ring"
                }
                Reward::Badge(b) => {
                    draw_badge(&mut ui.canvas, mid, 15.0, *b);
                    "Badge"
                }
            };
            if !open {
                ui.canvas
                    .round_rect_a(cx, cy, cell, tall - 24, 8, card(), 0.6);
            }
            let c = if open { text_col() } else { dim() };
            let t = format!("{n}. {kind}");
            let lw = ui.canvas.text_width(10.5, &t, false);
            ui.canvas
                .text(cx + (cell - lw) / 2, cy + tall - 20, 10.5, c, &t, false);
            if open && ui.clicked(cx, cy, cell, tall) {
                take = Some((n, r));
            }
        }
        ty += 4 * (tall + gap) + 6;
        let t = "Click something you earned to wear it. Rings and badges go on your profile, colours become a look on the Cosmetics page.";
        ty += ui.canvas.text_wrapped(tx, ty, tw, 12.0, muted(), t, 17);
        let t = format!(
            "Free, always. {} XP for a wave, {} for a win, plus the XP the game gives you.",
            season::WAVE_XP,
            season::WIN_XP
        );
        ui.canvas.text_wrapped(tx, ty + 6, tw, 11.5, dim(), &t, 16);

        if go.is_some() {
            self.season.view = go;
        }
        if let Some((n, r)) = take {
            self.wear_reward((view, n), r);
        }
    }

    /// Wears a reward, or takes a ring or badge off again.
    fn wear_reward(&mut self, pick: Pick, r: Reward) {
        let flip = |old: Option<Pick>| (old != Some(pick)).then_some(pick);
        match r {
            Reward::Colours(look) => {
                let done = self.wear_new_look(&look);
                match done {
                    Ok(()) => self.set_status(true, format!("Now wearing \"{}\"", look.name)),
                    Err(e) => self.set_status(false, e),
                }
                return;
            }
            Reward::Accent(_) => self.season.accent = flip(self.season.accent),
            Reward::Badge(_) => self.season.badge = flip(self.season.badge),
        }
        if let Err(e) = self.season.save_choices(&self.base) {
            self.set_status(false, format!("Could not save it: {e}"));
        }
        // Read again now, for the profile.
        self.season.read_at = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn month(points: u32, wins: u32, losses: u32) -> Month {
        Month {
            points,
            wins,
            losses,
            pass_xp: 0,
        }
    }

    #[test]
    fn friends_can_only_say_what_is_possible() {
        let h = Heard {
            season: 100,
            now: month(50, 2, 0),
            last: month(25, 3, 5),
        };
        assert_eq!(Heard::read(&h.write(), 100), Some(h));
        assert_eq!(Heard::read(&h.write(), 98), None);
        for bad in [
            json!(null),
            json!([100, 51, 2, 0, 0, 0, 0]),
            json!([100, -1, 2, 0, 0, 0, 0]),
            json!([100, 1, 200_000, 0, 0, 0, 0]),
            json!([100, 0, 0, 0]),
            json!([100, "1", 1, 0, 0, 0, 0]),
        ] {
            assert_eq!(Heard::read(&bad, 100), None, "{bad}");
        }
        // A friend last heard from a month ago has only last season's points.
        assert_eq!(h.month(101), Month::default());
        assert_eq!((h.month(100), h.month(99)), (h.now, h.last));
    }

    #[test]
    fn places_and_tiers() {
        let h = |now| {
            Some(Heard {
                season: 100,
                now,
                last: Month::default(),
            })
        };
        let friends = vec![
            ("A".to_string(), h(month(75, 3, 0))),
            ("B".to_string(), h(month(25, 1, 0))),
            ("C".to_string(), None),
            ("D".to_string(), h(month(0, 0, 0))),
        ];
        let l = ladder(month(25, 2, 4), &friends, 100);
        let names: Vec<&str> = l.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["A", "You", "B"]);
        assert_eq!(place(&l), Some(2));
        assert_eq!(place(&ladder(Month::default(), &friends, 100)), None);
        assert_eq!(
            (ordinal(1), ordinal(12), ordinal(22)),
            ("1st".into(), "12th".into(), "22nd".into())
        );
        assert_eq!(
            (tier(99).0 .0, tier(100).0 .0, tier(9999)),
            ("Bronze", "Silver", (("Legend", BAD), None))
        );
    }

    #[test]
    fn rewards_are_fixed_and_can_be_worn() {
        for s in [24323, 24324] {
            for n in 1..=season::PASS_LEVELS {
                let r = reward(s, n);
                assert_eq!(r, reward(s, n));
                if let Reward::Colours(look) = r {
                    let file = looks::export_look(&look).unwrap();
                    assert_eq!(looks::import_look(&file).unwrap(), look);
                    assert!(Look::from_code(&look.code()).is_some());
                }
            }
        }
        assert_ne!(reward(24323, 1), reward(24324, 1));
    }
}
