/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Records levels as replays (`TOUCHHLE_REPLAYS=1`), alone and online.
//!
//! Online, the snapshots and spells come from [super::game]. Alone, the game
//! is asked for the same snapshots here, and its own spell broadcasts are
//! noted. Building and selling is seen by comparing the game's list of towers
//! with the one a moment ago, which works the same way in every mode.

use super::replay::{self, Info};
use super::{game, watch};
use crate::hotkeys;
use crate::mem::ConstPtr;
use crate::Environment;
use serde_json::{json, Value};
use std::sync::{Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const LOOK_EVERY: Duration = Duration::from_millis(100);
const SNAPSHOT_EVERY_MS: u64 = 5000;
/// Soonest a new wave or an upgraded tower brings the next snapshot forward.
const SNAPSHOT_SOONEST_MS: u64 = 1000;
/// A level left before this is not kept.
const SHORTEST_MS: u64 = 20_000;
/// Recording stops here; far more than any level needs.
const MOST_BYTES: usize = 64 * 1024 * 1024;

/// What is read from the open level (CRoom, offsets of the 1.14 binary).
#[derive(Clone, Copy, Default)]
pub(super) struct Level {
    pub room: u32,
    /// Its files are loaded and the match has begun.
    pub running: bool,
    /// The level's own clock in ms. Snapshots carry it as "time".
    pub clock: u64,
    /// 0 playing, 1 lost, 2 won.
    pub result: u32,
    pub money: i32,
    next_wave: u32,
    players: u32,
    config: u32,
    slot: u32,
    gametype: u32,
}

pub(super) const MONEY: u32 = 0x4bc;

impl Level {
    pub fn open(env: &Environment) -> Option<Level> {
        let room = hotkeys::open_room(env)?;
        let word = |at: u32| env.mem.read(ConstPtr::<u32>::from_bits(room + at));
        let flag = |at: u32| env.mem.read(ConstPtr::<u8>::from_bits(room + at)) & 1 != 0;
        Some(Level {
            room,
            running: flag(0x18) && flag(0x2f6),
            clock: (word(0x35c) as i32).max(0) as u64,
            result: word(0x2f0),
            money: word(MONEY) as i32,
            next_wave: word(0x23c),
            players: word(0x2ac),
            config: word(0x2d8),
            slot: word(0x2e0),
            gametype: word(0x2e4),
        })
    }
}

struct Recording {
    level: Level,
    info: Info,
    room: Value,
    lines: Vec<u8>,
    towers: Vec<Value>,
    last_snapshot: Option<u64>,
    snapshot_soon: bool,
}

#[derive(Default)]
struct State {
    looked: Option<Instant>,
    now: Option<Recording>,
    /// A level that can't be recorded, not to be tried again.
    skip: u32,
    saving: Option<JoinHandle<()>>,
}
static STATE: Mutex<State> = Mutex::new(State {
    looked: None,
    now: None,
    skip: 0,
    saving: None,
});

/// Whether levels are recorded in this run.
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("TOUCHHLE_REPLAYS").is_ok_and(|v| v == "1") && !watch::watching()
    })
}

/// Called before each round of event handling, outside the game's own code.
pub(super) fn tick(env: &mut Environment) {
    if !on() {
        return;
    }
    let mut state = STATE.lock().unwrap();
    if state.looked.is_some_and(|t| t.elapsed() < LOOK_EVERY) {
        return;
    }
    state.looked = Some(Instant::now());
    // A replay of a custom level would play on the stock map.
    let level = Level::open(env).filter(|_| !crate::custom_play::active());
    let same = |old: &Recording| {
        // Restarting a level sets its clock back.
        level.is_some_and(|l| l.room == old.level.room && l.clock + 2000 >= old.level.clock)
    };
    if state.now.as_ref().is_some_and(|r| !same(r)) {
        let done = state.now.take();
        state.save(done);
    }
    let Some(level) = level.filter(|l| l.running && l.result <= 2) else {
        if state.skip != 0 && level.is_none() {
            state.skip = 0;
        }
        return;
    };
    if state.now.is_none() {
        // Never from the middle: a replay has to begin with an empty map.
        if level.result != 0 || level.clock > 15_000 || state.skip == level.room {
            return;
        }
        drop(state);
        let new = start(env, level);
        let mut state = STATE.lock().unwrap();
        if new.is_none() {
            state.skip = level.room;
        }
        state.now = new;
        return;
    }
    let towers = game::tower_summary(env);
    let recording = state.now.as_mut().unwrap();
    let ask = recording.look(level, towers) && !super::active();
    drop(state);
    if ask {
        game::ask_for_snapshot(env);
    }
}

fn start(env: &mut Environment, level: Level) -> Option<Recording> {
    let mut room = game::room_data(env)?;
    let fields = room.as_object_mut()?;
    // The game's own notes about when it last synced.
    fields.retain(|k, _| k != "sync" && !k.starts_with("room_"));
    for (key, value) in [
        ("configid", level.config),
        ("gametype", level.gametype),
        ("numplayers", level.players),
    ] {
        fields.insert(key.into(), json!(value));
    }
    if room["players"].as_array().is_none_or(|p| p.is_empty()) {
        let mut me = game::my_profile(env);
        me["slot"] = json!(level.slot);
        me["online"] = json!(1);
        me["active"] = json!(1);
        me["userid"] = json!("replay");
        room["players"] = json!([me]);
    }
    for p in room["players"].as_array_mut()? {
        if !p["screenname"].is_string() {
            p["screenname"] = json!("Player");
        }
    }
    // Online, everyone's look is in the room already.
    if let Some([me]) = room["players"].as_array_mut().map(Vec::as_mut_slice) {
        if let Some(me) = me.as_object_mut() {
            crate::looks::game::add_to_profile(me);
        }
    }
    if !replay::room_fits(&room) || !(1..=8).contains(&level.slot) {
        log!("Replays: this level can't be recorded.");
        return None;
    }
    log!("Replays: recording this level.");
    Some(Recording {
        level,
        info: Info {
            build: super::proto::build_id().to_string(),
            level: crate::presence::level_name(env),
            gametype: level.gametype.into(),
            players: level.players as usize,
            date: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
            length_ms: 0,
            result: 0,
            slot: level.slot as u8,
        },
        room,
        lines: Vec::new(),
        towers: Vec::new(),
        last_snapshot: None,
        snapshot_soon: false,
    })
}

/// An event other players' games would get. Called from [super::game].
pub(super) fn event(kind: &str, data: &Value) {
    // Towers are seen by [Recording::look].
    if !on() || matches!(kind, "buildingPlaced" | "removeTower" | "buildingChanged") {
        return;
    }
    if let Some(r) = STATE.lock().unwrap().now.as_mut() {
        if kind == "gameSync" {
            let mut data = data.clone();
            // The money of whoever is recording, not the host's.
            data["snapshot"]["viewMoney"] = json!(r.level.money);
            r.write(kind, &data);
        } else {
            r.write(kind, data);
        }
    }
}

/// The level is won but goes on (endless mode). The replay ends here: its
/// level has only its own waves, and the game playing it ends at the win.
pub fn won_early() {
    if let Some(r) = STATE.lock().unwrap().now.as_mut() {
        r.won();
    }
}

impl Recording {
    fn won(&mut self) {
        self.level.result = 2;
    }

    fn write(&mut self, kind: &str, data: &Value) {
        // What could not be read back would spoil the whole file.
        if self.level.result == 0
            && self.lines.len() < MOST_BYTES
            && replay::is_event(kind)
            && replay::event_fits(kind, data)
        {
            let line = replay::event_line(self.level.clock, kind, data);
            self.lines.extend(line);
        }
    }

    /// Notes what changed. True when a snapshot is due.
    fn look(&mut self, level: Level, towers: Vec<Value>) -> bool {
        if self.level.result != 0 {
            return false;
        }
        let clock = level.clock.max(self.level.clock);
        self.snapshot_soon |= level.next_wave != self.level.next_wave;
        self.level = Level { clock, ..level };
        if level.result != 0 {
            return false;
        }
        if towers != self.towers {
            for e in game::tower_fixes(&towers, &self.towers) {
                self.write(e["type"].as_str().unwrap_or(""), &e["data"]);
            }
            // Their levels are only in snapshots.
            self.snapshot_soon = true;
            self.towers = towers;
        }
        let since = clock - self.last_snapshot.unwrap_or(0);
        let due = since >= SNAPSHOT_EVERY_MS || self.snapshot_soon && since >= SNAPSHOT_SOONEST_MS;
        if due {
            self.last_snapshot = Some(clock);
            self.snapshot_soon = false;
        }
        due
    }

    fn save(mut self) {
        self.info.length_ms = self.level.clock;
        self.info.result = self.level.result as u8;
        let folder = crate::paths::user_data_base_path().join(replay::FOLDER);
        let name = format!("{}", self.info.date);
        let saved = replay::pack(&self.info, &self.room, &self.lines)
            .and_then(|bytes| replay::store(&folder, &name, &bytes, replay::FOLDER_LIMIT));
        match saved {
            Ok(_) => {
                log!("Replays: saved this level.");
            }
            Err(e) => {
                log!("Replays: could not save this level: {}", e);
            }
        }
    }
}

impl State {
    fn save(&mut self, done: Option<Recording>) {
        let Some(done) = done else { return };
        if done.level.result == 0 && done.level.clock < SHORTEST_MS {
            return;
        }
        self.wait();
        self.saving = Some(std::thread::spawn(move || done.save()));
    }

    fn wait(&mut self) {
        if let Some(saving) = self.saving.take() {
            let _ = saving.join();
        }
    }
}

/// The game is closing: keep what there is.
pub fn shutdown() {
    let mut state = STATE.lock().unwrap();
    let done = state.now.take();
    state.save(done);
    state.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_becomes_events() {
        let mut r = Recording {
            level: Level::default(),
            info: Info::default(),
            room: json!({}),
            lines: Vec::new(),
            towers: Vec::new(),
            last_snapshot: None,
            snapshot_soon: false,
        };
        let at = |clock, next_wave, result| Level {
            clock,
            next_wave,
            result,
            ..Default::default()
        };
        let tower = |level: i32| vec![json!([4, 5, 2, 1, level])];
        assert!(!r.look(at(100, 0, 0), vec![]));
        // A new tower: one event, and a snapshot as soon as allowed.
        assert!(!r.look(at(200, 0, 0), tower(1)));
        assert!(r.look(at(1000, 0, 0), tower(1)));
        assert!(!r.look(at(1100, 0, 0), tower(1)));
        // An upgrade and a wave only bring the snapshot forward.
        assert!(r.look(at(2100, 0, 0), tower(2)));
        assert!(r.look(at(3200, 1, 0), tower(2)));
        assert!(!r.look(at(8100, 1, 0), tower(2)));
        assert!(r.look(at(8200, 1, 0), tower(2)));
        // Sold.
        assert!(r.look(at(9500, 1, 0), vec![]));
        assert!(!r.look(at(9600, 1, 2), vec![]));
        r.write("waveLaunched", &json!({}));
        let text = String::from_utf8(r.lines.clone()).unwrap();
        let kinds: Vec<Value> = text
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap()[1].clone())
            .collect();
        assert_eq!(kinds, [json!("buildingPlaced"), json!("removeTower")]);
        assert_eq!(r.level.result, 2);
        // Won in endless mode: the game still says it is running.
        r.level.result = 0;
        let (before, clock) = (r.lines.len(), r.level.clock);
        r.won();
        assert!(!r.look(at(clock + 9000, 5, 0), tower(1)));
        r.write("waveLaunched", &json!({}));
        assert_eq!((r.lines.len(), r.level.clock), (before, clock));
        assert_eq!(r.level.result, 2);
    }
}
