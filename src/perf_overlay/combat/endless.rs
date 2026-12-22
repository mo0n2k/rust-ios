/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Endless mode (`TOUCHHLE_ENDLESS=1`): after a level is won, waves keep
//! coming until it is lost. Single player only.
//!
//! The game wins a level in CRoom::CheckGameState, which calls
//! CRoom::GameEnd (stops the level) and then CWinLoseScreen::Open (gives
//! medals and XP and saves the win). With GameEnd left out, the win is saved
//! as always and the level goes on. Then [update] closes the win screen, adds
//! copies of the level's own later waves and raises the enemies' health.
//! Losing calls GameEnd as for a win and shows the win screen again, so the
//! loss is not recorded and nothing is saved twice.

use super::{font, text_width, Canvas};
use super::{on, swap_code, text_size, vector, Picture, ROOM_CLOCK, ROOM_END, ROOM_WIN_SCREEN};
use crate::abi::{CallFromHost, GuestFunction};
use crate::hotkeys::{self, read_u32};
use crate::mem::{MutPtr, MutVoidPtr};
use crate::Environment;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

/// In CheckGameState: the call of GameEnd(2) for a win, and nothing instead.
const WIN: (u32, [u16; 2], [u16; 2]) = (0xd32fc, [0xf005, 0xfe9a], [0xbf00, 0xbf00]);
/// The 1 (lost) for GameEnd, and a 2 (won) instead.
const LOSS: (u32, [u16; 1], [u16; 1]) = (0xd330a, [0x2101], [0x2102]);
/// "movs r1, #0" before Open(false), and a jump past that call instead.
const LOSS_SCREEN: (u32, [u16; 1], [u16; 1]) = (0xd3314, [0x2100], [0xe001]);

/// std::vector<CWave*>::push_back(CWave* const&)
const PUSH_WAVE: u32 = 0xda100;
/// CTextObject(std::string, float, t_color, float*, t_color, float*) and
/// CTextObject::setText(const char*, alignment)
const NEW_TEXT: u32 = 0x122178;
const SET_TEXT: u32 = 0x1224b4;
/// The colour of the numbers in the wave bar: four floats.
const NUMBER_COLOR: u32 = 0x47e470;

/// CRoom: the countdown of a timed level, the multiplier of the enemies'
/// health, the last wave launched, how many waves there are, the number of
/// players, the config and the tutorial.
const ROOM_TIMED: u32 = 0x94;
const ROOM_HEALTH: u32 = 0x9c;
const ROOM_WAVE: u32 = 0x238;
const ROOM_WAVES: u32 = 0x240;
const ROOM_PLAYERS: u32 = 0x2ac;
const ROOM_CONFIG: u32 = 0x2d4;
const ROOM_TUTORIAL: u32 = 0x334;
/// The config's kind of game: sudden death.
const SUDDEN_DEATH: u32 = 3;

/// CWave and its fields; see [copy_wave].
const WAVE_SIZE: u32 = 0x70;
const WAVE_ENEMIES: u32 = 0x18;
const WAVE_SOURCES: u32 = 0x24;
const WAVE_COLORS: u32 = 0x30;
const WAVE_DELAY: u32 = 0x3c;
const WAVE_NUMBER: u32 = 0x40;
const WAVE_KIND: u32 = 0x44;
const WAVE_BACK: u32 = 0x4c;
const WAVE_TEXT: u32 = 0x50;
const WAVE_COUNT: u32 = 0x5c;

/// Waves kept ready after the last one launched, as many as the preview shows.
const AHEAD: u32 = 3;
/// How much more health each endless wave has than the one before.
const GROWTH: f32 = 1.1;
const MOST_GROWTH: f32 = 20_000.0;

const FILE: &str = "spice-launcher-endless.json";

/// The level setup of the last win, 0 if the game has not said.
static LEVEL: AtomicU32 = AtomicU32::new(0);

/// The game reported a win on this level setup (`configid`).
pub fn level_is(config: u32) {
    LEVEL.store(config, Ordering::Relaxed);
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Stage {
    /// Not won yet.
    Playing,
    /// Won and going on. Holds the last wave added.
    Endless { added: u32 },
    /// Over, or not a level for this.
    Done,
}

struct Level {
    room: u32,
    clock: u32,
    stage: Stage,
    /// The level's own waves, and the multiplier of its enemies' health.
    own: u32,
    health: f32,
    reached: u32,
    best: u32,
    drawn: Option<(u32, String, Picture)>,
}

static NOW: Mutex<Option<Level>> = Mutex::new(None);

/// Which of a level's `own` waves (from 0) the endless wave `extra` (from 0)
/// copies: the second half, over and over.
fn source(own: u32, extra: u32) -> u32 {
    let first = own / 2;
    first + extra % (own - first).max(1)
}

/// How much more health the enemies of a wave have than the level's own.
fn growth(own: u32, wave: u32) -> f32 {
    GROWTH
        .powi(wave.saturating_sub(own).min(1000) as i32)
        .min(MOST_GROWTH)
}

fn write(env: &mut Environment, at: u32, v: u32) {
    env.mem.write(MutPtr::<u32>::from_bits(at), v);
}

/// Whether the win is to be left running, and whether a loss is to end as one.
fn set_code(env: &mut Environment, win: bool, loss: bool) -> bool {
    fn put<const N: usize>(
        env: &mut Environment,
        (at, game, ours): (u32, [u16; N], [u16; N]),
        on: bool,
    ) -> bool {
        let (from, to) = if on { (game, ours) } else { (ours, game) };
        swap_code(env, at, &from, &to) || swap_code(env, at, &to, &to)
    }
    let win = put(env, WIN, win);
    let a = put(env, LOSS, loss);
    let b = put(env, LOSS_SCREEN, loss);
    win && a && b
}

/// Memory from the game's own allocator, so that the game can free it.
fn alloc(env: &mut Environment, words: &[u32]) -> u32 {
    let at = env.mem.alloc(words.len() as u32 * 4).to_bits();
    for (i, &w) in words.iter().enumerate() {
        write(env, at + 4 * i as u32, w);
    }
    at
}

/// Writes a std::vector of these words.
fn write_vector(env: &mut Environment, at: u32, items: &[u32]) {
    if items.is_empty() {
        return;
    }
    let begin = alloc(env, items);
    let end = begin + 4 * items.len() as u32;
    write(env, at, begin);
    write(env, at + 4, end);
    write(env, at + 8, end);
}

/// A CTextObject like those of the game's own waves.
fn number_text(env: &mut Environment, number: u32) -> u32 {
    /// A std::string with the font's name. It is never freed: the string
    /// itself counts as one more user of its text than there are.
    static FONT: AtomicU32 = AtomicU32::new(0);
    if FONT.load(Ordering::Relaxed) == 0 {
        // Length, capacity, other users, then the text the string points to.
        const NAME: &[u8; 12] = b"Kautiva Pro\0";
        let mut words = vec![11, 11, 1];
        words.extend(
            NAME.chunks(4)
                .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])),
        );
        let text = alloc(env, &words) + 12;
        FONT.store(alloc(env, &[text]), Ordering::Relaxed);
    }
    let font = MutVoidPtr::from_bits(FONT.load(Ordering::Relaxed));
    let object = env.mem.alloc(0xa0);
    let none = MutVoidPtr::from_bits(alloc(env, &[0, 0]));
    let c = [0, 4, 8, 12].map(|i| u64::from(read_u32(env, NUMBER_COLOR + i)));
    let (rg, ba) = (c[0] | c[1] << 32, c[2] | c[3] << 32);
    let new = GuestFunction::from_addr_with_thumb_bit(NEW_TEXT | 1);
    let () = new.call_from_host(env, (object, font, 20.0f32, rg, ba, none, rg, ba, none));
    env.mem.free(none);
    let text = env.mem.alloc_and_write_cstr(number.to_string().as_bytes());
    let set = GuestFunction::from_addr_with_thumb_bit(SET_TEXT | 1);
    let () = set.call_from_host(env, (object, text, 0i32));
    env.mem.free(text.cast());
    object.to_bits()
}

/// A new wave like `from`, as CRoom::InitWaves makes them.
fn copy_wave(env: &mut Environment, from: u32, number: u32) -> u32 {
    let wave = alloc(env, &[0; WAVE_SIZE as usize / 4]);
    // An empty std::map: its first and last are its own header.
    write(env, wave + 0xc, wave + 4);
    write(env, wave + 0x10, wave + 4);
    let enemies = vector(env, from + WAVE_ENEMIES);
    write_vector(env, wave + WAVE_ENEMIES, &enemies);
    let sources = vector(env, from + WAVE_SOURCES);
    write_vector(env, wave + WAVE_SOURCES, &sources);
    // The coloured strips in the wave bar: a colour and a width each.
    let mut colors = vec![];
    for strip in vector(env, from + WAVE_COLORS) {
        let words = [0, 4, 8, 12, 16].map(|i| read_u32(env, strip + i));
        colors.push(alloc(env, &words));
    }
    write_vector(env, wave + WAVE_COLORS, &colors);
    for field in [WAVE_DELAY, WAVE_KIND, WAVE_BACK] {
        let v = read_u32(env, from + field);
        write(env, wave + field, v);
    }
    write(env, wave + WAVE_NUMBER, number);
    // Gaps (-1) are not enemies.
    let count = enemies.iter().filter(|&&e| e != u32::MAX).count();
    write(env, wave + WAVE_COUNT, count as u32);
    let text = number_text(env, number);
    write(env, wave + WAVE_TEXT, text);
    wave
}

/// Adds waves until enough are ready. Returns the last one.
fn add_waves(env: &mut Environment, room: u32, own: u32) -> Option<u32> {
    let push = GuestFunction::from_addr_with_thumb_bit(PUSH_WAVE | 1);
    let last = read_u32(env, room + ROOM_WAVE);
    let mut waves = vector(env, room);
    while (waves.len() as u32) < last.max(own) + AHEAD {
        let number = waves.len() as u32 + 1;
        let from = *waves.get(source(own, number - own - 1) as usize)?;
        let wave = copy_wave(env, from, number);
        let slot = MutPtr::<u32>::from_bits(alloc(env, &[wave]));
        let () = push.call_from_host(env, (MutVoidPtr::from_bits(room), slot));
        env.mem.free(slot.cast());
        write(env, room + ROOM_WAVES, number);
        waves.push(wave);
    }
    waves.last().copied()
}

/// Shows or hides the win screen.
fn win_screen(env: &mut Environment, room: u32, show: bool) {
    let screen = read_u32(env, room + ROOM_WIN_SCREEN);
    write(env, screen, if show { 0 } else { 3 });
    // How visible it is, and how long it has been fading.
    write(env, screen + 0x14, 0);
    write(env, screen + 0x18, 0);
}

/// Whether endless mode can work on this level.
fn suits(env: &Environment, room: u32) -> bool {
    let config = read_u32(env, room + ROOM_CONFIG);
    let waves = vector(env, room);
    let in_order = |(i, &w): (usize, &u32)| read_u32(env, w + WAVE_NUMBER) == i as u32 + 1;
    // Not a replay or a custom level: those end where their maker had them end.
    crate::records::not_progress().is_none()
        && read_u32(env, room + ROOM_PLAYERS) == 1
        && read_u32(env, room + ROOM_TUTORIAL) == 0
        && (config == 0 || read_u32(env, config + 0x14) != SUDDEN_DEATH)
        && waves.iter().enumerate().all(in_order)
}

pub fn update(env: &mut Environment) {
    static ON: OnceLock<bool> = OnceLock::new();
    if !hotkeys::enabled() || !*ON.get_or_init(|| on("TOUCHHLE_ENDLESS")) {
        return;
    }
    let mut guard = NOW.lock().unwrap();
    let mut level = guard.take();
    drop(guard);
    step(env, &mut level);
    *NOW.lock().unwrap() = level;
}

fn step(env: &mut Environment, now: &mut Option<Level>) {
    let room = hotkeys::open_room(env)
        .filter(|&room| !crate::p2p::game::in_game() && read_u32(env, room + ROOM_WIN_SCREEN) != 0);
    let Some(room) = room else {
        if now.take().is_some() {
            set_code(env, false, false);
        }
        return;
    };
    let clock = read_u32(env, room + ROOM_CLOCK);
    let same = now.as_ref().is_some_and(|l| {
        l.room == room
            && clock >= l.clock
            && match l.stage {
                Stage::Endless { added } => vector(env, room).last() == Some(&added),
                _ => true,
            }
    });
    if !same {
        *now = None;
        set_code(env, false, false);
        let own = vector(env, room).len() as u32;
        if own == 0 {
            return; // still loading
        }
        LEVEL.store(0, Ordering::Relaxed);
        let stage = if suits(env, room) && set_code(env, true, false) {
            Stage::Playing
        } else {
            set_code(env, false, false);
            Stage::Done
        };
        *now = Some(Level {
            room,
            clock,
            stage,
            own,
            health: super::float(env, room + ROOM_HEALTH),
            reached: 0,
            best: 0,
            drawn: None,
        });
    }
    let l = now.as_mut().unwrap();
    l.clock = clock;
    let end = read_u32(env, room + ROOM_END);
    let screen = read_u32(env, room + ROOM_WIN_SCREEN);
    match l.stage {
        Stage::Playing if end != 0 => {
            set_code(env, false, false);
            l.stage = Stage::Done;
        }
        // Open, with the level still running: won and saved.
        Stage::Playing if read_u32(env, screen) < 2 => {
            l.health = super::float(env, room + ROOM_HEALTH);
            let added = if set_code(env, true, true) {
                add_waves(env, room, l.own)
            } else {
                None
            };
            let Some(added) = added else {
                // End the level as the game would have.
                log!("Endless mode: could not add waves");
                set_code(env, false, false);
                l.stage = Stage::Done;
                let end = GuestFunction::from_addr_with_thumb_bit(0xd9034 | 1);
                let () = end.call_from_host(env, (MutVoidPtr::from_bits(room), 2i32));
                return;
            };
            crate::p2p::record::won_early();
            write(env, room + ROOM_TIMED, 0);
            win_screen(env, room, false);
            l.reached = read_u32(env, room + ROOM_WAVE);
            l.best = best(&crate::p2p::sandbox_dir(), LEVEL.load(Ordering::Relaxed));
            l.stage = Stage::Endless { added };
            log!("Endless mode: level won and saved, more waves coming");
        }
        Stage::Endless { .. } if end != 0 => {
            set_code(env, false, false);
            l.stage = Stage::Done;
            log!("Endless mode: over at wave {}", l.reached);
            if end == 2 {
                win_screen(env, room, true);
            }
        }
        Stage::Endless { .. } => {
            let wave = read_u32(env, room + ROOM_WAVE);
            if wave > l.reached {
                l.reached = wave;
                let health = l.health * growth(l.own, wave);
                write(env, room + ROOM_HEALTH, health.to_bits());
                keep_best(l);
            }
            if let Some(added) = add_waves(env, room, l.own) {
                l.stage = Stage::Endless { added };
            }
        }
        _ => {}
    }
}

/// Saves the wave reached if it is the best on this level.
fn keep_best(l: &mut Level) {
    let config = LEVEL.load(Ordering::Relaxed);
    let sandbox = crate::p2p::sandbox_dir();
    l.best = l.best.max(best(&sandbox, config));
    if l.reached <= l.best.max(l.own) {
        return;
    }
    l.best = l.reached;
    if config == 0 || crate::records::refused(&sandbox).is_some() {
        return;
    }
    if let Err(e) = store(&sandbox, config, l.reached) {
        log!("Endless mode: best wave not saved: {}", e);
    }
}

/// The best wave per level setup.
fn load(sandbox: &Path) -> BTreeMap<u32, u32> {
    std::fs::read(sandbox.join(FILE))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn best(sandbox: &Path, config: u32) -> u32 {
    load(sandbox).get(&config).copied().unwrap_or(0)
}

fn store(sandbox: &Path, config: u32, wave: u32) -> Result<(), String> {
    let mut all = load(sandbox);
    let best = all.entry(config).or_default();
    *best = wave.max(*best);
    let text = serde_json::to_string(&all).map_err(|e| e.to_string())?;
    // Written next to it first, so a crash can't leave half a file.
    let tmp = sandbox.join(format!("{FILE}.new"));
    std::fs::write(&tmp, text)
        .and_then(|_| std::fs::rename(&tmp, sandbox.join(FILE)))
        .map_err(|e| e.to_string())
}

pub fn pictures(view: (f32, f32), draw: &mut impl FnMut(&Picture, (f32, f32))) {
    let mut guard = NOW.lock().unwrap();
    let Some(l) = guard.as_mut().filter(|l| l.reached > 0) else {
        return;
    };
    let mut text = if l.reached <= l.own {
        "Level won and saved. More waves are coming".to_string()
    } else if l.stage == Stage::Done {
        format!("Endless: reached wave {}", l.reached)
    } else {
        format!("Endless wave {}", l.reached)
    };
    if l.best > 0 {
        text += &format!("   Best {}", l.best);
    }
    let h = view.1 as u32;
    if l.drawn.as_ref().is_none_or(|d| d.0 != h || d.1 != text) {
        let px = text_size(view);
        let vm = font().v_metrics(rusttype::Scale::uniform(px));
        let (pad_x, pad_y) = ((px * 0.8).round(), (px * 0.35).round());
        let shown = crate::lang::tr(&text).into_owned();
        let w = text_width(&shown, px) + pad_x * 2.0;
        let tall = vm.ascent - vm.descent + pad_y * 2.0;
        let mut c = Canvas::new(w.ceil() as u32, tall.ceil() as u32);
        c.panel(0.72, (px * 0.5).min(10.0));
        c.text(&shown, pad_x, pad_y + vm.ascent, px, [1.0; 3], 1.0);
        l.drawn = Some((h, text, c.into_picture()));
    }
    // In the middle, just below the game's wave bar.
    let pic = &l.drawn.as_ref().unwrap().2;
    draw(
        pic,
        (
            ((view.0 - pic.w as f32) / 2.0).round(),
            (view.1 * 0.06).round(),
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_waves_come_again() {
        let of = |own, n| (0..n).map(|i| source(own, i)).collect::<Vec<_>>();
        assert_eq!(of(5, 7), [2, 3, 4, 2, 3, 4, 2]);
        assert_eq!(of(1, 3), [0, 0, 0]);
    }

    #[test]
    fn health_rises_without_running_away() {
        assert_eq!(growth(20, 20), 1.0);
        assert!((growth(20, 21) - 1.1).abs() < 1e-5);
        assert_eq!(growth(20, u32::MAX), MOST_GROWTH);
    }

    #[test]
    fn best_waves_are_kept_per_level() {
        let d = std::env::temp_dir().join(format!("endless-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert!(load(&d).is_empty());
        store(&d, 6, 25).unwrap();
        store(&d, 6, 22).unwrap();
        store(&d, 7, 30).unwrap();
        assert_eq!(load(&d), BTreeMap::from([(6, 25), (7, 30)]));
        std::fs::write(d.join(FILE), "broken").unwrap();
        assert!(load(&d).is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
