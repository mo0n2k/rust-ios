/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Keeps a joined player's enemies in step with the host's, smoothly.
//!
//! Each snapshot puts every enemy where the host has it. So that nobody sees
//! the step, an enemy is first drawn where it was, and the difference fades
//! out over the next moments. The game adds a fixed offset to every enemy's
//! position (its place across the road); the difference goes in there.
//!
//! Addresses and field offsets are those of the 1.14 binary.

use super::net::now_ms;
use crate::mem::{ConstPtr, MutPtr};
use crate::Environment;
use std::sync::Mutex;

/// std::vector<CCreep*>
const ENEMIES: u32 = 0x47ed54;
const ID: u32 = 0x138;
/// Position on the road, x and y.
const POS: u32 = 0x188;
/// Offset added to the position, x and y. Only set when an enemy appears.
const OFFSET: u32 = 0x1c8;
/// Copies of position plus offset that the game draws and aims with.
const COPIES: [u32; 3] = [0x4c, 0xc0, 0x190];
/// The difference shrinks to about a third in this time.
const FADE_MS: f64 = 350.0;
/// Farther than this (over a tile and a half) an enemy just jumps.
const TOO_FAR: f32 = 200.0;

pub struct Shown {
    enemy: u32,
    id: u32,
    at: [f32; 2],
}

struct Glide {
    enemy: u32,
    id: u32,
    /// What is in the enemy's offset now on top of the game's own value.
    extra: [f32; 2],
}

/// Enemies that are still fading, and when they were last moved on.
static GLIDES: Mutex<(Vec<Glide>, f64)> = Mutex::new((Vec::new(), 0.0));

fn word(env: &Environment, at: u32) -> u32 {
    env.mem.read(ConstPtr::<u32>::from_bits(at))
}

fn pair(env: &Environment, at: u32) -> [f32; 2] {
    [at, at + 4].map(|a| env.mem.read(ConstPtr::<f32>::from_bits(a)))
}

fn add(env: &mut Environment, at: u32, by: [f32; 2]) {
    let old = pair(env, at);
    for i in 0..2 {
        env.mem
            .write(MutPtr::<f32>::from_bits(at + 4 * i as u32), old[i] + by[i]);
    }
}

/// (object, id) of every enemy.
fn list(env: &Environment) -> Vec<(u32, u32)> {
    let (begin, end) = (word(env, ENEMIES), word(env, ENEMIES + 4));
    if begin == 0 || end < begin || end - begin > 4 * 4096 {
        return Vec::new();
    }
    (begin..end)
        .step_by(4)
        .map(|slot| word(env, slot))
        .filter(|&enemy| enemy != 0)
        .map(|enemy| (enemy, word(env, enemy + ID)))
        .collect()
}

/// In CBase::DoDamage: "bhi" past the part where a base with no health left
/// falls, and the same jump made unconditional.
const BASE_FALLS: (u32, u16, u16) = (0x763d2, 0xd81e, 0xe01e);

/// On a joined player's computer only the host's snapshots may fell a base.
/// Otherwise a base that falls here a moment early stays marked as fallen:
/// every enemy stops, or the match is lost here while the host plays on.
pub fn host_decides_bases(env: &mut Environment, on: bool) {
    let (at, original, skip) = BASE_FALLS;
    let (from, to) = if on { (original, skip) } else { (skip, original) };
    if env.mem.read(ConstPtr::<u16>::from_bits(at)) == from {
        env.mem.write(MutPtr::<u16>::from_bits(at), to);
        env.cpu.invalidate_cache_range(at, 2);
    }
}

/// How many bases have fallen.
pub fn fallen_bases(env: &Environment) -> usize {
    /// std::vector<CBase*>
    const BASES: u32 = 0x47ed30;
    const FALLEN: u32 = 0x6c;
    let (begin, end) = (word(env, BASES), word(env, BASES + 4));
    if begin == 0 || end < begin || end - begin > 4 * 256 {
        return 0;
    }
    (begin..end)
        .step_by(4)
        .map(|slot| word(env, slot))
        .filter(|&base| base != 0 && word(env, base + FALLEN) & 0xff == 1)
        .count()
}

/// Where every enemy is drawn now. Call before a snapshot is applied.
pub fn shown(env: &Environment) -> Vec<Shown> {
    list(env)
        .into_iter()
        .map(|(enemy, id)| {
            let (pos, offset) = (pair(env, enemy + POS), pair(env, enemy + OFFSET));
            Shown {
                enemy,
                id,
                at: [pos[0] + offset[0], pos[1] + offset[1]],
            }
        })
        .collect()
}

/// Draws every enemy where it was `before` the snapshot; [frame] then moves
/// it to its new place.
pub fn glide_from(env: &mut Environment, before: &[Shown]) {
    let now = list(env);
    let mut glides = GLIDES.lock().unwrap();
    let old = std::mem::take(&mut glides.0);
    for b in before {
        if !now.contains(&(b.enemy, b.id)) {
            continue;
        }
        let had = old
            .iter()
            .find(|g| (g.enemy, g.id) == (b.enemy, b.id))
            .map_or([0.0; 2], |g| g.extra);
        let (pos, offset) = (pair(env, b.enemy + POS), pair(env, b.enemy + OFFSET));
        let extra = step(b.at, [0, 1].map(|i| pos[i] + offset[i] - had[i]));
        let change = [0, 1].map(|i| extra[i] - had[i]);
        add(env, b.enemy + OFFSET, change);
        for copy in COPIES {
            add(env, b.enemy + copy, change);
        }
        if extra != [0.0; 2] {
            glides.0.push(Glide {
                enemy: b.enemy,
                id: b.id,
                extra,
            });
        }
    }
    glides.1 = now_ms();
}

/// The offset that keeps an enemy at `from` when its place is now `to`.
fn step(from: [f32; 2], to: [f32; 2]) -> [f32; 2] {
    let d = [from[0] - to[0], from[1] - to[1]];
    // Also false for a NaN.
    if d[0].hypot(d[1]) <= TOO_FAR {
        d
    } else {
        [0.0; 2]
    }
}

/// How much of the difference is left after `ms`.
fn fade(extra: [f32; 2], ms: f64) -> [f32; 2] {
    let left = extra.map(|v| v * (-ms / FADE_MS).exp() as f32);
    if left[0].hypot(left[1]) < 0.1 {
        [0.0; 2]
    } else {
        left
    }
}

/// Called for every frame the game shows.
pub fn frame(env: &mut Environment) {
    let mut glides = GLIDES.lock().unwrap();
    if glides.0.is_empty() {
        return;
    }
    let now = now_ms();
    let ms = now - glides.1;
    glides.1 = now;
    let alive = list(env);
    glides.0.retain_mut(|g| {
        if !alive.contains(&(g.enemy, g.id)) {
            return false;
        }
        let left = fade(g.extra, ms);
        add(env, g.enemy + OFFSET, [0, 1].map(|i| left[i] - g.extra[i]));
        g.extra = left;
        left != [0.0; 2]
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrections_fade_out() {
        let mut d = step([110.0, 50.0], [100.0, 50.0]);
        assert_eq!(d, [10.0, 0.0]);
        let mut frames = 0;
        while d != [0.0; 2] {
            let next = fade(d, 16.7);
            // Never more than half a pixel in a frame, and never the wrong way.
            assert!(next[0] < d[0] && d[0] - next[0] < 0.5);
            d = next;
            frames += 1;
        }
        assert!(frames < 120);
    }

    #[test]
    fn far_or_broken_positions_just_jump() {
        assert_eq!(step([0.0, 0.0], [300.0, 0.0]), [0.0; 2]);
        assert_eq!(step([f32::NAN, 0.0], [1.0, 0.0]), [0.0; 2]);
    }
}
