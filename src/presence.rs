//! Discord Rich Presence for Spice Bandits HD 1.14: shows on the player's
//! Discord profile what they are doing (menus, or the level, mode and wave,
//! and how many play). [ipc] talks to the Discord app on this computer; this
//! file reads the game.
//!
//! Off unless the launcher's setting is on (`TOUCHHLE_DISCORD=1`). Player
//! names and addresses are never part of the status.
//!
//! `TOUCHHLE_DISCORD_TEST_PIPE=<pipe or socket path>` is for testing: it uses
//! only that path, never the real Discord app.

mod ipc;

use crate::frameworks::foundation::ns_string::get_static_str;
use crate::hotkeys;
use crate::objc::{id, msg, msg_class, nil};
use crate::p2p;
use crate::Environment;
use ipc::{Activity, Client};
use serde_json::Value;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The application ID from Discord's developer portal. It is public, not a
/// secret. Empty: the feature is off. How to make one:
/// `dev-docs/discord-presence.md`.
pub const APP_ID: &str = "1585039938900992142";

const TEST_PIPE: &str = "TOUCHHLE_DISCORD_TEST_PIPE";

/// Whether this build can show a status at all (also used by the launcher).
pub fn available() -> bool {
    !APP_ID.is_empty() || std::env::var_os(TEST_PIPE).is_some()
}

static CLIENT: OnceLock<Option<Client>> = OnceLock::new();

fn client() -> Option<&'static Client> {
    CLIENT
        .get_or_init(|| {
            if !available() || !std::env::var("TOUCHHLE_DISCORD").is_ok_and(|v| v == "1") {
                return None;
            }
            let start = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
            let paths = match std::env::var_os(TEST_PIPE) {
                Some(p) => vec![p.into()],
                None => ipc::paths(),
            };
            let id = if APP_ID.is_empty() { "test" } else { APP_ID };
            log!("Discord status: on");
            Client::start(ipc::Config::new(paths, id, start))
        })
        .as_ref()
}

/// Called on the main thread before each round of event handling; reads the
/// game once a second.
pub fn tick(env: &mut Environment) {
    if !hotkeys::enabled() {
        return;
    }
    let Some(client) = client() else {
        return;
    };
    static READER: Mutex<Option<(Instant, Reader)>> = Mutex::new(None);
    let Ok(mut guard) = READER.lock() else {
        return;
    };
    let now = Instant::now();
    let (next, reader) = guard.get_or_insert_with(|| (now, Reader::default()));
    if now < *next {
        return;
    }
    *next = now + Duration::from_secs(1);
    client.set(reader.read(env));
}

/// Clears the status before the game closes. Waits a moment at most. After a
/// crash Discord clears it itself, when the connection drops.
pub fn shutdown() {
    if let Some(Some(client)) = CLIENT.get() {
        client.stop(Duration::from_millis(300));
    }
}

/// What the game says about the current room. A lobby has only the level
/// table's `config`, a single-player level only the other two.
#[derive(Clone, Copy, Default, PartialEq)]
struct Room {
    config: i64,
    location: i64,
    gametype: i64,
}

/// What to show for a room.
#[derive(Default)]
struct Level {
    name: String,
    gametype: i64,
    max_players: usize,
}

/// Remembers the last room, so the game's tables are read once per level.
#[derive(Default)]
struct Reader {
    room: Room,
    level: Level,
}

impl Reader {
    fn read(&mut self, env: &mut Environment) -> Activity {
        let waves = hotkeys::waves(env);
        let lobby = p2p::game::lobby_open();
        if waves.is_none() && !lobby {
            return Activity::menus();
        }
        let room = current_room(env);
        if room != self.room {
            self.room = room;
            self.level = level(
                room,
                waves.is_none(),
                &p2p::game::user_data_value(env, "configs"),
                &p2p::game::user_data_value(env, "tower_locations"),
            );
        }
        let players = if lobby || p2p::game::in_game() {
            p2p::game::player_count()
        } else {
            0
        };
        describe(&self.level, waves, players)
    }
}

/// `waves` is (current, total) in a level, None in a multiplayer lobby;
/// `players` is 0 when playing alone.
fn describe(level: &Level, waves: Option<(u32, u32)>, players: usize) -> Activity {
    let mut state = Vec::new();
    match level.gametype {
        1 => state.push("Normal".to_string()),
        3 => state.push("Sudden death".into()),
        6 => state.push("Air attack".into()),
        t @ (p2p::room::COMPETITION | p2p::room::COOPERATIVE | p2p::room::CAMPS) => {
            state.push(p2p::room::mode_name(t).into())
        }
        _ => {}
    }
    match waves {
        Some((n, total)) if n > 0 && n <= total => state.push(format!("Wave {n} of {total}")),
        _ => {}
    }
    if players > 0 {
        let max = level.max_players.max(players);
        state.push(format!("{players} of {max} players"));
    }
    let details = match (waves, level.name.is_empty()) {
        (Some(_), true) => "Playing a level".to_string(),
        (Some(_), false) => level.name.clone(),
        (None, true) => "Multiplayer lobby".into(),
        (None, false) => format!("Multiplayer lobby: {}", level.name),
    };
    Activity {
        details,
        state: state.join(" \u{b7} "),
    }
}

fn current_room(env: &mut Environment) -> Room {
    let player: id = msg_class![env; TDSession player];
    if player == nil {
        return Room::default();
    }
    let room: id = msg![env; player roomData];
    if room == nil {
        return Room::default();
    }
    let mut get = |key: &'static str| {
        let key = get_static_str(env, key);
        let value: id = msg![env; room objectForKey:key];
        p2p::int(&p2p::game::to_json(env, value))
    };
    Room {
        config: get("configid"),
        location: get("location"),
        gametype: get("gametype"),
    }
}

/// The name of the level being played, or "".
pub fn level_name(env: &mut Environment) -> String {
    let room = current_room(env);
    let configs = p2p::game::user_data_value(env, "configs");
    let places = p2p::game::user_data_value(env, "tower_locations");
    level(room, false, &configs, &places).name
}

/// Looks a room up in the game's tables of levels and places.
fn level(room: Room, lobby: bool, configs: &Value, places: &Value) -> Level {
    let find = |list: &Value, matches: &dyn Fn(&Value) -> bool| -> Value {
        list.as_array()
            .and_then(|a| a.iter().find(|e| matches(e)))
            .cloned()
            .unwrap_or(Value::Null)
    };
    let known = !lobby && room.location > 0 && room.gametype > 0;
    let entry = find(configs, &|e| {
        if known {
            p2p::int(&e["location"]) == room.location && p2p::int(&e["gametype"]) == room.gametype
        } else {
            room.config > 0 && p2p::int(&e["configid"]) == room.config
        }
    });
    let (location, gametype) = if known {
        (room.location, room.gametype)
    } else {
        (p2p::int(&entry["location"]), p2p::int(&entry["gametype"]))
    };
    let place = find(places, &|e| p2p::int(&e["id"]) == location);
    Level {
        name: place["name"].as_str().unwrap_or("").trim().to_string(),
        gametype,
        max_players: p2p::room::max_players(&entry),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn status_texts() {
        let cave = |gametype| Level {
            name: "The Cave".into(),
            gametype,
            max_players: 4,
        };
        let check = |l: &Level, waves, players, details: &str, state: &str| {
            let a = describe(l, waves, players);
            assert_eq!((&*a.details, &*a.state), (details, state));
        };
        check(
            &cave(1),
            Some((3, 20)),
            0,
            "The Cave",
            "Normal · Wave 3 of 20",
        );
        check(&cave(3), Some((0, 20)), 0, "The Cave", "Sudden death");
        check(
            &cave(4),
            Some((3, 20)),
            2,
            "The Cave",
            "Cooperative · Wave 3 of 20 · 2 of 4 players",
        );
        check(
            &cave(5),
            None,
            1,
            "Multiplayer lobby: The Cave",
            "Camps · 1 of 4 players",
        );
        check(&Level::default(), Some((0, 0)), 0, "Playing a level", "");
    }

    #[test]
    fn finds_the_level() {
        let configs = json!([
            {"configid": "8", "location": "2", "gametype": "1", "numplayers": "1"},
            {"configid": "11", "location": "2", "gametype": "4", "numplayers": "3"},
        ]);
        let places = json!([{"id": 1.0, "name": "Tutorial"}, {"id": 2.0, "name": "Freighter"}]);
        let get = |config, location, gametype, lobby| {
            let room = Room {
                config,
                location,
                gametype,
            };
            let l = level(room, lobby, &configs, &places);
            (l.name, l.gametype, l.max_players)
        };
        assert_eq!(get(0, 2, 1, false), ("Freighter".into(), 1, 2));
        assert_eq!(get(11, 2, 4, false), ("Freighter".into(), 4, 3));
        assert_eq!(get(11, 0, 0, true), ("Freighter".into(), 4, 3));
        // Left over from the level played before.
        assert_eq!(get(11, 1, 1, true), ("Freighter".into(), 4, 3));
        assert_eq!(get(99, 0, 0, true), (String::new(), 0, 2));
        assert_eq!(get(0, 0, 0, false), (String::new(), 0, 2));
    }
}
