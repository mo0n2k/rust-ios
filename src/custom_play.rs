/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Plays a custom level (see [crate::custom_levels]). Spice Bandits 1.14 only.
//!
//! `TOUCHHLE_CUSTOM_LEVEL=<path of a .spicelevel>` starts it once the game's
//! map screen has loaded. The game thinks it opens its own single-player level
//! on the same map; the answer to its join request, the map's hexes and the
//! level's settings are swapped in memory. No file of the game changes.
//!
//! Until the player is back on the map screen, everything that would save
//! progress (story, medals, XP, spice, career counters) is dropped. After
//! that the game is the stock game again.

use crate::abi::{CallFromHost, GuestArg, GuestFunction};
use crate::custom_levels::{self, Level, Map};
use crate::frameworks::foundation::ns_string::get_static_str;
use crate::fs::GuestPath;
use crate::mem::{ConstPtr, MutPtr};
use crate::objc::{id, msg, msg_class, nil, SEL};
use crate::Environment;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// CConfigManager::GetConfig(unsigned)
const GET_CONFIG: u32 = 0x77be4;
/// CTransitionScreen::Open(EOpenReason, bool, EType)
const TRANSITION_OPEN: u32 = 0xb29e4;
/// CScene: CLobby*, CRoom*, CTransitionScreen*, EAGLViewController*, CConfig*
/// and its number, CStoryScreen*, CByeScreen*, and "a level was picked".
const LOBBY: u32 = 0xc;
const ROOM: u32 = 0x10;
const TRANSITION: u32 = 0x14;
const CONTROLLER: u32 = 0x1c;
const CONFIG: u32 = 0x88;
const CONFIG_ID: u32 = 0x8c;
const STORY: u32 = 0xa8;
const BYE: u32 = 0xac;
const PICKED: u32 = 0xb4;
const LOBBY_LOADED: u32 = 0x1c;
/// CTransitionScreen: its state is first, and this one is "nothing going on".
const TRANSITION_IDLE: u32 = 3;
/// CConfig: the settings, a std::string.
const CONFIG_SETTINGS: u32 = 4;
/// CRoom: the state (2 or more: playing) and the money.
const ROOM_STATE: u32 = 0x384;
const ROOM_MONEY: u32 = 0x4bc;

/// Frames the map screen must be ready before the level opens.
const SETTLE: u32 = 30;

/// What saves progress: the player's own requests, and the medal counters.
const PLAYER_SAVES: [&str; 10] = [
    "addXP:",
    "modLevelWon:xp:perfectWon:data:",
    "modGiveMedals:forConfig:",
    "modSetStats:",
    // Bought spells: free here, as using them would take them from the save.
    "modUseConsumableWithTag:",
    "modAddSpice:",
    "modAddPUPoints:",
    "modAddXP:spice:puPoints:",
    "modPostStoryline:",
    "postCurrencyToCrystal",
];
const TRACKER_SAVES: [&str; 12] = [
    "setDefaultsValue:forKey:",
    "checkForMedals:achieve:",
    "killsRow:inRoom:",
    "upgradeTop:inRoom:",
    "moneyLeft:inRoom:",
    "builtTower:withType:",
    "usedMagic:withName:",
    "builtAll:",
    "wonSdAllEarly:",
    "wonAllEarly:",
    "wonGames:withMode:",
    "spiceMedal:",
];

struct Selectors {
    noop: u32,
    response: u32,
    won: u32,
    player: Vec<u32>,
    tracker: Vec<u32>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase {
    /// For the map screen; how many frames it has been ready.
    Waiting(u32),
    /// The level was asked for.
    Entering(Instant),
    Playing,
    /// Back on the map screen, or it could not start.
    Done,
}

struct State {
    phase: Phase,
    level: Level,
    /// The stock level it stands in for.
    config: u32,
    /// The map's xml with the level's hexes.
    map: Vec<u8>,
    /// The stock settings' address, and the level's in its place.
    settings: Option<(u32, u32)>,
    /// Whether the round being played has its money.
    paid: bool,
    first_try: Option<Instant>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// A custom level is being opened or played.
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// There is still something for [frame] to do.
static WATCH: AtomicBool = AtomicBool::new(false);
static SELECTORS: OnceLock<Selectors> = OnceLock::new();
static CARRIER: AtomicU32 = AtomicU32::new(0);

/// Whether the level being opened or played is a custom one.
pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

fn bits(sel: SEL) -> u32 {
    let mut r = [0u32; 1];
    sel.to_regs(&mut r);
    r[0]
}

/// Called for Spice Bandits HD 1.14 only, once its code is checked.
pub fn install(objc: &crate::objc::ObjC) {
    let Some(path) = std::env::var_os(custom_levels::ENV).filter(|p| !p.is_empty()) else {
        return;
    };
    let level = match read(std::path::Path::new(&path)) {
        Ok(l) => l,
        Err(e) => {
            log!("Custom level: can't be read, playing the stock game: {}", e);
            return;
        }
    };
    let find = |name: &str| objc.lookup_selector(name).map(bits);
    let all = |names: &[&str]| names.iter().filter_map(|n| find(n)).collect::<Vec<_>>();
    let (Some(noop), Some(response), Some(won)) = (
        find("self"),
        find("processResponse:"),
        find("modLevelWon:xp:perfectWon:data:"),
    ) else {
        return;
    };
    let _ = SELECTORS.set(Selectors {
        noop,
        response,
        won,
        player: all(&PLAYER_SAVES),
        tracker: all(&TRACKER_SAVES),
    });
    log!("Custom level: {:?} on map {}", level.name, level.map);
    *STATE.lock().unwrap() = Some(State {
        phase: Phase::Waiting(0),
        level,
        config: 0,
        map: Vec::new(),
        settings: None,
        paid: false,
        first_try: None,
    });
    WATCH.store(true, Ordering::Relaxed);
}

fn read(path: &std::path::Path) -> Result<Level, String> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    file.take(custom_levels::MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    custom_levels::import_level(&bytes)
}

/// Called for every message send. Returns the selector to send instead.
pub fn on_message(env: &mut Environment, receiver: id, sel: u32) -> Option<SEL> {
    if !ACTIVE.load(Ordering::Relaxed) {
        return None;
    }
    let s = SELECTORS.get()?;
    if sel == s.response {
        let regs = *env.cpu.regs();
        let new = swap_response(env, GuestArg::from_regs(&regs[2..3]));
        *env.cpu.regs_mut() = regs;
        if let Some(new) = new {
            new.to_regs(&mut env.cpu.regs_mut()[2..3]);
        }
        return None;
    }
    let drop = if s.player.contains(&sel) {
        crate::spice_levels::class_is(env, receiver, "TDPlayer")
    } else {
        s.tracker.contains(&sel) && crate::spice_levels::class_is(env, receiver, "AchTracker")
    };
    if !drop {
        return None;
    }
    if sel == s.won {
        log!("Custom level: won, nothing is saved");
        crate::quit_prompt::level_won();
    }
    Some(SEL::from_regs(&[s.noop]))
}

/// The answer to joining the stock level, with the custom one's entrances,
/// bases and waves. None for any other answer.
fn swap_response(env: &mut Environment, response: id) -> Option<id> {
    if response == nil {
        return None;
    }
    let dictionary: id = msg_class![env; NSDictionary class];
    let is_dictionary: bool = msg![env; response isKindOfClass:dictionary];
    if !is_dictionary {
        return None;
    }
    let room_key = get_static_str(env, "roomData");
    let room: id = msg![env; response objectForKey:room_key];
    if room == nil || !msg![env; room isKindOfClass:dictionary] {
        return None;
    }
    for key in ["waves", "sources", "bases"] {
        let key = get_static_str(env, key);
        let value: id = msg![env; room objectForKey:key];
        if value == nil {
            return None;
        }
    }
    let key = get_static_str(env, "configid");
    let config: id = msg![env; room objectForKey:key];
    if config != nil {
        let config: i32 = msg![env; config intValue];
        if config as u32 != CARRIER.load(Ordering::Relaxed) {
            return None;
        }
    }
    let data = custom_levels::room_data(&STATE.lock().unwrap().as_ref()?.level);
    let new_room: id = msg_class![env; NSMutableDictionary dictionary];
    () = msg![env; new_room addEntriesFromDictionary:room];
    let data = crate::p2p::game::from_json(env, &data);
    () = msg![env; new_room addEntriesFromDictionary:data];
    let new: id = msg_class![env; NSMutableDictionary dictionary];
    () = msg![env; new addEntriesFromDictionary:response];
    () = msg![env; new setObject:new_room forKey:room_key];
    log!("Custom level: joined");
    Some(new)
}

/// The level's own version of a file the game opens to read, if it has one.
pub fn file(path: &GuestPath) -> Option<Vec<u8>> {
    if !ACTIVE.load(Ordering::Relaxed) {
        return None;
    }
    let state = STATE.lock().unwrap();
    let state = state.as_ref()?;
    path.as_str()
        .ends_with(&format!("/maps/map_{}.xml", state.level.map))
        .then(|| state.map.clone())
}

fn word(env: &Environment, at: u32) -> u32 {
    env.mem.read(ConstPtr::<u32>::from_bits(at))
}

fn byte(env: &Environment, at: u32) -> u8 {
    env.mem.read(ConstPtr::<u8>::from_bits(at))
}

fn write(env: &mut Environment, at: u32, value: u32) {
    env.mem.write(MutPtr::<u32>::from_bits(at), value);
}

/// Called for every frame the game shows.
pub fn frame(env: &mut Environment) {
    if !WATCH.load(Ordering::Relaxed) || crate::p2p::active() {
        return;
    }
    let Some(scene) = crate::hotkeys::scene(env) else {
        return;
    };
    let Some(phase) = STATE.lock().unwrap().as_ref().map(|s| s.phase) else {
        return;
    };
    let (lobby, room) = (word(env, scene + LOBBY), word(env, scene + ROOM));
    let next = match phase {
        Phase::Waiting(n) => {
            let transition = word(env, scene + TRANSITION);
            let ready = lobby != 0
                && byte(env, lobby + LOBBY_LOADED) & 1 == 1
                && room == 0
                && transition != 0
                && word(env, transition) == TRANSITION_IDLE
                && word(env, scene + STORY) == 0
                && word(env, scene + BYE) == 0;
            if !ready {
                Phase::Waiting(0)
            } else if n < SETTLE {
                Phase::Waiting(n + 1)
            } else {
                match enter(env, scene) {
                    Ok(true) => Phase::Entering(Instant::now()),
                    Ok(false) => Phase::Waiting(0),
                    Err(e) => {
                        log!("Custom level: can't start: {}", e);
                        Phase::Done
                    }
                }
            }
        }
        // Stuck on the map screen: the game refused the level.
        Phase::Entering(since)
            if room == 0 && lobby != 0 && since.elapsed() > Duration::from_secs(20) =>
        {
            log!("Custom level: the game did not open it");
            Phase::Done
        }
        Phase::Entering(_) if room != 0 => Phase::Playing,
        Phase::Playing if room == 0 && lobby != 0 => {
            log!("Custom level: left, back to the stock game");
            Phase::Done
        }
        other => other,
    };
    if room != 0 && matches!(next, Phase::Playing) {
        money(env, room);
    }
    if next == Phase::Done {
        finish(env);
    }
    if let Some(s) = STATE.lock().unwrap().as_mut() {
        s.phase = next;
        // Replay takes the room away and makes a new one.
        s.paid &= room != 0;
    }
}

/// The starting money, once for every round (Replay starts a new one).
fn money(env: &mut Environment, room: u32) {
    let state = word(env, room + ROOM_STATE);
    let running = state != 0 && word(env, state) >= 2;
    let amount = {
        let mut st = STATE.lock().unwrap();
        let Some(s) = st.as_mut() else { return };
        let pay = running && !s.paid;
        s.paid = running;
        pay.then_some(s.level.money)
    };
    if let Some(amount) = amount {
        write(env, room + ROOM_MONEY, amount as u32);
    }
}

/// Opens the level, as picking its stock level on the map screen does.
/// Ok(false): the player's data is not there yet.
fn enter(env: &mut Environment, scene: u32) -> Result<bool, String> {
    let (level, waited) = {
        let mut st = STATE.lock().unwrap();
        let s = st.as_mut().ok_or("no level")?;
        let first = *s.first_try.get_or_insert_with(Instant::now);
        (s.level.clone(), first.elapsed())
    };
    let configs = crate::p2p::game::user_data_value(env, "offlineConfigs");
    let Some(configs) = configs.as_array().filter(|a| !a.is_empty()) else {
        return if waited < Duration::from_secs(30) {
            Ok(false)
        } else {
            Err("the player has no levels".into())
        };
    };
    let number = |v: &Value| v.as_i64().or_else(|| v.as_str()?.trim().parse().ok());
    let config = configs
        .iter()
        .find(|c| number(&c["map"]) == Some(level.map) && number(&c["gametype"]) == Some(1))
        .and_then(|c| number(&c["configid"]))
        .ok_or("the game has no level on this map")? as u32;

    crate::p2p::game::ensure_map(env, level.map);
    let xml = format!("maps/map_{}.xml", level.map);
    let downloads = env.fs.home_directory().join("Library/Caches/downloads");
    let map = [env.bundle.bundle_path().join(&xml), downloads.join(&xml)]
        .iter()
        .filter_map(|path| env.fs.read(path).ok())
        .find_map(|bytes| Map::parse(&bytes))
        .ok_or("the map's files are missing")?;
    if let Some(problem) = custom_levels::problems(&level, &map).first() {
        return Err(problem.clone());
    }

    let get = GuestFunction::from_addr_with_thumb_bit(GET_CONFIG | 1);
    let object: u32 = get.call_from_host(env, (config,));
    if object == 0 {
        return Err("the game has no such level".into());
    }
    let old = word(env, object + CONFIG_SETTINGS);
    let new = std_string(env, &custom_levels::settings(&level));
    write(env, object + CONFIG_SETTINGS, new);
    if let Some(s) = STATE.lock().unwrap().as_mut() {
        s.config = config;
        s.map = map.patched(&level).into_bytes();
        s.settings = Some((old, new));
        s.paid = false;
    }
    CARRIER.store(config, Ordering::Relaxed);
    ACTIVE.store(true, Ordering::Relaxed);

    log!("Custom level: opening it in place of level {}", config);
    write(env, scene + CONFIG_ID, config);
    write(env, scene + CONFIG, object);
    let open = GuestFunction::from_addr_with_thumb_bit(TRANSITION_OPEN | 1);
    let transition = word(env, scene + TRANSITION);
    let () = open.call_from_host(env, (transition, 1u32, 1u32, 9u32));
    let controller = id::from_regs(&[word(env, scene + CONTROLLER)]);
    if controller != nil {
        () = msg![env; controller enterMenu:200i32 liveGame:true];
    }
    env.mem.write(MutPtr::<u8>::from_bits(scene + PICKED), 1);
    Ok(true)
}

/// Text as the game's std::string keeps it: length, room and a count of
/// owners before the characters. The count is high, so it is never freed.
fn std_string(env: &mut Environment, text: &str) -> u32 {
    let n = text.len() as u32;
    let at = env.mem.alloc(12 + n + 1).to_bits();
    write(env, at, n);
    write(env, at + 4, n);
    write(env, at + 8, 1000);
    for (i, b) in text.bytes().chain([0]).enumerate() {
        env.mem
            .write(MutPtr::<u8>::from_bits(at + 12 + i as u32), b);
    }
    at + 12
}

/// Puts the stock level back.
fn finish(env: &mut Environment) {
    ACTIVE.store(false, Ordering::Relaxed);
    WATCH.store(false, Ordering::Relaxed);
    let swapped = STATE
        .lock()
        .unwrap()
        .as_mut()
        .and_then(|s| s.settings.take().map(|p| (s.config, p)));
    if let Some((config, (old, new))) = swapped {
        let get = GuestFunction::from_addr_with_thumb_bit(GET_CONFIG | 1);
        let object: u32 = get.call_from_host(env, (config,));
        // Only if the game still has ours there.
        if object != 0 && word(env, object + CONFIG_SETTINGS) == new {
            write(env, object + CONFIG_SETTINGS, old);
        }
    }
}
