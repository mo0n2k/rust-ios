/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! What the level editor needs from disk: the player's custom levels (one
//! `.spicelevel` file each, in `custom_levels/`), and the maps, pictures and
//! enemy list of the player's own copy of the game, which are only read.

use crate::editor::{dicts, num, text};
use crate::first_save;
use crate::ui::Img;
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use touchHLE::custom_levels::{self as cl, Base, Group, Level, Map, Pos, Wave};

/// The folder with the levels, next to the launcher's other data.
pub const DIR: &str = "custom_levels";
/// Largest file read from the game or a level download.
const MAX_FILE: u64 = 64 * 1024 * 1024;

// ---------- the player's levels ----------

/// Every level in the folder, by name. Files that can't be read are left out.
pub fn list(base: &Path) -> Vec<(PathBuf, Level)> {
    let Ok(dir) = fs::read_dir(base.join(DIR)) else {
        return Vec::new();
    };
    let mut all: Vec<_> = dir
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(cl::EXTENSION))
        })
        .filter_map(|p| Some((p.clone(), read(&p).ok()?)))
        .collect();
    all.sort_by_key(|(p, l)| (l.name.to_lowercase(), p.clone()));
    all
}

/// Reads and checks a level file.
pub fn read(path: &Path) -> Result<Level, String> {
    let file = fs::File::open(path).map_err(|_| "The level file can't be opened.")?;
    let mut bytes = Vec::new();
    file.take(cl::MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "The level file can't be read.")?;
    cl::import_level(&bytes)
}

/// Writes a level over `path`, by way of a second file so a full disk can't
/// leave half a level.
pub fn write(path: &Path, level: &Level) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("Could not save the level: {e}");
    let part = path.with_extension("part");
    fs::write(&part, cl::export_level(level)).map_err(failed)?;
    fs::rename(&part, path).map_err(failed)
}

/// Adds a level to the folder as a new file and returns its path.
pub fn add(base: &Path, level: &Level) -> Result<PathBuf, String> {
    let dir = base.join(DIR);
    fs::create_dir_all(&dir).map_err(|e| format!("Could not make the levels folder: {e}"))?;
    let stem = file_stem(&level.name);
    let path = (1..)
        .map(|n| match n {
            1 => dir.join(format!("{stem}.{}", cl::EXTENSION)),
            n => dir.join(format!("{stem}-{n}.{}", cl::EXTENSION)),
        })
        .find(|p| !p.exists())
        .unwrap();
    write(&path, level)?;
    Ok(path)
}

/// A file name for a level that is fine on every system.
fn file_stem(name: &str) -> String {
    let mut out = String::from("level");
    for word in name.split(|c: char| !c.is_ascii_alphanumeric()) {
        if !word.is_empty() {
            out.push('-');
            out.push_str(&word.to_ascii_lowercase());
        }
    }
    out
}

/// `name` with a number after it that none of `taken` has.
pub fn free_name(name: &str, taken: &[(PathBuf, Level)]) -> String {
    (1..)
        .map(|n| match n {
            1 => name.to_string(),
            n => {
                let end = format!(" {n}");
                let keep = cl::MAX_NAME - end.len();
                name.chars().take(keep).collect::<String>() + &end
            }
        })
        .find(|n| !taken.iter().any(|(_, l)| l.name == *n))
        .unwrap()
}

// ---------- the player's game ----------

pub struct Enemy {
    pub id: i64,
    pub name: String,
    pub flies: bool,
    pub hp: f64,
    picture: String,
}

/// A map with a level of the game's own on it.
pub struct Place {
    pub map: i64,
    pub name: String,
    pub entrances: Vec<Pos>,
    pub bases: Vec<Base>,
}

/// The player's copy of the game.
pub struct GameFiles {
    app: App,
    /// Level downloads: the server files, and what the game already unpacked.
    downloads: PathBuf,
    unpacked: PathBuf,
    pub places: Vec<Place>,
    pub enemies: Vec<Enemy>,
    pub money: i64,
}

enum App {
    Folder(PathBuf),
    /// The .ipa, and the folder in it that is the app.
    Ipa(Box<zip::ZipArchive<fs::File>>, String),
}

impl GameFiles {
    pub fn open(base: &Path, sandbox: &Path, game: &Path) -> Result<GameFiles, String> {
        let user = first_save::new_player(game)?;
        let app = if game.is_dir() {
            App::Folder(game.into())
        } else {
            let bad = || "The game file can't be read.".to_string();
            let zip = fs::File::open(game).map_err(|_| bad())?;
            let zip = zip::ZipArchive::new(zip).map_err(|_| bad())?;
            let root = zip
                .file_names()
                .find_map(|n| n.split_once(".app/").map(|(a, _)| format!("{a}.app/")))
                .ok_or_else(bad)?;
            App::Ipa(Box::new(zip), root)
        };
        let names: HashMap<i64, String> = dicts(&user, "tower_locations")
            .map(|l| (num(l.get("id")) as i64, text(l, "name").trim().to_string()))
            .collect();
        let mut places: Vec<Place> = dicts(&user, "offlineConfigs")
            .filter(|c| num(c.get("gametype")) == 1.0 && num(c.get("map")) >= 1.0)
            .map(|c| {
                let map = num(c.get("map")) as i64;
                let name = names.get(&(num(c.get("location")) as i64));
                let spots = |key| -> Vec<serde_json::Value> {
                    serde_json::from_str(text(c, key)).unwrap_or_default()
                };
                let n = |v: &serde_json::Value| {
                    v.as_i64()
                        .or_else(|| v.as_str()?.trim().parse().ok())
                        .unwrap_or(0)
                };
                let at = |v: &serde_json::Value| (n(&v["x"]), n(&v["y"]));
                Place {
                    map,
                    name: match name {
                        Some(n) if !n.is_empty() => n.clone(),
                        _ => format!("Map {map}"),
                    },
                    entrances: spots("sources")
                        .iter()
                        .take(cl::MAX_ENTRANCES)
                        .map(at)
                        .collect(),
                    bases: spots("bases")
                        .iter()
                        .take(cl::MAX_BASES)
                        .map(|b| Base {
                            at: at(b),
                            hp: 100,
                            look: n(&b["type"]).clamp(0, cl::BASE_LOOKS - 1),
                        })
                        .collect(),
                }
            })
            .collect();
        places.sort_by_key(|p| p.name.to_lowercase());
        let enemies = dicts(&user, "tower_creeps")
            .enumerate()
            .filter(|(i, _)| cl::is_enemy(*i as i64))
            .map(|(i, c)| Enemy {
                id: i as i64,
                name: text(c, "name").trim().to_string(),
                flies: text(c, "class") == "air",
                hp: num(c.get("hp")),
                picture: format!("creeps/{}_{}.png", text(c, "filename"), text(c, "color")),
            })
            .collect();
        Ok(GameFiles {
            app,
            downloads: base.join(crate::assets::DIR).join("tdlevels"),
            unpacked: sandbox.join("Library/Caches/downloads"),
            places,
            enemies,
            money: (num(user.get("money")) as i64).clamp(0, cl::MAX_MONEY),
        })
    }

    fn in_app(&mut self, name: &str) -> Option<Vec<u8>> {
        match &mut self.app {
            App::Folder(dir) => read_file(fs::File::open(dir.join(name)).ok()?),
            App::Ipa(zip, root) => read_file(zip.by_name(&format!("{root}{name}")).ok()?),
        }
    }

    /// A file of map `map`: from the app, the game's own downloads, or the
    /// server files.
    fn map_file(&mut self, map: i64, name: &str) -> Option<Vec<u8>> {
        // The names inside a map come from its xml: stay in the maps folder.
        if name.split(['/', '\\']).any(|p| p.is_empty() || p == "..") || name.contains(':') {
            return None;
        }
        if let Some(bytes) = self.in_app(name) {
            return Some(bytes);
        }
        if let Some(bytes) = fs::File::open(self.unpacked.join(name))
            .ok()
            .and_then(read_file)
        {
            return Some(bytes);
        }
        let zip = fs::File::open(self.downloads.join(format!("{map}.zip"))).ok()?;
        let mut zip = zip::ZipArchive::new(zip).ok()?;
        let file = zip.by_name(name).ok()?;
        read_file(file)
    }

    pub fn map(&mut self, map: i64) -> Result<Map, String> {
        let bytes = self
            .map_file(map, &format!("maps/map_{map}.xml"))
            .ok_or("The files of this map are missing. Get them on the Server files page.")?;
        Map::parse(&bytes).ok_or_else(|| "This map can't be read.".into())
    }

    pub fn enemy_picture(&mut self, id: i64) -> Option<Img> {
        let name = self.enemies.iter().find(|e| e.id == id)?.picture.clone();
        let (w, h, px) = touchHLE::enemy_picture(&self.in_app(&name)?)?;
        Some(Img::from_rgba(w, h, px))
    }

    /// The map as the game draws it, `w` by `h` pixels.
    pub fn picture(&mut self, number: i64, map: &Map, w: u32, h: u32) -> Img {
        let xml = map.xml();
        let mut sheets: HashMap<i64, Option<Sheet>> = HashMap::new();
        let mut names: HashMap<i64, (String, bool)> = HashMap::new();
        for r in blocks(xml, "res") {
            if let (Some(id), Some(name)) = (int(r, "id"), tag(r, "filename")) {
                names.insert(id, (name.into(), int(r, "map_opt") == Some(1)));
            }
        }
        let mut out = Picture::new(map.pixels, w, h);
        let objects = blocks(xml, "obj");
        // The ground first, then what stands on it.
        for ground in [true, false] {
            for o in &objects {
                let Some(atlas) = int(o, "atlas_id") else {
                    continue;
                };
                let Some((name, is_ground)) = names.get(&atlas) else {
                    continue;
                };
                if *is_ground != ground {
                    continue;
                }
                let sheet = sheets
                    .entry(atlas)
                    .or_insert_with(|| self.sheet(number, name));
                if let (Some(s), Some(tile), Some(x), Some(y)) =
                    (sheet, int(o, "tile_id"), int(o, "x"), int(o, "y"))
                {
                    if let Some(t) = s.tiles.iter().find(|t| t.id == tile) {
                        out.draw(s, t, x, y);
                    }
                }
            }
        }
        out.finish()
    }

    fn sheet(&mut self, map: i64, name: &str) -> Option<Sheet> {
        let bytes = self
            .map_file(map, &format!("maps/{name}.png"))
            .or_else(|| self.map_file(map, &format!("maps/{name}.jpg")))?;
        let image = touchHLE::image::Image::from_bytes(&bytes).ok()?;
        let (w, h) = image.dimensions();
        let xml = self
            .map_file(map, &format!("maps/{name}.xml"))
            .unwrap_or_default();
        let xml = String::from_utf8_lossy(&xml);
        let mut found = blocks(&xml, "tile");
        found.extend(blocks(&xml, "t"));
        let tiles = found
            .iter()
            .filter_map(|t| {
                Some(Tile {
                    id: int(t, "id")?,
                    x: int(t, "sx").unwrap_or(0),
                    y: int(t, "sy").unwrap_or(0),
                    w: int(t, "w").unwrap_or(w as i64),
                    h: int(t, "h").unwrap_or(h as i64),
                    flip: int(t, "fliph") == Some(1),
                })
            })
            .collect();
        Some(Sheet {
            w: w as i64,
            h: h as i64,
            px: image.pixels().to_vec(),
            tiles,
        })
    }
}

fn read_file(file: impl Read) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(MAX_FILE).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// The insides of every `<name>` element.
fn blocks<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{name}>"), format!("</{name}>"));
    xml.split(&open)
        .skip(1)
        .filter_map(|s| s.split(&close).next())
        .collect()
}

fn tag<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    Some(blocks(s, name).first()?.trim())
}

fn int(s: &str, name: &str) -> Option<i64> {
    tag(s, name)?.parse().ok()
}

struct Tile {
    id: i64,
    x: i64,
    y: i64,
    w: i64,
    h: i64,
    flip: bool,
}

struct Sheet {
    w: i64,
    h: i64,
    /// Premultiplied, as all of the emulator's images.
    px: Vec<u8>,
    tiles: Vec<Tile>,
}

/// A map being drawn small: every pixel averages 2 by 2 points of the map.
struct Picture {
    w: i64,
    h: i64,
    scale: (f32, f32),
    px: Vec<[f32; 3]>,
}

impl Picture {
    const N: i64 = 2;

    fn new(map: Pos, w: u32, h: u32) -> Picture {
        let (w, h) = (w as i64 * Self::N, h as i64 * Self::N);
        Picture {
            w,
            h,
            scale: (map.0 as f32 / w as f32, map.1 as f32 / h as f32),
            px: vec![[0.0; 3]; (w * h) as usize],
        }
    }

    fn draw(&mut self, s: &Sheet, t: &Tile, x: i64, y: i64) {
        let (sx, sy) = self.scale;
        let first = |v: i64, s: f32| ((v as f32 / s).ceil() as i64).max(0);
        let (x1, y1) = (
            first(x + t.w, sx).min(self.w),
            first(y + t.h, sy).min(self.h),
        );
        for py in first(y, sy)..y1 {
            let v = (py as f32 * sy) as i64 - y;
            for px in first(x, sx)..x1 {
                let mut u = (px as f32 * sx) as i64 - x;
                if t.flip {
                    u = t.w - 1 - u;
                }
                let (tx, ty) = (t.x + u, t.y + v);
                if !(0..s.w).contains(&tx) || !(0..s.h).contains(&ty) {
                    continue;
                }
                let p = &s.px[((ty * s.w + tx) * 4) as usize..][..4];
                let to = &mut self.px[(py * self.w + px) as usize];
                let under = 1.0 - p[3] as f32 / 255.0;
                for c in 0..3 {
                    to[c] = p[c] as f32 + to[c] * under;
                }
            }
        }
    }

    fn finish(self) -> Img {
        let n = Self::N;
        let (w, h) = (self.w / n, self.h / n);
        let mut out = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                let mut sum = [0.0; 3];
                for i in 0..n * n {
                    let p = self.px[((y * n + i / n) * self.w + x * n + i % n) as usize];
                    (0..3).for_each(|c| sum[c] += p[c]);
                }
                let c = |v: f32| (v / (n * n) as f32).min(255.0) as u8;
                out.push([c(sum[0]), c(sum[1]), c(sum[2]), 255]);
            }
        }
        Img::from_rgba(w as u32, h as u32, out)
    }
}

/// A new level on a map: where the enemies come from and go to as in the
/// game's level there, with a few simple waves of its own.
pub fn starter(place: &Place, name: String, money: i64) -> Level {
    let group = |enemy, count| Group {
        enemy,
        count,
        entrance: cl::ANY_ENTRANCE,
    };
    let wave = |groups| Wave {
        kind: "chain".into(),
        delay: 1000,
        groups,
    };
    Level {
        name,
        map: place.map,
        money,
        wave_delay: 30_000,
        enemy_health: 0,
        hexes: Vec::new(),
        entrances: place.entrances.clone(),
        bases: place.bases.clone(),
        waves: vec![
            wave(vec![group(1, 6)]),
            wave(vec![group(1, 10)]),
            wave(vec![group(1, 6), group(5, 2)]),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_are_kept_as_files() {
        let base = std::env::temp_dir().join(format!("custom-levels-{}", std::process::id()));
        let place = Place {
            map: 7,
            name: "Here".into(),
            entrances: vec![(1, 1)],
            bases: vec![],
        };
        let level = starter(&place, "../CON: my level".into(), 200);
        let one = add(&base, &level).unwrap();
        let two = add(&base, &level).unwrap();
        assert_eq!(one.parent(), Some(base.join(DIR).as_path()));
        assert_eq!(one.file_name().unwrap(), "level-con-my-level.spicelevel");
        assert_ne!(one, two);
        fs::write(base.join(DIR).join("bad.spicelevel"), "{}").unwrap();
        let all = list(&base);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].1, level);
        let again = free_name(&level.name, &all);
        assert_eq!(again, "../CON: my level 2");
        let long = Level {
            name: "x".repeat(cl::MAX_NAME),
            ..level
        };
        let taken = [(one, long.clone())];
        assert_eq!(free_name(&long.name, &taken).chars().count(), cl::MAX_NAME);
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_map_picture_puts_things_on_the_ground() {
        let sheet = |c: [u8; 4]| Sheet {
            w: 4,
            h: 4,
            px: c.repeat(16),
            tiles: vec![],
        };
        let tile = Tile {
            id: 1,
            x: 0,
            y: 0,
            w: 4,
            h: 4,
            flip: false,
        };
        let mut p = Picture::new((8, 8), 4, 4);
        p.draw(&sheet([200, 0, 0, 255]), &tile, 0, 0);
        p.draw(&sheet([0, 50, 0, 127]), &tile, -2, 0);
        // Off the picture on every side: nothing breaks.
        p.draw(&sheet([9, 9, 9, 255]), &tile, 100, -100);
        assert_eq!(p.px[3], [200.0, 0.0, 0.0]);
        assert!(p.px[0][1] == 50.0 && p.px[0][0] < 110.0);
        assert_eq!(p.px[7], [0.0; 3]);
        p.finish();
    }
}
