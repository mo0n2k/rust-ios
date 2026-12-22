/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Custom levels: the `.spicelevel` file, its checks, and how one becomes the
//! data the game reads. Used by the launcher's level editor and by
//! [crate::custom_play], which plays one.
//!
//! A level file is a small JSON object. It names one of the game's own maps
//! by number and never holds any of the game's art or map data. Files come
//! from other people, so [import_level] is strict: unknown keys, wrong types
//! and numbers out of range are all refused.
//!
//! ```json
//! {"format": "spicelevel", "version": 1, "name": "My level", "map": 304,
//!  "money": 200, "wave_delay": 30000, "enemy_health": 0,
//!  "hexes": [[3, 4, "blocked"]],
//!  "entrances": [[2, 3]],
//!  "bases": [{"x": 4, "y": 11, "hp": 100, "look": 3}],
//!  "waves": [{"type": "chain", "delay": 1000, "enemies": [[1, 5, 0]]}]}
//! ```
//!
//! `enemies` lists groups in the order they come: enemy number, how many,
//! and entrance (-1 takes the entrances in turn). Enemy 0 is a gap.

use crate::p2p::room::Grid;
use serde_json::{json, Map as Object, Value};

pub const EXTENSION: &str = "spicelevel";
/// The path of the level to play, for the game. Unset: the stock game.
pub const ENV: &str = "TOUCHHLE_CUSTOM_LEVEL";
pub const VERSION: i64 = 1;
/// Largest level file read. A full level is well under this.
pub const MAX_BYTES: usize = 256 * 1024;
pub const MAX_NAME: usize = 40;
/// The game's own limits (`tower_max_waves`, `tower_max_wave_length`).
pub const MAX_WAVES: usize = 50;
pub const MAX_WAVE_LENGTH: usize = 100;
pub const MAX_ENTRANCES: usize = 8;
pub const MAX_BASES: usize = 8;
pub const MAX_HEXES: usize = 300;
pub const MAX_MONEY: i64 = 99_999;
pub const MAX_BASE_HP: i64 = 9_999;
/// Milliseconds between waves, and between the enemies of one.
pub const WAVE_DELAY: (i64, i64) = (1_000, 600_000);
pub const ENEMY_DELAY: (i64, i64) = (200, 10_000);
/// Percent on top of the enemies' normal health.
pub const ENEMY_HEALTH: (i64, i64) = (-90, 900);
/// Looks of a base (`bases/base<n>.xml` in the app).
pub const BASE_LOOKS: i64 = 20;
/// The entrance of a group that takes them in turn.
pub const ANY_ENTRANCE: i64 = -1;
/// The wave types the game's levels use.
pub const WAVE_TYPES: [(&str, &str); 5] = [
    ("chain", "Normal"),
    ("fast", "Fast"),
    ("slow", "Slow"),
    ("boss", "Boss"),
    ("", "No type"),
];

/// Whether the game has an enemy with this number.
pub fn is_enemy(id: i64) -> bool {
    (1..=30).contains(&id) && id != 21
}

/// What a level makes of a hex of the map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hex {
    /// An obstacle: no enemies, no towers.
    Blocked,
    /// Enemies walk here and towers can stand here.
    Open,
    /// Enemies walk here but no towers.
    NoTowers,
}

impl Hex {
    const ALL: [(Hex, &'static str); 3] = [
        (Hex::Blocked, "blocked"),
        (Hex::Open, "open"),
        (Hex::NoTowers, "no_towers"),
    ];

    /// (enemies can walk on it, towers can stand on it)
    pub fn flags(self) -> (bool, bool) {
        match self {
            Hex::Blocked => (false, false),
            Hex::Open => (true, true),
            Hex::NoTowers => (true, false),
        }
    }
}

pub type Pos = (i64, i64);

#[derive(Clone, Debug, PartialEq)]
pub struct Base {
    pub at: Pos,
    pub hp: i64,
    pub look: i64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Group {
    /// Enemy number, 0 for a gap.
    pub enemy: i64,
    pub count: i64,
    /// Index into the entrances, or [ANY_ENTRANCE].
    pub entrance: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Wave {
    /// One of [WAVE_TYPES].
    pub kind: String,
    /// Milliseconds between two enemies.
    pub delay: i64,
    pub groups: Vec<Group>,
}

impl Wave {
    /// Places taken in the wave, gaps included.
    pub fn len(&self) -> usize {
        self.groups.iter().map(|g| g.count.max(0) as usize).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.groups.iter().all(|g| g.enemy == 0 || g.count <= 0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    pub name: String,
    /// Number of the game's own map it is played on.
    pub map: i64,
    pub money: i64,
    pub wave_delay: i64,
    pub enemy_health: i64,
    pub hexes: Vec<(Pos, Hex)>,
    pub entrances: Vec<Pos>,
    pub bases: Vec<Base>,
    pub waves: Vec<Wave>,
}

/// A level as a `.spicelevel` file.
pub fn export_level(level: &Level) -> Vec<u8> {
    let hex_name = |h: Hex| Hex::ALL.iter().find(|a| a.0 == h).unwrap().1;
    let v = json!({
        "format": EXTENSION,
        "version": VERSION,
        "name": level.name,
        "map": level.map,
        "money": level.money,
        "wave_delay": level.wave_delay,
        "enemy_health": level.enemy_health,
        "hexes": level.hexes.iter()
            .map(|&((x, y), h)| json!([x, y, hex_name(h)])).collect::<Vec<_>>(),
        "entrances": level.entrances.iter().map(|&(x, y)| json!([x, y])).collect::<Vec<_>>(),
        "bases": level.bases.iter()
            .map(|b| json!({"x": b.at.0, "y": b.at.1, "hp": b.hp, "look": b.look}))
            .collect::<Vec<_>>(),
        "waves": level.waves.iter().map(|w| json!({
            "type": w.kind,
            "delay": w.delay,
            "enemies": w.groups.iter()
                .map(|g| json!([g.enemy, g.count, g.entrance])).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    });
    v.to_string().into_bytes()
}

/// Reads a `.spicelevel` file from anyone. An unfinished level (no waves yet)
/// is fine here: [problems] says whether it can be played.
pub fn import_level(bytes: &[u8]) -> Result<Level, String> {
    if bytes.len() > MAX_BYTES {
        return Err("This level file is too big.".into());
    }
    let v: Value = serde_json::from_slice(bytes).map_err(|_| "This is not a level file.")?;
    if v["format"] != EXTENSION {
        return Err("This is not a level file.".into());
    }
    match v["version"].as_i64() {
        Some(VERSION) => (),
        Some(n) if n > VERSION => {
            return Err(
                "This level was made with a newer launcher. Update yours to open it.".into(),
            )
        }
        _ => return Err("This level file has an unknown version.".into()),
    }
    let o = keys(
        &v,
        &[
            "format",
            "version",
            "name",
            "map",
            "money",
            "wave_delay",
            "enemy_health",
            "hexes",
            "entrances",
            "bases",
            "waves",
        ],
    )?;
    let name = o["name"].as_str().ok_or_else(damaged)?;
    if name != clean_name(name) || name.is_empty() {
        return Err("The level's name can't be used.".into());
    }
    let coord = |v: &Value| int(v, (0, 199));
    let mut hexes: Vec<(Pos, Hex)> = Vec::new();
    for h in list(&o["hexes"], MAX_HEXES)? {
        let h = tuple(h, 3)?;
        let at = (coord(&h[0])?, coord(&h[1])?);
        let kind = h[2].as_str().ok_or_else(damaged)?;
        let kind = Hex::ALL.iter().find(|a| a.1 == kind).ok_or_else(damaged)?.0;
        if hexes.iter().any(|e| e.0 == at) {
            return Err(damaged());
        }
        hexes.push((at, kind));
    }
    let mut entrances = Vec::new();
    for e in list(&o["entrances"], MAX_ENTRANCES)? {
        let e = tuple(e, 2)?;
        entrances.push((coord(&e[0])?, coord(&e[1])?));
    }
    let mut bases = Vec::new();
    for b in list(&o["bases"], MAX_BASES)? {
        let b = keys(b, &["x", "y", "hp", "look"])?;
        bases.push(Base {
            at: (coord(&b["x"])?, coord(&b["y"])?),
            hp: int(&b["hp"], (1, MAX_BASE_HP))?,
            look: int(&b["look"], (0, BASE_LOOKS - 1))?,
        });
    }
    let mut waves = Vec::new();
    for w in list(&o["waves"], MAX_WAVES)? {
        let w = keys(w, &["type", "delay", "enemies"])?;
        let kind = w["type"].as_str().ok_or_else(damaged)?;
        if !WAVE_TYPES.iter().any(|t| t.0 == kind) {
            return Err(damaged());
        }
        let mut groups = Vec::new();
        for g in list(&w["enemies"], MAX_WAVE_LENGTH)? {
            let g = tuple(g, 3)?;
            let enemy = int(&g[0], (0, 30))?;
            if enemy != 0 && !is_enemy(enemy) {
                return Err(damaged());
            }
            groups.push(Group {
                enemy,
                count: int(&g[1], (1, MAX_WAVE_LENGTH as i64))?,
                entrance: int(&g[2], (ANY_ENTRANCE, entrances.len() as i64 - 1))?,
            });
        }
        let wave = Wave {
            kind: kind.into(),
            delay: int(&w["delay"], ENEMY_DELAY)?,
            groups,
        };
        if wave.len() > MAX_WAVE_LENGTH {
            return Err(format!("A wave has more than {MAX_WAVE_LENGTH} enemies."));
        }
        waves.push(wave);
    }
    Ok(Level {
        name: name.into(),
        map: int(&o["map"], (1, 99_999))?,
        money: int(&o["money"], (0, MAX_MONEY))?,
        wave_delay: int(&o["wave_delay"], WAVE_DELAY)?,
        enemy_health: int(&o["enemy_health"], ENEMY_HEALTH)?,
        hexes,
        entrances,
        bases,
        waves,
    })
}

fn damaged() -> String {
    "This level file is damaged.".into()
}

/// `v` as an object with exactly these keys.
fn keys<'a>(v: &'a Value, names: &[&str]) -> Result<&'a Object<String, Value>, String> {
    v.as_object()
        .filter(|o| o.len() == names.len() && names.iter().all(|n| o.contains_key(*n)))
        .ok_or_else(damaged)
}

fn list(v: &Value, most: usize) -> Result<&Vec<Value>, String> {
    v.as_array().filter(|a| a.len() <= most).ok_or_else(damaged)
}

fn tuple(v: &Value, n: usize) -> Result<&Vec<Value>, String> {
    v.as_array().filter(|a| a.len() == n).ok_or_else(damaged)
}

fn int(v: &Value, (lo, hi): (i64, i64)) -> Result<i64, String> {
    v.as_i64()
        .filter(|n| (lo..=hi).contains(n))
        .ok_or_else(damaged)
}

/// A level name without control, invisible or direction-changing characters,
/// not too long and without spaces around it.
pub fn clean_name(s: &str) -> String {
    let ok = |c: &char| {
        !c.is_control()
            && !matches!(*c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff0}'..='\u{ffff}')
    };
    let s: String = s.chars().filter(ok).collect();
    let s: String = s.trim().chars().take(MAX_NAME).collect();
    s.trim_end().into()
}

/// One of the game's maps, as far as the editor and the checks need it.
pub struct Map {
    pub w: i64,
    pub h: i64,
    /// The picture's size.
    pub pixels: (i64, i64),
    offset: Pos,
    hex_base: i64,
    hex_side: i64,
    pub hex_h: i64,
    /// (enemies can walk on it, towers can stand on it), row by row.
    cells: Vec<(bool, bool)>,
    xml: String,
}

impl Map {
    pub fn parse(xml: &[u8]) -> Option<Map> {
        let xml = String::from_utf8_lossy(xml).into_owned();
        let n = |name: &str| tag(&xml, name)?.parse::<i64>().ok();
        let grid = &xml[xml.find("<hex_grid>")?..];
        let cells: Option<Vec<_>> = grid
            .split("<c>")
            .skip(1)
            .map(|c| Some((tag(c, "w")? != "0", tag(c, "b")? != "0")))
            .collect();
        let map = Map {
            w: n("hex_width")?,
            h: n("hex_height")?,
            pixels: (n("width_pixels")?, n("height_pixels")?),
            offset: (n("hex_offset_x")?, n("hex_offset_y")?),
            hex_base: n("hex_base")?,
            hex_side: n("hex_side")?,
            hex_h: n("hex_h")?,
            cells: cells?,
            xml: xml.clone(),
        };
        let sizes = [
            map.w,
            map.h,
            map.pixels.0,
            map.pixels.1,
            map.hex_h,
            map.hex_base,
        ];
        (sizes.iter().all(|n| (1..=8192).contains(n)) && map.cells.len() as i64 == map.w * map.h)
            .then_some(map)
    }

    /// The map's xml, for its picture.
    pub fn xml(&self) -> &str {
        &self.xml
    }

    pub fn contains(&self, (x, y): Pos) -> bool {
        x >= 0 && y >= 0 && x < self.w && y < self.h
    }

    /// The middle of a hex in the picture, as in CHexMap::UpdateCellPositions.
    pub fn center(&self, (x, y): Pos) -> Pos {
        (
            self.offset.0 + self.hex_side + (self.hex_base + self.hex_side) * x + self.hex_base / 2,
            self.offset.1 + self.hex_h * y + (x & 1) * (self.hex_h / 2) + self.hex_h / 2,
        )
    }

    /// The hex at a point of the picture: the one with the nearest middle.
    pub fn hex_at(&self, (px, py): Pos) -> Option<Pos> {
        let col = (px - self.center((0, 0)).0) / (self.hex_base + self.hex_side);
        let row = (py - self.center((0, 0)).1) / self.hex_h;
        (col - 1..=col + 1)
            .flat_map(|x| (row - 2..=row + 1).map(move |y| (x, y)))
            .filter(|&p| self.contains(p))
            .map(|p| {
                let c = self.center(p);
                ((c.0 - px).pow(2) + (c.1 - py).pow(2), p)
            })
            .min()
            .filter(|&(d, _)| d <= self.hex_h * self.hex_h / 2)
            .map(|(_, p)| p)
    }

    /// The corners of a hex around its middle.
    pub fn corners(&self) -> [(f32, f32); 6] {
        let (a, b) = (self.hex_base as f32 / 2.0, self.hex_side as f32);
        let h = self.hex_h as f32 / 2.0;
        [
            (a, -h),
            (a + b, 0.0),
            (a, h),
            (-a, h),
            (-a - b, 0.0),
            (-a, -h),
        ]
    }

    /// (enemies can walk on it, towers can stand on it) in the stock map.
    pub fn stock(&self, at: Pos) -> (bool, bool) {
        if self.contains(at) {
            self.cells[(at.1 * self.w + at.0) as usize]
        } else {
            (false, false)
        }
    }

    /// The same with the level's changes.
    pub fn cell(&self, level: &Level, at: Pos) -> (bool, bool) {
        match level.hexes.iter().find(|h| h.0 == at) {
            Some((_, h)) if self.contains(at) => h.flags(),
            _ => self.stock(at),
        }
    }

    /// The map's xml with the level's hexes. New obstacles get a palm tree
    /// from the app itself, so players see them.
    pub fn patched(&self, level: &Level) -> String {
        /// The app's picture of one palm, and half its size.
        const PALM: (&str, i64, i64) = ("jungle/900/level35_one_palm", 60, 59);
        let grid_at = self.xml.find("<hex_grid>").unwrap_or(0);
        let (head, grid) = self.xml.split_at(grid_at);
        let mut cells = grid.split("<c>");
        let mut out_grid = cells.next().unwrap_or("").to_string();
        for (i, cell) in cells.enumerate() {
            let at = (i as i64 % self.w, i as i64 / self.w);
            out_grid.push_str("<c>");
            if level.hexes.iter().any(|h| h.0 == at) {
                let (walk, build) = self.cell(level, at);
                let cell = with_tag(cell, "w", walk as i64);
                out_grid.push_str(&with_tag(&cell, "b", build as i64));
            } else {
                out_grid.push_str(cell);
            }
        }
        let palms: Vec<Pos> = level
            .hexes
            .iter()
            .filter(|&&(at, h)| h == Hex::Blocked && self.stock(at) != (false, false))
            .map(|h| self.center(h.0))
            .collect();
        let mut head = head.to_string();
        let ends = (head.find("</tile_res>"), head.find("</objects>"));
        if let (false, (Some(res_at), Some(obj_at))) = (palms.is_empty(), ends) {
            let most = |part: &str, name: &str| {
                part.split(&format!("<{name}>"))
                    .skip(1)
                    .filter_map(|s| s.split('<').next()?.trim().parse::<i64>().ok())
                    .max()
                    .unwrap_or(0)
            };
            let res = most(&head[..res_at], "id") + 1;
            let first = most(&head, "obj_id") + 1;
            let objects: String = palms
                .iter()
                .enumerate()
                .map(|(i, (x, y))| {
                    format!(
                        "<obj>\n<obj_id>{}</obj_id>\n<atlas_id>{res}</atlas_id>\n\
                         <tile_id>1</tile_id>\n<x>{}</x>\n<y>{}</y>\n</obj>\n",
                        first + i as i64,
                        x - PALM.1,
                        y - PALM.2
                    )
                })
                .collect();
            let res = format!(
                "<res>\n<id>{res}</id>\n<filename>{}</filename>\n</res>\n",
                PALM.0
            );
            // The later one first, so the other position stays right.
            let mut inserts = [(res_at, res), (obj_at, objects)];
            inserts.sort_by_key(|i| std::cmp::Reverse(i.0));
            for (at, text) in inserts {
                head.insert_str(at, &text);
            }
        }
        head + &out_grid
    }
}

/// The text of the first `<name>` in `s`.
fn tag<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let start = s.find(&format!("<{name}>"))? + name.len() + 2;
    Some(s[start..].split('<').next()?.trim())
}

fn with_tag(s: &str, name: &str, value: i64) -> String {
    let open = format!("<{name}>");
    let Some(start) = s.find(&open).map(|i| i + open.len()) else {
        return s.into();
    };
    let end = s[start..].find('<').map_or(s.len(), |i| start + i);
    format!("{}{value}{}", &s[..start], &s[end..])
}

/// What stops the level from being played on `map`, in words for the player.
/// Empty: it can be played.
pub fn problems(level: &Level, map: &Map) -> Vec<String> {
    let mut out = Vec::new();
    let bases: Vec<Pos> = level.bases.iter().map(|b| b.at).collect();
    let spots: Vec<Pos> = level.entrances.iter().chain(&bases).copied().collect();
    let hexes = level.hexes.iter().map(|h| h.0);
    if !spots.iter().copied().chain(hexes).all(|p| map.contains(p)) {
        return vec!["Something is outside the map.".into()];
    }
    if level.entrances.is_empty() {
        out.push("Add an entrance for the enemies.".into());
    }
    if bases.is_empty() {
        out.push("Add a base to defend.".into());
    }
    if (1..spots.len()).any(|i| spots[..i].contains(&spots[i])) {
        out.push("Two entrances or bases are on the same hex.".into());
    }
    if let Some(grid) = Grid::parse(&map.patched(level)) {
        if bases.iter().any(|&b| !grid.shown(b)) {
            out.push("A base is too close to the edge of the map.".into());
        }
        // From the bases: a base may stand on a hex nobody can walk on.
        let near: Vec<_> = bases.iter().map(|&b| grid.distances(b, &[])).collect();
        for (i, e) in level.entrances.iter().enumerate() {
            if !map.cell(level, *e).0 {
                out.push(format!("Entrance {} is on a blocked hex.", i + 1));
            } else if !bases.is_empty() && !near.iter().any(|d| d.contains_key(e)) {
                out.push(format!(
                    "Enemies from entrance {} can't reach a base.",
                    i + 1
                ));
            }
        }
    } else {
        out.push("This map can't be read.".into());
    }
    if level.waves.is_empty() {
        out.push("Add a wave.".into());
    }
    if level.waves.len() > MAX_WAVES {
        out.push(format!("There can be at most {MAX_WAVES} waves."));
    }
    for (i, w) in level.waves.iter().enumerate() {
        if w.is_empty() {
            out.push(format!("Wave {} has no enemies.", i + 1));
        } else if w.len() > MAX_WAVE_LENGTH {
            out.push(format!(
                "Wave {} is too long: {} of at most {MAX_WAVE_LENGTH}.",
                i + 1,
                w.len()
            ));
        }
        let n = level.entrances.len() as i64;
        if n > 0 && w.groups.iter().any(|g| g.entrance >= n) {
            out.push(format!("Wave {} uses an entrance that is gone.", i + 1));
        }
    }
    out
}

/// The level's part of the game's `roomData`, written as its own levels are.
pub fn room_data(level: &Level) -> Value {
    let waves: Vec<Value> = level
        .waves
        .iter()
        .map(|w| {
            let (mut creeps, mut sources) = (Vec::new(), Vec::new());
            let mut turn = 0;
            for g in &w.groups {
                for _ in 0..g.count {
                    creeps.push(match g.enemy {
                        0 => "-".to_string(),
                        n => n.to_string(),
                    });
                    sources.push(match g.entrance {
                        _ if g.enemy == 0 => "0".to_string(),
                        ANY_ENTRANCE => {
                            turn += 1;
                            ((turn - 1) % level.entrances.len().max(1)).to_string()
                        }
                        n => n.to_string(),
                    });
                }
            }
            json!({"delay": w.delay, "type": w.kind,
                "creeps": creeps.join(","), "sources": sources.join(",")})
        })
        .collect();
    json!({
        "wavedelay": level.wave_delay.to_string(),
        "sources": level.entrances.iter().map(|(x, y)| json!({"x": x.to_string(),
            "y": y.to_string(), "neutrality": "0", "target": "0", "type": "0"}))
            .collect::<Vec<_>>(),
        "bases": level.bases.iter().map(|b| json!({"x": b.at.0.to_string(),
            "y": b.at.1.to_string(), "player": "1", "type": b.look.to_string(),
            "hp": b.hp.to_string(), "hpmax": b.hp.to_string()}))
            .collect::<Vec<_>>(),
        "waves": waves,
    })
}

/// The level's `settings`, as the game's levels write them. Without the
/// stock level's leaderboards.
pub fn settings(level: &Level) -> String {
    json!({"dumbcreeps": 0, "build_around_base": 1,
        "creep_hp": level.enemy_health.to_string()})
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A map of 6 by 5 hexes, all open but for a wall in column 3.
    fn map() -> Map {
        let cells: String = (0..30)
            .map(|i| {
                let v = (i % 6 != 3) as i32;
                format!("<c>\n<w>{v}</w>\n<b>{v}</b>\n<p>0</p>\n</c>\n")
            })
            .collect();
        let xml = format!(
            "<xml><hex_offset_x>0</hex_offset_x><hex_offset_y>0</hex_offset_y>\
             <hex_width>6</hex_width><hex_height>5</hex_height><hex_base>44</hex_base>\
             <hex_side>22</hex_side><hex_h>62</hex_h><width_pixels>500</width_pixels>\
             <height_pixels>400</height_pixels><tile_res>\n<res>\n<id>7</id>\n</res>\n</tile_res>\
             <objects>\n<obj><obj_id>4</obj_id></obj>\n</objects><hex_grid>{cells}</hex_grid></xml>"
        );
        Map::parse(xml.as_bytes()).unwrap()
    }

    fn level() -> Level {
        Level {
            name: "Tést level".into(),
            map: 304,
            money: 250,
            wave_delay: 30_000,
            enemy_health: -20,
            hexes: vec![
                ((3, 2), Hex::Open),
                ((1, 1), Hex::Blocked),
                ((2, 2), Hex::NoTowers),
            ],
            entrances: vec![(0, 0), (0, 4)],
            bases: vec![Base {
                at: (5, 2),
                hp: 100,
                look: 3,
            }],
            waves: vec![Wave {
                kind: "chain".into(),
                delay: 1000,
                groups: vec![
                    Group {
                        enemy: 1,
                        count: 3,
                        entrance: ANY_ENTRANCE,
                    },
                    Group {
                        enemy: 0,
                        count: 1,
                        entrance: ANY_ENTRANCE,
                    },
                    Group {
                        enemy: 5,
                        count: 1,
                        entrance: 1,
                    },
                ],
            }],
        }
    }

    #[test]
    fn files_round_trip() {
        assert_eq!(import_level(&export_level(&level())).unwrap(), level());
    }

    #[test]
    fn bad_files_are_refused() {
        let good: Value = serde_json::from_slice(&export_level(&level())).unwrap();
        let refused = |path: &str, v: Value| {
            let mut bad = good.clone();
            match path.strip_prefix('+') {
                Some(new) => bad[new] = v,
                None => *bad.pointer_mut(path).unwrap() = v,
            }
            assert!(import_level(bad.to_string().as_bytes()).is_err(), "{path}");
        };
        refused("/version", json!(2));
        refused("/format", json!("zip"));
        refused("/map", json!("../304"));
        refused("/map", json!(-1));
        refused("/money", json!(1.5));
        refused("/money", json!(1_000_000_000));
        refused("/name", json!("a\u{202e}b"));
        refused("/name", json!("x".repeat(MAX_NAME + 1)));
        refused("/name", json!(" "));
        refused("/hexes/0/2", json!("lava"));
        refused("/hexes/1", json!([3, 2, "open"]));
        refused("/entrances/0", json!([0, 0, 0]));
        refused("/bases/0/hp", json!(0));
        refused("/bases/0/look", json!(20));
        refused("/waves/0/type", json!("evil"));
        refused("/waves/0/delay", json!(0));
        refused("/waves/0/enemies/0/0", json!(21));
        refused("/waves/0/enemies/0/1", json!(99));
        refused("/waves/0/enemies/0/2", json!(2));
        refused(
            "/waves",
            json!(vec![good["waves"][0].clone(); MAX_WAVES + 1]),
        );
        refused("+image", json!("x.png"));
        assert!(import_level(b"").is_err() && import_level(b"[]").is_err());
        assert!(import_level(&vec![b' '; MAX_BYTES + 1]).is_err());
        assert!(import_level("[".repeat(100_000).as_bytes()).is_err());
    }

    #[test]
    fn unplayable_levels_say_why() {
        let map = map();
        assert_eq!(problems(&level(), &map), Vec::<String>::new());
        let with = |f: &dyn Fn(&mut Level)| {
            let mut l = level();
            f(&mut l);
            problems(&l, &map).join(" ")
        };
        // Without the gap in the wall nobody gets through.
        assert!(with(&|l| l.hexes.clear()).contains("entrance 2 can't reach"));
        assert!(with(&|l| l.hexes.push(((0, 0), Hex::Blocked))).contains("on a blocked hex"));
        assert!(with(&|l| l.entrances.push((40, 0))).contains("outside the map"));
        assert!(with(&|l| l.entrances[0] = (5, 2)).contains("same hex"));
        assert!(with(&|l| l.entrances.clear()).contains("Add an entrance"));
        assert!(with(&|l| l.bases.clear()).contains("Add a base"));
        assert!(with(&|l| l.waves.clear()).contains("Add a wave"));
        assert!(with(&|l| l.waves[0].groups.retain(|g| g.enemy == 0)).contains("no enemies"));
        assert!(with(&|l| l.waves[0].groups[0].count = 100).contains("too long"));
    }

    #[test]
    fn the_game_gets_its_own_format() {
        let room = room_data(&level());
        assert_eq!(room["waves"][0]["creeps"], "1,1,1,-,5");
        assert_eq!(room["waves"][0]["sources"], "0,1,0,0,1");
        assert_eq!(room["sources"][1]["y"], "4");
        assert_eq!(room["bases"][0]["hpmax"], "100");
        assert_eq!(room["wavedelay"], "30000");
    }

    #[test]
    fn hexes_change_in_the_map() {
        let map = map();
        let level = level();
        let new = Map::parse(map.patched(&level).as_bytes()).unwrap();
        for i in 0..30 {
            let at = (i % 6, i / 6);
            assert_eq!(new.stock(at), map.cell(&level, at), "{at:?}");
        }
        // One new obstacle: one palm with ids of its own.
        assert_eq!(new.xml().matches("level35_one_palm").count(), 1);
        assert!(new
            .xml()
            .contains("<obj_id>5</obj_id>\n<atlas_id>8</atlas_id>"));
        let plain = Level {
            hexes: vec![],
            ..level
        };
        assert_eq!(map.patched(&plain), map.xml());
    }

    #[test]
    fn points_find_their_hex() {
        let map = map();
        for i in 0..30 {
            let at = (i % 6, i / 6);
            let (x, y) = map.center(at);
            assert_eq!(map.hex_at((x + 12, y - 12)), Some(at));
        }
        assert_eq!(map.hex_at((-500, 0)), None);
    }
}
