/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Looks: custom colours and pictures for the player's Spice Bandits
//! character. The launcher edits them, the game (`looks/game.rs`) draws them.
//!
//! The game draws a character as a stack of 512 x 512 pictures, one for each
//! thing worn. A look changes those pictures after they are loaded, so
//! neither the game's files nor the save ever change.
//!
//! A look is one `.spicelook` file in `mods/looks` in the data folder. Files
//! may come from strangers: [import_look] limits every size and number,
//! and pictures are decoded and written anew, so nothing else in them
//! survives.
//!
//! Layout of a file: [MAGIC], a u16 version, a u32 length and that much JSON,
//! then for each picture a part number (u8), a u32 length and a PNG. Last, the
//! SHA-1 of everything before it. Numbers are little endian.

use crate::image::Image;
use serde_json::{json, Map, Value};
use sha1::{Digest, Sha1};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

pub(crate) mod game;

pub const EXTENSION: &str = "spicelook";
const MAGIC: &[u8; 9] = b"SPICELOOK";
const VERSION: u16 = 1;
/// Side of the pictures the game draws.
pub const SHEET: u32 = 512;
/// The most bytes in a shared look, and in one picture in it.
pub const MAX_LOOK: usize = 4 * 1024 * 1024;
const MAX_PICTURE: usize = 1024 * 1024 + 256 * 1024;
const MAX_META: usize = 8 * 1024;
/// The most a picture the player imports may have: bytes, and pixels a side.
const MAX_IMPORT: usize = 8 * 1024 * 1024;
const MAX_IMPORT_SIDE: u32 = 4096;
const MAX_NAME: usize = 32;
/// The longest colour code (what multiplayer sends).
const MAX_CODE: usize = 200;

/// Colours for everything, or a picture instead of the whole character.
pub const WHOLE: u8 = 0;

/// What a character wears: the game's slot number, its name, and where such
/// a thing usually is in its picture (x, y, w, h).
pub const PARTS: [(u8, &str, [i32; 4]); 11] = [
    (WHOLE, "Everything", [124, 76, 264, 408]),
    (1, "Body", [128, 136, 260, 340]),
    (2, "Eyes", [200, 184, 108, 108]),
    (3, "Costume", [124, 128, 264, 348]),
    (10, "Hat", [160, 76, 196, 132]),
    (6, "Coat", [136, 300, 252, 156]),
    (5, "Pants", [168, 328, 188, 148]),
    (9, "Belt", [168, 336, 188, 92]),
    (11, "Tie or pipe", [220, 316, 76, 132]),
    (7, "Left hand", [70, 256, 100, 190]),
    (8, "Right hand", [350, 380, 100, 110]),
];

pub fn part_name(part: u8) -> &'static str {
    PARTS.iter().find(|p| p.0 == part).map_or("Extra", |p| p.1)
}

/// The slot of one of the game's item pictures, by its file name.
pub fn part_of(file: &str) -> Option<u8> {
    const NAMES: [(&str, u8); 17] = [
        ("body", 1),
        ("eyes", 2),
        ("costume", 3),
        ("pants", 5),
        ("coat", 6),
        ("shirt", 6),
        ("suit", 6),
        ("lefthand", 7),
        ("parrot", 7),
        ("stick", 7),
        ("righthand", 8),
        ("bag", 8),
        ("belt", 9),
        ("hat", 10),
        ("tie", 11),
        ("pipe", 11),
        ("magritte", 12),
    ];
    let file = file.to_ascii_lowercase();
    NAMES.iter().find(|n| file.contains(n.0)).map(|n| n.1)
}

/// How the colours of a part change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colour {
    /// Degrees, -180 to 180.
    pub hue: i16,
    /// Percent, 0 to 200.
    pub saturation: u8,
    pub brightness: u8,
    /// Paint everything in one colour (for grey and black things, which have
    /// no colour to turn) instead of turning the colours it has.
    pub paint: bool,
}

impl Default for Colour {
    fn default() -> Self {
        Colour {
            hue: 0,
            saturation: 100,
            brightness: 100,
            paint: false,
        }
    }
}

/// How much red, green and blue make up lightness.
const LUMA: [f32; 3] = [0.299, 0.587, 0.114];

impl Colour {
    pub fn is_stock(&self) -> bool {
        *self == Colour::default()
    }

    fn checked(hue: i64, saturation: i64, brightness: i64, paint: bool) -> Option<Colour> {
        let ok = (-180..=180).contains(&hue)
            && (0..=200).contains(&saturation)
            && (0..=200).contains(&brightness);
        ok.then_some(Colour {
            hue: hue as i16,
            saturation: saturation as u8,
            brightness: brightness as u8,
            paint,
        })
    }

    /// One matrix for all of it. Being linear, it works on colours that are
    /// already multiplied by their alpha.
    fn matrix(&self) -> [[f32; 3]; 3] {
        let s = self.saturation as f32 / 100.0;
        let b = self.brightness as f32 / 100.0;
        let mut m = [[0.0; 3]; 3];
        if self.paint {
            let c = pure(self.hue);
            let light: f32 = (0..3).map(|i| c[i] * LUMA[i]).sum();
            for (row, c) in m.iter_mut().zip(c) {
                // Towards grey with less saturation.
                let c =
                    1.0 + (c / (0.4 + 0.6 * light) - 1.0) * (s / 2.0 + 0.5).min(1.0) * s.min(1.0);
                for (v, l) in row.iter_mut().zip(LUMA) {
                    *v = c * l * b;
                }
            }
            return m;
        }
        // Turning around the grey line keeps the lightness.
        let (sin, cos) = (self.hue as f32).to_radians().sin_cos();
        let turn = [
            [-LUMA[0], -LUMA[1], 1.0 - LUMA[2]],
            [0.143, 0.140, -0.283],
            [LUMA[0] - 1.0, LUMA[1], LUMA[2]],
        ];
        for r in 0..3 {
            for c in 0..3 {
                let same = if r == c { 1.0 } else { 0.0 };
                let hue = LUMA[c] + cos * (same - LUMA[c]) + sin * turn[r][c];
                m[r][c] = (LUMA[c] + (hue - LUMA[c]) * s) * b;
            }
        }
        m
    }

    /// Changes premultiplied RGBA pixels.
    pub fn apply(&self, px: &mut [u8]) {
        if self.is_stock() {
            return;
        }
        let m = self.matrix();
        for p in px.chunks_exact_mut(4).filter(|p| p[3] != 0) {
            let (c, most) = ([p[0] as f32, p[1] as f32, p[2] as f32], p[3] as f32);
            for (v, row) in p.iter_mut().zip(&m) {
                let sum = row[0] * c[0] + row[1] * c[1] + row[2] * c[2];
                *v = sum.clamp(0.0, most).round() as u8;
            }
        }
    }
}

/// The full colour of a hue in degrees.
fn pure(hue: i16) -> [f32; 3] {
    let h = (hue as f32 / 60.0).rem_euclid(6.0);
    let ramp = |shift: f32| {
        let d = ((h + shift).rem_euclid(6.0) - 3.0).abs() - 1.0;
        d.clamp(0.0, 1.0)
    };
    [ramp(0.0), ramp(4.0), ramp(2.0)]
}

/// A picture worn instead of the game's own.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// At most [SHEET] pixels a side.
    png: Vec<u8>,
    /// Size in percent, then how far right and down it is moved.
    pub place: [i16; 3],
}

const PLACES: [(i64, i64); 3] = [(10, 300), (-256, 256), (-256, 256)];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub name: String,
    /// By part. [WHOLE] is for every part without a colour of its own.
    pub colours: BTreeMap<u8, Colour>,
    pub pictures: BTreeMap<u8, Picture>,
}

/// The width and height a PNG says it has, before anything is unpacked.
fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let head = bytes.get(..24)?;
    if &head[..8] != b"\x89PNG\r\n\x1a\n" || &head[12..16] != b"IHDR" {
        return None;
    }
    let n = |i: usize| u32::from_be_bytes(head[i..i + 4].try_into().unwrap());
    Some((n(16), n(20)))
}

/// Unpacks a PNG that is at most `side` pixels a side.
fn read_png(bytes: &[u8], side: u32) -> Result<Image, String> {
    let (w, h) = png_size(bytes).ok_or("That is not a PNG picture.")?;
    if w == 0 || h == 0 || w > side || h > side {
        return Err(format!(
            "The picture is too big. {side} by {side} pixels is the most."
        ));
    }
    let img = Image::from_bytes(bytes).map_err(|_| "The picture is damaged.")?;
    if img.dimensions() != (w, h) {
        return Err("The picture is damaged.".into());
    }
    Ok(img)
}

/// A small PNG of premultiplied RGBA pixels.
fn write_png(px: &[u8], (w, h): (u32, u32)) -> Vec<u8> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
    let mut above = vec![0u8; w as usize * 4];
    for row in px.chunks_exact(w as usize * 4) {
        let row: Vec<u8> = row
            .chunks_exact(4)
            .flat_map(|p| {
                let a = p[3] as u32;
                let un = |c: u8| ((c as u32 * 255 + a / 2) / a).min(255) as u8;
                match a {
                    0 => [0; 4],
                    _ => [un(p[0]), un(p[1]), un(p[2]), p[3]],
                }
            })
            .collect();
        // Row filter 2: the difference to the row above.
        let mut line = vec![2u8];
        line.extend(row.iter().zip(&above).map(|(a, b)| a.wrapping_sub(*b)));
        // Writing to memory can't fail.
        let _ = z.write_all(&line);
        above = row;
    }
    let data = z.finish().unwrap_or_default();
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut crc = flate2::Crc::new();
        crc.update(kind);
        crc.update(data);
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&crc.sum().to_be_bytes());
    };
    let mut head = [w.to_be_bytes(), h.to_be_bytes()].concat();
    head.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(b"IHDR", &head);
    chunk(b"IDAT", &data);
    chunk(b"IEND", &[]);
    out
}

/// Draws a premultiplied picture into `(x, y, w, h)` of an empty `side` x
/// `side` one, averaging where it shrinks.
fn fit(src: &[u8], (sw, sh): (u32, u32), side: u32, (x, y, w, h): (f32, f32, f32, f32)) -> Vec<u8> {
    let mut out = vec![0u8; (side * side * 4) as usize];
    let (fx, fy) = (sw as f32 / w.max(1.0), sh as f32 / h.max(1.0));
    let span = |v: f32, f: f32, most: u32| {
        let a = (v * f).max(0.0) as u32;
        let b = (((v + 1.0) * f).ceil() as u32).clamp(a + 1, most.max(a + 1));
        (a < most && v >= 0.0).then_some((a, b.min(most)))
    };
    for oy in 0..side {
        let Some((y0, y1)) = span(oy as f32 - y, fy, sh) else {
            continue;
        };
        for ox in 0..side {
            let Some((x0, x1)) = span(ox as f32 - x, fx, sw) else {
                continue;
            };
            let mut sum = [0u32; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let i = ((sy * sw + sx) * 4) as usize;
                    (0..4).for_each(|k| sum[k] += src[i + k] as u32);
                }
            }
            let n = (x1 - x0) * (y1 - y0);
            let i = ((oy * side + ox) * 4) as usize;
            (0..4).for_each(|k| out[i + k] = (sum[k] / n) as u8);
        }
    }
    out
}

/// A premultiplied picture at `side` x `side`.
pub fn shrink(px: &[u8], size: (u32, u32), side: u32) -> Vec<u8> {
    fit(px, size, side, (0.0, 0.0, side as f32, side as f32))
}

/// One line of plain text for a name.
pub fn clean_name(text: &str) -> String {
    let t: String = text.chars().filter(|c| !c.is_control()).collect();
    let t: String = t.trim().chars().take(MAX_NAME).collect();
    t.trim_end().to_string()
}

impl Picture {
    /// A picture the player picked. A full 512 x 512 one stays where it is,
    /// like the game's own; any other size is put where the part usually is.
    pub fn import(bytes: &[u8]) -> Result<Picture, String> {
        if bytes.len() > MAX_IMPORT {
            return Err("The picture's file is too big. 8 MB is the most.".into());
        }
        let img = read_png(bytes, MAX_IMPORT_SIDE)?;
        let (w, h) = img.dimensions();
        let png = if w.max(h) <= SHEET {
            write_png(img.pixels(), (w, h))
        } else {
            // Made smaller, in the middle of a square.
            let f = SHEET as f32 / w.max(h) as f32;
            let (nw, nh) = (w as f32 * f, h as f32 * f);
            let at = ((SHEET as f32 - nw) / 2.0, (SHEET as f32 - nh) / 2.0);
            let px = fit(img.pixels(), (w, h), SHEET, (at.0, at.1, nw, nh));
            write_png(&px, (SHEET, SHEET))
        };
        if png.len() > MAX_PICTURE {
            return Err("The picture has too much detail. Try a simpler one.".into());
        }
        Ok(Picture {
            png,
            place: [100, 0, 0],
        })
    }

    /// The picture as the game would have it, `side` x `side`, premultiplied.
    pub fn sheet(&self, part: u8, side: u32) -> Option<Vec<u8>> {
        let img = read_png(&self.png, SHEET).ok()?;
        let (w, h) = img.dimensions();
        let (w, h) = (w as f32, h as f32);
        let full = (w, h) == (SHEET as f32, SHEET as f32);
        let bx = PARTS.iter().find(|p| p.0 == part)?.2.map(|v| v as f32);
        let bx = if full { [0.0, 0.0, w, h] } else { bx };
        let f = (bx[2] / w).min(bx[3] / h) * self.place[0] as f32 / 100.0;
        let (nw, nh) = (w * f, h * f);
        let x = bx[0] + (bx[2] - nw) / 2.0 + self.place[1] as f32;
        let y = bx[1] + (bx[3] - nh) / 2.0 + self.place[2] as f32;
        let k = side as f32 / SHEET as f32;
        let at = (x * k, y * k, nw * k, nh * k);
        Some(fit(img.pixels(), img.dimensions(), side, at))
    }
}

impl Look {
    /// The colour a part gets.
    pub fn colour(&self, part: u8) -> Colour {
        let c = self.colours.get(&part).or(self.colours.get(&WHOLE));
        c.copied().unwrap_or_default()
    }

    /// Whether it changes nothing.
    pub fn is_stock(&self) -> bool {
        self.pictures.is_empty() && self.colours.values().all(Colour::is_stock)
    }

    /// The colours as a short text, for multiplayer. `#` marks a look with
    /// pictures of its own, which stay on this computer.
    pub fn code(&self) -> String {
        let mut t = String::from("v1");
        for (part, c) in &self.colours {
            // A stock colour matters when everything else is changed.
            if !c.is_stock() || self.colours.contains_key(&WHOLE) {
                let paint = if c.paint { "p" } else { "" };
                t += &format!(";{part}:{},{},{}{paint}", c.hue, c.saturation, c.brightness);
            }
        }
        if !self.pictures.is_empty() {
            let mut h = Sha1::new();
            for (part, p) in &self.pictures {
                h.update([*part]);
                h.update(format!("{:?}", p.place));
                h.update(&p.png);
            }
            t += ";#";
            t.extend(h.finalize()[..4].iter().map(|b| format!("{b:02x}")));
        }
        t
    }

    /// The colours in another player's code. None if anything in it is off.
    pub fn from_code(code: &str) -> Option<Look> {
        if code.len() > MAX_CODE {
            return None;
        }
        let mut parts = code.split(';');
        if parts.next() != Some("v1") {
            return None;
        }
        let mut look = Look::default();
        for p in parts.filter(|p| !p.starts_with('#')) {
            let (part, c) = p.split_once(':')?;
            let part = known_part(part.parse().ok()?)?;
            let (c, paint) = c.strip_suffix('p').map_or((c, false), |c| (c, true));
            let mut n = c.split(',').map(|n| n.parse::<i64>().ok());
            let c = Colour::checked(n.next()??, n.next()??, n.next()??, paint)?;
            if n.next().is_some() || look.colours.insert(part, c).is_some() {
                return None;
            }
        }
        Some(look)
    }

    /// Changes one of the game's pictures, `side` x `side` and premultiplied.
    /// The whole-character picture is put in the body's.
    pub fn dress(&self, part: u8, px: &mut Vec<u8>, side: u32) {
        let own = match self.pictures.get(&WHOLE) {
            Some(p) if part == 1 => p.sheet(WHOLE, side),
            Some(_) => {
                px.fill(0);
                return;
            }
            None => self.pictures.get(&part).and_then(|p| p.sheet(part, side)),
        };
        if let Some(own) = own {
            *px = own;
        }
        self.colour(part).apply(px);
    }
}

fn known_part(part: u64) -> Option<u8> {
    PARTS.iter().map(|p| p.0).find(|p| *p as u64 == part)
}

/// A look as the bytes of a `.spicelook` file.
pub fn export_look(look: &Look) -> Result<Vec<u8>, String> {
    let name = clean_name(&look.name);
    if name.is_empty() {
        return Err("Give the look a name first.".into());
    }
    let colours: Map<_, _> = look
        .colours
        .iter()
        .map(|(part, c)| {
            let c = json!([c.hue, c.saturation, c.brightness, c.paint as u8]);
            (part.to_string(), c)
        })
        .collect();
    let places: Map<_, _> = look
        .pictures
        .iter()
        .map(|(part, p)| (part.to_string(), json!(p.place)))
        .collect();
    let meta = json!({"name": name, "colours": colours, "places": places}).to_string();
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&(meta.len() as u32).to_le_bytes());
    out.extend_from_slice(meta.as_bytes());
    for (part, p) in &look.pictures {
        out.push(*part);
        out.extend_from_slice(&(p.png.len() as u32).to_le_bytes());
        out.extend_from_slice(&p.png);
    }
    let sum = Sha1::digest(&out);
    out.extend_from_slice(&sum);
    if out.len() > MAX_LOOK {
        return Err("This look is too big to share. Use fewer or simpler pictures.".into());
    }
    Ok(out)
}

/// Reads a `.spicelook` file. Nothing in it is trusted.
pub fn import_look(bytes: &[u8]) -> Result<Look, String> {
    const DAMAGED: &str = "This look is incomplete or changed.";
    if bytes.len() > MAX_LOOK {
        return Err("This look is too big.".into());
    }
    if !bytes.starts_with(MAGIC) {
        return Err("That is not a look file.".into());
    }
    let mut rest = &bytes[MAGIC.len()..];
    let mut take = |n: usize| -> Result<&[u8], String> {
        let (a, b) = rest.split_at_checked(n).ok_or(DAMAGED)?;
        rest = b;
        Ok(a)
    };
    let number = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap()) as usize;
    if take(2)? != VERSION.to_le_bytes() {
        return Err("This look is from a newer launcher. Update to use it.".into());
    }
    let (body, sum) = bytes
        .split_at_checked(bytes.len().saturating_sub(20))
        .ok_or(DAMAGED)?;
    if Sha1::digest(body).as_slice() != sum {
        return Err(DAMAGED.into());
    }
    let n = number(take(4)?);
    if n > MAX_META {
        return Err(DAMAGED.into());
    }
    let meta: Value = serde_json::from_slice(take(n)?).map_err(|_| DAMAGED)?;
    let mut look = Look {
        name: clean_name(meta["name"].as_str().ok_or(DAMAGED)?),
        ..Default::default()
    };
    if look.name.is_empty() {
        return Err(DAMAGED.into());
    }
    let part = |k: &str| k.parse().ok().and_then(known_part).ok_or(DAMAGED);
    for (k, c) in meta["colours"].as_object().ok_or(DAMAGED)? {
        let n = |i: usize| c[i].as_i64().ok_or(DAMAGED);
        let c = Colour::checked(n(0)?, n(1)?, n(2)?, n(3)? == 1).ok_or(DAMAGED)?;
        look.colours.insert(part(k)?, c);
    }
    loop {
        let head = take(1)?;
        // What is left after the last picture is the sum.
        if head.as_ptr() == sum.as_ptr() {
            break;
        }
        let at = known_part(head[0] as u64).ok_or(DAMAGED)?;
        let n = number(take(4)?);
        if n > MAX_PICTURE || look.pictures.contains_key(&at) {
            return Err(DAMAGED.into());
        }
        let img = read_png(take(n)?, SHEET)?;
        let mut place = [0i16; 3];
        for (i, (low, high)) in PLACES.into_iter().enumerate() {
            let v = meta["places"][at.to_string()][i].as_i64().ok_or(DAMAGED)?;
            place[i] = v.clamp(low, high) as i16;
        }
        let png = write_png(img.pixels(), img.dimensions());
        look.pictures.insert(at, Picture { png, place });
    }
    Ok(look)
}

// ---- the folder ----

/// Everything the player adds: `mods` in the data folder.
pub fn mods_folder(base: &Path) -> PathBuf {
    base.join("mods")
}

pub fn folder(base: &Path) -> PathBuf {
    mods_folder(base).join("looks")
}

/// Pictures here with the name of one of the game's item pictures, such as
/// hero_hat_3.png, are worn instead of that item.
pub fn clothes_folder(base: &Path) -> PathBuf {
    mods_folder(base).join("clothes")
}

fn active_file(base: &Path) -> PathBuf {
    mods_folder(base).join("active look.txt")
}

fn read_limited(path: &Path, most: usize) -> Option<Vec<u8>> {
    use std::io::Read;
    // Not a link or a device.
    if !std::fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let mut v = Vec::new();
    let f = std::fs::File::open(path).ok()?;
    f.take(most as u64 + 1).read_to_end(&mut v).ok()?;
    (v.len() <= most).then_some(v)
}

/// The player's own picture for one of the game's item pictures, as
/// `side` x `side` premultiplied pixels. It must be a full 512 x 512 one.
pub fn clothes(base: &Path, file: &str, side: u32) -> Option<Vec<u8>> {
    if file.contains(['/', '\\', ':']) || !file.to_ascii_lowercase().ends_with(".png") {
        return None;
    }
    let bytes = read_limited(&clothes_folder(base).join(file), MAX_IMPORT)?;
    let img = read_png(&bytes, SHEET).ok()?;
    if img.dimensions() != (SHEET, SHEET) {
        return None;
    }
    Some(if side == SHEET {
        img.pixels().to_vec()
    } else {
        shrink(img.pixels(), img.dimensions(), side)
    })
}

/// Whether there are any such pictures.
pub fn has_clothes(base: &Path) -> bool {
    std::fs::read_dir(clothes_folder(base)).is_ok_and(|mut d| d.next().is_some())
}

/// A file name for a look: plain letters, so it works on every system.
fn file_name(name: &str) -> String {
    let plain: String = clean_name(name)
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || " -_".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    // The start also keeps names such as CON and "..." harmless.
    format!("look {}.{EXTENSION}", plain.trim())
}

/// The saved looks: (file name, look).
pub fn list(base: &Path) -> Vec<(String, Look)> {
    let mut out: Vec<(String, Look)> = std::fs::read_dir(folder(base))
        .into_iter()
        .flatten()
        .flatten()
        .take(200)
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let look = load(base, &name)?;
            Some((name, look))
        })
        .collect();
    out.sort_by_key(|l| (l.1.name.to_lowercase(), l.0.clone()));
    out
}

pub fn load(base: &Path, file: &str) -> Option<Look> {
    if file.contains(['/', '\\', ':']) || !file.ends_with(&format!(".{EXTENSION}")) {
        return None;
    }
    import_look(&read_limited(&folder(base).join(file), MAX_LOOK)?).ok()
}

fn write_whole(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)
        .and_then(|_| std::fs::write(&tmp, bytes))
        .and_then(|_| std::fs::rename(&tmp, path))
        .map_err(|e| format!("Could not save it: {e}."))
}

/// Saves a look, over `file` if it has one already, and returns its file name.
pub fn save(base: &Path, look: &Look, file: Option<&str>) -> Result<String, String> {
    let bytes = export_look(look)?;
    let name = match file {
        Some(f) => f.to_string(),
        None => {
            // Another look with this name keeps its file.
            let first = file_name(&look.name);
            let stem = first.trim_end_matches(&format!(".{EXTENSION}")).to_string();
            (2..1000)
                .map(|n| format!("{stem} {n}.{EXTENSION}"))
                .fold(
                    first,
                    |a, b| if folder(base).join(&a).exists() { b } else { a },
                )
        }
    };
    write_whole(&folder(base).join(&name), &bytes)?;
    Ok(name)
}

/// The file name of the look the player wears.
pub fn active(base: &Path) -> Option<String> {
    let t = std::fs::read_to_string(active_file(base)).ok()?;
    let t = t.trim();
    (!t.is_empty()).then(|| t.to_string())
}

pub fn set_active(base: &Path, file: Option<&str>) -> Result<(), String> {
    write_whole(&active_file(base), file.unwrap_or("").as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look() -> Look {
        let px: Vec<u8> = (0..32 * 16)
            .flat_map(|i| [i as u8 / 2, 40, 9, 255])
            .collect();
        let pic = Picture::import(&write_png(&px, (32, 16))).unwrap();
        let blue = Colour::checked(-150, 120, 90, false).unwrap();
        let paint = Colour::checked(30, 100, 100, true).unwrap();
        Look {
            name: "Night".into(),
            colours: [(WHOLE, blue), (6, paint), (10, Colour::default())].into(),
            pictures: [(10, pic)].into(),
        }
    }

    /// A file around any content, with a right sum, as a forger would make.
    fn forged(change: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
        let mut b = export_look(&look()).unwrap();
        b.truncate(b.len() - 20);
        change(&mut b);
        let sum = Sha1::digest(&b);
        b.extend_from_slice(&sum);
        b
    }

    #[test]
    fn files_round_trip_and_bad_ones_are_refused() {
        let bytes = export_look(&look()).unwrap();
        assert_eq!(import_look(&bytes).unwrap(), look());
        assert_eq!(import_look(&forged(|_| ())).unwrap(), look());
        for cut in [0, 5, 9, 12, 40, bytes.len() - 21, bytes.len() - 1] {
            assert!(import_look(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        let mut flipped = bytes.clone();
        flipped[60] ^= 1;
        assert!(import_look(&flipped).is_err());
        // A right sum doesn't help a file with bad content.
        assert!(import_look(&forged(|b| b[9] = 2)).is_err());
        assert!(import_look(&forged(|b| b[11..15].fill(0xff))).is_err());
        assert!(import_look(&forged(|b| b.push(10))).is_err());
        assert!(import_look(&forged(|b| b.extend([1, 255, 255, 255, 255]))).is_err());
        let wild = |from: &str, to: &str| {
            forged(|b| {
                let at = b.windows(from.len()).position(|w| w == from.as_bytes());
                let at = at.unwrap();
                b[at..at + to.len()].copy_from_slice(to.as_bytes());
            })
        };
        assert!(import_look(&wild("-150", "-950")).is_err());
        assert!(import_look(&vec![0; MAX_LOOK + 1]).is_err());
    }

    #[test]
    fn huge_pictures_are_refused_before_unpacking() {
        let mut png = write_png(&[0; 4], (1, 1));
        png[16..24].copy_from_slice(&[0, 1, 0, 0, 0, 1, 0, 0]);
        assert!(Picture::import(&png).unwrap_err().contains("too big"));
        assert!(Picture::import(b"GIF89a").is_err());
        let wide = write_png(&vec![200; 2000 * 10 * 4], (2000, 10));
        let p = Picture::import(&wide).unwrap();
        assert_eq!(png_size(&p.png), Some((SHEET, SHEET)));
    }

    #[test]
    fn codes_carry_colours_only_and_are_checked() {
        let l = look();
        let back = Look::from_code(&l.code()).unwrap();
        assert_eq!(back.colours, l.colours);
        assert!(back.pictures.is_empty());
        assert!(l.code().len() < MAX_CODE);
        for bad in [
            "",
            "v2",
            "v1;1:0,100",
            "v1;1:0,100,100,5",
            "v1;1:999,100,100",
            "v1;4:0,100,100",
            "v1;1:0,100,100;1:0,100,100",
            "v1;x",
        ] {
            assert_eq!(Look::from_code(bad), None, "{bad}");
        }
        assert_eq!(Look::from_code(&format!("v1;#{}", "a".repeat(300))), None);
        // The longest one the launcher can make still fits.
        let c = Colour::checked(-180, 200, 200, true).unwrap();
        let full = Look {
            colours: PARTS.iter().map(|p| (p.0, c)).collect(),
            pictures: l.pictures,
            ..Default::default()
        };
        assert!(Look::from_code(&full.code()).is_some());
    }

    #[test]
    fn colours_turn_and_stay_inside_their_alpha() {
        let turn = Colour::checked(120, 100, 100, false).unwrap();
        let mut red = [200, 20, 20, 255];
        turn.apply(&mut red);
        assert!(red[1] > red[0] && red[1] > red[2], "{red:?}");
        let mut grey = [90, 90, 90, 255];
        turn.apply(&mut grey);
        assert!(grey[..3].iter().all(|c| c.abs_diff(90) <= 1), "{grey:?}");
        let paint = Colour::checked(0, 200, 200, true).unwrap();
        let mut half = [60, 60, 60, 64];
        paint.apply(&mut half);
        assert!(
            half[0] > half[1] && half[..3].iter().all(|c| *c <= 64),
            "{half:?}"
        );
        let mut same = [1, 2, 3, 4];
        Colour::default().apply(&mut same);
        assert_eq!(same, [1, 2, 3, 4]);
    }

    #[test]
    fn saved_looks_come_back() {
        let dir = std::env::temp_dir().join(format!("looks-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut l = look();
        l.name = "../CON: night".into();
        let a = save(&dir, &l, None).unwrap();
        let b = save(&dir, &l, None).unwrap();
        assert_ne!(a, b);
        assert!(!a.contains(['/', ':']));
        assert_eq!(save(&dir, &l, Some(&a)).unwrap(), a);
        assert_eq!(list(&dir).len(), 2);
        assert_eq!(active(&dir), None);
        set_active(&dir, Some(&a)).unwrap();
        assert_eq!(load(&dir, &active(&dir).unwrap()), Some(l));
        assert_eq!(load(&dir, "../active look.txt"), None);
        set_active(&dir, None).unwrap();
        assert_eq!(active(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_names_give_the_part() {
        for (f, part) in [
            ("hero_body_0.png", 1),
            ("hero_shirt_0.png", 6),
            ("hero_christmas_elf_hat.png", 10),
            ("hero_christmas_santa_stick.png", 7),
            ("hero_christmas_santa_bag.png", 8),
            ("hero_righthand_0.png", 8),
            ("hero_costume_3.png", 3),
            ("pipe.png", 11),
        ] {
            assert_eq!(part_of(f), Some(part), "{f}");
        }
    }
}
