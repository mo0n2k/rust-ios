/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Spice Bandits HD 1.14 only: keyboard shortcuts for gameplay.
//!
//! The game itself is C++ and only knows touches, so most shortcuts tap the
//! matching on-screen control, the way a finger would: the game keeps all its
//! own rules (prices, sounds, tutorials). Where a control moves around (the
//! sell and targeting buttons beside the selected tower) its position is read
//! from the game's tower panel. Shortcuts only act while a level is being
//! played (the room exists and is running); elsewhere they do nothing.
//!
//! Game state used (Spice Bandits HD 1.14 "Tower" binary):
//! - EAGLView (receiver of -drawView:) holds the CScene at the ivar offset
//!   stored at 0x47a7b4; CScene+0x10 is the CRoom of the level being played.
//! - CRoom: +0xc CMap, +0x2b8 CTowerPanel, +0x384 -> game state (>= 2: playing).
//! - CTowerPanel: +0x0/+0x4 tower position on screen, +0x5c CTower, +0x62
//!   visible, +0x2e0/+0x2e4 anchor of the buttons around the tower.
//! - The towers built are the vector at 0x47ed08; CTower +0x40 active,
//!   +0x70 position on the map, +0x194 being removed.

use crate::abi::{CallFromHost, GuestFunction};
use crate::hotkey_actions::ACTIONS;
use crate::mem::{ConstPtr, MutPtr, Ptr};
use crate::objc::{id, SEL};
use crate::Environment;
use crate::window::{Coords, Event, FingerId};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub mod keep_placing;
pub mod pad;

/// Index into [ACTIONS].
pub type Action = u8;

static ENABLED: AtomicBool = AtomicBool::new(false);
static DRAW_SEL: AtomicU32 = AtomicU32::new(0);
static VIEW: AtomicU32 = AtomicU32::new(0);
static BINDS: OnceLock<HashMap<String, Action>> = OnceLock::new();

/// Synthesized touches waiting for their time: (due, x, y, phase), with x
/// and y as fractions of the screen.
static PENDING: Mutex<Vec<(Instant, f32, f32, u8)>> = Mutex::new(Vec::new());

/// Keys pressed while an earlier one still taps, oldest first. Kept short, so
/// that spamming keys leaves nothing playing after the player stops.
static WAITING: Mutex<VecDeque<(Instant, Action)>> = Mutex::new(VecDeque::new());
const MAX_WAITING: usize = 2;
const MAX_WAIT: Duration = Duration::from_millis(1200);
/// Between two synthesized taps.
const TAP_GAP: Duration = Duration::from_millis(80);

struct Fingers {
    /// The player's own fingers (or mouse button) on the screen.
    own: Option<HashSet<FingerId>>,
    /// Where the synthesized finger is down, and when it last went up.
    tap: Option<Coords>,
    tap_ended: Option<Instant>,
}
static FINGERS: Mutex<Fingers> = Mutex::new(Fingers {
    own: None,
    tap: None,
    tap_ended: None,
});

// Game addresses (see the module comment).
const SCENE_IVAR_OFFSET: u32 = 0x47a7b4;
const TOWER_LIST: u32 = 0x47ed08;
/// CMap::GetPosInScreen(int&, int&, const float(&)[2])
const MAP_GET_POS_IN_SCREEN: u32 = 0x109f74;
/// CRoom::CancelTowerBuilding()
const ROOM_CANCEL_TOWER_BUILDING: u32 = 0xd90bc;

/// The game's screen, in points (landscape iPad).
const SCREEN_W: f32 = 1024.0;
const SCREEN_H: f32 = 768.0;

fn debug() -> bool {
    static D: OnceLock<bool> = OnceLock::new();
    *D.get_or_init(|| std::env::var("TOUCHHLE_HOTKEYS_DEBUG").is_ok_and(|v| v == "1"))
}

fn sel_bits(sel: SEL) -> u32 {
    let mut r = [0u32; 1];
    crate::abi::GuestArg::to_regs(sel, &mut r);
    r[0]
}

/// Called for Spice Bandits HD 1.14 only, once its code is checked.
pub fn install(objc: &crate::objc::ObjC) {
    if let Some(sel) = objc.lookup_selector("drawView:") {
        DRAW_SEL.store(sel_bits(sel), Ordering::Relaxed);
        ENABLED.store(true, Ordering::Relaxed);
        keep_placing::install(objc);
    }
}

/// True once Spice Bandits HD 1.14 is running.
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// The key of every action, in [ACTIONS] order.
fn keys() -> &'static [String] {
    static KEYS: OnceLock<Vec<String>> = OnceLock::new();
    KEYS.get_or_init(|| {
        let mut keys: Vec<String> = ACTIONS.iter().map(|a| a.1.to_string()).collect();
        if let Ok(spec) = std::env::var("TOUCHHLE_KEYBINDS") {
            for (id, key) in crate::hotkey_actions::parse(&spec) {
                if let Some(i) = ACTIONS.iter().position(|a| a.0 == id) {
                    keys[i] = crate::hotkey_actions::key_name(&key).to_string();
                }
            }
        }
        keys
    })
}

/// The action with this id.
pub fn action(id: &str) -> Option<Action> {
    ACTIONS.iter().position(|a| a.0 == id).map(|i| i as Action)
}

/// The key of one action ("" = none).
fn key_of(id: &str) -> &'static str {
    let i = ACTIONS.iter().position(|a| a.0 == id).unwrap();
    &keys()[i]
}

fn binds() -> &'static HashMap<String, Action> {
    BINDS.get_or_init(|| {
        let mut map = HashMap::new();
        for (i, key) in keys().iter().enumerate() {
            // keep_placing is held, not pressed: its own module watches it.
            if !key.is_empty() && ACTIONS[i].0 != keep_placing::ID {
                map.entry(key.to_lowercase()).or_insert(i as Action);
            }
        }
        map
    })
}

/// The action bound to an SDL key name, if any. Outside Spice Bandits only
/// the overlay keys work.
pub fn action_for_key(name: &str) -> Option<Action> {
    let name = crate::hotkey_actions::key_name(name).to_lowercase();
    let action = binds().get(&name).copied()?;
    let any_app = matches!(ACTIONS[action as usize].0, "perf_overlay" | "net_stats");
    (any_app || ENABLED.load(Ordering::Relaxed)).then_some(action)
}

/// Whether a key (as in [ACTIONS]) does anything.
pub fn is_bound(key: &str) -> bool {
    keys().iter().any(|k| k.eq_ignore_ascii_case(key))
}

/// Called for every message send: remembers the game's EAGLView.
pub fn on_message(env: &mut Environment, receiver: id, selector: SEL) {
    keep_placing::on_message(env, selector);
    let draw = DRAW_SEL.load(Ordering::Relaxed);
    if draw != 0 && sel_bits(selector) == draw {
        let mut r = [0u32; 1];
        crate::abi::GuestArg::to_regs(receiver, &mut r);
        VIEW.store(r[0], Ordering::Relaxed);
    }
}

/// Feeds due synthesized touches to the window. Called before each round
/// of event handling.
pub fn tick(env: &mut Environment) {
    pad::tick(env);
    crate::p2p::watch::tick(env);
    keep_placing::tick(env);
    play_waiting(env);
    let due: Vec<_> = {
        let mut pending = PENDING.lock().unwrap();
        if pending.is_empty() {
            return;
        }
        let now = Instant::now();
        let (due, wait) = pending.drain(..).partition(|p| p.0 <= now);
        *pending = wait;
        due
    };
    for (_, x, y, phase) in due {
        if debug() {
            let panel = room(env).map_or(0, |r| read_u32(env, r + 0x2b8));
            log!(
                "Hotkey touch {} at ({}, {}); panel vis {} 300 {} 304 {}",
                phase,
                x * SCREEN_W,
                y * SCREEN_H,
                read_u8(env, panel + 0x62),
                read_u32(env, panel + 0x300),
                f32::from_bits(read_u32(env, panel + 0x304))
            );
        }
        env.window_mut().queue_fraction_touch(x, y, phase);
    }
}

/// A hotkey was pressed: runs it once the taps of earlier ones are done.
pub fn press(env: &mut Environment, action: Action) {
    match ACTIONS.get(action as usize) {
        None => return,
        // These two don't touch the game.
        Some(a) if matches!(a.0, "perf_overlay" | "net_stats") => return run(env, action),
        Some(a) if !crate::p2p::watch::allow_key(a.0) => return,
        Some(_) => (),
    }
    queue_press(&mut WAITING.lock().unwrap(), action, Instant::now());
    play_waiting(env);
}

/// A key waits only once, and the newest keys win.
fn queue_press(waiting: &mut VecDeque<(Instant, Action)>, action: Action, now: Instant) {
    waiting.retain(|w| w.1 != action);
    while waiting.len() >= MAX_WAITING {
        waiting.pop_front();
    }
    waiting.push_back((now, action));
}

/// Whether something touches the screen or is about to.
fn busy() -> bool {
    let fingers = FINGERS.lock().unwrap();
    fingers.tap.is_some()
        || fingers.own.as_ref().is_some_and(|o| !o.is_empty())
        || fingers.tap_ended.is_some_and(|t| t.elapsed() < TAP_GAP)
        || !PENDING.lock().unwrap().is_empty()
}

/// Runs waiting keys while nothing is touching the screen. They look at the
/// game only now, so each one sees what the key before it did.
fn play_waiting(env: &mut Environment) {
    loop {
        {
            let mut waiting = WAITING.lock().unwrap();
            waiting.retain(|w| w.0.elapsed() < MAX_WAIT);
            if waiting.is_empty() || busy() {
                return;
            }
        }
        if crate::frameworks::uikit::typing(env) {
            WAITING.lock().unwrap().clear();
            return;
        }
        let Some((_, action)) = WAITING.lock().unwrap().pop_front() else {
            return;
        };
        run(env, action);
    }
}

/// Called for every touch before the game gets it; false drops it. The player
/// always wins: touching the screen ends the hotkeys' taps, because the game
/// takes two fingers for a pinch and ignores clicks during one.
pub fn allow_touch(env: &mut Environment, event: &Event) -> bool {
    pad::before_touch(env, event);
    if !crate::p2p::watch::allow_touch(env, event) {
        return false;
    }
    let (Event::TouchesDown(map) | Event::TouchesMove(map) | Event::TouchesUp(map)) = event else {
        return true;
    };
    let mut fingers = FINGERS.lock().unwrap();
    if let Some(&coords) = map.get(&FingerId::Hotkey) {
        let own = fingers.own.as_ref().is_some_and(|o| !o.is_empty());
        return match event {
            Event::TouchesDown(_) if own => false,
            Event::TouchesDown(_) => {
                fingers.tap = Some(coords);
                true
            }
            Event::TouchesUp(_) => {
                fingers.tap_ended = Some(Instant::now());
                fingers.tap.take().is_some()
            }
            _ => fingers.tap.is_some(),
        };
    }
    let own = fingers.own.get_or_insert_with(HashSet::new);
    match event {
        Event::TouchesDown(_) => own.extend(map.keys()),
        Event::TouchesUp(_) => own.retain(|f| !map.contains_key(f)),
        _ => (),
    }
    if matches!(event, Event::TouchesDown(_)) {
        let tap = fingers.tap.take();
        drop(fingers);
        PENDING.lock().unwrap().clear();
        WAITING.lock().unwrap().clear();
        if let Some(coords) = tap {
            let up = Event::TouchesUp(HashMap::from([(FingerId::Hotkey, coords)]));
            crate::frameworks::uikit::ui_touch::handle_event(env, up);
        }
    }
    true
}

/// Tap the game screen at (x, y) points: a press now, the release a little
/// later (the game reads touches once a frame and needs to see both).
fn tap(x: f32, y: f32) {
    tap_after(x, y, 0);
}

/// [tap], at least `wait_ms` after the previous synthesized touch ends.
fn tap_after(x: f32, y: f32, wait_ms: u64) {
    let (fx, fy) = (x / SCREEN_W, y / SCREEN_H);
    let mut pending = PENDING.lock().unwrap();
    let now = Instant::now();
    let start = pending
        .iter()
        .map(|p| p.0 + TAP_GAP + Duration::from_millis(wait_ms))
        .max()
        .map_or(now, |t| t.max(now));
    pending.push((start, fx, fy, 0));
    pending.push((start + Duration::from_millis(150), fx, fy, 2));
}

pub(crate) fn read_u32(env: &Environment, addr: u32) -> u32 {
    if addr < 0x1000 {
        return 0;
    }
    env.mem.read(Ptr::<u32, false>::from_bits(addr))
}
fn read_i32(env: &Environment, addr: u32) -> i32 {
    read_u32(env, addr) as i32
}
pub(crate) fn read_u8(env: &Environment, addr: u32) -> u8 {
    if addr < 0x1000 {
        return 0;
    }
    env.mem.read(Ptr::<u8, false>::from_bits(addr))
}

fn read_cstr(env: &Environment, addr: u32) -> String {
    let mut s = String::new();
    for i in 0..32 {
        match read_u8(env, addr.wrapping_add(i)) {
            0 => break,
            c => s.push(c as char),
        }
    }
    s
}

/// The game's CScene.
pub(crate) fn scene(env: &Environment) -> Option<u32> {
    let view = VIEW.load(Ordering::Relaxed);
    if view == 0 {
        return None;
    }
    let offset = read_u32(env, SCENE_IVAR_OFFSET);
    (offset != 0 && offset <= 0x1000).then_some(view + offset)
}

/// The CRoom of the level that is open, even before it starts or after it
/// ends.
pub(crate) fn open_room(env: &Environment) -> Option<u32> {
    let room = read_u32(env, scene(env)? + 0x10);
    (room != 0).then_some(room)
}

/// The CRoom of the level being played, if one is running.
fn room(env: &Environment) -> Option<u32> {
    let room = open_room(env)?;
    let state = read_u32(env, room + 0x384);
    if state == 0 || read_u32(env, state) < 2 {
        return None;
    }
    Some(room)
}

/// Keeps a level zoomed in once the mouse wheel stops. The game itself slides
/// back to its normal size as soon as the fingers lift: lifting them sets
/// CMap (CRoom +0xc) +0x1be, which starts that on the next frame.
pub fn keep_level_zoom(env: &mut Environment) {
    if let Some(room) = room(env) {
        let map = read_u32(env, room + 0xc);
        if map != 0 {
            env.mem.write(MutPtr::<u8>::from_bits(map + 0x1be), 0);
        }
    }
}

/// The pause menu (CRoom +0x390) is open while CPauseScreen +0x8 > 0.
pub(crate) fn pause_open(env: &Environment, room: u32) -> bool {
    let pause = read_u32(env, room + 0x390);
    pause != 0 && f32::from_bits(read_u32(env, pause + 8)) > 0.0
}

/// The current wave (0 before the first) and how many there are, while a
/// level is open (its end screen too). CRoom starts with its vector of waves,
/// and +0x238 is the number of the newest one launched.
pub fn waves(env: &Environment) -> Option<(u32, u32)> {
    let room = open_room(env)?;
    let (begin, end) = (read_u32(env, room), read_u32(env, room + 4));
    let total = end.saturating_sub(begin) / 4;
    Some((read_u32(env, room + 0x238), total))
}

/// The selected tower and its panel, if the tower panel is open.
pub(crate) fn selected(env: &Environment, room: u32) -> Option<(u32, u32)> {
    let panel = read_u32(env, room + 0x2b8);
    if panel == 0 || read_u8(env, panel + 0x62) & 1 == 0 {
        return None;
    }
    let tower = read_u32(env, panel + 0x5c);
    (tower != 0).then_some((panel, tower))
}

/// The build bar's buttons, left to right: (button, its tower type). CRoom
/// +0x2bc..+0x2c0 lists them (CRoom::InitTowerButtons); a button has its
/// left and top edge at +0x0/+0x4 and its tower type at +0x8, which CRoom
/// +0x484 holds while that tower is picked.
fn dock(env: &Environment, room: u32) -> Vec<(u32, u32)> {
    let (begin, end) = (read_u32(env, room + 0x2bc), read_u32(env, room + 0x2c0));
    if begin == 0 || end < begin || end - begin > 4 * 32 {
        return Vec::new();
    }
    (begin..end)
        .step_by(4)
        .map(|p| read_u32(env, p))
        .filter(|&b| b != 0)
        .map(|b| (b, read_u32(env, b + 8)))
        .collect()
}

fn tap_dock_button(env: &Environment, btn: u32) {
    let (x, y) = (read_i32(env, btn), read_i32(env, btn + 4));
    tap(x as f32 + 31.0, y as f32 + 29.0);
}

/// The player's built towers, in build order.
pub(crate) fn towers(env: &Environment) -> Vec<u32> {
    let (begin, end) = (read_u32(env, TOWER_LIST), read_u32(env, TOWER_LIST + 4));
    if begin == 0 || end < begin || end - begin > 4 * 1000 {
        return Vec::new();
    }
    (begin..end)
        .step_by(4)
        .map(|p| read_u32(env, p))
        .filter(|&t| t != 0 && read_u8(env, t + 0x40) & 1 != 0 && read_u8(env, t + 0x194) & 1 == 0)
        .collect()
}

/// Where a tower is on screen, in points.
fn tower_on_screen(env: &mut Environment, room: u32, tower: u32) -> (f32, f32) {
    let map: ConstPtr<u8> = Ptr::from_bits(read_u32(env, room + 0xc));
    let out: MutPtr<i32> = env.mem.alloc(8).cast();
    let f = GuestFunction::from_addr_with_thumb_bit(MAP_GET_POS_IN_SCREEN | 1);
    let pos: ConstPtr<f32> = Ptr::from_bits(tower + 0x70);
    let () = f.call_from_host(env, (map, out, out + 1, pos));
    let (x, y) = (env.mem.read(out), env.mem.read(out + 1));
    env.mem.free(out.cast());
    (x as f32, y as f32)
}

fn run(env: &mut Environment, action: Action) {
    let Some(&(name, ..)) = ACTIONS.get(action as usize) else {
        return;
    };
    match name {
        "perf_overlay" => return perf_overlay_cycle(),
        "net_stats" => return net_stats_cycle(),
        _ => (),
    }
    let Some(room) = room(env) else {
        if debug() {
            let view = VIEW.load(Ordering::Relaxed);
            let off = read_u32(env, SCENE_IVAR_OFFSET);
            let room = if view != 0 {
                read_u32(env, view + off + 0x10)
            } else {
                0
            };
            let state = if room != 0 {
                read_u32(env, room + 0x384)
            } else {
                0
            };
            let st = if state != 0 { read_u32(env, state) } else { 0 };
            log!(
                "Hotkey {}: not in a level (view {:#x} off {:#x} room {:#x} state {:#x} = {})",
                name,
                view,
                off,
                room,
                state,
                st
            );
        }
        return;
    };
    if debug() {
        dump(env, room, name);
    }
    // The pause menu covers the level: only the keys that close it work then.
    // The "menu" button top right opens and closes it.
    if pause_open(env, room) {
        if matches!(name, "pause" | "cancel") {
            tap(1004.0, 15.0);
        }
        return;
    }
    let sel = selected(env, room);
    match name {
        "cancel" => {
            if keep_placing::put_back_own(env, room).is_some() {
                return;
            }
            let picked = read_u32(env, room + 0x484);
            if read_u32(env, room + 0xa0) != 0 {
                // A tower being dragged onto the map.
                let f = GuestFunction::from_addr_with_thumb_bit(ROOM_CANCEL_TOWER_BUILDING | 1);
                let room_ptr: MutPtr<u8> = Ptr::from_bits(room);
                let () = f.call_from_host(env, (room_ptr,));
            } else if let Some(&(btn, ..)) = dock(env, room)
                .iter()
                .find(|b| picked != 0 && b.1 == picked)
            {
                // A tower picked from the build bar: tapping it again puts
                // it back.
                tap_dock_button(env, btn);
            } else if let Some((panel, _)) = sel {
                // CTowerPanel::SetVisible(false)
                env.mem.write(Ptr::<u8, true>::from_bits(panel + 0x62), 0);
            } else {
                tap(1004.0, 15.0);
            }
        }
        n if n.starts_with("tower_") => {
            let i: usize = n[6..].parse::<usize>().unwrap() - 1;
            let dock = dock(env, room);
            if let Some(&(btn, kind)) = dock.get(i) {
                if keep_placing::put_back_own(env, room) == Some(kind) {
                    return;
                }
                // Another tower is picked: the game's first tap on a new
                // button only puts the old one back, so put it back first
                // and then pick the new one, in one key press. The same
                // number again just puts the tower back.
                let picked = read_u32(env, room + 0x484);
                if picked != 0 && picked != kind {
                    if read_u32(env, room + 0xa0) != 0 {
                        let f = GuestFunction::from_addr_with_thumb_bit(
                            ROOM_CANCEL_TOWER_BUILDING | 1,
                        );
                        let room_ptr: MutPtr<u8> = Ptr::from_bits(room);
                        let () = f.call_from_host(env, (room_ptr,));
                    }
                    if let Some(&(old, _)) = dock.iter().find(|b| b.1 == picked) {
                        tap_dock_button(env, old);
                    }
                }
                tap_dock_button(env, btn);
            }
        }
        "prev_tower" | "next_tower" => {
            let list = towers(env);
            if list.is_empty() {
                return;
            }
            let cur = sel.and_then(|(_, t)| list.iter().position(|&x| x == t));
            let n = list.len();
            let i = match (cur, name) {
                (Some(c), "next_tower") => (c + 1) % n,
                (Some(c), _) => (c + n - 1) % n,
                (None, "next_tower") => 0,
                (None, _) => n - 1,
            };
            let (x, y) = tower_on_screen(env, room, list[i]);
            tap(x, y);
        }
        "upgrade" | "upgrade_2" => {
            // The upgrades panel at the bottom right: one "upgrade" button
            // at the bottom, or two stacked when the tower can branch
            // (CTowerPanel +0x2b4 set). U takes the bottom (first) one, I
            // the top (second) one; with a single choice both take it.
            if let Some((panel, _)) = sel {
                let two = read_u8(env, panel + 0x2b4) != 0;
                if name == "upgrade_2" && two {
                    tap(860.0, 582.0);
                } else {
                    tap(856.0, 690.0);
                }
            }
        }
        "sell" => {
            // The "$" button, placed from the anchor the panel keeps on
            // screen, then the "Confirm selling" button it brings up beside
            // it (on the left, or on the right when CTowerPanel +0x2ec is 0).
            // CTowerPanel +0x300 is 2 while that confirm button is up.
            if let Some((panel, _)) = sel {
                let ax = read_i32(env, panel + 0x2e0) as f32;
                let ay = read_i32(env, panel + 0x2e4) as f32;
                let confirm_x = if read_u8(env, panel + 0x2ec) & 1 != 0 {
                    ax - 34.0
                } else {
                    ax + 128.0
                };
                if read_u32(env, panel + 0x300) == 2 {
                    tap(confirm_x, ay + 37.0);
                } else {
                    tap(ax + 47.0, ay + 36.0);
                    tap_after(confirm_x, ay + 37.0, 700);
                }
            }
        }
        "target" => {
            // The W / S / F buttons under the tower: weakest, strongest,
            // fastest. CTower +0x6c points at the current mode's name.
            if let Some((panel, tower)) = sel {
                let mode = read_cstr(env, read_u32(env, tower + 0x6c));
                let dx = match mode.as_str() {
                    "weakest" => 1.0,    // -> strongest
                    "strongest" => 70.0, // -> fastest
                    _ => -71.0,          // -> weakest
                };
                let tx = read_i32(env, panel) as f32;
                let ty = read_i32(env, panel + 4) as f32;
                tap(tx + dx, ty + 90.0);
            }
        }
        "speed" => tap(20.0, 15.0),
        // Tapping the wave bar sends the next wave early (the game counts
        // it as an "early wave").
        "next_wave" => tap(92.0, 15.0),
        n if n.starts_with("spell_") => {
            let i: f32 = n[6..].parse::<f32>().unwrap() - 1.0;
            tap(804.0 + 60.0 * i, 733.0);
        }
        "pause" => tap(1004.0, 15.0),
        // The magnifier button between the build bar and the magic items.
        "magic" => tap(728.0, 737.0),
        _ => {}
    }
}

fn perf_overlay_cycle() {
    crate::perf_overlay::cycle();
}

fn net_stats_cycle() {
    crate::p2p::cycle_net_stats();
}

fn dump(env: &mut Environment, room: u32, name: &str) {
    let panel = read_u32(env, room + 0x2b8);
    let pause = read_u32(env, room + 0x390);
    let mut s = format!(
        "Hotkey {}: room {:#x} state {} pause {:#x} open {} panel {:#x}",
        name,
        room,
        read_u32(env, read_u32(env, room + 0x384)),
        pause,
        f32::from_bits(read_u32(env, pause + 8)),
        panel
    );
    if panel != 0 {
        s += &format!(
            " vis {} tower {:#x} pos ({}, {}) anchor ({}, {}) 2ec {} 63 {} 300 {}",
            read_u8(env, panel + 0x62),
            read_u32(env, panel + 0x5c),
            read_i32(env, panel),
            read_i32(env, panel + 4),
            read_i32(env, panel + 0x2e0),
            read_i32(env, panel + 0x2e4),
            read_u8(env, panel + 0x2ec),
            read_u8(env, panel + 0x63),
            read_u32(env, panel + 0x300),
        );
        let tex = read_u32(env, panel + 0x68);
        if tex != 0 {
            s += &format!(
                " btn {}x{}",
                read_i32(env, tex + 8),
                read_i32(env, tex + 12)
            );
        }
    }
    s += &format!(
        " a0 {:#x} 484 {:#x} 33c {} 340 {} 344 {} 348 {}",
        read_u32(env, room + 0xa0),
        read_u32(env, room + 0x484),
        read_i32(env, room + 0x33c),
        read_i32(env, room + 0x340),
        read_i32(env, room + 0x344),
        read_i32(env, room + 0x348)
    );
    let b = read_u32(env, room + 0x2bc);
    let e = read_u32(env, room + 0x2c0);
    s += &format!(" dock {:#x}..{:#x}", b, e);
    let list = towers(env);
    s += &format!(" towers {}", list.len());
    for t in list.iter().take(4) {
        let (x, y) = tower_on_screen(env, room, *t);
        s += &format!(" [{:#x} at ({}, {})]", t, x, y);
    }
    log!("{}", s);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spammed_keys_do_not_pile_up() {
        let mut waiting = VecDeque::new();
        let now = Instant::now();
        let keys = |w: &VecDeque<(Instant, Action)>| w.iter().map(|w| w.1).collect::<Vec<_>>();
        for _ in 0..50 {
            queue_press(&mut waiting, 1, now);
        }
        assert_eq!(keys(&waiting), [1]);
        // Two different quick presses both count, in order.
        queue_press(&mut waiting, 2, now);
        assert_eq!(keys(&waiting), [1, 2]);
        for i in 0..50 {
            queue_press(&mut waiting, i % 7, now);
        }
        assert_eq!(keys(&waiting), [6, 0]);
    }
}
