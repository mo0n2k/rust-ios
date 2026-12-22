/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The Profile tab of the Achievements page: one player at a time, picked
//! from a list of every save profile and every friend's score card.
//!
//! Everything here only reads. A save gives its statistics (`stats.rs`) plus
//! spice, the XP bar and the outfit; a friend's card holds only a name and
//! totals, so it is always shown as unverified. The rank badge and the
//! outfit pictures come from the player's own game files at run time (the
//! app bundle and the server files folder), never from the launcher.

use crate::profiles::Profiles;
use crate::scorecard::{Card, TOTALS};
use crate::stats::{Level, Stats};
use crate::ui::*;
use crate::{assets, editor, save};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

const LIST_W: i32 = 196;
const LIST_RH: i32 = 34;
const LIST_ID: u32 = 930;
/// Each profile keeps its own scroll position: this plus its row.
const BODY_ID: u32 = 20_000;
/// Best scores listed on a profile (the Records tab has them all).
const BEST_SHOWN: usize = 5;
/// Biggest picture file read from the game's files.
const MAX_PICTURE: u64 = 4 * 1024 * 1024;

/// The rank badges the game ships, by the save's short rank name.
const BADGES: [&str; 8] = ["cdt", "cpt", "maj", "ltc", "col", "ltg", "gen", "adm"];

/// Wins by mode: (career counter, label), in the game's mode order.
pub const MODES: [(&str, &str); 6] = [
    ("won_games_normal", "Normal"),
    ("won_games_sd", "Sudden death"),
    ("won_games_coop", "Co-op"),
    ("won_games_mp", "Multiplayer"),
    ("won_games_camps", "Camps"),
    ("won_games_air", "Air attack"),
];

/// Outfit slots in the order the pieces are drawn over each other, with names.
const SLOTS: [(&str, &str); 10] = [
    ("1", "Body"),
    ("2", "Eyes"),
    ("3", "Costume"),
    ("5", "Pants"),
    ("6", "Coat"),
    ("9", "Belt"),
    ("11", "Extra"),
    ("7", "Left hand"),
    ("8", "Right hand"),
    ("10", "Hat"),
];

/// One piece of the outfit the player wears.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub slot: String,
    pub name: String,
    /// The picture's file name (checked: plain name, PNG).
    pub file: Option<String>,
    /// A full costume, drawn instead of most other pieces.
    pub covers: bool,
}

/// A save's profile: its statistics and what the profile shows besides.
#[derive(Clone, Debug)]
pub struct Profile {
    pub stats: Stats,
    pub spice: u64,
    /// The save's short rank name, if it is one the game has a badge for.
    pub badge: Option<&'static str>,
    /// XP into this level and XP the level needs; None at the top level.
    pub xp_bar: Option<(u64, u64)>,
    pub outfit: Vec<Piece>,
}

impl Profile {
    pub fn read(sandbox: &Path) -> Result<Profile, String> {
        let stats = Stats::read(sandbox)?;
        let u = save::player(sandbox)?;
        let short = editor::text(&u, "rank_short");
        let level = stats.level.clamp(1, 999);
        let xp_bar = (level < 999).then(|| {
            let from = editor::xp_for_level(level);
            let to = editor::xp_for_level(level + 1);
            (
                (stats.xp as f64 - from).clamp(0.0, to - from) as u64,
                (to - from) as u64,
            )
        });
        Ok(Profile {
            spice: editor::num(u.get("spice")).max(0.0) as u64,
            badge: BADGES.iter().find(|b| **b == short).copied(),
            xp_bar,
            outfit: outfit(&u),
            stats,
        })
    }

    /// Wins in each mode, then the total the game keeps.
    pub fn wins(&self) -> Vec<(&'static str, u64)> {
        MODES
            .iter()
            .map(|(k, label)| (*label, self.stats.count(k)))
            .collect()
    }
}

/// The pieces the player wears (`dress`: "s<slot>" to an item id), in
/// drawing order.
fn outfit(u: &plist::Dictionary) -> Vec<Piece> {
    let Some(dress) = u.get("dress").and_then(|v| v.as_dictionary()) else {
        return vec![];
    };
    let (mut out, mut held) = (vec![], vec![]);
    for (slot, label) in SLOTS {
        let Some(v) = dress.get(&format!("s{slot}")) else {
            continue;
        };
        let id = editor::num(Some(v));
        if id < 0.0 {
            continue;
        }
        let Some(item) = editor::dicts(u, "tower_dress")
            .find(|d| editor::text(d, "slot") == slot && editor::num(d.get("id")) == id)
        else {
            continue;
        };
        let tag = editor::text(item, "needsunlock");
        let shop = editor::dicts(u, "shopList")
            .find(|s| !tag.is_empty() && editor::text(s, "unlockstring") == tag)
            .map(|s| editor::text(s, "itemname").trim())
            .filter(|n| !n.is_empty());
        let name = match shop {
            Some(n) => n.to_string(),
            None if tag.is_empty() => "Standard".into(),
            None => editor::text(item, "title").trim().to_string(),
        };
        out.push(Piece {
            slot: label.into(),
            name: clean(&name, 40),
            file: picture_name(editor::text(item, "URL")),
            covers: editor::text(item, "stopDrawing") == "YES",
        });
        held.push(editor::text(item, "group") == "3");
    }
    // Under a full costume the game draws only the costume and group 3
    // (hand-held items, belt, tie).
    if out.iter().any(|p| p.covers) {
        let mut keep = held.into_iter();
        out.retain(|p| keep.next().unwrap_or(false) || p.covers);
    }
    out
}

/// The file name at the end of an item's URL, if it is a plain PNG name.
fn picture_name(url: &str) -> Option<String> {
    let name = url.rsplit('/').next()?;
    let plain = name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c));
    (plain && !name.starts_with('.') && name.to_ascii_lowercase().ends_with(".png"))
        .then(|| name.to_string())
}

/// Text from a save for showing: no control characters, limited length.
fn clean(s: &str, most: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(most).collect()
}

/// A file from the game's app bundle (an .ipa or an .app folder).
fn app_file(game: &Path, name: &str) -> Option<Vec<u8>> {
    let mut v = vec![];
    if game
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ipa"))
    {
        let mut zip = zip::ZipArchive::new(std::fs::File::open(game).ok()?).ok()?;
        let app = (0..zip.len()).find_map(|i| {
            let f = zip.by_index(i).ok()?;
            let rest = f.name().strip_prefix("Payload/")?;
            let end = rest.find(".app/")?;
            Some(format!("Payload/{}.app/", &rest[..end]))
        })?;
        let f = zip.by_name(&format!("{app}{name}")).ok()?;
        f.take(MAX_PICTURE).read_to_end(&mut v).ok()?;
    } else {
        std::fs::File::open(game.join(name))
            .ok()?
            .take(MAX_PICTURE)
            .read_to_end(&mut v)
            .ok()?;
    }
    Some(v)
}

/// Premultiplied RGBA from PNG bytes.
fn decode(bytes: &[u8]) -> Option<((u32, u32), Vec<u8>)> {
    let img = touchHLE::image::Image::from_bytes(bytes).ok()?;
    let (w, h) = img.dimensions();
    (w > 0 && h > 0 && w <= 2048 && h <= 2048).then(|| ((w, h), img.pixels().to_vec()))
}

/// The game's own rank badge, from the player's copy of the game.
fn badge_picture(game: &Path, short: &str) -> Option<Img> {
    let (size, px) = decode(&app_file(game, &format!("{short}.png"))?)?;
    // The cadet's badge is next to empty: show the initial instead.
    let solid = px.chunks_exact(4).filter(|p| p[3] > 32).count();
    (solid * 50 >= px.len() / 4).then(|| Img::from_premultiplied(size, &px))
}

/// An outfit piece's picture, premultiplied, from the server files or the app.
pub(crate) fn sheet(base: &Path, game: Option<&Path>, file: &str) -> Option<((u32, u32), Vec<u8>)> {
    let items = base.join(assets::DIR).join("tditems");
    let mut bytes = vec![];
    let from_items = std::fs::File::open(items.join(file))
        .and_then(|f| f.take(MAX_PICTURE).read_to_end(&mut bytes))
        .is_ok();
    let bytes = if from_items {
        Some(bytes)
    } else {
        game.and_then(|g| app_file(g, file))
    };
    bytes.as_deref().and_then(decode)
}

/// The outfit as the game draws it: the pieces' pictures over each other.
/// They come from the server files (`tditems`), or the app for the base
/// body. Pieces whose picture is missing are left out.
fn outfit_picture(base: &Path, game: Option<&Path>, pieces: &[Piece]) -> Option<Img> {
    let mut acc: Option<((u32, u32), Vec<u8>)> = None;
    for p in pieces {
        let Some(file) = &p.file else { continue };
        let Some((size, px)) = sheet(base, game, file) else {
            continue;
        };
        match &mut acc {
            None => acc = Some((size, px)),
            Some((s, out)) if *s == size => {
                for (d, s) in out.chunks_exact_mut(4).zip(px.chunks_exact(4)) {
                    let keep = 255 - s[3] as u32;
                    for k in 0..4 {
                        d[k] = (s[k] as u32 + (d[k] as u32 * keep + 127) / 255).min(255) as u8;
                    }
                }
            }
            Some(_) => (),
        }
    }
    acc.map(|(size, px)| Img::from_premultiplied(size, &px))
}

/// One row of the list on the left.
#[derive(Clone)]
enum Who {
    /// A save profile: its name and folder.
    Save(String, PathBuf),
    /// A friend's score card.
    Card(Card),
}

#[derive(Default)]
pub struct View {
    list: Vec<Who>,
    active: String,
    pick: usize,
    read: bool,
    /// Read saves by folder.
    saves: HashMap<PathBuf, Result<Profile, String>>,
    badges: HashMap<&'static str, Option<Img>>,
    /// The picked save's outfit picture.
    outfit: Option<(PathBuf, Option<Img>)>,
    /// Place names for level ids, from the save being played.
    places: HashMap<u32, String>,
    /// A friend's card to show once the list is read.
    wanted: Option<String>,
}

impl View {
    /// Reads the saves and cards again the next time it is drawn.
    pub fn refresh(&mut self) {
        self.read = false;
    }

    /// Shows a friend's card the next time it is drawn.
    pub fn show_card(&mut self, name: &str) {
        self.wanted = Some(name.to_string());
    }

    /// Picks the card asked for by `show_card`, if it is listed.
    fn pick_wanted(&mut self) {
        let Some(name) = self.wanted.take() else {
            return;
        };
        if let Some(i) = self
            .list
            .iter()
            .position(|w| matches!(w, Who::Card(c) if c.name == name))
        {
            self.pick = i;
        }
    }

    fn load(&mut self, base: &Path, sandbox: &Path, cards: &[Card], playing: Option<&Stats>) {
        let picked = self.list.get(self.pick).map(label);
        let bundle = sandbox.file_name().unwrap_or_default().to_string_lossy();
        let profiles = Profiles::new(base, &bundle, sandbox.to_path_buf());
        self.active = profiles.active();
        self.list = profiles
            .list()
            .into_iter()
            .map(|n| {
                let at = profiles.save_folder(&n);
                Who::Save(n, at)
            })
            .chain(cards.iter().cloned().map(Who::Card))
            .collect();
        self.pick = picked
            .and_then(|p| self.list.iter().position(|w| label(w) == p))
            .or_else(|| {
                let active = self.active.clone();
                self.list
                    .iter()
                    .position(|w| matches!(w, Who::Save(n, _) if *n == active))
            })
            .unwrap_or(0);
        self.saves.clear();
        self.outfit = None;
        self.places = playing
            .map(|s| {
                s.levels
                    .iter()
                    .map(|l| (l.id, format!("{} ({})", l.place, l.mode)))
                    .collect()
            })
            .unwrap_or_default();
        self.read = true;
    }

    /// Draws the tab in `area`. `cards` are the friends' cards already read
    /// by the page, `playing` the statistics of the save being played.
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        (x, y, w, h): (i32, i32, i32, i32),
        base: &Path,
        sandbox: &Path,
        game: Option<&Path>,
        (cards, playing): (&[Card], Option<&Stats>),
    ) {
        if !self.read {
            self.load(base, sandbox, cards, playing);
        }
        self.pick_wanted();
        self.draw_list(ui, (x, y, LIST_W, h));
        let area = (x + LIST_W + 12, y, w - LIST_W - 12, h);
        ui.canvas.glass_card(area.0, area.1, area.2, area.3, CARD_R);
        match self.list.get(self.pick).cloned() {
            Some(Who::Save(name, at)) => {
                let p = self.saves.remove(&at).unwrap_or_else(|| Profile::read(&at));
                match &p {
                    Ok(p) => self.draw_save(ui, area, base, game, &at, p),
                    Err(_) => {
                        let t = format!("\"{name}\" has no player data yet.");
                        ui.canvas
                            .text(area.0 + 20, area.1 + 20, 14.0, text_col(), &t, true);
                        let t = "It is filled in the first time the game plays on it.";
                        ui.canvas
                            .text(area.0 + 20, area.1 + 44, 12.5, muted(), t, false);
                    }
                }
                self.saves.insert(at, p);
            }
            Some(Who::Card(c)) => self.draw_card(ui, area, &c),
            None => (),
        }
    }

    fn draw_list(&mut self, ui: &mut Ui, (x, y, w, h): (i32, i32, i32, i32)) {
        ui.canvas.glass_card(x, y, w, h, CARD_R);
        let saves = self
            .list
            .iter()
            .filter(|w| matches!(w, Who::Save(..)))
            .count();
        let cards = self.list.len() - saves;
        // Rows with headings: (heading or item index).
        let mut rows: Vec<Result<&str, usize>> = vec![Ok("Saves")];
        rows.extend((0..saves).map(Err));
        rows.push(Ok("Friends' cards"));
        if cards == 0 {
            rows.push(Ok(""));
        }
        rows.extend((saves..self.list.len()).map(Err));
        let off = ui.scroll_area(LIST_ID, x, y + 2, w, h - 4, rows.len() as i32 * LIST_RH + 8);
        for (i, row) in rows.iter().enumerate() {
            let ry = y + 6 - off + i as i32 * LIST_RH;
            if ry + LIST_RH <= y || ry >= y + h {
                continue;
            }
            match *row {
                Ok("") => {
                    ui.canvas
                        .text(x + 16, ry + 8, 12.0, dim(), "None yet", false);
                }
                Ok(head) => ui.section(x + 12, ry + 14, head),
                Err(k) => {
                    let sel = k == self.pick;
                    ui.highlight(x + 6, ry, w - 12, LIST_RH - 2, 7, sel);
                    let (name, sub) = match &self.list[k] {
                        Who::Save(n, _) if *n == self.active => (n.as_str(), "playing"),
                        Who::Save(n, _) => (n.as_str(), ""),
                        Who::Card(c) => (c.name.as_str(), ""),
                    };
                    let sw = if sub.is_empty() {
                        0
                    } else {
                        ui.canvas.text_width(11.0, sub, false) + 8
                    };
                    let col = if sel { accent() } else { text_col() };
                    let t = fit(&ui.canvas, 13.0, &touchHLE::lang::save_name(name), sel, w - 36 - sw);
                    ui.canvas.text(x + 18, ry + 8, 13.0, col, &t, sel);
                    if sw > 0 {
                        let sx = x + w - 14 - sw + 8;
                        ui.canvas.text(sx, ry + 10, 11.0, GOOD, sub, false);
                    }
                    if ui.clicked(x + 6, ry, w - 12, LIST_RH - 2) {
                        self.pick = k;
                    }
                }
            }
        }
        ui.end_scroll_area();
    }

    fn draw_save(
        &mut self,
        ui: &mut Ui,
        (x, y, w, h): (i32, i32, i32, i32),
        base: &Path,
        game: Option<&Path>,
        at: &Path,
        p: &Profile,
    ) {
        let s = &p.stats;
        let badge = p.badge.and_then(|b| {
            self.badges
                .entry(b)
                .or_insert_with(|| game.and_then(|g| badge_picture(g, b)))
                .as_ref()
        });
        // The outfit picture is made once per save shown.
        if self.outfit.as_ref().is_none_or(|(f, _)| f != at) {
            self.outfit = Some((at.to_path_buf(), outfit_picture(base, game, &p.outfit)));
        }
        let outfit_img = self.outfit.as_ref().and_then(|(_, i)| i.as_ref());

        let mut best: Vec<&Level> = s.levels.iter().filter(|l| l.best.is_some()).collect();
        best.sort_by_key(|l| std::cmp::Reverse(l.best.map_or(0, |b| b.score)));
        let best: Vec<(String, u64)> = best
            .iter()
            .take(BEST_SHOWN)
            .map(|l| {
                (
                    format!("{} ({})", l.place, l.mode),
                    l.best.map_or(0, |b| b.score),
                )
            })
            .collect();
        let content = 150
            + 22
            + 120
            + 28
            + 120
            + 28
            + 60
            + 22
            + 26 * best.len().max(1) as i32
            + 34
            + 22 * ((p.outfit.len() as i32 + 1) / 2 + 1)
            + 24;
        let off = ui.scroll_area(BODY_ID + self.pick as u32, x, y + 2, w, h - 4, content);
        let (x, w) = (x + 20, w - 40);
        let mut top = y + 18 - off;
        let name = if s.name.trim().is_empty() {
            "No name yet".to_string()
        } else {
            clean(&s.name, 40)
        };
        let label = if s.modified {
            ("Modified", BAD)
        } else {
            ("Legit", GOOD)
        };
        let rank = title_case(&s.rank);
        let mut tags = vec![label];
        let season = if s.modified {
            None
        } else {
            crate::season_page::tag()
        };
        tags.extend(season.iter().map(|(t, c)| (t.as_str(), *c)));
        header(
            ui,
            (x, top, w),
            badge,
            &name,
            &tags,
            &format!("Level {}, {rank}", s.level),
        );
        if !s.modified {
            crate::season_page::decorate(ui, x, top);
        }
        // The XP bar to the next level.
        let bar_w = (w - 150).min(320);
        let by = top + 76;
        match p.xp_bar {
            Some((have, need)) => {
                let t = format!(
                    "{} XP to level {}",
                    group(need.saturating_sub(have)),
                    s.level + 1
                );
                ui.canvas.text(x, by, 12.0, section_col(), &t, false);
                let part = if need == 0 {
                    1.0
                } else {
                    have as f32 / need as f32
                };
                ui.canvas.round_rect(x, by + 20, bar_w, 7, 3, control());
                let fill = (bar_w as f32 * part.clamp(0.0, 1.0)) as i32;
                if fill > 0 {
                    ui.canvas
                        .round_rect(x, by + 20, fill.max(7), 7, 3, accent());
                }
                let t = format!("{} XP in all", group(s.xp));
                ui.canvas.text(x, by + 33, 11.5, muted(), &t, false);
            }
            None => {
                ui.canvas
                    .text(x, by, 12.0, section_col(), "Top level reached", false);
            }
        }
        if let Some(img) = outfit_img {
            let size = 128;
            ui.canvas.blit(img, x + w - size + 8, top - 10, size, size);
        }
        top += 150;

        ui.section(x, top, "Play");
        top += 22;
        let play = [
            ("Spice", p.spice),
            ("Towers built", s.count("TotalTowersBuild")),
            ("Creeps killed", s.count("TotalCreepsKilled")),
            ("Money spent", s.count("MoneySpent")),
            ("Games won", s.count("GamesWon")),
        ];
        top = tiles(ui, (x, top, w), &play);
        ui.section(x, top + 6, "Games won by mode");
        top = tiles(ui, (x, top + 28, w), &p.wins());

        ui.section(x, top + 6, "Medals and stars");
        top += 28;
        let grades = [
            ("Gold", 1, GOLD),
            ("Silver", 2, SILVER),
            ("Bronze", 3, BRONZE),
        ];
        let t = format!("{} of {} medals", s.medals_earned(), s.medals.len());
        ui.canvas.text(x, top + 2, 14.0, text_col(), &t, true);
        let mut tx = x + ui.canvas.text_width(14.0, &t, true) + 12;
        for (word, grade, col) in grades {
            let n = s
                .medals
                .iter()
                .filter(|m| m.grade == grade && m.times > 0)
                .count();
            tx += ui.small_tag(tx, top + 2, &format!("{word} {n}"), col) + 6;
        }
        let beaten = s.levels.iter().filter(|l| l.beaten).count();
        let t = format!(
            "{} {}, {beaten} of {} levels beaten",
            s.stars(),
            if s.stars() == 1 { "star" } else { "stars" },
            s.levels.len()
        );
        ui.canvas.text(x, top + 28, 12.5, section_col(), &t, false);
        top += 60;

        ui.section(x, top, "Best scores");
        top += 22;
        let empty = if s.records_damaged {
            "The records file was changed by hand, so it isn't used."
        } else {
            "No scores recorded yet."
        };
        top = scores(ui, (x, top, w), &best, empty);

        ui.section(x, top + 6, "Outfit");
        top += 28;
        if p.outfit.is_empty() {
            ui.canvas
                .text(x, top, 12.5, muted(), "The save names no outfit.", false);
        } else {
            // Two columns: slot, then the piece's name.
            let cw = w / 2;
            for (i, o) in p.outfit.iter().enumerate() {
                let (ox, oy) = (x + (i as i32 % 2) * cw, top + (i as i32 / 2) * 22);
                ui.canvas.text(ox, oy, 12.5, muted(), &o.slot, false);
                let t = fit(&ui.canvas, 12.5, &o.name, false, cw - 100);
                ui.canvas.text(ox + 84, oy, 12.5, text_col(), &t, false);
            }
            if outfit_img.is_none() {
                let t = "Get the server files to see it drawn.";
                let oy = top + (p.outfit.len() as i32 + 1) / 2 * 22;
                ui.canvas.text(x, oy, 11.5, muted(), t, false);
            }
        }
        ui.end_scroll_area();
    }

    fn draw_card(&mut self, ui: &mut Ui, (x, y, w, h): (i32, i32, i32, i32), c: &Card) {
        let rows = c.levels.len().clamp(1, BEST_SHOWN) as i32;
        let off = ui.scroll_area(
            BODY_ID + self.pick as u32,
            x,
            y + 2,
            w,
            h - 4,
            110 + 82 + 34 + rows * 26 + 30,
        );
        let (x, w) = (x + 20, w - 40);
        let mut top = y + 18 - off;
        header(
            ui,
            (x, top, w),
            None,
            &c.name,
            &[("Unverified", GOLD)],
            "From a friend's score card",
        );
        let t = "A card holds only a name and totals, and anyone determined can fake one.";
        ui.canvas.text(x, top + 76, 12.0, muted(), t, false);
        top += 110;
        ui.section(x, top, "Totals");
        let totals: Vec<(&str, u64)> = TOTALS
            .iter()
            .zip(c.totals)
            .map(|((_, label), n)| (*label, n))
            .collect();
        top = tiles(ui, (x, top + 22, w), &totals);
        ui.section(x, top + 6, "Best scores");
        let mut best: Vec<(u32, u64)> = c.levels.iter().map(|(k, v)| (*k, *v)).collect();
        best.sort_by_key(|(_, v)| std::cmp::Reverse(*v));
        let best: Vec<(String, u64)> = best
            .into_iter()
            .take(BEST_SHOWN)
            .map(|(id, v)| {
                let place = self.places.get(&id).cloned();
                (place.unwrap_or_else(|| format!("Level setup {id}")), v)
            })
            .collect();
        scores(ui, (x, top + 28, w), &best, "No scores on this card.");
        ui.end_scroll_area();
    }
}

fn label(w: &Who) -> String {
    match w {
        Who::Save(n, _) => format!("s:{n}"),
        Who::Card(c) => format!("c:{}", c.name),
    }
}

/// The top of a profile: badge, name with its labels, and one line under it.
fn header(
    ui: &mut Ui,
    (x, y, w): (i32, i32, i32),
    badge: Option<&Img>,
    name: &str,
    tags: &[(&str, u32)],
    sub: &str,
) {
    let size = 60;
    match badge {
        Some(img) => ui.canvas.blit(img, x, y, size, size),
        None => {
            let (cx, cy) = (x as f32 + 30.0, y as f32 + 30.0);
            ui.canvas.circle(cx, cy, 29.0, control());
            let first: String = name.chars().take(1).collect::<String>().to_uppercase();
            let tw = ui.canvas.text_width(24.0, &first, true);
            ui.canvas
                .text(x + 30 - tw / 2, y + 15, 24.0, text_col(), &first, true);
        }
    }
    let tx = x + size + 16;
    // Room for the labels, and for the outfit picture on the right.
    let tags_w: i32 = tags
        .iter()
        .map(|(t, _)| ui.canvas.text_width(11.0, t, true) + 20)
        .sum();
    let name = fit(&ui.canvas, 20.0, name, true, w - size - 16 - 130 - tags_w);
    ui.canvas.text(tx, y + 6, 20.0, text_col(), &name, true);
    let mut gx = tx + ui.canvas.text_width(20.0, &name, true) + 10;
    for (t, col) in tags {
        gx += ui.small_tag(gx, y + 10, t, *col) + 6;
    }
    ui.canvas.text(tx, y + 36, 13.0, section_col(), sub, false);
}

/// Numbers in tiles, three to a row. Returns the y under them.
fn tiles(ui: &mut Ui, (x, y, w): (i32, i32, i32), items: &[(&str, u64)]) -> i32 {
    let per = 3;
    let tw = (w - (per - 1) * 10) / per;
    for (i, (label, n)) in items.iter().enumerate() {
        let (col, row) = (i as i32 % per, i as i32 / per);
        let (tx, ty) = (x + col * (tw + 10), y + row * 60);
        ui.canvas.round_rect_a(tx, ty, tw, 52, 8, control(), 0.35);
        let num_col = if *n > 0 { text_col() } else { dim() };
        ui.canvas
            .text(tx + 12, ty + 7, 17.0, num_col, &group(*n), true);
        ui.canvas
            .text(tx + 12, ty + 31, 11.5, muted(), label, false);
    }
    y + (items.len() as i32 + per - 1) / per * 60
}

/// A short list of (level, best score). Returns the y under it.
fn scores(ui: &mut Ui, (x, y, w): (i32, i32, i32), list: &[(String, u64)], empty: &str) -> i32 {
    if list.is_empty() {
        ui.canvas.text(x, y, 12.5, muted(), empty, false);
        return y + 26;
    }
    for (i, (place, score)) in list.iter().enumerate() {
        let ry = y + i as i32 * 26;
        if i > 0 {
            ui.canvas.fill_rect_a(x, ry - 5, w, 1, line_col(), 0.7);
        }
        let t = group(*score);
        let sw = ui.canvas.text_width(13.0, &t, true);
        let place = fit(&ui.canvas, 13.0, place, false, w - sw - 20);
        ui.canvas.text(x, ry, 13.0, text_col(), &place, false);
        ui.canvas.text(x + w - sw, ry, 13.0, text_col(), &t, true);
    }
    y + list.len() as i32 * 26
}

/// "lieutenant colonel" -> "Lieutenant colonel".
fn title_case(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => "No rank".into(),
    }
}

/// 1234567 -> "1,234,567".
pub fn group(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Shortens text to `max` pixels.
fn fit(c: &Canvas, size: f32, s: &str, bold: bool, max: i32) -> String {
    let mut t = s.to_string();
    while c.text_width(size, &t, bold) > max && t.pop().is_some() {
        if c.text_width(size, &format!("{t}..."), bold) <= max {
            return format!("{}...", t.trim_end());
        }
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use plist::Value;

    #[test]
    fn numbers_and_names() {
        assert_eq!(group(0), "0");
        assert_eq!(group(999), "999");
        assert_eq!(group(1000), "1,000");
        assert_eq!(group(1234567), "1,234,567");
        assert_eq!(title_case("lieutenant colonel"), "Lieutenant colonel");
        assert_eq!(
            picture_name("http://a/b/hero_hat_5.png").as_deref(),
            Some("hero_hat_5.png")
        );
        for bad in [
            "http://a/..",
            "http://a/x.exe",
            "http://a/",
            "http://a/b%2f.png",
            "..\\x.png",
        ] {
            assert_eq!(picture_name(bad), None, "{bad}");
        }
    }

    fn d(v: Vec<(&str, Value)>) -> plist::Dictionary {
        v.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
    }

    #[test]
    fn outfit_in_drawing_order() {
        let item = |slot: &str, id: f64, url: &str, tag: &str, extra: Vec<(&str, Value)>| {
            let group = match slot {
                "1" => "0",
                "9" => "3",
                _ => "1",
            };
            let mut x = d(vec![
                ("slot", slot.into()),
                ("id", id.to_string().into()),
                ("URL", url.into()),
                ("needsunlock", tag.into()),
                ("title", "MyHat".into()),
                ("group", group.into()),
            ]);
            for (k, v) in extra {
                x.insert(k.into(), v);
            }
            Value::Dictionary(x)
        };
        let save = |costume: f64| {
            d(vec![
                (
                    "dress",
                    Value::Dictionary(d(vec![
                        ("s10", Value::Real(5.0)),
                        ("s1", Value::Real(0.0)),
                        ("s3", Value::Real(costume)),
                        ("s9", Value::Real(1.0)),
                        ("s7", Value::Real(9.0)),
                    ])),
                ),
                (
                    "tower_dress",
                    Value::Array(vec![
                        item("10", 5.0, "http://x/hero_hat_5.png", "D5S10", vec![]),
                        item("1", 0.0, "http://x/hero_body_0.png", "", vec![]),
                        item("9", 1.0, "http://x/belt.png", "D1S9", vec![]),
                        item(
                            "3",
                            0.0,
                            "http://x/c.png",
                            "",
                            vec![("stopDrawing", "YES".into())],
                        ),
                    ]),
                ),
                (
                    "shopList",
                    Value::Array(vec![Value::Dictionary(d(vec![
                        ("unlockstring", "D5S10".into()),
                        ("itemname", "Top hat\n".into()),
                    ]))]),
                ),
            ])
        };
        let names = |o: &[Piece]| -> Vec<(String, String)> {
            o.iter().map(|p| (p.slot.clone(), p.name.clone())).collect()
        };
        // No costume (-1) and no left hand item 9: body, belt, hat.
        let o = outfit(&save(-1.0));
        let s = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            names(&o),
            [
                s("Body", "Standard"),
                s("Belt", "MyHat"),
                s("Hat", "Top hat")
            ]
        );
        assert_eq!(o[2].file.as_deref(), Some("hero_hat_5.png"));
        // A costume hides the body and hat, but not the belt.
        let o = outfit(&save(0.0));
        assert_eq!(names(&o), [s("Costume", "Standard"), s("Belt", "MyHat")]);
        assert!(outfit(&d(vec![])).is_empty());
    }

    #[test]
    fn reads_a_save_profile() {
        let s = Value::Dictionary(d(vec![
            ("won_games_coop", Value::Real(18.0)),
            ("won_games_sd", Value::Real(2.0)),
            ("GamesWon", Value::Real(20.0)),
        ]));
        let dir = crate::stats::tests::sandbox("profile", s);
        let p = Profile::read(&dir).unwrap();
        let wins = p.wins();
        assert_eq!(wins[1], ("Sudden death", 2));
        assert_eq!(wins[2], ("Co-op", 18));
        // 50 XP: level 3 (starts at 38, level 4 at 90).
        assert_eq!(p.stats.level, 3);
        assert_eq!(p.xp_bar, Some((12, 52)));
        assert_eq!(p.badge, Some("cdt"));
        assert!(!p.stats.modified);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(Profile::read(&dir).is_err());
    }

    #[test]
    fn lists_every_save_and_card() {
        let base = std::env::temp_dir().join(format!("profile-list-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let sandbox = base.join("touchHLE_sandbox").join("game");
        std::fs::create_dir_all(&sandbox).unwrap();
        let p = Profiles::new(&base, "game", sandbox.clone());
        p.create("Second", false).unwrap();
        let card = Card {
            name: "Pat".into(),
            ..Default::default()
        };
        let mut v = View::default();
        v.load(&base, &sandbox, &[card], None);
        let got: Vec<String> = v.list.iter().map(label).collect();
        assert_eq!(got, ["s:Main", "s:Second", "c:Pat"]);
        // The save being played is picked first, and read from the sandbox.
        assert_eq!(v.pick, 0);
        assert!(matches!(&v.list[0], Who::Save(_, at) if *at == sandbox));
        assert!(matches!(&v.list[1], Who::Save(_, at) if at.ends_with("Second")));
        v.show_card("Pat");
        v.pick_wanted();
        assert_eq!(v.pick, 2);
        // The pick stays on a refresh; a card that is gone goes back to the
        // save being played.
        v.pick = 1;
        v.load(&base, &sandbox, &[], None);
        assert_eq!(v.pick, 1);
        v.pick = 2;
        v.load(&base, &sandbox, &[], None);
        assert_eq!(v.pick, 0);
        std::fs::remove_dir_all(&base).unwrap();
    }
}
