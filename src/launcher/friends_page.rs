/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The fake friends editor (Debug > Fake friends > Edit friends): a list of
//! the friends, and everything the game shows about the picked one. It starts
//! from the made-up friends the game would show, and writes
//! `fake_friends.txt` in the launcher's folder on the first change. The save
//! is only read, for the names of the outfit pieces, medals and skills.

use crate::editor;
use crate::editor_page::elide;
use crate::ui::*;
use crate::{friends_seed, App, Tab, FRIEND_STYLES, SPICE};
use std::path::{Path, PathBuf};
use touchHLE::fake_friends::{self as ff, Custom, Style, Tables};

const ID_LIST: u32 = 1400;
const ID_TABS: u32 = 1402;
const ID_STYLE: u32 = 1403;
/// Scroll areas of the tabs: this plus the tab.
const ID_BODY: u32 = 1410;
/// Fields of the open tab: see `field_id`.
const ID_FIELD: u32 = 1500;
/// Height of a friend in the list, and of a row with a line of detail.
const LH: i32 = 44;
const RH: i32 = 52;
const TABS: [&str; 4] = ["Profile", "Outfit", "Medals", "Skills"];

type Area = (i32, i32, i32, i32);

/// An outfit slot: its number, name, and pieces (id, name, picture file).
struct Slot {
    slot: i32,
    name: String,
    items: Vec<(i32, String, String)>,
}

struct Medal {
    name: String,
    grade: i64,
    how: String,
}

struct Skill {
    key: &'static str,
    name: String,
    what: String,
}

#[derive(Default)]
pub struct Page {
    friends: Vec<Custom>,
    sel: usize,
    tab: usize,
    /// The friends before the last button, for Undo.
    undo: Option<(Vec<Custom>, usize)>,
    /// What the save offers. Empty before the first game.
    tables: Tables,
    slots: Vec<Slot>,
    medals: Vec<Medal>,
    skills: Vec<Skill>,
    /// The picture of an outfit, kept until the outfit changes.
    picture: Option<(Vec<(i32, i32)>, Option<Img>)>,
}

/// Names for the outfit slots. The game's own names are only "My Hat".
fn slot_name(slot: i32) -> String {
    match slot {
        1 => "Body",
        2 => "Eyes",
        3 => "Costume",
        5 => "Pants",
        6 => "Coat",
        7 => "Left hand",
        8 => "Right hand",
        9 => "Belt",
        10 => "Hat",
        11 => "Tie",
        12 => "Extra",
        n => return format!("Slot {n}"),
    }
    .into()
}

/// Everyone wears a body and eyes.
fn always_worn(slot: i32) -> bool {
    matches!(slot, 1 | 2)
}

fn now_seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64)
}

impl Page {
    /// Reads the outfit pieces, medals, skills and levels from the save.
    fn read_save(&mut self, sandbox: &Path) {
        self.tables = Tables::default();
        self.slots.clear();
        self.medals.clear();
        self.skills = ff::SKILLS
            .iter()
            .map(|key| Skill {
                key,
                name: key.trim_start_matches("up_").replace('_', " "),
                what: String::new(),
            })
            .collect();
        let Ok(save) = editor::read_save(sandbox) else {
            return;
        };
        let Some(u) = editor::main_user(&save) else {
            return;
        };
        let text = editor::text;
        for x in editor::dicts(u, "tower_dress") {
            let id = |k| editor::num(x.get(k)) as i32;
            let (slot, item) = (id("slot"), id("id"));
            let title = text(x, "title").trim();
            let title = title.strip_prefix("My ").unwrap_or(title).to_string();
            // Only the file's name: the picture comes from the server files.
            let file = text(x, "URL").rsplit(['/', '\\']).next().unwrap_or("");
            let i = match self.slots.iter().position(|s| s.slot == slot) {
                Some(i) => i,
                None => {
                    self.slots.push(Slot {
                        slot,
                        name: slot_name(slot),
                        items: vec![],
                    });
                    self.slots.len() - 1
                }
            };
            self.slots[i].items.push((item, title, file.to_string()));
        }
        self.slots.sort_by_key(|s| s.slot);
        for s in &mut self.slots {
            // Pieces that share a name get a number.
            let titles: Vec<String> = s.items.iter().map(|i| i.1.clone()).collect();
            for (n, item) in s.items.iter_mut().enumerate() {
                if item.1.is_empty() || titles.iter().filter(|t| **t == item.1).count() > 1 {
                    item.1 = format!("{} {}", s.name, n + 1);
                }
            }
            let ids = s.items.iter().map(|i| i.0).collect();
            self.tables.slots.push((s.slot, ids));
        }
        for m in editor::dicts(u, "tower_medals") {
            self.medals.push(Medal {
                name: text(m, "name").to_string(),
                grade: editor::num(m.get("grade")) as i64,
                how: text(m, "description").to_string(),
            });
            self.tables.medals.push(ff::medals::Medal {
                key: text(m, "key").to_string(),
                need: editor::num(m.get("param")) as u32,
                grade: editor::num(m.get("grade")) as i32,
                career: editor::num(m.get("global")) > 0.0,
            });
        }
        // Ids are strings in some saves and numbers in others.
        let id = |c: &plist::Dictionary, k: &str| match c.get(k) {
            Some(v) if v.as_string().is_none() => (editor::num(Some(v)) as i64).to_string(),
            _ => text(c, k).to_string(),
        };
        for c in editor::dicts(u, "configs") {
            let level = (id(c, "configid"), id(c, "grantsunlock"), id(c, "location"));
            if !level.0.is_empty() && !level.1.is_empty() {
                self.tables.levels.push(level);
            }
        }
        let Some(ups) = u.get("tower_upgrades").and_then(|v| v.as_dictionary()) else {
            return;
        };
        for s in &mut self.skills {
            let Some(d) = ups.get(s.key).and_then(|v| v.as_dictionary()) else {
                continue;
            };
            if !text(d, "name").is_empty() {
                s.name = text(d, "name").to_string();
            }
            if let Some(n) = d.get("percent").or(d.get("tower_percent")) {
                let n = format!("{}%", editor::num(Some(n)).abs());
                s.what = text(d, "description").replace("%@%%", &n);
            }
        }
    }

    /// Every layer of an outfit in one picture, if the server files have it.
    fn compose(&self, base: &Path, f: &Custom) -> Option<Img> {
        let dir = base.join(crate::assets::DIR).join("tditems");
        let mut out: Option<((u32, u32), Vec<u8>)> = None;
        for s in &self.slots {
            let worn = f.item(s.slot);
            let item = s.items.iter().find(|i| Some(i.0) == worn);
            let item = item.or(s.items.first().filter(|_| always_worn(s.slot)));
            let Some(img) = item
                .and_then(|i| std::fs::read(dir.join(&i.2)).ok())
                .and_then(|b| touchHLE::image::Image::from_bytes(&b).ok())
            else {
                continue;
            };
            match &mut out {
                None => out = Some((img.dimensions(), img.pixels().to_vec())),
                Some((size, px)) if *size == img.dimensions() => {
                    for (d, s) in px.chunks_exact_mut(4).zip(img.pixels().chunks_exact(4)) {
                        let keep = 255 - s[3] as u32;
                        for k in 0..4 {
                            d[k] = (s[k] as u32 + (d[k] as u32 * keep + 127) / 255).min(255) as u8;
                        }
                    }
                }
                _ => (),
            }
        }
        out.map(|(size, px)| Img::from_premultiplied(size, &px))
    }

    fn remember(&mut self) {
        self.undo = Some((self.friends.clone(), self.sel));
    }

    fn rename(&mut self, i: usize, seed: u64, style: Style) {
        let taken: Vec<String> = self.friends.iter().map(|f| f.name.clone()).collect();
        self.friends[i].name = ff::random_name(seed, style, &taken);
    }
}

/// What a button does to one friend or all of them.
#[derive(Clone, Copy)]
enum Act {
    Max,
    Min,
    Randomise,
    Rename,
}

const ACTS: [(&str, &str, Act); 4] = [
    ("Max", "Max", Act::Max),
    ("Min", "Min", Act::Min),
    ("Randomise", "Randomise", Act::Randomise),
    ("Random name", "Randomise names", Act::Rename),
];

/// A small button that moves `x` past itself.
fn button(ui: &mut Ui, x: &mut i32, y: i32, label: &str) -> bool {
    let w = ui.canvas.text_width(FONT, label, true) + 18;
    let hit = ui.pill(*x, y, w, 28, label, control());
    *x += w + 6;
    hit
}

impl App {
    pub(crate) fn friends_file(&self) -> PathBuf {
        self.base.join(ff::FILE)
    }

    /// Opens the editor: the edited friends, or the made-up ones the game
    /// would show now.
    pub(crate) fn open_friends(&mut self) {
        let sandbox = self.sandbox(SPICE);
        let file = ff::load(&self.friends_file());
        let s = &self.settings;
        let p = &mut self.friends;
        p.read_save(&sandbox);
        p.friends = file.unwrap_or_else(|| {
            ff::make(
                friends_seed(&self.prof_active, s.fake_friends_seed),
                s.fake_friends_count as usize,
                Style::from_id(&s.fake_friends_style),
                &p.tables,
            )
            .iter()
            .map(|f| Custom::from_friend(f, &p.tables))
            .collect()
        });
        p.sel = 0;
        p.undo = None;
        p.picture = None;
        self.tab = Tab::Friends;
    }

    /// Writes the friends. The first time, it also turns them on.
    fn save_friends(&mut self) {
        let path = self.friends_file();
        let first = !path.exists();
        if let Err(e) = ff::save(&path, &self.friends.friends) {
            self.set_status(false, format!("Could not save the friends: {e}"));
            return;
        }
        if first {
            self.settings.fake_friends = true;
            self.settings.fake_friends_custom = true;
            self.settings.save(&self.base);
        }
    }

    fn friends_act(&mut self, act: Act, all: bool) {
        let style = Style::from_id(&self.settings.fake_friends_style);
        let seed = now_seed();
        let p = &mut self.friends;
        p.remember();
        let range = if all {
            0..p.friends.len()
        } else {
            p.sel..p.sel + 1
        };
        for i in range {
            let seed = seed.wrapping_add((i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
            match act {
                Act::Max => p.friends[i].max(&p.tables),
                Act::Min => p.friends[i].min(),
                Act::Randomise => p.friends[i].randomise(seed, &p.tables),
                Act::Rename => p.rename(i, seed, style),
            }
        }
        let who = if all {
            "everyone".to_string()
        } else {
            p.friends[p.sel].name.clone()
        };
        let what = match act {
            Act::Max => "Highest stats for",
            Act::Min => "Lowest stats for",
            Act::Randomise => "New stats and outfit for",
            Act::Rename => "New name for",
        };
        self.set_status(true, format!("{what} {who}. Applies on the next launch."));
        self.save_friends();
    }

    pub(crate) fn draw_friends(&mut self, ui: &mut Ui, (x0, y0, w, h): Area) {
        // Top row: back, the switch, and undo.
        if ui.pill(x0, y0, 70, 30, "Back", control()) {
            self.tab = Tab::Debug;
            return;
        }
        let on = self.settings.fake_friends && self.settings.fake_friends_custom;
        ui.row(x0 + 70, y0 - 8, 180, "Show in game", true);
        if ui.toggle(x0 + 70, y0 - 8, 180, on) {
            if !on && !self.friends_file().exists() {
                self.save_friends();
            }
            self.settings.fake_friends = !on;
            self.settings.fake_friends_custom = true;
            self.settings.save(&self.base);
        }
        if self.friends.undo.is_some() && ui.pill(x0 + w - 70, y0, 70, 30, "Undo", control()) {
            if let Some((f, sel)) = self.friends.undo.take() {
                self.friends.friends = f;
                self.friends.sel = sel;
                self.save_friends();
                self.set_status(true, "Undone.");
            }
        }

        // Everyone.
        let ay = y0 + 40;
        ui.canvas.glass_card(x0, ay, w, ROW, CARD_R);
        ui.canvas
            .row_text(x0 + 18, ay, ROW, text_col(), "Everyone", true);
        let mut bx = x0 + 104;
        for (_, label, act) in ACTS {
            if button(ui, &mut bx, ay + 9, label) && !self.friends.friends.is_empty() {
                self.friends_act(act, true);
            }
        }
        // The names the name buttons pick from.
        let labels: Vec<String> = FRIEND_STYLES.iter().map(|s| s.1.to_string()).collect();
        let cur = FRIEND_STYLES
            .iter()
            .position(|s| s.0 == self.settings.fake_friends_style)
            .unwrap_or(0);
        if let Some(i) = ui.combo(ID_STYLE, x0, ay, w, &labels, cur) {
            self.settings.fake_friends_style = FRIEND_STYLES[i.min(labels.len() - 1)].0.into();
            self.settings.save(&self.base);
        }

        let top = ay + ROW + 10;
        let lh = y0 + h - top;
        let lw = 216;
        self.draw_friend_list(ui, (x0, top, lw, lh));
        let right = (x0 + lw + 12, top, w - lw - 12, lh);
        if self.friends.friends.is_empty() {
            ui.canvas
                .glass_card(right.0, right.1, right.2, right.3, CARD_R);
            let t = "No friends yet. Add one on the left.";
            ui.canvas
                .text(right.0 + 18, top + 18, 13.0, muted(), t, false);
            return;
        }
        self.draw_friend(ui, right);
    }

    fn draw_friend_list(&mut self, ui: &mut Ui, (x, y, w, h): Area) {
        ui.canvas.glass_card(x, y, w, h, CARD_R);
        let p = &mut self.friends;
        let n = p.friends.len();
        let view = h - 48;
        let off = ui.scroll_area(ID_LIST, x, y + 2, w, view, n as i32 * LH + 8);
        for (i, f) in p.friends.iter().enumerate() {
            let fy = y + 6 + i as i32 * LH - off;
            if fy + LH < y || fy > y + view {
                continue;
            }
            ui.highlight(x + 6, fy, w - 18, LH - 2, 8, i == p.sel);
            let dot = if f.online { GOOD } else { dim() };
            ui.canvas
                .circle((x + 20) as f32, fy as f32 + 21.0, 4.0, dot);
            let name = elide(&ui.canvas, 14.0, &touchHLE::lang::raw(&f.name), true, w - 56);
            ui.canvas
                .text(x + 34, fy + 6, 14.0, text_col(), &name, true);
            let sub = format!("Level {}, {}", f.level, ff::rank(f.level));
            ui.canvas.text(x + 34, fy + 25, 11.0, muted(), &sub, false);
            if ui.clicked(x + 6, fy, w - 18, LH - 2) {
                p.sel = i;
            }
        }
        ui.end_scroll_area();
        let label = format!("Add friend ({n} of {})", ff::MAX_FRIENDS);
        if ui.pill(x + 8, y + h - 38, w - 16, 30, &label, control()) && self.room_for_more() {
            let seed = now_seed();
            let style = Style::from_id(&self.settings.fake_friends_style);
            let p = &mut self.friends;
            p.remember();
            let mut f = Custom::default();
            f.randomise(seed, &p.tables);
            p.friends.push(f);
            p.sel = n;
            p.rename(n, seed ^ 1, style);
            self.save_friends();
        }
    }

    fn room_for_more(&mut self) -> bool {
        let room = self.friends.friends.len() < ff::MAX_FRIENDS;
        if !room {
            self.set_status(false, format!("{} friends is the most.", ff::MAX_FRIENDS));
        }
        room
    }

    fn draw_friend(&mut self, ui: &mut Ui, (x, y, w, h): Area) {
        let sel = self.friends.sel;
        let was = self.friends.friends[sel].clone();
        let mut f = was.clone();

        // Head: the picture, the name and the buttons for this friend.
        const HEAD: i32 = 126;
        ui.canvas.glass_card(x, y, w, HEAD, CARD_R);
        if self.friends.picture.as_ref().is_none_or(|p| p.0 != f.dress) {
            let img = self.friends.compose(&self.base, &f);
            self.friends.picture = Some((f.dress.clone(), img));
        }
        if let Some((_, Some(img))) = &self.friends.picture {
            ui.canvas.blit(img, x + 6, y + 6, 114, 114);
        }
        let tx = x + 128;
        // One box per friend: a click on another friend must not carry the
        // name being typed over to them.
        let name_id = field_id(sel, 127);
        if !ui.typing() {
            ui.set_search_text(name_id, &f.name);
        }
        let (typed, _) = ui.path_field(name_id, tx, y + 12, w - 128 - 14, "Name");
        if let Some(name) = ff::clean_name(&typed) {
            f.name = name;
        }
        let sub = format!("Level {}, {}", f.level, ff::rank(f.level));
        ui.canvas.text(tx + 2, y + 58, 12.0, muted(), &sub, false);
        let mut bx = tx + 190;
        let copy = button(ui, &mut bx, y + 50, "Duplicate");
        let remove = button(ui, &mut bx, y + 50, "Remove");
        let mut act = None;
        let mut bx = tx;
        for (label, _, a) in ACTS {
            if button(ui, &mut bx, y + 88, label) {
                act = Some(a);
            }
        }

        // The tabs and the rows of the open one.
        let ty = y + HEAD + 10;
        if let Some(i) = ui.segmented(ID_TABS, x, ty, &TABS, self.friends.tab) {
            self.friends.tab = i;
        }
        let top = ty + SEG_H + 8;
        let body = (x, top, w, y + h - top);
        ui.canvas.glass_card(body.0, body.1, body.2, body.3, CARD_R);
        match self.friends.tab {
            0 => draw_profile(ui, body, sel, &mut f),
            1 => draw_outfit(ui, body, sel, &mut f, &self.friends.slots),
            2 => draw_medals(ui, body, sel, &mut f, &self.friends.medals),
            _ => draw_skills(ui, body, sel, &mut f, &self.friends.skills),
        }

        if f != was {
            self.friends.friends[sel] = f;
            self.save_friends();
        }
        if let Some(a) = act {
            self.friends_act(a, false);
        } else if copy && self.room_for_more() {
            let p = &mut self.friends;
            p.remember();
            p.friends.insert(sel + 1, p.friends[sel].clone());
            p.sel = sel + 1;
            self.save_friends();
        } else if remove {
            let p = &mut self.friends;
            p.remember();
            let gone = p.friends.remove(sel);
            p.sel = sel.min(p.friends.len().saturating_sub(1));
            self.set_status(true, format!("Removed {}.", gone.name));
            self.save_friends();
        }
    }
}

/// Widget ids differ per friend, so a half-typed number is never set on
/// another one.
fn field_id(friend: usize, row: usize) -> u32 {
    ID_FIELD + friend as u32 * 128 + row as u32
}

/// A label with a line of detail under it. The control goes on the right.
fn label(ui: &mut Ui, x: i32, y: i32, max: i32, name: &str, detail: &str) {
    let name = elide(&ui.canvas, 14.0, name, true, max);
    let detail = elide(&ui.canvas, 11.5, detail, false, max);
    ui.canvas.text(x + 18, y + 9, 14.0, text_col(), &name, true);
    ui.canvas
        .text(x + 18, y + 29, 11.5, section_col(), &detail, false);
}

/// Runs `row(ui, i, y)` for the rows that show, in a scrolling list.
fn rows(
    ui: &mut Ui,
    (x, y, w, h): Area,
    id: u32,
    n: usize,
    mut row: impl FnMut(&mut Ui, usize, i32),
) {
    let off = ui.scroll_area(id, x, y + 2, w, h - 4, n as i32 * RH + 8);
    for i in 0..n {
        let ry = y + 6 + i as i32 * RH - off;
        if ry + RH < y || ry > y + h {
            continue;
        }
        if i > 0 {
            ui.canvas
                .fill_rect_a(x + 16, ry, w - 32, 1, line_col(), 0.7);
        }
        row(ui, i, ry);
    }
    ui.end_scroll_area();
}

/// The y of a control beside a `label`.
fn mid(y: i32) -> i32 {
    y + (RH - ROW) / 2
}

fn draw_profile(ui: &mut Ui, area: Area, sel: usize, f: &mut Custom) {
    let (x, _, w, _) = area;
    rows(ui, area, ID_BODY, 8, |ui, i, y| {
        let id = field_id(sel, i);
        let number = |ui: &mut Ui, name: &str, detail: &str, value: u32| {
            label(ui, x, y, w - 210, name, detail);
            ui.number_field(id, x, mid(y), w, &value.to_string(), true)
                .and_then(|v| v.trim().parse::<u32>().ok())
        };
        // A share of `hi`, shown as the profile's percentage.
        let share = |ui: &mut Ui, name: &str, v: u32, lo: u32, hi: u32| {
            let pct = (v as f32 * 100.0 / hi as f32).round();
            label(ui, x, y, w - 230, name, &format!("Shows as {pct}%."));
            let steps = (hi - lo + 1) as usize;
            let text = format!("{v}/{hi}");
            ui.slider(id, x, mid(y), w, steps, (v - lo) as usize, &text)
                .map(|n| lo + n as u32)
        };
        match i {
            0 => {
                let d = "Shown as online in the friends lists.";
                label(ui, x, y, w - 90, "Online", d);
                if ui.toggle(x, mid(y), w, f.online) {
                    f.online = !f.online;
                }
            }
            1 => {
                let d = format!("1 to {}. Rank: {}.", ff::MAX_LEVEL, ff::rank(f.level));
                if let Some(n) = number(ui, "Level", &d, f.level as u32) {
                    f.set_level(n.min(ff::MAX_LEVEL as u32) as i32);
                }
            }
            2 => {
                let d = "Shown on the main menu. Sets the level too.";
                if let Some(n) = number(ui, "XP", d, f.xp) {
                    f.set_xp(n);
                }
            }
            3 => {
                if let Some(n) = number(ui, "Towers built", "Career total.", f.built) {
                    f.built = n.min(ff::MAX_STAT);
                }
            }
            4 => {
                if let Some(n) = number(ui, "Creeps killed", "Career total.", f.killed) {
                    f.killed = n.min(ff::MAX_STAT);
                }
            }
            5 => {
                if let Some(n) = number(ui, "Money spent", "Career total.", f.spent) {
                    f.spent = n.min(ff::MAX_STAT);
                }
            }
            6 => {
                let (lo, hi) = ff::TOWERS;
                if let Some(n) = share(ui, "Tower development", f.towers_owned, lo, hi) {
                    f.towers_owned = n;
                }
            }
            _ => {
                if let Some(n) = share(ui, "Location progress", f.places, 0, ff::MAX_PLACES) {
                    f.places = n;
                }
            }
        }
    });
}

/// Shown where the save's own lists are needed but there is no save yet.
fn no_save(ui: &mut Ui, (x, y, _, _): Area) {
    let t = "Play the game once first: these come from the save.";
    ui.canvas.text(x + 18, y + 18, 13.0, muted(), t, false);
}

fn draw_outfit(ui: &mut Ui, area: Area, sel: usize, f: &mut Custom, slots: &[Slot]) {
    if slots.is_empty() {
        return no_save(ui, area);
    }
    let (x, _, w, _) = area;
    rows(ui, area, ID_BODY + 1, slots.len(), |ui, i, y| {
        let s = &slots[i];
        let none = !always_worn(s.slot) as usize;
        let mut options: Vec<String> = s.items.iter().map(|i| i.1.clone()).collect();
        if none == 1 {
            options.insert(0, "None".into());
        }
        let worn = f.item(s.slot);
        let worn = s.items.iter().position(|i| Some(i.0) == worn);
        let cur = worn.map_or(0, |n| n + none);
        let n = s.items.len();
        let d = format!("{n} {}", if n == 1 { "choice" } else { "choices" });
        label(ui, x, y, w - 230, &s.name, &d);
        if let Some(n) = ui.combo(field_id(sel, i), x, mid(y), w, &options, cur) {
            let item = n.checked_sub(none).and_then(|n| s.items.get(n));
            f.set_item(s.slot, item.map(|i| i.0));
        }
    });
}

fn draw_medals(ui: &mut Ui, area: Area, sel: usize, f: &mut Custom, medals: &[Medal]) {
    if medals.is_empty() {
        return no_save(ui, area);
    }
    let (x, _, w, _) = area;
    // 100 rows is all `field_id` has room for; the game has 78 medals.
    let n = medals.len().min(100);
    rows(ui, area, ID_BODY + 2, n, |ui, i, y| {
        let m = &medals[i];
        label(ui, x, y, w - 210, &m.name, &m.how);
        let tier = match m.grade {
            1 => Some(("Gold", GOLD)),
            2 => Some(("Silver", SILVER)),
            3 => Some(("Bronze", BRONZE)),
            _ => None,
        };
        if let Some((t, c)) = tier {
            let nw = ui.canvas.text_width(14.0, &m.name, true).min(w - 210);
            ui.small_tag(x + 18 + nw + 8, y + 8, t, c);
        }
        let v = f.medal(i).to_string();
        let new = ui.number_field(field_id(sel, i), x, mid(y), w, &v, true);
        if let Some(n) = new.and_then(|v| v.trim().parse::<u32>().ok()) {
            f.set_medal(i, n);
        }
    });
}

fn draw_skills(ui: &mut Ui, area: Area, sel: usize, f: &mut Custom, skills: &[Skill]) {
    let (x, _, w, _) = area;
    rows(ui, area, ID_BODY + 3, skills.len(), |ui, i, y| {
        let s = &skills[i];
        label(ui, x, y, w - 230, &s.name, &s.what);
        let v = f.skill(s.key);
        let steps = ff::MAX_SKILL as usize + 1;
        let id = field_id(sel, i);
        if let Some(n) = ui.slider(id, x, mid(y), w, steps, v as usize, &v.to_string()) {
            f.set_skill(s.key, n as u32);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use plist::{Dictionary, Value};

    fn dict(items: &[(&str, &str)]) -> Value {
        let d = items
            .iter()
            .map(|(k, v)| (k.to_string(), Value::String(v.to_string())));
        Value::Dictionary(d.collect::<Dictionary>())
    }

    #[test]
    fn reads_what_the_save_offers() {
        let dir = std::env::temp_dir().join(format!("friends-page-{}", std::process::id()));
        let prefs = dir.join("Library/Preferences");
        let mut p = Page::default();
        // No save: only the skills, under plain names.
        p.read_save(&dir);
        assert!(p.slots.is_empty() && p.medals.is_empty());
        assert_eq!(p.skills.len(), ff::SKILLS.len());

        std::fs::create_dir_all(&prefs).unwrap();
        let hat = |id: &str, title: &str, url: &str| {
            dict(&[("slot", "10"), ("id", id), ("title", title), ("URL", url)])
        };
        let mut u = Dictionary::new();
        u.insert(
            "tower_dress".into(),
            Value::Array(vec![
                hat("0", "My Hat", "http://x/a.png"),
                hat("4", "My Hat", "http://x/..\\..\\b.png"),
                hat("5", "Elf hat", ""),
                dict(&[("slot", "1"), ("id", "0"), ("title", "My Body")]),
                Value::Integer(3.into()),
            ]),
        );
        u.insert(
            "configs".into(),
            Value::Array(vec![dict(&[
                ("configid", "7"),
                ("grantsunlock", "mo1_sp"),
                ("location", "3"),
            ])]),
        );
        let mut d = Dictionary::new();
        d.insert("AnonymousUserData".into(), Value::Dictionary(u));
        Value::Dictionary(d)
            .to_file_binary(prefs.join(format!("{SPICE}.plist")))
            .unwrap();
        p.read_save(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(p.tables.slots, vec![(1, vec![0]), (10, vec![0, 4, 5])]);
        let hats: Vec<&str> = p.slots[1].items.iter().map(|i| i.1.as_str()).collect();
        assert_eq!(hats, ["Hat 1", "Hat 2", "Elf hat"]);
        assert_eq!(p.slots[1].items[1].2, "b.png");
        assert_eq!(
            p.tables.levels,
            vec![("7".to_string(), "mo1_sp".to_string(), "3".to_string())]
        );
    }

    #[test]
    fn style_ids_match_the_game() {
        let mut seen = vec![];
        for (id, _) in FRIEND_STYLES {
            let s = Style::from_id(id);
            assert!(!seen.contains(&s), "{id}");
            seen.push(s);
        }
    }
}
