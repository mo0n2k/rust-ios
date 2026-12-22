/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Damage numbers over the enemies (`TOUCHHLE_DAMAGE_NUMBERS=1`), from their
//! health dropping between two frames.

use super::{float, font, on, text_width, vector, Canvas, Picture, ROOM_CLOCK, ROOM_END};
use crate::hotkeys::{self, read_u32, read_u8};
use crate::Environment;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// std::vector<CCreep*>
const ENEMIES: u32 = 0x47ed54;
/// CCreep: its number, health, state (2 and 3: dying) and place on the map.
const ID: u32 = 0x138;
const HEALTH: u32 = 0x140;
const STATE: u32 = 0x170;
const PLACE: u32 = 0x190;
/// CRoom: the CMap, with the camera's scale and offset as in
/// CMap::GetPosInScreen, in points of a 1024x768 screen.
const ROOM_MAP: u32 = 0xc;
const MAP_SCALE: u32 = 0x19c;
const MAP_OFFSET: u32 = 0x128;

/// The most numbers on screen. The oldest make room for new ones.
const MOST: usize = 40;
/// Hits on one enemy within this time add up to one number.
const MERGE: Duration = Duration::from_millis(450);
const LIFE: Duration = Duration::from_millis(950);

struct Number {
    enemy: (u32, u32),
    amount: f32,
    born: Instant,
    /// On the map, so it follows the camera.
    place: (f32, f32),
    /// The picture, with the amount and text size it was made for.
    drawn: Option<(u32, u32, Picture)>,
}

#[derive(Default)]
struct State {
    level: (u32, u32),
    /// The health of every enemy, by address and number.
    health: HashMap<(u32, u32), f32>,
    numbers: Vec<Number>,
    camera: (f32, f32, f32),
    hidden: bool,
}

static NOW: Mutex<Option<State>> = Mutex::new(None);

/// One enemy as the game has it now.
struct Enemy {
    key: (u32, u32),
    health: f32,
    dying: bool,
    place: (f32, f32),
}

impl State {
    fn see(&mut self, enemies: &[Enemy], now: Instant) {
        let mut health = HashMap::with_capacity(enemies.len());
        for e in enemies {
            let left = if e.dying { 0.0 } else { e.health.max(0.0) };
            let before = self.health.get(&e.key).copied().unwrap_or(left);
            let lost = before - left;
            // Less than one point waits until there is more of it.
            if lost > 0.0 && lost < 1.0 && left > 0.0 {
                health.insert(e.key, before);
                continue;
            }
            health.insert(e.key, left);
            if lost > 0.0 {
                self.hit(e, lost, now);
            }
        }
        self.health = health;
        self.numbers
            .retain(|n| now.saturating_duration_since(n.born) < LIFE);
    }

    fn hit(&mut self, e: &Enemy, lost: f32, now: Instant) {
        let same = self
            .numbers
            .iter_mut()
            .find(|n| n.enemy == e.key && now.saturating_duration_since(n.born) < MERGE);
        if let Some(n) = same {
            n.amount += lost;
            n.place = e.place;
            return;
        }
        if self.numbers.len() >= MOST {
            self.numbers.remove(0);
        }
        self.numbers.push(Number {
            enemy: e.key,
            amount: lost,
            born: now,
            place: e.place,
            drawn: None,
        });
    }
}

pub fn update(env: &mut Environment) {
    static ON: OnceLock<bool> = OnceLock::new();
    if !hotkeys::enabled() || !*ON.get_or_init(|| on("TOUCHHLE_DAMAGE_NUMBERS")) {
        return;
    }
    let mut guard = NOW.lock().unwrap();
    let map = hotkeys::open_room(env).map(|room| (room, read_u32(env, room + ROOM_MAP)));
    let Some((room, map)) = map.filter(|m| m.1 != 0) else {
        *guard = None;
        return;
    };
    let clock = read_u32(env, room + ROOM_CLOCK);
    let st = guard.get_or_insert_with(State::default);
    if st.level.0 != room || clock < st.level.1 {
        *st = State::default();
    }
    st.level = (room, clock);
    st.hidden = read_u32(env, room + ROOM_END) != 0 || hotkeys::pause_open(env, room);
    st.camera = (
        float(env, map + MAP_SCALE),
        float(env, map + MAP_OFFSET),
        float(env, map + MAP_OFFSET + 4),
    );
    let enemies: Vec<Enemy> = vector(env, ENEMIES)
        .into_iter()
        .filter(|&e| e != 0)
        .map(|e| Enemy {
            key: (e, read_u32(env, e + ID)),
            health: float(env, e + HEALTH),
            dying: matches!(read_u8(env, e + STATE), 2 | 3),
            place: (float(env, e + PLACE), float(env, e + PLACE + 4)),
        })
        .collect();
    st.see(&enemies, Instant::now());
}

/// A place on the map in pixels of the view.
fn on_screen(place: (f32, f32), camera: (f32, f32, f32), view: (f32, f32)) -> (f32, f32) {
    let (scale, x, y) = camera;
    (
        (place.0 * scale + x) * view.0 / 1024.0,
        (place.1 * scale + y) * view.1 / 768.0,
    )
}

fn render(amount: u32, px: f32) -> Picture {
    let text = amount.to_string();
    let vm = font().v_metrics(rusttype::Scale::uniform(px));
    let edge = (px * 0.08).max(1.0);
    let w = text_width(&text, px) + edge * 2.0 + 2.0;
    let h = vm.ascent - vm.descent + edge * 2.0;
    let mut c = Canvas::new(w.ceil() as u32, h.ceil() as u32);
    let (x, y) = (edge + 1.0, edge + vm.ascent);
    for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
        c.text(&text, x + dx * edge, y + dy * edge, px, [0.0; 3], 0.8);
    }
    c.text(&text, x, y, px, [1.0, 0.86, 0.35], 1.0);
    c.into_picture()
}

pub fn pictures(view: (f32, f32), draw: &mut impl FnMut(&Picture, (f32, f32))) {
    let mut guard = NOW.lock().unwrap();
    let Some(st) = guard.as_mut().filter(|st| !st.hidden) else {
        return;
    };
    let now = Instant::now();
    for n in &mut st.numbers {
        let age = now.saturating_duration_since(n.born).as_secs_f32() / LIFE.as_secs_f32();
        let (x, y) = on_screen(n.place, st.camera, view);
        if age >= 1.0 || x < 0.0 || y < 0.0 || x > view.0 || y > view.1 {
            continue;
        }
        let amount = n.amount.round().max(1.0) as u32;
        // Bigger hits are a little larger.
        let size = 0.021 + 0.004 * (amount as f32).log10().min(4.0);
        let px = (view.1 * size).round().max(11.0) as u32;
        if n.drawn.as_ref().is_none_or(|d| (d.0, d.1) != (amount, px)) {
            n.drawn = Some((amount, px, render(amount, px as f32)));
        }
        let pic = &n.drawn.as_ref().unwrap().2;
        let at = (
            (x - pic.w as f32 / 2.0).round(),
            (y - view.1 * (0.03 + 0.035 * age) - pic.h as f32).round(),
        );
        let fade = ((1.0 - age) / 0.3).min(1.0);
        if fade >= 1.0 {
            draw(pic, at);
        } else {
            // Premultiplied, so fading scales all four channels.
            let rgba = pic.rgba.iter().map(|&v| (v as f32 * fade) as u8).collect();
            draw(&Picture { rgba, ..*pic }, at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enemy(id: u32, health: f32, dying: bool) -> Enemy {
        Enemy {
            key: (1, id),
            health,
            dying,
            place: (0.0, 0.0),
        }
    }

    fn amounts(st: &State) -> Vec<f32> {
        st.numbers.iter().map(|n| n.amount).collect()
    }

    #[test]
    fn quick_hits_add_up_and_later_ones_do_not() {
        let (mut st, t) = (State::default(), Instant::now());
        st.see(&[enemy(1, 100.0, false)], t);
        assert!(st.numbers.is_empty());
        st.see(&[enemy(1, 90.0, false)], t);
        st.see(&[enemy(1, 85.0, false)], t + MERGE / 2);
        assert_eq!(amounts(&st), [15.0]);
        st.see(&[enemy(1, 80.0, false)], t + MERGE);
        assert_eq!(amounts(&st), [15.0, 5.0]);
        st.see(&[], t + LIFE);
        assert_eq!(amounts(&st), [5.0]);
    }

    #[test]
    fn kills_count_what_was_left_and_escapes_nothing() {
        let (mut st, t) = (State::default(), Instant::now());
        st.see(&[enemy(1, 10.0, false), enemy(2, 10.0, false)], t);
        // One dies with damage to spare, the other leaves the map.
        st.see(&[enemy(1, -50.0, true)], t);
        st.see(&[enemy(1, -50.0, true)], t);
        assert_eq!(amounts(&st), [10.0]);
    }

    #[test]
    fn crumbs_wait_and_numbers_are_capped() {
        let (mut st, t) = (State::default(), Instant::now());
        st.see(&[enemy(1, 10.0, false)], t);
        st.see(&[enemy(1, 9.4, false)], t);
        assert!(st.numbers.is_empty());
        st.see(&[enemy(1, 8.8, false)], t);
        assert!((amounts(&st)[0] - 1.2).abs() < 0.01);
        let many = |h| {
            (0..100)
                .map(|i| enemy(i + 10, h, false))
                .collect::<Vec<_>>()
        };
        st.see(&many(9.0), t);
        st.see(&many(1.0), t);
        assert_eq!(st.numbers.len(), MOST);
    }

    #[test]
    fn numbers_follow_the_camera() {
        let view = (2048.0, 1536.0);
        assert_eq!(on_screen((10.0, 20.0), (1.0, 5.0, 6.0), view), (30.0, 52.0));
        assert_eq!(on_screen((10.0, 20.0), (2.0, 0.0, 0.0), view), (40.0, 80.0));
    }
}
