/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The wave preview: what is in the next waves, under the game's wave bar.
//!
//! [update] reads the level's waves from the game (the 1.14 binary's classes
//! and field offsets) and draws the picture; [picture] hands it to
//! [crate::gles::present]. `TOUCHHLE_WAVE_PREVIEW=0` turns it off.

use super::{font, text_width, Canvas, Picture};
use crate::image::Image;
use crate::mem::{ConstPtr, MutVoidPtr};
use crate::objc::{id, msg, msg_class, nil};
use crate::Environment;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How many waves are shown.
const WAVES: usize = 3;

/// CRoom: std::vector<CWave*> at 0, and the number of the wave that came last.
const ROOM_WAVE: u32 = 0x238;
/// CWave: std::vector<int> of enemy types, and the wave's number.
const WAVE_ENEMIES: u32 = 0x18;
const WAVE_NUMBER: u32 = 0x40;
/// std::vector<CBase*>, and in a CBase whether it has fallen.
const BASES: u32 = 0x47ed30;
const BASE_FALLEN: u32 = 0x6c;
/// CCreepResManager's std::map<int, CCreepRes*>.
const TYPES: u32 = 0x47ed3c;
/// CCreepRes: 1 for an enemy on the ground, 2 for a flying one, and its
/// picture's name (std::string).
const TYPE_CLASS: u32 = 0x4;
const TYPE_PICTURE: u32 = 0x28;

#[derive(Clone, PartialEq, Debug)]
struct Group {
    picture: String,
    air: bool,
    count: usize,
}

#[derive(Clone, PartialEq, Debug)]
struct Wave {
    number: i32,
    groups: Vec<Group>,
}

#[derive(Default)]
struct State {
    checked: Option<Instant>,
    waves: Vec<Wave>,
    /// The picture, and the height of the view it was made for.
    shown: Option<(u32, Picture)>,
    sprites: HashMap<String, Option<Sprite>>,
}

/// One frame of an enemy, premultiplied.
struct Sprite {
    w: u32,
    h: u32,
    px: Vec<[f32; 4]>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn word(env: &Environment, at: u32) -> u32 {
    env.mem.read(ConstPtr::<u32>::from_bits(at))
}

/// The words of a std::vector, or nothing if it doesn't look like one.
fn vector(env: &Environment, at: u32) -> Vec<u32> {
    let (begin, end) = (word(env, at), word(env, at + 4));
    if begin == 0 || end < begin || end - begin > 4 * 4096 {
        return Vec::new();
    }
    (begin..end).step_by(4).map(|a| word(env, a)).collect()
}

/// (picture, flies) of an enemy type.
fn enemy_type(env: &Environment, kind: u32) -> Option<(String, bool)> {
    // A red-black tree: left +8, right +12, key +16, value +20.
    let mut node = word(env, TYPES + 8);
    for _ in 0..64 {
        if node == 0 {
            return None;
        }
        let key = word(env, node + 16);
        if key == kind {
            let res = word(env, node + 20);
            if res == 0 {
                return None;
            }
            let name = word(env, res + TYPE_PICTURE);
            let name = env.mem.cstr_at_utf8(ConstPtr::from_bits(name)).ok()?;
            return Some((name.to_string(), word(env, res + TYPE_CLASS) == 2));
        }
        node = word(env, node + if (kind as i32) < key as i32 { 8 } else { 12 });
    }
    None
}

/// The enemies of a wave as (picture, flies), grouped in order of appearance.
fn group(enemies: impl Iterator<Item = (String, bool)>) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for (picture, air) in enemies {
        match groups.iter_mut().find(|g| g.picture == picture) {
            Some(g) => g.count += 1,
            None => groups.push(Group {
                picture,
                air,
                count: 1,
            }),
        }
    }
    groups
}

/// Whether every base has fallen, so the level is lost.
fn lost(env: &Environment) -> bool {
    let bases = vector(env, BASES);
    !bases.is_empty()
        && bases
            .into_iter()
            .all(|base| base != 0 && word(env, base + BASE_FALLEN) & 0xff == 1)
}

fn coming(env: &Environment, room: u32) -> Vec<Wave> {
    let last = word(env, room + ROOM_WAVE) as i32;
    vector(env, room)
        .into_iter()
        .filter(|&wave| wave != 0)
        .map(|wave| (word(env, wave + WAVE_NUMBER) as i32, wave))
        .filter(|&(number, _)| number > last)
        .take(WAVES)
        .map(|(number, wave)| Wave {
            number,
            groups: group(
                vector(env, wave + WAVE_ENEMIES)
                    .into_iter()
                    .filter_map(|kind| enemy_type(env, kind)),
            ),
        })
        .collect()
}

/// The game's level, if one is running.
fn room(env: &mut Environment) -> Option<u32> {
    let proxy: id = msg_class![env; TDEventProxy sharedProxy];
    if proxy == nil {
        return None;
    }
    let room: MutVoidPtr = msg![env; proxy room];
    (!room.is_null()).then(|| room.to_bits())
}

/// Look at the game's waves again. Called for every frame the game shows.
pub fn update(env: &mut Environment) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| {
        env.bundle.bundle_identifier() == "com.chillingo.spicepirateshd"
            && !std::env::var("TOUCHHLE_WAVE_PREVIEW").is_ok_and(|v| v == "0")
    }) {
        return;
    }
    {
        let mut st = STATE.lock().unwrap();
        let st = st.get_or_insert_with(State::default);
        if st
            .checked
            .is_some_and(|t| t.elapsed() < Duration::from_millis(250))
        {
            return;
        }
        st.checked = Some(Instant::now());
    }
    let waves = match room(env) {
        Some(room) if !lost(env) => coming(env, room),
        _ => Vec::new(),
    };
    let mut st = STATE.lock().unwrap();
    let st = st.as_mut().unwrap();
    if waves == st.waves {
        return;
    }
    for g in waves.iter().flat_map(|w| &w.groups) {
        st.sprites
            .entry(g.picture.clone())
            .or_insert_with(|| load_sprite(env, &g.picture));
    }
    st.waves = waves;
    st.shown = None;
}

fn load_sprite(env: &Environment, name: &str) -> Option<Sprite> {
    let path = env.bundle.bundle_path().join(format!("creeps/{name}.png"));
    let image = Image::from_bytes(&env.fs.read(path).ok()?).ok()?;
    first_frame(image.pixels(), image.dimensions())
}

/// Cut the first frame out of a sheet: the shape nearest the top left corner,
/// where the enemy faces the player.
fn first_frame(rgba: &[u8], (w, h): (u32, u32)) -> Option<Sprite> {
    const AREA: u32 = 160;
    let (aw, ah) = (w.min(AREA) as i32, h.min(AREA) as i32);
    let at = |x: i32, y: i32| (y as usize * w as usize + x as usize) * 4;
    let solid = |x: i32, y: i32| rgba[at(x, y) + 3] > 40;
    let start = (0..aw + ah)
        .flat_map(|d| (0..=d).map(move |y| (d - y, y)))
        .find(|&(x, y)| x < aw && y < ah && solid(x, y))?;
    let mut seen = vec![false; (aw * ah) as usize];
    let mut todo = vec![start];
    seen[(start.1 * aw + start.0) as usize] = true;
    let (mut x0, mut y0, mut x1, mut y1) = (start.0, start.1, start.0, start.1);
    while let Some((x, y)) = todo.pop() {
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let (nx, ny) = (x + dx, y + dy);
            if nx < 0 || ny < 0 || nx >= aw || ny >= ah {
                continue;
            }
            let i = (ny * aw + nx) as usize;
            if !seen[i] && solid(nx, ny) {
                seen[i] = true;
                todo.push((nx, ny));
            }
        }
    }
    let px = (y0..=y1)
        .flat_map(|y| (x0..=x1).map(move |x| (x, y)))
        .map(|(x, y)| {
            if !seen[(y * aw + x) as usize] {
                return [0.0; 4];
            }
            let p = &rgba[at(x, y)..at(x, y) + 4];
            // Already premultiplied, as all of the emulator's images.
            [0, 1, 2, 3].map(|c| f32::from(p[c]) / 255.0)
        })
        .collect();
    Some(Sprite {
        w: (x1 - x0 + 1) as u32,
        h: (y1 - y0 + 1) as u32,
        px,
    })
}

impl Canvas {
    /// Draw a sprite in the middle of a square, as large as fits.
    fn sprite(&mut self, s: &Sprite, x: f32, y: f32, size: f32) {
        let scale = size / s.w.max(s.h) as f32;
        let (w, h) = (s.w as f32 * scale, s.h as f32 * scale);
        let (x, y) = (
            (x + (size - w) / 2.0).round(),
            (y + (size - h) / 2.0).round(),
        );
        const N: usize = 4;
        for py in 0..h.ceil() as u32 {
            for px in 0..w.ceil() as u32 {
                // The average of 4x4 points under this pixel.
                let mut sum = [0.0; 4];
                for i in 0..N * N {
                    let part = |k: usize| (k as f32 + 0.5) / N as f32;
                    let sx = ((px as f32 + part(i % N)) / scale) as u32;
                    let sy = ((py as f32 + part(i / N)) / scale) as u32;
                    if sx < s.w && sy < s.h {
                        let p = s.px[(sy * s.w + sx) as usize];
                        (0..4).for_each(|c| sum[c] += p[c] / (N * N) as f32);
                    }
                }
                let a = sum[3];
                if a > 0.0 {
                    let c = [sum[0] / a, sum[1] / a, sum[2] / a];
                    self.blend(x as i32 + px as i32, y as i32 + py as i32, c, a);
                }
            }
        }
    }
}

fn render(waves: &[Wave], sprites: &HashMap<String, Option<Sprite>>, view_h: u32) -> Picture {
    let px = (view_h as f32 * 0.021 * crate::access::text_scale()).round().max(11.0);
    let small = (px * 0.72).round();
    let (icon, row, pad) = ((px * 1.7).round(), (px * 2.05).round(), (px * 0.55).round());
    let label_w = waves
        .iter()
        .map(|w| text_width(&w.number.to_string(), px))
        .fold(0.0, f32::max);
    let first_x = pad + label_w + px * 0.7;
    let gap = px * 0.7;
    let width = |g: &Group| {
        let count = text_width(&format!("x{}", g.count), px);
        icon + px * 0.2 + count.max(if g.air { text_width(&crate::lang::tr("AIR"), small) } else { 0.0 })
    };
    let row_w = |w: &Wave| w.groups.iter().map(|g| width(g) + gap).sum::<f32>() - gap;
    let w = first_x + waves.iter().map(row_w).fold(0.0, f32::max) + pad;
    let h = row * waves.len() as f32 + pad;
    let mut c = Canvas::new(w.ceil() as u32, h.ceil() as u32);
    c.panel(0.62, (px * 0.5).min(10.0));
    let vm = font().v_metrics(rusttype::Scale::uniform(px));
    let middle = |top: f32| top + (row + vm.ascent + vm.descent) / 2.0;
    for (i, wave) in waves.iter().enumerate() {
        // The next wave stands out from the ones after it.
        let ink = if i == 0 { 1.0 } else { 0.72 };
        let top = pad / 2.0 + row * i as f32;
        let number = wave.number.to_string();
        c.text(
            &number,
            pad + label_w - text_width(&number, px),
            middle(top),
            px,
            [1.0; 3],
            ink,
        );
        let mut x = first_x;
        for g in &wave.groups {
            if let Some(Some(s)) = sprites.get(&g.picture) {
                c.sprite(s, x, top + (row - icon) / 2.0, icon);
            }
            let tx = x + icon + px * 0.2;
            let up = if g.air { small * 0.45 } else { 0.0 };
            c.text(
                &format!("x{}", g.count),
                tx,
                middle(top) - up,
                px,
                [1.0; 3],
                ink,
            );
            if g.air {
                c.text(
                    &crate::lang::tr("AIR"),
                    tx,
                    middle(top) + small * 0.6,
                    small,
                    [0.45, 0.8, 1.0],
                    ink,
                );
            }
            x += width(g) + gap;
        }
    }
    c.into_picture()
}

/// Hand over the preview for a view of this size, if there is one to show,
/// with its top left corner.
pub fn picture(view: (f32, f32), draw: impl FnOnce(&Picture, (f32, f32))) {
    let mut st = STATE.lock().unwrap();
    let Some(st) = st.as_mut().filter(|st| !st.waves.is_empty()) else {
        return;
    };
    let h = view.1 as u32;
    if st.shown.as_ref().is_none_or(|&(for_h, _)| for_h != h) {
        st.shown = Some((h, render(&st.waves, &st.sprites, h)));
    }
    // Just below the game's wave bar.
    draw(
        &st.shown.as_ref().unwrap().1,
        (view.1 * 0.01, view.1 * 0.054),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enemies_are_counted_in_order() {
        let of = |names: &[(&str, bool)]| {
            group(names.iter().map(|&(n, a)| (n.to_string(), a)))
                .into_iter()
                .map(|g| (g.picture, g.air, g.count))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            of(&[("tank", false), ("jet", true), ("tank", false)]),
            [("tank".to_string(), false, 2), ("jet".to_string(), true, 1)]
        );
        assert!(of(&[]).is_empty());
    }

    #[test]
    fn first_frame_leaves_the_next_one_out() {
        // Two 2x2 shapes with an empty column between them.
        let (w, h) = (6, 3);
        let mut rgba = vec![0; w * h * 4];
        for (x, y) in [(1, 0), (2, 0), (1, 1), (2, 1), (4, 0), (5, 0)] {
            rgba[(y * w + x) * 4..][..4].fill(255);
        }
        let s = first_frame(&rgba, (w as u32, h as u32)).unwrap();
        assert_eq!((s.w, s.h), (2, 2));
        assert!(first_frame(&vec![0; 64], (4, 4)).is_none());
    }
}

/// The enemy on a sheet's first frame, for the launcher: its size and
/// straight-alpha pixels.
pub fn enemy_picture(png: &[u8]) -> Option<(u32, u32, Vec<[u8; 4]>)> {
    let image = Image::from_bytes(png).ok()?;
    let s = first_frame(image.pixels(), image.dimensions())?;
    let straight = |p: &[f32; 4]| {
        let c = |v: f32| (v / p[3].max(1.0 / 255.0) * 255.0).min(255.0) as u8;
        [c(p[0]), c(p[1]), c(p[2]), (p[3] * 255.0) as u8]
    };
    Some((s.w, s.h, s.px.iter().map(straight).collect()))
}
