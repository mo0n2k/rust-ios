//! The room server the host runs: what the game's old server did for one
//! multiplayer room. Pure logic (no sockets, no emulator), so it is tested
//! on its own. Requests come in as (slot, module, params) exactly as the
//! game sent them to its server; the answers are server events and
//! responses for one player, everyone, or everyone but the sender.

use super::competition;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum To {
    Slot(u8),
    All,
    Others(u8),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Out {
    /// A realtime event: `{type, data, R: "RCPTID"}`.
    Evt(String, Value),
    /// A server response (`roomData`, `userData`, ...).
    Resp(Value),
    /// A message to show the player.
    Info(String),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Phase {
    Lobby,
    /// Room data and the first gameStarted (closes the lobby) are out;
    /// waiting for every game to have its room built.
    Starting,
    Playing,
}

#[derive(Debug, Clone)]
pub struct Player {
    pub slot: u8,
    pub name: String,
    pub profile: Value,
    pub legit: bool,
    pub in_lobby: bool,
    pub ready: bool,
    pub room_ready: bool,
    /// launchWave requests this player sent this game.
    pub launches: u32,
}

pub struct Room {
    pub players: Vec<Player>,
    /// Config id of the level the host's lobby is open on.
    pub config: Option<i32>,
    /// Level data for that config (see `template_for`).
    pub template: Option<Value>,
    /// Most players the level takes.
    pub max: usize,
    pub phase: Phase,
    pub roomid: i64,
    /// Waves launched this game.
    pub waves: u32,
    /// Snapshots relayed.
    pub syncs: u32,
    /// Matches started.
    pub matches: usize,
}

/// Config gametypes of the three multiplayer modes.
/// The most players any level takes. Until the host picks a level, that
/// many may connect.
pub const MAX_PLAYERS: usize = 8;
pub const COMPETITION: i64 = 2;
pub const COOPERATIVE: i64 = 4;
pub const CAMPS: i64 = 5;

pub fn mode_name(gametype: i64) -> &'static str {
    match gametype {
        COMPETITION => "Competition",
        COOPERATIVE => "Cooperative",
        CAMPS => "Camps",
        _ => "Single player",
    }
}

pub(super) fn int(v: &Value) -> i64 {
    match v {
        Value::Number(n) => n.as_i64().unwrap_or(n.as_f64().unwrap_or(0.0) as i64),
        Value::String(s) => s.trim().parse::<f64>().map_or(0, |f| f as i64),
        Value::Bool(b) => *b as i64,
        _ => 0,
    }
}

/// What starts a match whose rooms are all built: the "Waiting for other
/// players" screen lifts once a room has seen every player (itself included)
/// ready, so mark them all, then start.
pub fn begin_events(slots: impl IntoIterator<Item = u8>) -> Vec<(String, Value)> {
    let ready = |slot| {
        let data = json!({"player": slot, "ready_forced": 0});
        ("playerIsReady".to_string(), data)
    };
    let mut out: Vec<_> = slots.into_iter().map(ready).collect();
    out.push(("gameStarted".into(), json!({})));
    out
}

/// The event a game's "broadcast" request is for the others.
pub fn broadcast_event(params: &Value) -> Option<(String, Value)> {
    let kind = params["type"].as_str().filter(|k| !k.is_empty())?;
    let data = match &params["data"] {
        // The game's writer leaves NUL bytes between tokens.
        Value::String(s) => serde_json::from_str(&s.replace('\0', "")).unwrap_or(json!({})),
        Value::Object(_) => params["data"].clone(),
        _ => json!({}),
    };
    Some((kind.to_string(), data))
}

/// A game's snapshot as the "gameSync" event for the others.
pub fn sync_data(snapshot: Value, roomid: i64) -> Value {
    let mut data = match snapshot {
        Value::Object(m) if m.contains_key("snapshot") => Value::Object(m),
        other => json!({"snapshot": other}),
    };
    data["roomid"] = json!(roomid);
    if data.get("time").is_none() {
        data["time"] = data["snapshot"]["time"].clone();
    }
    data
}

impl Default for Room {
    fn default() -> Self {
        Room {
            players: Vec::new(),
            config: None,
            template: None,
            max: MAX_PLAYERS,
            phase: Phase::Lobby,
            roomid: 1,
            waves: 0,
            syncs: 0,
            matches: 0,
        }
    }
}

impl Room {
    pub fn player(&self, slot: u8) -> Option<&Player> {
        self.players.iter().find(|p| p.slot == slot)
    }
    fn player_mut(&mut self, slot: u8) -> Option<&mut Player> {
        self.players.iter_mut().find(|p| p.slot == slot)
    }

    /// The lowest free slot, or None when the level is full.
    pub fn free_slot(&self) -> Option<u8> {
        let max = self.max.max(2) as u8;
        (1..=max).find(|s| self.player(*s).is_none())
    }

    pub fn add_player(
        &mut self,
        slot: u8,
        name: &str,
        profile: Value,
        legit: bool,
    ) -> Vec<(To, Out)> {
        self.players.retain(|p| p.slot != slot);
        self.players.push(Player {
            slot,
            name: name.to_string(),
            profile,
            legit,
            in_lobby: false,
            ready: false,
            room_ready: false,
            launches: 0,
        });
        self.players.sort_by_key(|p| p.slot);
        let mut out = vec![(To::Others(slot), Out::Info(format!("{name} joined.")))];
        out.extend(self.lobby_update());
        out
    }

    pub fn remove_player(&mut self, slot: u8) -> Vec<(To, Out)> {
        let Some(p) = self.player(slot) else {
            return Vec::new();
        };
        let name = p.name.clone();
        self.players.retain(|p| p.slot != slot);
        let mut out = vec![(To::All, Out::Info(format!("{name} left the game.")))];
        if self.phase == Phase::Lobby {
            out.extend(self.lobby_update());
        } else if self.players.len() <= 1 {
            // Nobody left to play with: the next lobby starts fresh.
            self.reset();
        } else if self.phase == Phase::Starting {
            out.extend(self.check_room_ready());
        }
        out
    }

    fn reset(&mut self) {
        self.phase = Phase::Lobby;
        self.waves = 0;
        for p in &mut self.players {
            p.ready = false;
            p.room_ready = false;
            p.launches = 0;
        }
    }

    /// The host opened (Some) or left (None) a lobby.
    pub fn set_lobby(&mut self, config: Option<(i32, Value, usize)>) -> Vec<(To, Out)> {
        match config {
            Some((c, template, max)) => {
                if self.config != Some(c) {
                    self.roomid += 1;
                }
                self.config = Some(c);
                self.template = Some(template);
                self.max = max.max(2);
                self.reset();
                if let Some(p) = self.player_mut(1) {
                    p.in_lobby = true;
                }
            }
            None => {
                self.config = None;
                self.reset();
                if let Some(p) = self.player_mut(1) {
                    p.in_lobby = false;
                }
            }
        }
        self.lobby_update()
    }

    fn player_entry(p: &Player) -> Value {
        let mut e = match &p.profile {
            Value::Object(m) => m.clone(),
            _ => Map::new(),
        };
        e.insert("slot".into(), json!(p.slot));
        e.insert("online".into(), json!(1));
        e.insert("active".into(), json!(1));
        // The lobby's ready marker.
        e.insert("ready".into(), json!(p.ready as i32));
        // Shown as a badge in the lobby: an unedited save.
        e.insert("legit".into(), json!(p.legit as i32));
        e.entry("screenname").or_insert_with(|| json!(p.name));
        Value::Object(e)
    }

    pub fn players_json(&self) -> Value {
        Value::Array(self.players.iter().map(Self::player_entry).collect())
    }

    /// Room data the lobby shows: level and players, no game yet.
    pub fn lobby_room_data(&self) -> Option<Value> {
        let config = self.config?;
        Some(json!({
            "configid": config,
            "roomid": self.roomid,
            "players": self.players_json(),
        }))
    }

    /// Sends the lobby to every player whose lobby is open.
    pub fn lobby_update(&self) -> Vec<(To, Out)> {
        let Some(room) = self.lobby_room_data() else {
            return Vec::new();
        };
        self.players
            .iter()
            .filter(|p| p.in_lobby)
            .map(|p| (To::Slot(p.slot), Out::Resp(json!({"roomData": room}))))
            .collect()
    }

    /// Full room data for starting the game.
    pub fn game_room_data(&self) -> Option<Value> {
        let template = self.template.as_ref()?;
        let mut room = match template {
            Value::Object(m) => m.clone(),
            _ => return None,
        };
        let n = self.players.len();
        let gametype = int(&room.get("gametype").cloned().unwrap_or(Value::Null));
        if gametype == CAMPS {
            camps_routes(&mut room, n);
        } else if gametype == COMPETITION {
            competition::set_up(&mut room, n);
        }
        // The map grid is only for placing bases; the game never sees it.
        room.remove(GRID_KEY);
        if let Some(Value::Array(bases)) = room.get("bases").cloned() {
            room.insert(
                "bases".into(),
                Value::Array(assign_bases(bases, gametype, n)),
            );
        }
        // Bases and spawns were dealt to players 1..=n. Someone may have left
        // the lobby, so hand them to the slots actually in it.
        let mut slots: Vec<u8> = self.players.iter().map(|p| p.slot).collect();
        slots.sort_unstable();
        if gametype == COMPETITION {
            // When two bases are as well protected, all bandits go for the
            // slightly closer one. Take turns having it.
            slots.rotate_left(self.matches % n.max(1));
        }
        assign_slots(&mut room, "bases", "player", &slots);
        if gametype == CAMPS {
            assign_slots(&mut room, "sources", "neutrality", &slots);
        }
        room.insert("configid".into(), json!(self.config?));
        room.insert("roomid".into(), json!(self.roomid));
        room.insert("numplayers".into(), json!(n));
        room.insert("players".into(), self.players_json());
        room.insert("status".into(), json!("game"));
        Some(Value::Object(room))
    }

    fn check_start(&mut self) -> Vec<(To, Out)> {
        if self.phase != Phase::Lobby
            || self.players.len() < 2
            || !self.players.iter().all(|p| p.ready && p.in_lobby)
        {
            return Vec::new();
        }
        let Some(room) = self.game_room_data() else {
            return Vec::new();
        };
        self.phase = Phase::Starting;
        self.matches += 1;
        self.waves = 0;
        let mut out = Vec::new();
        for p in &mut self.players {
            p.room_ready = false;
            p.launches = 0;
            out.push((
                To::Slot(p.slot),
                Out::Resp(json!({
                    "roomData": room,
                    "userData": {"slot": p.slot, "room": self.roomid},
                })),
            ));
        }
        // Closes the lobbies; the games then build their rooms.
        out.push((To::All, Out::Evt("gameStarted".into(), json!({}))));
        out
    }

    fn check_room_ready(&mut self) -> Vec<(To, Out)> {
        if self.phase != Phase::Starting || !self.players.iter().all(|p| p.room_ready) {
            return Vec::new();
        }
        self.phase = Phase::Playing;
        // Every room exists now.
        self.begin_events()
            .into_iter()
            .map(|(kind, data)| (To::All, Out::Evt(kind, data)))
            .collect()
    }

    pub fn begin_events(&self) -> Vec<(String, Value)> {
        begin_events(self.players.iter().map(|p| p.slot))
    }

    /// One request from the game in `slot`.
    pub fn handle(&mut self, slot: u8, module: &str, params: &Value) -> Vec<(To, Out)> {
        if self.player(slot).is_none() {
            return Vec::new();
        }
        let num = |k: &str| int(&params[k]);
        match module {
            "joinGame" | "quickmatch" | "bgsyncroom" => self.enter_lobby(slot),
            "room" => {
                if num("roomid") == 0 && !params["roomid"].is_null() {
                    self.leave_lobby(slot)
                } else {
                    self.enter_lobby(slot)
                }
            }
            "leaveLobby" => self.leave_lobby(slot),
            "matchMaking" => {
                if let Some(p) = self.player_mut(slot) {
                    p.ready = true;
                    p.in_lobby = true;
                }
                let mut out = self.lobby_update();
                out.push((
                    To::Others(slot),
                    Out::Evt(
                        "playerIsReady".into(),
                        json!({"player": slot, "ready_forced": 0}),
                    ),
                ));
                out.extend(self.check_start());
                out
            }
            "roomReady" => {
                if let Some(p) = self.player_mut(slot) {
                    p.room_ready = true;
                }
                self.check_room_ready()
            }
            "placeBuilding" => vec![(
                To::Others(slot),
                Out::Evt(
                    "buildingPlaced".into(),
                    json!({"building": {
                        "x": num("x"), "y": num("y"), "type": num("type"),
                        // Tower art is loaded for levels 1-3 only.
                        "player": slot, "level": 1,
                    }}),
                ),
            )],
            "changeBuilding" => vec![(
                To::Others(slot),
                Out::Evt(
                    "buildingChanged".into(),
                    json!({"x": num("x"), "y": num("y"), "action": params["action"].clone()}),
                ),
            )],
            "removeTower" => vec![(
                To::Others(slot),
                Out::Evt("removeTower".into(), json!({"x": num("x"), "y": num("y")})),
            )],
            "broadcast" => match broadcast_event(params) {
                Some((kind, data)) => vec![(To::Others(slot), Out::Evt(kind, data))],
                None => Vec::new(),
            },
            "launchWave" => {
                if self.phase != Phase::Playing {
                    return Vec::new();
                }
                let Some(p) = self.player_mut(slot) else {
                    return Vec::new();
                };
                p.launches += 1;
                let n = p.launches;
                // The first player to ask for wave n launches it for all;
                // the others' requests for the same wave are already served.
                if n > self.waves {
                    self.waves = n;
                    vec![(To::All, Out::Evt("waveLaunched".into(), json!({})))]
                } else {
                    Vec::new()
                }
            }
            "snapshot" => {
                // Only the host's game is asked for snapshots.
                if slot != 1 || self.phase == Phase::Lobby {
                    return Vec::new();
                }
                let snap = match &params["data"] {
                    // The game's writer leaves NUL bytes between tokens.
                    Value::String(s) => {
                        serde_json::from_str(&s.replace('\0', "")).unwrap_or(Value::Null)
                    }
                    v => v.clone(),
                };
                if snap.is_null() {
                    return Vec::new();
                }
                self.syncs += 1;
                let data = sync_data(snap, self.roomid);
                vec![(To::Others(1), Out::Evt("gameSync".into(), data))]
            }
            "chat" | "sendChatLine" | "sendLine" => {
                // The event proxy resolves author with GetPlayerByStrId.
                // Use the host-assigned ID, including for duplicate names.
                let Some(author) = self.player(slot).and_then(|p| p.profile["userid"].as_str())
                else {
                    return Vec::new();
                };
                let phrase = params["phrase"]
                    .as_str()
                    .or(params["line"].as_str())
                    .or(params["text"].as_str())
                    .unwrap_or("")
                    .to_string();
                vec![(
                    To::All,
                    Out::Evt(
                        "chatLine".into(),
                        json!({"author": author, "phrase": phrase}),
                    ),
                )]
            }
            "endGame" => {
                self.reset();
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn enter_lobby(&mut self, slot: u8) -> Vec<(To, Out)> {
        if let Some(p) = self.player_mut(slot) {
            p.in_lobby = true;
        }
        if self.phase != Phase::Lobby && self.players.iter().all(|p| !p.room_ready) {
            // Everyone came back to a lobby: the last game is over.
            self.reset();
        }
        self.lobby_update()
    }

    fn leave_lobby(&mut self, slot: u8) -> Vec<(To, Out)> {
        if let Some(p) = self.player_mut(slot) {
            p.in_lobby = false;
            p.ready = false;
        }
        self.lobby_update()
    }

    /// A game ended in `slot` (it went back to the menus).
    pub fn game_over(&mut self, slot: u8) {
        if let Some(p) = self.player_mut(slot) {
            p.room_ready = false;
            p.ready = false;
        }
        if self.players.iter().all(|p| !p.room_ready) {
            self.reset();
        }
    }
}

/// Key of the map grid in a lobby template (removed before the game gets it).
pub const GRID_KEY: &str = "_grid";

pub(super) fn json_list(v: Option<&Value>) -> Vec<Value> {
    match v {
        Some(Value::String(s)) => serde_json::from_str::<Value>(s).ok(),
        Some(v) => Some(v.clone()),
        None => None,
    }
    .and_then(|v| v.as_array().cloned())
    .unwrap_or_default()
}

/// Some single-player levels' waves name a spawn their list doesn't have (map
/// 300 has one spawn and uses two). Takes the missing ones from another level
/// on the same map, or else sends those bandits to the spawns there are.
fn add_missing_spawns(room: &mut Map<String, Value>, same_map: &[&Value]) {
    if waves_fit(&Value::Object(room.clone())) {
        return;
    }
    let mut spawns = json_list(room.get("sources"));
    for other in same_map {
        let theirs = json_list(other.get("sources"));
        spawns.extend(theirs.into_iter().skip(spawns.len()));
        room.insert("sources".into(), Value::Array(spawns.clone()));
        if waves_fit(&Value::Object(room.clone())) {
            return;
        }
    }
    let count = spawns.len();
    let waves = room.get_mut("waves").and_then(Value::as_array_mut);
    for wave in waves.into_iter().flatten().filter(|_| count > 0) {
        if let Some(list) = wave["sources"].as_str() {
            let fixed: Vec<String> = list
                .split(',')
                .map(|i| (i.trim().parse::<usize>().unwrap_or(0) % count).to_string())
                .collect();
            wave["sources"] = json!(fixed.join(","));
        }
    }
}

/// Whether every spawn a level's waves name is in its spawn list.
fn waves_fit(level: &Value) -> bool {
    let spawns = json_list(level.get("sources")).len();
    json_list(level.get("waves")).iter().all(|w| {
        w["sources"].as_str().is_none_or(|list| {
            list.split(',')
                .all(|i| i.trim().parse::<usize>().is_ok_and(|i| i < spawns))
        })
    })
}

/// The folder with the local server assets, as in ns_url_connection.
pub fn assets_root() -> std::path::PathBuf {
    std::env::var("TOUCHHLE_SERVER_ASSETS")
        .unwrap_or_else(|_| "touchHLE_server_assets".into())
        .into()
}

/// A level's hex grid: which tiles bandits can walk on, which take towers
/// and which are on screen. Stored row-major, like the game's
/// `map_<id>.xml`.
pub struct Grid {
    w: i64,
    h: i64,
    walk: Vec<bool>,
    build: Vec<bool>,
    shown: Vec<bool>,
}

impl Grid {
    /// Reads the hex layout, and each cell's `<w>` (walkable) and `<b>`
    /// (buildable) from a map xml.
    pub fn parse(xml: &str) -> Option<Grid> {
        let tag = |name: &str| -> Option<i64> {
            let start = xml.find(&format!("<{name}>"))? + name.len() + 2;
            xml[start..].split('<').next()?.trim().parse().ok()
        };
        let (w, h) = (tag("hex_width")?, tag("hex_height")?);
        let grid = &xml[xml.find("<hex_grid>")?..];
        let flags = |name: &str| -> Vec<bool> {
            grid.split("<c>")
                .skip(1)
                .filter_map(|c| {
                    let v = c.split(name).nth(1)?.split('<').next()?;
                    Some(v.trim() != "0")
                })
                .collect()
        };
        let (walk, build) = (flags("<w>"), flags("<b>"));
        // Maps have walkable tiles outside the picture, where nobody could
        // see a base. Tile centres as in CHexMap::UpdateCellPositions; the
        // game's own bases are all at least this far from the edges.
        let on_screen = |x: i64, y: i64| -> Option<bool> {
            let (base, side, hex) = (tag("hex_base")?, tag("hex_side")?, tag("hex_h")?);
            let px = tag("hex_offset_x")? + side + (base + side) * x + base / 2;
            let py = tag("hex_offset_y")? + hex * y + (x & 1) * (hex / 2) + hex / 2;
            let (right, bottom) = (tag("width_pixels")? - 60, tag("height_pixels")? - 50);
            Some((60..=right).contains(&px) && (50..=bottom).contains(&py))
        };
        let shown = (0..w * h)
            .map(|i| on_screen(i % w, i / w).unwrap_or(true))
            .collect();
        let cells = |list: &Vec<bool>| list.len() as i64 == w * h;
        (w > 0 && h > 0 && cells(&walk) && cells(&build)).then_some(Grid {
            w,
            h,
            walk,
            build,
            shown,
        })
    }

    /// The grid of map `map` from the local server assets, if they're there.
    pub fn load(assets: &std::path::Path, map: i64) -> Option<Grid> {
        let file = std::fs::File::open(assets.join("tdlevels").join(format!("{map}.zip"))).ok()?;
        let mut zip = zip::ZipArchive::new(file).ok()?;
        let mut entry = zip.by_name(&format!("maps/map_{map}.xml")).ok()?;
        let mut xml = String::new();
        std::io::Read::read_to_string(&mut entry, &mut xml).ok()?;
        Grid::parse(&xml)
    }

    pub fn from_value(v: &Value) -> Option<Grid> {
        let w = v["w"].as_i64()?;
        let h = v["h"].as_i64()?;
        let flags = |key: &str| -> Option<Vec<bool>> {
            let list: Vec<bool> = v[key].as_str()?.chars().map(|c| c == '1').collect();
            (list.len() as i64 == w * h).then_some(list)
        };
        let walk = flags("walk")?;
        Some(Grid {
            w,
            h,
            build: flags("build").unwrap_or_else(|| walk.clone()),
            shown: flags("shown").unwrap_or_else(|| vec![true; walk.len()]),
            walk,
        })
    }

    pub fn to_value(&self) -> Value {
        let flags = |list: &[bool]| -> String {
            list.iter().map(|&b| if b { '1' } else { '0' }).collect()
        };
        json!({"w": self.w, "h": self.h, "walk": flags(&self.walk),
            "build": flags(&self.build), "shown": flags(&self.shown)})
    }

    fn flag(&self, list: &[bool], (x, y): (i64, i64)) -> bool {
        x >= 0 && y >= 0 && x < self.w && y < self.h && list[(y * self.w + x) as usize]
    }

    fn walkable(&self, tile: (i64, i64)) -> bool {
        self.flag(&self.walk, tile)
    }

    /// Whether players can see this tile.
    pub fn shown(&self, tile: (i64, i64)) -> bool {
        self.flag(&self.shown, tile)
    }

    /// Steps from `from` to every tile bandits can reach, with `blocked`
    /// tiles in the way.
    pub fn distances(
        &self,
        from: (i64, i64),
        blocked: &[(i64, i64)],
    ) -> HashMap<(i64, i64), i64> {
        let mut out = HashMap::from([(from, 0)]);
        let mut queue = std::collections::VecDeque::from([(from, 0)]);
        while let Some((t, d)) = queue.pop_front() {
            for n in Self::steps(t) {
                if self.walkable(n) && !blocked.contains(&n) && !out.contains_key(&n) {
                    out.insert(n, d + 1);
                    queue.push_back((n, d + 1));
                }
            }
        }
        out
    }

    /// How many tiles within three steps of `from` can take a tower.
    pub fn space(&self, from: (i64, i64)) -> usize {
        let mut near = std::collections::HashSet::from([from]);
        for _ in 0..3 {
            near = near
                .iter()
                .flat_map(|&t| Self::steps(t).into_iter().chain([t]))
                .collect();
        }
        near.remove(&from);
        near.iter()
            .filter(|&&t| self.flag(&self.build, t) && self.shown(t))
            .count()
    }

    /// The six neighbours of a hex. Odd columns sit half a tile lower; on
    /// this layout every entrance of every level reaches its base.
    fn steps((x, y): (i64, i64)) -> [(i64, i64); 6] {
        let up = y - 1 + (x & 1);
        [
            (x, y - 1),
            (x, y + 1),
            (x - 1, up),
            (x - 1, up + 1),
            (x + 1, up),
            (x + 1, up + 1),
        ]
    }

    /// Walkable tiles reachable from `from` (which may itself be a base on
    /// a blocked tile), with their step distance.
    fn reachable(&self, from: (i64, i64)) -> Vec<((i64, i64), i64)> {
        let mut seen = vec![false; self.walk.len()];
        let mut out = Vec::new();
        let mut queue = std::collections::VecDeque::from([(from, 0)]);
        while let Some((t, d)) = queue.pop_front() {
            for n in Self::steps(t) {
                if self.walkable(n) && !seen[(n.1 * self.w + n.0) as usize] {
                    seen[(n.1 * self.w + n.0) as usize] = true;
                    out.push((n, d + 1));
                    queue.push_back((n, d + 1));
                }
            }
        }
        out
    }

    /// The closest walkable tile to a camp at `camp` that isn't a camp,
    /// breaking ties toward `target`.
    pub fn spawn_near(
        &self,
        camp: (i64, i64),
        target: (i64, i64),
        camps: &[(i64, i64)],
    ) -> Option<(i64, i64)> {
        let far = |t: (i64, i64)| (t.0 - target.0).pow(2) + (t.1 - target.1).pow(2);
        self.reachable(camp)
            .into_iter()
            .filter(|(t, _)| !camps.contains(t))
            .min_by_key(|&(t, d)| (d, far(t)))
            .map(|(t, _)| t)
    }

    /// A reachable walkable tile as far as possible from every camp.
    pub fn farthest_free(&self, camps: &[(i64, i64)]) -> Option<(i64, i64)> {
        let first = *camps.first()?;
        let near = |t: (i64, i64)| {
            camps
                .iter()
                .map(|c| (t.0 - c.0).pow(2) + (t.1 - c.1).pow(2))
                .min()
                .unwrap_or(0)
        };
        self.reachable(first)
            .into_iter()
            .map(|(t, _)| t)
            .filter(|t| !camps.contains(t))
            .max_by_key(|&t| (near(t), -t.1, -t.0))
    }
}

/// Turns owner numbers 1..=n in `room[list][..][key]` into lobby slots.
fn assign_slots(room: &mut Map<String, Value>, list: &str, key: &str, slots: &[u8]) {
    for v in room
        .get_mut(list)
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let owner = int(&v[key]);
        if let Some(slot) = usize::try_from(owner - 1).ok().and_then(|i| slots.get(i)) {
            v[key] = json!(slot.to_string());
        }
    }
}

/// The squared distance between the two closest bases.
fn nearest(bases: &[Value]) -> i64 {
    let gap = |a: &Value, b: &Value| {
        (int(&a["x"]) - int(&b["x"])).pow(2) + (int(&a["y"]) - int(&b["y"])).pow(2)
    };
    (1..bases.len())
        .flat_map(|i| (0..i).map(move |j| (i, j)))
        .map(|(i, j)| gap(&bases[i], &bases[j]))
        .min()
        .unwrap_or(i64::MAX)
}

/// The first base and then, one at a time, whichever is furthest from the
/// ones already picked.
fn spread(mut bases: Vec<Value>, count: usize) -> Vec<Value> {
    let at = |b: &Value| (int(&b["x"]), int(&b["y"]));
    let mut picked = vec![bases.remove(0)];
    while picked.len() < count && !bases.is_empty() {
        let gap = |b: &Value| {
            let (x, y) = at(b);
            picked
                .iter()
                .map(|p| (at(p).0 - x).pow(2) + (at(p).1 - y).pow(2))
                .min()
        };
        let far = (0..bases.len()).rev().max_by_key(|&i| gap(&bases[i]));
        picked.push(bases.remove(far.unwrap_or(0)));
    }
    picked
}

/// Build one shared set of routes. On single-base maps the original
/// entrance supplies a walkable location for the opposing camp.
fn camps_routes(room: &mut Map<String, Value>, players: usize) {
    if players < 2 {
        return;
    }
    let grid = room.get(GRID_KEY).and_then(Grid::from_value);
    let (Some(mut bases), Some(entrances)) = (
        room.get("bases").and_then(Value::as_array).cloned(),
        room.get("sources").and_then(Value::as_array),
    ) else {
        return;
    };
    if bases.is_empty() {
        return;
    }
    // One camp each. With several, the game ends a player's match when their
    // first camp falls while the others play on.
    if bases.len() > players {
        bases = spread(bases, players);
    }
    // Camps right next to each other end a match at once: let the entrances
    // compete for the spots too.
    if nearest(&bases) < 3 * 3 && !entrances.is_empty() {
        let mut spots = bases.clone();
        spots.extend(entrances.iter().map(|e| {
            let mut base = bases[0].clone();
            base["x"] = e["x"].clone();
            base["y"] = e["y"].clone();
            base
        }));
        bases = spread(spots, players);
    }
    // Still side by side: keep the first and pick free tiles for the others.
    if nearest(&bases) < 3 * 3 && grid.is_some() {
        bases.truncate(1);
    }
    for entrance in entrances {
        if bases.len() >= players {
            break;
        }
        let mut base = bases[0].clone();
        base["x"] = entrance["x"].clone();
        base["y"] = entrance["y"].clone();
        bases.push(base);
        // Not on or right by another camp, if a free tile can do instead.
        let gap = nearest(&bases);
        if gap == 0 || (gap < 3 * 3 && grid.is_some()) {
            bases.pop();
        }
    }
    if bases.len() < players {
        // Not enough bases and entrances: put the extra camps on walkable
        // tiles that the bandits can reach, as far from the others as the
        // map allows.
        if let Some(grid) = &grid {
            while bases.len() < players {
                let taken: Vec<(i64, i64)> =
                    bases.iter().map(|b| (int(&b["x"]), int(&b["y"]))).collect();
                let Some((x, y)) = grid.farthest_free(&taken) else {
                    break;
                };
                let mut base = bases[0].clone();
                base["x"] = json!(x.to_string());
                base["y"] = json!(y.to_string());
                bases.push(base);
            }
        }
    }
    if bases.len() < players {
        return;
    }
    // target 0 lets the game pathfind to a hostile base. A fixed player
    // number here leaves ground units stationary on their spawn tile.
    let sources: Vec<_> = bases
        .iter()
        .take(players)
        .enumerate()
        .map(|(i, b)| {
            // A base blocks its own tile. Spawn one step toward the target.
            let target = &bases[(i + 1) % players];
            let (mut x, mut y) = (int(&b["x"]), int(&b["y"]));
            let (tx, ty) = (int(&target["x"]), int(&target["y"]));
            let taken: Vec<(i64, i64)> =
                bases.iter().map(|b| (int(&b["x"]), int(&b["y"]))).collect();
            match grid
                .as_ref()
                .and_then(|g| g.spawn_near((x, y), (tx, ty), &taken))
            {
                // The closest walkable tile next to the camp, toward the target.
                Some(tile) => (x, y) = tile,
                None => {
                    let (dx, dy) = (tx - x, ty - y);
                    if dx.abs() >= dy.abs() {
                        x += dx.signum();
                    } else {
                        y += dy.signum();
                    }
                }
            }
            json!({"x": x.to_string(), "y": y.to_string(), "type": "0",
               "neutrality": (i + 1).to_string(), "target": "0"})
        })
        .collect();
    if let Some(waves) = room.get_mut("waves").and_then(Value::as_array_mut) {
        for wave in waves {
            if let Some(creeps) = wave["creeps"].as_str() {
                let routes: Vec<_> = creeps
                    .split(',')
                    .enumerate()
                    .map(|(i, _)| (i % players).to_string())
                    .collect();
                wave["sources"] = json!(routes.join(","));
            }
        }
    }
    room.insert("bases".into(), Value::Array(bases));
    room.insert("sources".into(), Value::Array(sources));
}

/// Bases for a multiplayer game made from a single-player level: in
/// Cooperative all players share them; in Competition and Camps every
/// player needs bases of their own, so they are dealt out in turn.
/// `competition::set_up` and `camps_routes` have made sure there are
/// enough; without the map's grid they can't always, and then the extra
/// players get a copy of the first base.
pub fn assign_bases(bases: Vec<Value>, gametype: i64, players: usize) -> Vec<Value> {
    let players = players.max(1);
    if bases.is_empty() {
        return bases;
    }
    if gametype == COOPERATIVE {
        // Owner 0 is everyone's base (CBaseManager::IsPlayerBasesAlive).
        return bases
            .into_iter()
            .map(|mut b| {
                b["player"] = json!("0");
                b
            })
            .collect();
    }
    let mut out: Vec<Value> = bases
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let mut b = b.clone();
            b["player"] = json!(((i % players) + 1).to_string());
            b
        })
        .collect();
    for p in bases.len()..players {
        let mut b = bases[0].clone();
        b["player"] = json!((p + 1).to_string());
        out.push(b);
    }
    out
}

/// Level data for a multiplayer config, made from the single-player level
/// on the same map (the server's own multiplayer levels are gone; the app
/// only has the single-player ones in `offlineConfigs`). `config` is the
/// entry in `userData.configs`, `offline` the `offlineConfigs` list.
/// sources/bases/waves are JSON strings there and objects here.
pub fn template_for(config: &Value, offline: &Value) -> Option<Value> {
    let map = int(&config["map"]);
    let list = offline.as_array()?;
    let same_map: Vec<&Value> = list.iter().filter(|c| int(&c["map"]) == map).collect();
    // Always the normal single-player level: the other kinds have rules of
    // their own (Sudden Death bases have 1 HP).
    let base = same_map
        .iter()
        .find(|c| int(&c["gametype"]) == 1)
        .or(same_map.first())?;
    let mut room = Map::new();
    for key in ["location", "map", "wavedelay"] {
        if let Some(v) = base.get(key) {
            room.insert(key.into(), v.clone());
        }
    }
    for key in ["sources", "bases", "waves"] {
        let v = match base.get(key) {
            Some(Value::String(s)) => serde_json::from_str(s).unwrap_or(Value::Null),
            Some(v) => v.clone(),
            None => Value::Null,
        };
        room.insert(key.into(), v);
    }
    add_missing_spawns(&mut room, &same_map);
    room.insert("gametype".into(), config["gametype"].clone());
    room.insert("configid".into(), config["configid"].clone());
    Some(Value::Object(room))
}

/// Most players a config takes (its `numplayers`, at least 2).
pub fn max_players(config: &Value) -> usize {
    int(&config["numplayers"]).clamp(2, 8) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks every multiplayer config in a level-data export against its
    /// map grid. Not run by default: it needs the game's own data, which is
    /// never committed. Export it to target/mp-compat/levels.json (see
    /// docs/MULTIPLAYER_COMPAT.md), then run
    /// `MP_LEVELS=target/mp-compat/levels.json cargo test --release --lib catalogue -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn catalogue_check() {
        let Ok(path) = std::env::var("MP_LEVELS") else {
            return;
        };
        let data: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let grids = &data["grids"];
        // With MP_DUMP, writes every room to that file, to compare two builds.
        let mut dump = String::new();
        let (mut checked, mut problems) = (0, 0);
        for config in data["configs"].as_array().unwrap() {
            let max = int(&config["numplayers"]);
            if max < 2 {
                continue;
            }
            let gt = int(&config["gametype"]);
            let map = config["map"].as_str().unwrap_or("").to_string();
            let grid = &grids[&map];
            let walk = |x: i64, y: i64| -> Option<i64> {
                let (w, h) = (grid["w"].as_i64()?, grid["h"].as_i64()?);
                if x < 0 || y < 0 || x >= w || y >= h {
                    return None;
                }
                grid["cells"][(y * w + x) as usize][0].as_i64()
            };
            let Some(template) = template_for(config, &data["offlineConfigs"]) else {
                println!("NO-TEMPLATE cfg {} map {map}", config["configid"]);
                problems += 1;
                continue;
            };
            let mut template = template;
            // A cell is [walkable, buildable, p, on screen]; the last is
            // optional.
            let flags = |i: usize| -> Option<String> {
                let cells = grid["cells"].as_array()?.iter();
                Some(cells.map(|c| if c[i] == 0 { '0' } else { '1' }).collect())
            };
            let map_grid = Grid::from_value(&json!({"w": grid["w"], "h": grid["h"],
                "walk": flags(0), "build": flags(1), "shown": flags(3)}));
            if let Some(g) = &map_grid {
                template[GRID_KEY] = g.to_value();
            }
            for n in 2..=max as usize {
                checked += 1;
                let mut r = Room::default();
                for p in 1..=n as u8 {
                    r.add_player(
                        p,
                        &format!("P{p}"),
                        json!({"screenname": format!("P{p}"), "userid": format!("p2p-{p}")}),
                        p == 1,
                    );
                }
                r.set_lobby(Some((
                    int(&config["configid"]) as i32,
                    template.clone(),
                    max as usize,
                )));
                let room = r.game_room_data().unwrap();
                dump += &format!("cfg {} map {map} gt {gt} n {n} {room}\n", config["configid"]);
                let mut notes = Vec::new();
                let empty = Vec::new();
                let bases = room["bases"].as_array().unwrap_or(&empty);
                let sources = room["sources"].as_array().unwrap_or(&empty);
                for (kind, list) in [("base", bases), ("spawn", sources)] {
                    for v in list {
                        let (x, y) = (int(&v["x"]), int(&v["y"]));
                        match walk(x, y) {
                            None => notes.push(format!("{kind} ({x},{y}) off the grid")),
                            Some(0) => notes.push(format!("{kind} ({x},{y}) not walkable")),
                            _ => {}
                        }
                    }
                }
                if gt != COOPERATIVE {
                    for p in 1..=n {
                        if !bases.iter().any(|b| int(&b["player"]) == p as i64) {
                            notes.push(format!("player {p} has no base"));
                        }
                    }
                }
                if bases.iter().any(|b| int(&b["hp"]) < 10) {
                    notes.push("a base has almost no health".into());
                }
                if gt != COOPERATIVE && nearest(bases) == 0 {
                    notes.push("bases share a tile".into());
                }
                if gt == COMPETITION {
                    match &map_grid {
                        Some(g) => {
                            let (unfair, walks) = competition::check(&room, g, n);
                            notes.extend(unfair);
                            println!(
                                "walks: cfg {} map {map} n {n}: {walks:.1?}",
                                config["configid"]
                            );
                        }
                        None => notes.push("no grid".into()),
                    }
                }
                if gt == CAMPS {
                    if nearest(bases) < 9 {
                        notes.push("camps next to each other".into());
                    }
                    if sources.len() != n {
                        notes.push(format!(
                            "camps kept {} spawns for {n} players",
                            sources.len()
                        ));
                    }
                    for s in sources {
                        if bases.iter().any(|b| b["x"] == s["x"] && b["y"] == s["y"]) {
                            notes.push(format!("spawn ({},{}) on a base", s["x"], s["y"]));
                        }
                    }
                }
                for wave in room["waves"].as_array().unwrap_or(&empty) {
                    if let Some(list) = wave["sources"].as_str() {
                        if list.split(',').any(|i| {
                            i.trim()
                                .parse::<usize>()
                                .map_or(true, |i| i >= sources.len())
                        }) {
                            notes.push("a wave uses a missing spawn".into());
                            break;
                        }
                    }
                }
                notes.dedup();
                if !notes.is_empty() {
                    problems += 1;
                    println!(
                        "cfg {} map {map} gt {gt} n {n}: {}",
                        config["configid"],
                        notes.join("; ")
                    );
                }
            }
        }
        if let Some(path) = std::env::var_os("MP_DUMP") {
            std::fs::write(path, dump).unwrap();
        }
        println!("checked {checked} config/player-count combinations, {problems} with problems");
    }

    fn room_with_two() -> Room {
        let mut r = Room::default();
        r.add_player(1, "Host", json!({"screenname": "Host"}), true);
        r.add_player(
            2,
            "Guest",
            json!({"screenname": "Guest", "userid": "p2p-2"}),
            false,
        );
        let template = json!({"gametype": "4", "map": "300", "bases": [{"x": "1", "player": "1"}]});
        r.set_lobby(Some((11, template, 2)));
        r
    }

    fn events(out: &[(To, Out)], kind: &str) -> usize {
        out.iter()
            .filter(|(_, o)| matches!(o, Out::Evt(t, _) if t == kind))
            .count()
    }

    #[test]
    fn eight_can_connect_before_a_level_is_picked() {
        let mut r = Room::default();
        for slot in 1..=8 {
            assert_eq!(r.free_slot(), Some(slot));
            r.add_player(slot, "P", json!({}), true);
        }
        assert_eq!(r.free_slot(), None);
    }

    #[test]
    fn a_gap_in_the_slots_leaves_nobody_without_a_base() {
        let mut r = Room::default();
        r.add_player(1, "Host", json!({}), true);
        r.add_player(3, "Third", json!({}), true);
        let template = json!({"gametype": "5", "map": "1",
            "bases": [{"x": "1", "y": "1", "player": "1"}, {"x": "9", "y": "1", "player": "1"}],
            "sources": [{"x": "5", "y": "0"}], "waves": []});
        r.set_lobby(Some((1, template, 4)));
        let room = r.game_room_data().unwrap();
        let owners = |list: &str, key: &str| -> Vec<i64> {
            room[list].as_array().unwrap().iter().map(|v| int(&v[key])).collect()
        };
        assert_eq!(owners("bases", "player"), [1, 3]);
        assert_eq!(owners("sources", "neutrality"), [1, 3]);
    }

    #[test]
    fn competition_players_take_turns_with_the_bases() {
        let mut r = room_with_two();
        r.template = Some(json!({"gametype": "2",
            "bases": [{"x": "1", "y": "1"}, {"x": "9", "y": "1"}], "sources": [], "waves": []}));
        let owners = |r: &Room| -> Vec<i64> {
            let room = r.game_room_data().unwrap();
            room["bases"].as_array().unwrap().iter().map(|b| int(&b["player"])).collect()
        };
        assert_eq!(owners(&r), [1, 2]);
        r.matches += 1;
        assert_eq!(owners(&r), [2, 1]);
        r.matches += 1;
        assert_eq!(owners(&r), [1, 2]);
    }

    #[test]
    fn camps_get_one_camp_each_far_apart() {
        // The Arctic: five bases in one column.
        let bases: Vec<Value> = (4..9)
            .map(|y| json!({"x": "9", "y": y.to_string(), "player": "1"}))
            .collect();
        let ys = |n| -> Vec<i64> { spread(bases.clone(), n).iter().map(|b| int(&b["y"])).collect() };
        assert_eq!(ys(2), [4, 8]);
        assert_eq!(ys(3), [4, 8, 6]);
        assert_eq!(ys(5).len(), 5);
    }

    #[test]
    fn camps_side_by_side_move_to_an_entrance() {
        // Skate Track: two bases one tile apart.
        let mut room = json!({
            "bases": [{"x": "15", "y": "7"}, {"x": "16", "y": "8"}],
            "sources": [{"x": "1", "y": "7"}], "waves": []});
        camps_routes(room.as_object_mut().unwrap(), 2);
        let xs: Vec<i64> = room["bases"].as_array().unwrap().iter().map(|b| int(&b["x"])).collect();
        assert_eq!(xs, [15, 1]);
        assert_eq!(room["sources"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn missing_spawns_never_change_the_level() {
        // Desert Freighter: the waves use two spawns, the level has one, and
        // the Sudden Death level that has both gives its base 1 HP.
        let level = |gt: &str, hp: &str, spawns: &str| {
            json!({"map": "300", "gametype": gt, "location": "2", "wavedelay": "1",
                "sources": spawns, "bases": format!(r#"[{{"x":"16","y":"8","hp":"{hp}"}}]"#),
                "waves": r#"[{"creeps":"1,1","sources":"0,1"}]"#})
        };
        let one = r#"[{"x":"4","y":"11"}]"#;
        let two = r#"[{"x":"4","y":"11"},{"x":"5","y":"2"}]"#;
        let config = json!({"map": "300", "gametype": "5", "configid": "12"});
        let offline = json!([level("3", "1", two), level("1", "100", one)]);
        let t = template_for(&config, &offline).unwrap();
        assert_eq!(t["bases"][0]["hp"], "100");
        assert_eq!(t["sources"].as_array().unwrap().len(), 2);
        assert_eq!(t["waves"][0]["sources"], "0,1");
        // Nobody has the second spawn: its bandits use the first.
        let t = template_for(&config, &json!([level("1", "100", one)])).unwrap();
        assert_eq!(t["waves"][0]["sources"], "0,0");
    }

    #[test]
    fn hexes_step_diagonally() {
        // Seen live: odd columns sit lower, so (3,1) touches (4,2).
        assert!(Grid::steps((3, 1)).contains(&(4, 2)));
        assert!(Grid::steps((0, 7)).contains(&(1, 6)));
        assert!(!Grid::steps((0, 7)).contains(&(1, 8)));
    }

    #[test]
    fn lobby_ready_start_and_waves() {
        let mut r = room_with_two();
        let out = r.handle(2, "joinGame", &json!({"config": "11"}));
        assert!(out
            .iter()
            .any(|(to, o)| *to == To::Slot(2) && matches!(o, Out::Resp(_))));
        assert_eq!(r.players_json().as_array().unwrap().len(), 2);
        assert!(events(&r.handle(1, "matchMaking", &json!({})), "gameStarted") == 0);
        let out = r.handle(2, "matchMaking", &json!({}));
        assert_eq!(events(&out, "gameStarted"), 1);
        assert_eq!(r.phase, Phase::Starting);
        let start = out
            .iter()
            .rev()
            .find(|(to, o)| *to == To::Slot(2) && matches!(o, Out::Resp(_)))
            .unwrap();
        let Out::Resp(body) = &start.1 else { panic!() };
        assert_eq!(body["userData"]["slot"], json!(2));
        assert_eq!(body["roomData"]["numplayers"], json!(2));
        // Waves are refused until every room is built.
        assert!(r.handle(1, "launchWave", &json!({})).is_empty());
        assert!(r.handle(1, "roomReady", &json!({})).is_empty());
        let out = r.handle(2, "roomReady", &json!({}));
        assert_eq!(events(&out, "gameStarted"), 1);
        // Everyone is marked ready in every room, the sender included.
        assert_eq!(events(&out, "playerIsReady"), 2);
        assert_eq!(r.phase, Phase::Playing);
        // Both games ask for wave 1: it launches once.
        assert_eq!(
            events(&r.handle(2, "launchWave", &json!({})), "waveLaunched"),
            1
        );
        assert!(r.handle(1, "launchWave", &json!({})).is_empty());
        assert_eq!(
            events(&r.handle(1, "launchWave", &json!({})), "waveLaunched"),
            1
        );
    }

    #[test]
    fn snapshot_with_nul_bytes() {
        let mut r = room_with_two();
        r.phase = Phase::Playing;
        let raw = "{\"time\"\0:5\0,\0\"bases\"\0:[]}";
        let out = r.handle(1, "snapshot", &json!({"data": raw}));
        assert_eq!(events(&out, "gameSync"), 1);
    }

    #[test]
    fn relays_go_to_the_others() {
        let mut r = room_with_two();
        let out = r.handle(
            2,
            "placeBuilding",
            &json!({"x": "3", "y": "4", "type": "1"}),
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, To::Others(2));
        let Out::Evt(t, d) = &out[0].1 else { panic!() };
        assert_eq!(t, "buildingPlaced");
        assert_eq!(d["building"]["player"], json!(2));
        assert_eq!(d["building"]["x"], json!(3));
        let out = r.handle(
            1,
            "broadcast",
            &json!({"type": "magicFreeze", "data": "{\"freezers\":[]}"}),
        );
        assert_eq!(
            out[0].1,
            Out::Evt("magicFreeze".into(), json!({"freezers": []}))
        );
    }

    #[test]
    fn players_leaving() {
        let mut r = room_with_two();
        r.handle(2, "room", &json!({"roomid": "0"}));
        assert!(!r.player(2).unwrap().in_lobby);
        let out = r.remove_player(2);
        assert!(out
            .iter()
            .any(|(_, o)| matches!(o, Out::Info(m) if m.contains("Guest left"))));
        assert_eq!(r.free_slot(), Some(2));
    }

    #[test]
    fn chat_and_magic_use_the_game_request_names() {
        let mut r = room_with_two();
        let chat = r.handle(2, "sendChatLine", &json!({"phrase":"hello"}));
        assert_eq!(
            chat,
            vec![(
                To::All,
                Out::Evt(
                    "chatLine".into(),
                    json!({"author":"p2p-2","phrase":"hello"})
                )
            )]
        );
        let spell = json!({"lsd":[{"time":0},{"time":15000}]});
        let wire = spell.to_string().replace(':', "\0:");
        let out = r.handle(2, "broadcast", &json!({"type":"magicLsd","data":wire}));
        assert_eq!(
            out,
            vec![(To::Others(2), Out::Evt("magicLsd".into(), spell))]
        );
    }

    #[test]
    fn camps_routes_use_opposing_bases() {
        let mut r = room_with_two();
        r.template = Some(json!({
            "gametype": "5",
            "bases": [{"x":"16","y":"8","hp":"100"}],
            "sources": [{"x":"4","y":"11"}],
            "waves": [{"creeps":"1,2,3,4","sources":"0,0,0,0"}]
        }));
        let room = r.game_room_data().unwrap();
        assert_eq!(room, r.game_room_data().unwrap());
        assert_eq!(room["bases"][1]["x"], "4");
        assert_eq!(room["bases"][1]["hp"], "100");
        for i in 0..2 {
            let source = &room["sources"][i];
            assert_eq!(source["x"], ["15", "5"][i]);
            assert_eq!(source["neutrality"], room["bases"][i]["player"]);
            assert_eq!(source["target"], "0");
        }
        assert_eq!(room["waves"][0]["sources"], "0,1,0,1");
    }

    #[test]
    fn bases_per_mode() {
        let one = vec![json!({"x": "1", "player": "1"})];
        let coop = assign_bases(one.clone(), COOPERATIVE, 2);
        assert_eq!(coop.len(), 1);
        assert_eq!(coop[0]["player"], json!("0"));
        let comp = assign_bases(one, COMPETITION, 2);
        assert_eq!(comp.len(), 2);
        assert_eq!(comp[1]["player"], json!("2"));
        let three = vec![json!({"x": "1"}), json!({"x": "2"}), json!({"x": "3"})];
        let camps = assign_bases(three, CAMPS, 2);
        assert_eq!(
            camps
                .iter()
                .map(|b| b["player"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["1", "2", "1"]
        );
    }

    #[test]
    fn template_from_single_player_level() {
        let config = json!({"configid": "11", "gametype": "4", "map": "300", "numplayers": "2"});
        let offline = json!([
            {"configid": 10, "gametype": "3", "map": "300", "bases": "[]"},
            {"configid": 8, "gametype": "1", "map": "300", "location": "2", "wavedelay": "5",
             "bases": "[{\"x\":\"16\",\"y\":\"8\",\"player\":\"1\"}]", "sources": "[]", "waves": "[{\"type\":\"1\"}]"},
        ]);
        let t = template_for(&config, &offline).unwrap();
        assert_eq!(t["bases"][0]["x"], json!("16"));
        assert_eq!(t["gametype"], json!("4"));
        assert_eq!(t["waves"][0]["type"], json!("1"));
        assert_eq!(max_players(&config), 2);
    }
}
