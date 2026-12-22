/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Watching instead of playing: a friend's game (`TOUCHHLE_MP_WATCH=1` next
//! to `TOUCHHLE_MP_JOIN`) or a replay (`TOUCHHLE_REPLAY=<file>`).
//!
//! Both work the same way. The game opens the level as a joined player would,
//! seen from the side of one of its players, and gets the events and
//! snapshots of the match: from the host, or from the file ([Feed]). Such a
//! run only watches: nothing the game asks for goes out, touches in the level
//! are dropped, the save is not written, and leaving the level closes it.

use super::game;
use super::net::now_ms;
use super::record::{self, Level};
use super::replay::{self, Replay};
use crate::hotkeys;
use crate::mem::MutPtr;
use crate::window::{Event, FingerId};
use crate::Environment;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Mutex;

static WATCHING: AtomicBool = AtomicBool::new(false);
static REPLAYING: AtomicBool = AtomicBool::new(false);
/// The game's own speeds: 0 normal, 1 double, 2 four times.
static SPEED: AtomicU8 = AtomicU8::new(0);
static NOTE: Mutex<String> = Mutex::new(String::new());
/// When to close the game, on the [now_ms] clock.
static LEAVE: Mutex<Option<f64>> = Mutex::new(None);
/// Events that came before the level was ready: (when, event).
static HELD: Mutex<Vec<(f64, Value)>> = Mutex::new(Vec::new());
/// What opens the level, kept until the lobby has finished sliding in.
static OPENING: Mutex<Vec<Value>> = Mutex::new(Vec::new());
static LOBBY_AT: Mutex<f64> = Mutex::new(0.0);
const LOBBY_SLIDE_MS: f64 = 2500.0;
/// What the last snapshot's towers still needed. None before the first one.
static FIXES: Mutex<Option<Vec<Value>>> = Mutex::new(None);

pub(super) fn begin(replay: bool) {
    WATCHING.store(true, Ordering::Relaxed);
    REPLAYING.store(replay, Ordering::Relaxed);
}

/// This run only watches.
pub fn watching() -> bool {
    WATCHING.load(Ordering::Relaxed)
}

pub fn replaying() -> bool {
    REPLAYING.load(Ordering::Relaxed)
}

/// Shows `text` in place of "Watching".
pub(super) fn say(text: &str) {
    *NOTE.lock().unwrap() = text.to_string();
}

/// Closes the game in `ms`.
pub(super) fn leave_in(ms: f64) {
    LEAVE.lock().unwrap().get_or_insert(now_ms() + ms);
}

/// Requests of the game that may go on to the host.
pub(super) fn may_ask(module: &str) -> bool {
    matches!(
        module,
        "joinGame" | "quickmatch" | "matchMaking" | "room" | "roomReady"
    )
}

/// Requests that would change the save, or start a level to play.
pub(super) fn changes_save(module: &str) -> bool {
    module.starts_with("buy")
        || matches!(
            module,
            "joinGame"
                | "launchWave"
                | "useConsumable"
                | "giveMedal"
                | "addSpice"
                | "provideSpice"
                | "addPoints"
                | "levelWon"
                | "postData"
                | "setStats"
                | "savestoryline"
                | "setAwardTime"
        )
}

/// Called before each round of event handling, outside the game's own code.
pub fn tick(env: &mut Environment) {
    record::tick(env);
    if !watching() {
        return;
    }
    if LEAVE.lock().unwrap().is_some_and(|t| now_ms() >= t) {
        log!("Watching: done, closing the game.");
        crate::frameworks::uikit::ui_application::exit(env);
    }
    if replaying() {
        if let Some(level) = Level::open(env) {
            const SPEED_AT: u32 = 0x3f8;
            let speed = SPEED.load(Ordering::Relaxed).into();
            env.mem
                .write(MutPtr::<u32>::from_bits(level.room + SPEED_AT), speed);
        }
    }
}

// ---------- events ----------

fn ready(env: &Environment) -> bool {
    Level::open(env).is_some_and(|l| l.running)
}

pub(super) fn lobby_opened() {
    *LOBBY_AT.lock().unwrap() = now_ms();
}

fn lobby_sliding() -> bool {
    now_ms() < *LOBBY_AT.lock().unwrap() + LOBBY_SLIDE_MS
}

/// Keeps an event for later if the game is not ready for it.
pub(super) fn hold(env: &Environment, body: &Value) -> bool {
    let kind = body["type"].as_str().unwrap_or("");
    // Closing the lobby while it still opens would confuse the game.
    let opens = kind == "gameStarted" || super::int(&body["roomData"]["numplayers"]) >= 2;
    if opens && lobby_sliding() {
        OPENING.lock().unwrap().push(body.clone());
        return true;
    }
    if !replay::is_event(kind) || ready(env) {
        return false;
    }
    let mut held = HELD.lock().unwrap();
    if kind == "gameSync" {
        // It has everything that happened before it.
        held.clear();
    }
    held.push((now_ms(), body.clone()));
    true
}

/// The events kept by [hold], once the game is ready for them.
pub(super) fn release(env: &Environment) -> Vec<Value> {
    if !lobby_sliding() {
        let opening = std::mem::take(&mut *OPENING.lock().unwrap());
        if !opening.is_empty() {
            return opening;
        }
    }
    let mut held = HELD.lock().unwrap();
    if held.is_empty() || !ready(env) {
        return Vec::new();
    }
    let now = now_ms();
    held.drain(..)
        .map(|(came, mut body)| {
            // The game plays on from the snapshot to this time.
            if let Some(time) = body["data"]["time"].as_f64() {
                body["data"]["time"] = json!((time + now - came) as i64);
            }
            body
        })
        .collect()
}

/// Which of the tower fixes a snapshot asks for to make now: all of them the
/// first time (joined midway), then only what the last one asked for too, as
/// a tower may just be on its way.
fn fixes_now(last: &mut Option<Vec<Value>>, wanted: Vec<Value>) -> Vec<Value> {
    let now = match last {
        None => wanted.clone(),
        Some(last) => {
            let again = wanted.iter().filter(|f| last.contains(f));
            again.cloned().collect()
        }
    };
    *last = Some(wanted);
    now
}

/// A snapshot went in: sets what the game does not take from it.
pub(super) fn after_sync(env: &mut Environment, body: &Value) {
    let Some(level) = Level::open(env) else {
        return;
    };
    let snapshot = &body["data"]["snapshot"];
    if let Some(money) = snapshot["viewMoney"].as_i64() {
        let at = MutPtr::<i32>::from_bits(level.room + record::MONEY);
        env.mem.write(at, money.clamp(0, i32::MAX.into()) as i32);
    }
    let theirs: Vec<Value> = snapshot["towers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(game::tower_key)
        .collect();
    let mine = game::tower_summary(env);
    let (fixes, first) = {
        let mut last = FIXES.lock().unwrap();
        let first = last.is_none();
        let wanted = game::tower_fixes(&theirs, &mine);
        (fixes_now(&mut last, wanted), first)
    };
    for fix in &fixes {
        let event = json!({"type": fix["type"], "data": fix["data"], "R": "RCPTID"});
        game::inject(env, &event);
    }
    if first && !fixes.is_empty() {
        // Once more, now that there are towers to give their levels to.
        game::inject(env, body);
    }
}

// ---------- replays ----------

/// The room a replay plays in.
const ROOM: i64 = 7;

/// Plays a replay: takes the place of the host.
pub struct Feed {
    replay: Replay,
    next: usize,
}

impl Feed {
    pub fn new(replay: Replay) -> Feed {
        Feed { replay, next: 0 }
    }

    pub fn gametype(&self) -> i64 {
        super::int(&self.replay.room["gametype"])
    }

    fn slots(&self) -> Vec<i64> {
        let players = self.replay.room["players"].as_array();
        let slots = players
            .into_iter()
            .flatten()
            .map(|p| super::int(&p["slot"]));
        slots.collect()
    }

    /// The answer that opens the level. A level played alone gets a second
    /// player who does nothing: with one, the game would run it by itself.
    pub fn start(&self) -> Value {
        let mut room = self.replay.room.clone();
        let mut slots = self.slots();
        if let Some(players) = room["players"].as_array_mut().filter(|p| p.len() == 1) {
            let mut viewer = players[0].clone();
            let slot = if slots[0] == 1 { 2 } else { 1 };
            viewer["slot"] = json!(slot);
            viewer["screenname"] = json!("Viewer");
            viewer["userid"] = json!("viewer");
            players.push(viewer);
            slots.push(slot);
        }
        let slot = Some(i64::from(self.replay.info.slot)).filter(|s| slots.contains(s));
        room["numplayers"] = json!(slots.len());
        room["roomid"] = json!(ROOM);
        room["status"] = json!("game");
        json!({"roomData": room, "userData": {"slot": slot.unwrap_or(slots[0]), "room": ROOM}})
    }

    /// What is due when the level's clock stands at `clock`. After a gap only
    /// the newest snapshot is played, and what came after it.
    pub fn due(&mut self, clock: u64) -> Vec<(String, Value)> {
        let left = &self.replay.events[self.next..];
        let n = left.iter().take_while(|e| e.ms <= clock).count();
        let due = &left[..n];
        self.next += n;
        let last_sync = due.iter().rposition(|e| e.kind == "gameSync").unwrap_or(0);
        let mut out = Vec::new();
        for (i, e) in due.iter().enumerate() {
            let mut data = e.data.clone();
            if e.kind == "gameSync" {
                if i < last_sync {
                    continue;
                }
                data["roomid"] = json!(ROOM);
                let time = data["time"].as_f64().unwrap_or(0.0);
                data["time"] = json!(time.max(clock as f64) as i64);
            }
            out.push((e.kind.clone(), data));
        }
        out
    }

    /// Nothing more is coming. A won or lost level gets a moment longer to
    /// reach its own end screen.
    pub fn over(&self, clock: u64) -> bool {
        let info = &self.replay.info;
        let grace = if info.result == 0 { 1500 } else { 20_000 };
        self.next >= self.replay.events.len() && clock >= info.length_ms + grace
    }
}

// ---------- touches, keys and the label ----------

/// Where the label is, as fractions of the screen.
const LABEL_TOP: f32 = 0.075;
const LABEL_HIT: (f32, f32, f32) = (0.22, 0.065, 0.12);
/// The game's menu button, top right.
const MENU_BUTTON: (f32, f32) = (0.95, 0.06);

/// Fingers whose touch down was dropped.
static DROPPED: Mutex<Option<HashSet<FingerId>>> = Mutex::new(None);

/// While a level is watched only its menu button works, and once that menu or
/// the end screen is open, everything on it.
pub fn allow_touch(env: &mut Environment, event: &Event) -> bool {
    let (Event::TouchesDown(map) | Event::TouchesMove(map) | Event::TouchesUp(map)) = event else {
        return true;
    };
    if !watching() {
        return true;
    }
    let mut dropped = DROPPED.lock().unwrap();
    let dropped = dropped.get_or_insert_with(HashSet::new);
    if !matches!(event, Event::TouchesDown(_)) {
        let drop = map.keys().any(|f| dropped.contains(f));
        if matches!(event, Event::TouchesUp(_)) {
            dropped.retain(|f| !map.contains_key(f));
        }
        return !drop;
    }
    let Some(level) = Level::open(env) else {
        return true;
    };
    if level.result != 0 || hotkeys::pause_open(env, level.room) {
        return true;
    }
    let places: Vec<(f32, f32)> = map
        .values()
        .map(|&at| env.window().touch_fraction(at))
        .collect();
    if places
        .iter()
        .all(|p| p.0 >= MENU_BUTTON.0 && p.1 <= MENU_BUTTON.1)
    {
        return true;
    }
    let (half, top, bottom) = LABEL_HIT;
    let on_label = |p: &(f32, f32)| (p.0 - 0.5).abs() < half && p.1 > top && p.1 < bottom;
    if replaying() && places.iter().any(on_label) {
        next_speed();
    }
    dropped.extend(map.keys());
    false
}

/// The same for the keyboard shortcuts. The speed key works in replays.
pub fn allow_key(name: &str) -> bool {
    if !watching() {
        return true;
    }
    if name == "speed" && replaying() {
        next_speed();
    }
    matches!(name, "pause" | "cancel")
}

fn next_speed() {
    SPEED.store((SPEED.load(Ordering::Relaxed) + 1) % 3, Ordering::Relaxed);
}

/// What the label says, and how far down the screen it is.
pub(super) fn label() -> Option<(String, f32)> {
    if !watching() {
        return None;
    }
    let note = NOTE.lock().unwrap().clone();
    let text = if !note.is_empty() {
        note
    } else if game::in_game() && replaying() {
        let speed = 1 << SPEED.load(Ordering::Relaxed);
        format!("Watching a replay at {speed}x. Click here to change the speed.")
    } else if game::in_game() {
        "Watching".into()
    } else if game::lobby_open() {
        "You will watch this game when it starts.".into()
    } else {
        "Getting ready to watch. This takes about a minute.".into()
    };
    Some((text, LABEL_TOP))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::p2p::replay::{Event, Info};

    fn feed(players: Value, slot: u8, result: u8) -> Feed {
        let event = |ms, kind: &str, data| Event {
            ms,
            kind: kind.into(),
            data,
        };
        let sync = |t: u64| json!({"time": t, "roomid": 3, "snapshot": {"towers": []}});
        Feed::new(Replay {
            info: Info {
                slot,
                result,
                length_ms: 9000,
                ..Default::default()
            },
            room: json!({"map": 1, "configid": 5, "numplayers": 1, "players": players}),
            events: vec![
                event(100, "buildingPlaced", json!({})),
                event(1000, "gameSync", sync(1000)),
                event(1200, "waveLaunched", json!({})),
                event(6000, "gameSync", sync(6000)),
                event(6100, "magicMine", json!({})),
            ],
        })
    }

    #[test]
    fn a_level_played_alone_gets_a_second_player() {
        let start = feed(json!([{"slot": 1, "screenname": "A"}]), 1, 0).start();
        let room = &start["roomData"];
        assert_eq!(room["numplayers"], 2);
        assert_eq!(room["players"][1]["slot"], 2);
        assert_eq!(
            start["userData"],
            json!({"slot": 1, "room": room["roomid"]})
        );
        let two = json!([{"slot": 1, "screenname": "A"}, {"slot": 3, "screenname": "B"}]);
        let start = feed(two, 3, 0).start();
        assert_eq!(start["roomData"]["players"].as_array().unwrap().len(), 2);
        assert_eq!(start["userData"]["slot"], 3);
    }

    #[test]
    fn events_come_when_they_are_due() {
        let kinds = |due: Vec<(String, Value)>| due.into_iter().map(|e| e.0).collect::<Vec<_>>();
        let mut f = feed(json!([{"slot": 1}]), 1, 0);
        assert!(f.due(50).is_empty());
        assert_eq!(kinds(f.due(150)), ["buildingPlaced"]);
        let sync = f.due(1100);
        assert_eq!(
            (sync[0].1["time"].as_i64(), &sync[0].1["roomid"]),
            (Some(1100), &json!(ROOM))
        );
        assert!(!f.over(20_000));
        assert_eq!(
            kinds(f.due(7000)),
            ["waveLaunched", "gameSync", "magicMine"]
        );
        assert!(!f.over(9000) && f.over(10_500));
        // Old snapshots are left out when catching up.
        let mut f = feed(json!([{"slot": 1}]), 1, 2);
        let all = ["buildingPlaced", "waveLaunched", "gameSync", "magicMine"];
        assert_eq!(kinds(f.due(8000)), all);
        assert!(!f.over(10_500) && f.over(29_000));
    }

    #[test]
    fn towers_are_put_right_when_twice_wrong() {
        let (a, b) = (json!("a"), json!("b"));
        let mut last = None;
        assert_eq!(fixes_now(&mut last, vec![a.clone()]), [a.clone()]);
        assert_eq!(fixes_now(&mut last, vec![a.clone(), b.clone()]), [a]);
        assert_eq!(fixes_now(&mut last, vec![b.clone()]), [b.clone()]);
        assert!(fixes_now(&mut last, vec![]).is_empty());
        assert!(fixes_now(&mut last, vec![b]).is_empty());
    }

    #[test]
    fn a_watcher_changes_nothing() {
        for module in [
            "buyUnlock",
            "levelWon",
            "giveMedal",
            "setStats",
            "addPoints",
        ] {
            assert!(changes_save(module) && !may_ask(module));
        }
        for module in [
            "placeBuilding",
            "removeTower",
            "broadcast",
            "chat",
            "gameOver",
        ] {
            assert!(!may_ask(module));
        }
    }
}
