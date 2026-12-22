/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Hold a key (Shift by default) to keep placing the same tower.
//!
//! The game drops the picked tower at the end of every placement
//! (CRoom::EndTowerBuilding). While the key is held, the same tower is picked
//! again right after, by setting what tapping its build bar button sets
//! (CRoom::CheckTowerBuilding). Placing itself is left to the game, so prices,
//! rules and the multiplayer messages are the game's own.
//!
//! Every placement is noticed by the [hasUnlock:] message EndTowerBuilding
//! sends when the player lets go of a tower they can afford, however it was
//! picked (key, click or drag), and whether or not the spot turns out to be
//! allowed. Putting a tower back sends nothing, so that never picks it again.
//!
//! Game state used, besides what the parent module lists:
//! - CRoom: +0x10 CChat (+0x48 <= 1: open), +0x24 towers this player built,
//!   +0xa0 / +0xd0 / +0xe8 the tower / mine / portal being placed, +0xb8,
//!   +0xe0 and +0xf8 the same picked but not started, +0x2ac number of
//!   players, +0x2f0 result once the game has ended, +0x334 the tutorial,
//!   +0x344/+0x348 where the last touch began or ended, +0x34c finger down,
//!   +0x484 CTowerRes picked, +0x48c a press on the map has begun, +0x4bc money.
//! - CMap: +0x1a scrolling allowed, +0x1b a tower is picked, +0x168 grid shown.
//! - CTowerRes +0x3c price; CTower +0xf0 its CTowerRes.

use super::{debug, read_i32, read_u32, read_u8, sel_bits};
use crate::mem::Ptr;
use crate::objc::SEL;
use crate::Environment;
use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};
use std::sync::Mutex;

pub const ID: &str = "keep_placing";

/// The return address of EndTowerBuilding's [hasUnlock:].
const PLACED_LR: u32 = 0xcad53;

static UNLOCK_SEL: AtomicU32 = AtomicU32::new(0);
/// Which of the bound keys are down (there can be a left and a right one).
static HELD: AtomicU8 = AtomicU8::new(0);

/// A tower the player just let go of.
#[derive(Clone, Copy)]
struct Placed {
    room: u32,
    /// Its CTowerRes.
    kind: u32,
    /// The towers built before it.
    built: u32,
}

struct State {
    placed: Option<Placed>,
    /// The tower type picked by this module and not placed yet.
    picked: Option<u32>,
}
static STATE: Mutex<State> = Mutex::new(State {
    placed: None,
    picked: None,
});

pub fn install(objc: &crate::objc::ObjC) {
    if let Some(sel) = objc.lookup_selector("hasUnlock:") {
        UNLOCK_SEL.store(sel_bits(sel), Ordering::Relaxed);
    }
}

/// A key went down or up (SDL key name).
pub fn key(name: &str, down: bool) {
    let bound = super::key_of(ID);
    if bound.is_empty() || !bound.eq_ignore_ascii_case(crate::hotkey_actions::key_name(name)) {
        return;
    }
    let bit = if name.starts_with("Right ") { 2 } else { 1 };
    if down {
        HELD.fetch_or(bit, Ordering::Relaxed);
    } else {
        HELD.fetch_and(!bit, Ordering::Relaxed);
    }
}

/// The window lost the keyboard: the key may be let go of unseen.
pub fn release_keys() {
    HELD.store(0, Ordering::Relaxed);
}

/// Called for every message send, so cheap unless it is the one waited for.
pub fn on_message(env: &Environment, selector: SEL) {
    let sel = UNLOCK_SEL.load(Ordering::Relaxed);
    if sel == 0 || sel_bits(selector) != sel || env.cpu.regs()[crate::cpu::Cpu::LR] != PLACED_LR {
        return;
    }
    let room = env.cpu.regs()[4];
    let kind = read_u32(env, read_u32(env, room + 0xa0) + 0xf0);
    let mut state = STATE.lock().unwrap();
    state.picked = None;
    state.placed = (HELD.load(Ordering::Relaxed) != 0 && kind != 0).then(|| Placed {
        room,
        kind,
        built: read_u32(env, room + 0x24),
    });
}

/// Called before each round of event handling, outside the game's own code.
pub fn tick(env: &mut Environment) {
    let (placed, picked) = {
        let mut state = STATE.lock().unwrap();
        (state.placed.take(), state.picked)
    };
    if placed.is_none() && picked.is_none() {
        return;
    }
    let Some(room) = super::room(env) else {
        // The level is over: CRoom::GameEnd ended the placing.
        STATE.lock().unwrap().picked = None;
        return;
    };
    let held = HELD.load(Ordering::Relaxed) != 0
        && !super::pause_open(env, room)
        && !chat_open(env, room)
        && !crate::frameworks::uikit::typing(env);
    if let Some(Placed {
        room: placed_in,
        kind,
        built,
    }) = placed
    {
        // Dropped back on the build bar: the player changed their mind.
        let dropped = read_u32(env, room + 0x24) == built && on_bar(env, room);
        let again = held && placed_in == room && !dropped && can_pick(env, room, kind);
        if again {
            pick(env, room, kind);
            STATE.lock().unwrap().picked = Some(kind);
        }
        if debug() {
            log!(
                "Keep placing: held {} picked again {}; built {} money {}",
                held,
                again,
                read_u32(env, room + 0x24),
                read_u32(env, room + 0x4bc)
            );
        }
        return;
    }
    if !is_picked(env, room, picked.unwrap()) {
        // Being dragged, put back or swapped for another one by the player.
        STATE.lock().unwrap().picked = None;
    } else if !held && flag(env, room + 0x34c) == 0 && flag(env, room + 0x48c) == 0 {
        // The key is up. A press already begun on the map still counts.
        put_back(env, room);
    }
}

/// Puts back the tower if it was picked by this module. Returns its type.
pub fn put_back_own(env: &mut Environment, room: u32) -> Option<u32> {
    let kind = STATE.lock().unwrap().picked?;
    if !is_picked(env, room, kind) {
        return None;
    }
    put_back(env, room);
    Some(kind)
}

fn flag(env: &Environment, addr: u32) -> u8 {
    read_u8(env, addr) & 1
}

fn write_u8(env: &mut Environment, addr: u32, v: u8) {
    env.mem.write(Ptr::<u8, true>::from_bits(addr), v);
}

fn write_u32(env: &mut Environment, addr: u32, v: u32) {
    env.mem.write(Ptr::<u32, true>::from_bits(addr), v);
}

fn chat_open(env: &Environment, room: u32) -> bool {
    let chat = read_u32(env, room + 0x10);
    chat != 0 && read_u32(env, room + 0x2ac) >= 2 && read_u32(env, chat + 0x48) <= 1
}

fn is_picked(env: &Environment, room: u32, kind: u32) -> bool {
    read_u32(env, room + 0x484) == kind && flag(env, read_u32(env, room + 0xc) + 0x1b) != 0
}

/// Whether the game would let the player pick this tower now, with nothing
/// else picked. The tutorial decides itself which tower comes next.
fn can_pick(env: &Environment, room: u32, kind: u32) -> bool {
    let nothing_else = [0xa0, 0xd0, 0xe8, 0x484]
        .iter()
        .all(|o| read_u32(env, room + o) == 0)
        && flag(env, room + 0xe0) == 0
        && flag(env, room + 0xf8) == 0
        && flag(env, read_u32(env, room + 0xc) + 0x1b) == 0;
    nothing_else
        && read_u32(env, room + 0x2f0) == 0
        && read_u32(env, room + 0x334) == 0
        && read_u32(env, room + 0x4bc) as i32 >= read_u32(env, kind + 0x3c) as i32
        && super::dock(env, room).iter().any(|b| b.1 == kind)
}

/// Whether the last touch ended on the build bar.
fn on_bar(env: &Environment, room: u32) -> bool {
    let (x, y) = (read_i32(env, room + 0x344), read_i32(env, room + 0x348));
    super::dock(env, room)
        .iter()
        .any(|&(b, _)| (0..62).contains(&(x - read_i32(env, b))) && y >= read_i32(env, b + 4))
}

fn pick(env: &mut Environment, room: u32, kind: u32) {
    let map = read_u32(env, room + 0xc);
    write_u8(env, map + 0x168, 1);
    write_u8(env, map + 0x1b, 1);
    write_u32(env, room + 0x484, kind);
    write_u8(env, room + 0x48c, 0);
    write_u8(env, room + 0xb8, 0);
}

pub(super) fn put_back(env: &mut Environment, room: u32) {
    let map = read_u32(env, room + 0xc);
    write_u8(env, map + 0x168, 0);
    write_u8(env, map + 0x1b, 0);
    write_u8(env, map + 0x1a, 1);
    write_u32(env, room + 0x484, 0);
    write_u32(env, room + 0x344, -100i32 as u32);
    write_u32(env, room + 0x348, -100i32 as u32);
    write_u8(env, room + 0x48c, 0);
    write_u8(env, room + 0xb8, 0);
    STATE.lock().unwrap().picked = None;
}
