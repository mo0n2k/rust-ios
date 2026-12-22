/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The controller's side of the game (see `gamepad.rs`): cycling the build
//! bar, selecting built towers by direction, moving a zoomed map, putting back
//! a dragged tower, and noticing that the base is hit.
//!
//! Game state used, besides what the parent module and [keep_placing] list:
//! - CRoom: +0xe4 the first portal of a pair being placed.
//! - The bases are the vector at 0x47ed30; CBase +0x5c its health (float).
//! - CMap::OnMousePress, MoveMap and OnReleaseMove are what a finger dragging
//!   the map calls, so its limits are the game's own.

use super::{keep_placing, read_i32, read_u32, read_u8};
use crate::abi::{CallFromHost, GuestFunction};
use crate::gamepad::{Dir, LINK};
use crate::mem::{MutPtr, Ptr};
use crate::window::{Event, FingerId};
use crate::Environment;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MAP_ON_MOUSE_PRESS: u32 = 0x108650;
const MAP_ON_RELEASE_MOVE: u32 = 0x1086a4;
const MAP_MOVE: u32 = 0x109a88;
const ROOM_CANCEL_MINE_BUILDING: u32 = 0xd90f4;
const ROOM_CANCEL_PORTAL_BUILDING: u32 = 0xd4270;
const BASES: u32 = 0x47ed30;

/// How long the game may take to get to a button press.
const MAX_WAIT: Duration = Duration::from_millis(1200);

struct State {
    /// The place in the build bar last picked with the controller.
    last: usize,
    /// Parts of a point not moved yet.
    rest: (f32, f32),
    /// When the bases were last looked at, which ones, and their health.
    looked: Option<Instant>,
    bases: (u32, u32, u32),
    health: f32,
}
static STATE: Mutex<State> = Mutex::new(State {
    last: 0,
    rest: (0.0, 0.0),
    looked: None,
    bases: (0, 0, 0),
    health: 0.0,
});

/// Called before each round of event handling. Does nothing until a
/// controller is used.
pub fn tick(env: &mut Environment) {
    if !LINK.lock().unwrap().used {
        return;
    }
    let playing = super::room(env).filter(|&room| !super::pause_open(env, room));
    watch_bases(env, playing);
    let idle = playing.is_some() && !super::busy();
    let (cycle, select, scroll, scrolling, at) = {
        let mut link = LINK.lock().unwrap();
        link.level = playing.is_some();
        if playing.is_none() || link.asked.is_some_and(|t| t.elapsed() > MAX_WAIT) {
            (link.cycle, link.select, link.asked) = (0, None, None);
        }
        let (cycle, select) = if idle {
            (std::mem::take(&mut link.cycle), link.select.take())
        } else {
            (0, None)
        };
        let scroll = std::mem::take(&mut link.scroll);
        (cycle, select, scroll, link.scrolling, link.at)
    };
    if let Some(room) = playing {
        if cycle != 0 {
            pick_next(env, room, cycle);
        } else if let Some(dir) = select {
            select_next(env, room, dir, at);
        }
    }
    let menu = super::open_room(env).is_none();
    crate::frameworks::uikit::ui_touch::pad::scroll(env, at, scroll, menu && scrolling);
    if let Some(room) = playing.filter(|_| scrolling) {
        pan(env, room, scroll);
    }
}

fn pick_next(env: &mut Environment, room: u32, by: i32) {
    let money = read_i32(env, room + 0x4bc);
    let picked = read_u32(env, room + 0x484);
    // The shortcuts reach nine towers.
    let kinds: Vec<u32> = super::dock(env, room).iter().map(|b| b.1).take(9).collect();
    let can: Vec<bool> = kinds
        .iter()
        .map(|&kind| kind != 0 && read_i32(env, kind + 0x3c) <= money)
        .collect();
    let now = kinds.iter().position(|&kind| picked != 0 && kind == picked);
    let last = STATE.lock().unwrap().last;
    if let Some(i) = next_in_bar(&can, now, last, by) {
        STATE.lock().unwrap().last = i;
        if let Some(action) = super::action(&format!("tower_{}", i + 1)) {
            super::run(env, action);
        }
    }
}

/// The place `by` steps from the picked one, over the towers the player can
/// pay for. With none picked, the last one comes first.
fn next_in_bar(can: &[bool], now: Option<usize>, last: usize, by: i32) -> Option<usize> {
    let n = can.len() as i32;
    let step = by.signum();
    if n == 0 || step == 0 {
        return None;
    }
    let mut at = now.unwrap_or(last.min(can.len() - 1)) as i32;
    if now.is_none() {
        at -= step;
    }
    let mut found = None;
    for _ in 0..by.abs().min(n) {
        for _ in 0..n {
            at = (at + step).rem_euclid(n);
            if can[at as usize] {
                found = Some(at as usize);
                break;
            }
        }
    }
    found.filter(|_| found != now)
}

fn select_next(env: &mut Environment, room: u32, dir: Dir, at: (f32, f32)) {
    // A tap on the map would build the picked tower.
    if [0xa0, 0xd0, 0xe4, 0xe8, 0x484]
        .iter()
        .any(|o| read_u32(env, room + o) != 0)
    {
        return;
    }
    let selected = super::selected(env, room).map(|s| s.1);
    let mut from = (at.0 * super::SCREEN_W, at.1 * super::SCREEN_H);
    let mut others = Vec::new();
    for tower in super::towers(env) {
        let p = super::tower_on_screen(env, room, tower);
        if Some(tower) == selected {
            from = p;
        } else if (8.0..=1016.0).contains(&p.0) && (34.0..=690.0).contains(&p.1) {
            // Not under the bars or off the screen, where a tap would miss.
            others.push(p);
        }
    }
    if let Some((x, y)) = nearest(from, dir, &others) {
        super::tap(x, y);
        LINK.lock().unwrap().move_to = Some((x / super::SCREEN_W, y / super::SCREEN_H));
    }
}

/// The closest point roughly in a direction: being off to the side counts
/// double.
fn nearest(from: (f32, f32), dir: Dir, points: &[(f32, f32)]) -> Option<(f32, f32)> {
    let (dx, dy) = dir.vector();
    let far = |p: &(f32, f32)| {
        let (x, y) = (p.0 - from.0, p.1 - from.1);
        let (along, side) = (x * dx + y * dy, (x * dy - y * dx).abs());
        (along > 4.0 && side <= along * 2.0).then_some(along + side * 2.0)
    };
    points
        .iter()
        .filter_map(|p| Some((far(p)?, *p)))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, p)| p)
}

/// Moves the level's map as a finger dragging it by this many points would.
fn pan(env: &mut Environment, room: u32, by: (f32, f32)) {
    let (dx, dy) = {
        let rest = &mut STATE.lock().unwrap().rest;
        let sum = (rest.0 + by.0, rest.1 + by.1);
        *rest = (sum.0.fract(), sum.1.fract());
        (sum.0 as i32, sum.1 as i32)
    };
    let map = read_u32(env, room + 0xc);
    // Like the game: not while a tower's panel is open, nor with a finger down.
    if (dx, dy) == (0, 0)
        || map == 0
        || read_u8(env, room + 0x34c) & 1 != 0
        || super::selected(env, room).is_some()
    {
        return;
    }
    let locked = read_u8(env, map + 0x1a);
    let map_ptr: MutPtr<u8> = Ptr::from_bits(map);
    let (x, y) = (512i32, 384i32);
    let call = |at: u32| GuestFunction::from_addr_with_thumb_bit(at | 1);
    let () = call(MAP_ON_MOUSE_PRESS).call_from_host(env, (map_ptr, x, y));
    let () = call(MAP_MOVE).call_from_host(env, (map_ptr, dx, dy, x, y));
    let () = call(MAP_ON_RELEASE_MOVE).call_from_host(env, (map_ptr, x, y));
    env.mem.write(map_ptr + 0x1a, locked);
}

/// Called for every touch before the game gets it: B pressed during a drag
/// puts back what was dragged, and then the finger lifts.
pub fn before_touch(env: &mut Environment, event: &Event) {
    let Event::TouchesUp(map) = event else {
        return;
    };
    if !map.contains_key(&FingerId::VirtualCursor)
        || !std::mem::take(&mut LINK.lock().unwrap().drop)
    {
        return;
    }
    let Some(room) = super::room(env) else {
        return;
    };
    let room_ptr: MutPtr<u8> = Ptr::from_bits(room);
    let call = |at: u32| GuestFunction::from_addr_with_thumb_bit(at | 1);
    if read_u32(env, room + 0xa0) != 0 {
        let () = call(super::ROOM_CANCEL_TOWER_BUILDING).call_from_host(env, (room_ptr,));
        keep_placing::put_back(env, room);
    } else if read_u32(env, room + 0xd0) != 0 {
        let () = call(ROOM_CANCEL_MINE_BUILDING).call_from_host(env, (room_ptr,));
        keep_placing::put_back(env, room);
    } else if read_u32(env, room + 0xe8) != 0 || read_u32(env, room + 0xe4) != 0 {
        let () = call(ROOM_CANCEL_PORTAL_BUILDING).call_from_host(env, (room_ptr, 1u32, 1u32));
        keep_placing::put_back(env, room);
    }
}

/// Asks for a vibration when the bases lost health since the last look.
fn watch_bases(env: &Environment, room: Option<u32>) {
    let mut st = STATE.lock().unwrap();
    if st
        .looked
        .is_some_and(|t| t.elapsed() < Duration::from_millis(150))
    {
        return;
    }
    st.looked = Some(Instant::now());
    let Some(room) = room else {
        return;
    };
    let (begin, end) = (read_u32(env, BASES), read_u32(env, BASES + 4));
    if begin == 0 || end < begin || end - begin > 4 * 256 {
        return;
    }
    let health: f32 = (begin..end)
        .step_by(4)
        .map(|slot| read_u32(env, slot))
        .filter(|&base| base != 0)
        .map(|base| f32::from_bits(read_u32(env, base + 0x5c)).max(0.0))
        .sum();
    if st.bases == (room, begin, end) && health < st.health - 0.01 {
        LINK.lock().unwrap().rumble = true;
    }
    st.bases = (room, begin, end);
    st.health = health;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bumpers_skip_what_costs_too_much() {
        let can = [true, false, true, true];
        assert_eq!(next_in_bar(&can, Some(0), 0, 1), Some(2));
        assert_eq!(next_in_bar(&can, Some(0), 0, -1), Some(3));
        assert_eq!(next_in_bar(&can, Some(3), 0, 2), Some(2));
        // Nothing picked: the last one again, or the next that can be paid.
        assert_eq!(next_in_bar(&can, None, 2, 1), Some(2));
        assert_eq!(next_in_bar(&can, None, 2, -1), Some(2));
        assert_eq!(next_in_bar(&can, None, 1, 1), Some(2));
        assert_eq!(next_in_bar(&can, None, 30, 1), Some(3));
        // Never the one already picked: that would put it back.
        assert_eq!(next_in_bar(&[true, false], Some(0), 0, 1), None);
        assert_eq!(next_in_bar(&[false, false], None, 0, 1), None);
        assert_eq!(next_in_bar(&[], None, 0, 1), None);
    }

    #[test]
    fn d_pad_goes_the_way_it_points() {
        let points = [
            (200.0, 100.0),
            (300.0, 110.0),
            (100.0, 300.0),
            (110.0, 90.0),
        ];
        let from = (100.0, 100.0);
        assert_eq!(nearest(from, Dir::Right, &points), Some((110.0, 90.0)));
        assert_eq!(nearest(from, Dir::Down, &points), Some((100.0, 300.0)));
        assert_eq!(nearest(from, Dir::Left, &points), None);
        assert_eq!(
            nearest((200.0, 100.0), Dir::Right, &points),
            Some((300.0, 110.0))
        );
    }
}
