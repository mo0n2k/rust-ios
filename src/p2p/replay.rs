/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Replay files: a level as the events and snapshots a multiplayer host would
//! send. Written by [super::record], played by [super::watch], listed by the
//! launcher. Nothing here touches the game, so it is tested on its own.
//!
//! The file: [MAGIC], the format version (one byte), then the same [Info]
//! line twice: once plain with its length in front (4 bytes, big-endian), so
//! that a list of replays is quick to read, and once as the first line of the
//! gzipped rest. After it come the room (`roomData`) and one
//! `[ms, type, data]` line per event. Gzip's checksum finds damaged files.
//!
//! A replay may come from someone else, so everything read is checked: sizes,
//! the kinds of events, and the numbers in them.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"SBREPLAY";
/// Raise when old files can no longer be played.
const FORMAT: u8 = 1;
pub const EXTENSION: &str = "sbreplay";
/// The folder in the data directory.
pub const FOLDER: &str = "replays";
/// All replays together; the oldest go when a new one would pass it.
pub const FOLDER_LIMIT: u64 = 200 * 1024 * 1024;
/// Largest file and largest unpacked replay that is read or recorded.
const FILE_LIMIT: u64 = 32 * 1024 * 1024;
pub const UNPACKED_LIMIT: u64 = 128 * 1024 * 1024;
const INFO_LIMIT: usize = 64 * 1024;
/// A replay longer than this (in game time) is not believed.
const LONGEST_MS: u64 = 12 * 3600 * 1000;

const TOO_OLD: &str = "This replay was made by another version and can't be played.";
const DAMAGED: &str = "This replay file is damaged.";

/// The events a replay may hold: what a level sends while it is played.
const EVENTS: [&str; 11] = [
    "gameSync",
    "buildingPlaced",
    "buildingChanged",
    "removeTower",
    "waveLaunched",
    "magicFreeze",
    "magicMine",
    "magicPortal",
    "magicActDef",
    "magicLsd",
    "chatLine",
];

pub fn is_event(kind: &str) -> bool {
    EVENTS.contains(&kind)
}

/// What the list of replays shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    /// The build that recorded it.
    pub build: String,
    pub level: String,
    pub gametype: i64,
    pub players: usize,
    /// Seconds since 1970.
    pub date: u64,
    pub length_ms: u64,
    /// 0 left early, 1 lost, 2 won.
    pub result: u8,
    /// Which player's side it shows.
    pub slot: u8,
}

impl Info {
    pub fn mode(&self) -> &'static str {
        match self.gametype {
            1 => "Normal",
            3 => "Sudden death",
            6 => "Air attack",
            t => super::room::mode_name(t),
        }
    }

    pub fn outcome(&self) -> &'static str {
        match self.result {
            1 => "Lost",
            2 => "Won",
            _ => "Not finished",
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "build": self.build, "level": self.level, "gametype": self.gametype,
            "players": self.players, "date": self.date, "length": self.length_ms,
            "result": self.result, "slot": self.slot,
        })
    }

    fn from_json(v: &Value) -> Option<Info> {
        let text = |k: &str| -> Option<String> {
            let clean = v[k].as_str()?.chars().filter(|c| !c.is_control());
            Some(clean.take(80).collect())
        };
        Some(Info {
            build: text("build")?,
            level: text("level")?,
            gametype: v["gametype"].as_i64()?,
            players: v["players"].as_u64()?.min(8) as usize,
            date: v["date"].as_u64()?,
            length_ms: v["length"].as_u64().filter(|&l| l <= LONGEST_MS)?,
            result: v["result"].as_u64().filter(|&r| r <= 2)? as u8,
            slot: v["slot"].as_u64().filter(|s| (1..=8).contains(s))? as u8,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// On the level's own clock, which stands still while it is paused.
    pub ms: u64,
    pub kind: String,
    pub data: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Replay {
    pub info: Info,
    pub room: Value,
    pub events: Vec<Event>,
}

/// Events as they are written, so that a long level is not kept as objects.
pub fn event_line(ms: u64, kind: &str, data: &Value) -> Vec<u8> {
    let mut line = serde_json::to_vec(&json!([ms, kind, data])).unwrap_or_default();
    line.push(b'\n');
    line
}

/// A whole file from its parts; `lines` are [event_line]s.
pub fn pack(info: &Info, room: &Value, lines: &[u8]) -> std::io::Result<Vec<u8>> {
    let info = serde_json::to_vec(&info.to_json())?;
    let mut out = MAGIC.to_vec();
    out.push(FORMAT);
    out.extend((info.len() as u32).to_be_bytes());
    out.extend(&info);
    let mut gz = flate2::write::GzEncoder::new(out, flate2::Compression::default());
    gz.write_all(&info)?;
    gz.write_all(b"\n")?;
    gz.write_all(&serde_json::to_vec(room)?)?;
    gz.write_all(b"\n")?;
    gz.write_all(lines)?;
    gz.finish()
}

/// Reads up to and including the plain info. Also returns its bytes.
fn read_start(r: &mut impl Read) -> Result<(Info, Vec<u8>), String> {
    let damaged = |_| DAMAGED.to_string();
    let mut start = [0u8; 13];
    r.read_exact(&mut start).map_err(damaged)?;
    if &start[..8] != MAGIC {
        return Err("This file is not a replay.".into());
    }
    if start[8] != FORMAT {
        return Err(TOO_OLD.into());
    }
    let len = u32::from_be_bytes([start[9], start[10], start[11], start[12]]) as usize;
    if len > INFO_LIMIT {
        return Err(DAMAGED.into());
    }
    let mut bytes = vec![0; len];
    r.read_exact(&mut bytes).map_err(damaged)?;
    let info = serde_json::from_slice(&bytes).ok();
    let info = info.as_ref().and_then(Info::from_json).ok_or(DAMAGED)?;
    Ok((info, bytes))
}

/// Only what the list shows.
pub fn read_info(path: &Path) -> Result<Info, String> {
    let f = std::fs::File::open(path).map_err(|_| "This replay can't be opened.")?;
    Ok(read_start(&mut BufReader::new(f))?.0)
}

/// Reads and checks a whole replay.
pub fn read(path: &Path) -> Result<Replay, String> {
    let f = std::fs::File::open(path).map_err(|_| "This replay can't be opened.")?;
    if f.metadata().map_or(true, |m| m.len() > FILE_LIMIT) {
        return Err("This replay is too big.".into());
    }
    unpack(BufReader::new(f), UNPACKED_LIMIT)
}

fn unpack(mut r: impl Read, limit: u64) -> Result<Replay, String> {
    let (info, bytes) = read_start(&mut r)?;
    // Read past the limit by one, to tell a too big file from a whole one.
    let mut rest = BufReader::new(flate2::read::GzDecoder::new(r).take(limit + 1));
    let mut total = 0u64;
    let mut line = Vec::new();
    let mut next = |line: &mut Vec<u8>| -> Result<bool, String> {
        line.clear();
        let n = rest.read_until(b'\n', line).map_err(|_| DAMAGED)?;
        total += n as u64;
        if total > limit {
            return Err("This replay is too big.".into());
        }
        if n > 0 && line.pop() != Some(b'\n') {
            return Err(DAMAGED.into());
        }
        Ok(n > 0)
    };
    if !next(&mut line)? || line != bytes || !next(&mut line)? {
        return Err(DAMAGED.into());
    }
    let room: Value = serde_json::from_slice(&line).map_err(|_| DAMAGED)?;
    if !room_fits(&room) {
        return Err(DAMAGED.into());
    }
    let mut events: Vec<Event> = Vec::new();
    while next(&mut line)? {
        let v: Value = serde_json::from_slice(&line).map_err(|_| DAMAGED)?;
        let event = read_event(v).ok_or(DAMAGED)?;
        if events.last().is_some_and(|e| e.ms > event.ms) {
            return Err(DAMAGED.into());
        }
        events.push(event);
    }
    Ok(Replay { info, room, events })
}

fn read_event(v: Value) -> Option<Event> {
    let Value::Array(parts) = v else { return None };
    let [ms, kind, data]: [Value; 3] = parts.try_into().ok()?;
    let event = Event {
        ms: ms.as_u64().filter(|&m| m <= LONGEST_MS)?,
        kind: kind.as_str().filter(|k| is_event(k))?.to_string(),
        data,
    };
    event_fits(&event.kind, &event.data).then_some(event)
}

/// A number the game can use as one (it also takes numbers as text).
fn number(v: &Value, range: std::ops::RangeInclusive<i64>) -> bool {
    (v.is_number() || v.is_string()) && range.contains(&super::int(v))
}

fn tower_fits(t: &Value) -> bool {
    number(&t["x"], 0..=511)
        && number(&t["y"], 0..=511)
        && number(&t["type"], 1..=64)
        && number(&t["player"], 0..=8)
        && number(&t["level"], 0..=16)
}

/// No number is beyond what the game can be given, and nothing is absurdly long.
fn sane(v: &Value) -> bool {
    match v {
        Value::Number(n) => n.as_f64().is_some_and(|f| f.abs() < 1e15),
        Value::String(s) => s.len() <= 1 << 20,
        Value::Array(a) => a.len() <= 4096 && a.iter().all(sane),
        Value::Object(m) => m.len() <= 4096 && m.values().all(sane),
        _ => true,
    }
}

pub fn event_fits(kind: &str, data: &Value) -> bool {
    if !data.is_object() || !sane(data) {
        return false;
    }
    match kind {
        "buildingPlaced" => tower_fits(&data["building"]),
        "removeTower" | "buildingChanged" => {
            number(&data["x"], 0..=511) && number(&data["y"], 0..=511)
        }
        "gameSync" => {
            let towers = data["snapshot"]["towers"].as_array();
            data["time"].is_number() && towers.is_some_and(|t| t.iter().all(tower_fits))
        }
        _ => true,
    }
}

pub fn room_fits(room: &Value) -> bool {
    room.is_object()
        && sane(room)
        && number(&room["map"], 1..=100_000)
        && number(&room["configid"], 1..=1_000_000)
        && number(&room["gametype"], 0..=16)
        && number(&room["numplayers"], 1..=8)
        && room["players"].as_array().is_some_and(|p| {
            (1..=8).contains(&p.len())
                && p.iter()
                    .all(|p| number(&p["slot"], 1..=8) && p["screenname"].is_string())
        })
}

/// The replays in `folder`, newest first. A file that can't be read is listed
/// with what is wrong with it.
pub fn list(folder: &Path) -> Vec<(PathBuf, Result<Info, String>)> {
    let mut files = files(folder);
    files.reverse();
    files
        .into_iter()
        .map(|(_, _, path)| (path.clone(), read_info(&path)))
        .collect()
}

/// (when written, size, path) of each replay, oldest first.
fn files(folder: &Path) -> Vec<(std::time::SystemTime, u64, PathBuf)> {
    let mut files: Vec<_> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == EXTENSION))
        .filter_map(|e| {
            let m = e.metadata().ok().filter(|m| m.is_file())?;
            Some((m.modified().ok()?, m.len(), e.path()))
        })
        .collect();
    files.sort();
    files
}

/// Writes a replay, then deletes the oldest while they take more than `limit`.
pub fn store(folder: &Path, name: &str, bytes: &[u8], limit: u64) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    // Under another name until it is whole.
    let part = folder.join(format!("{name}.part"));
    std::fs::write(&part, bytes)?;
    let path = folder.join(format!("{name}.{EXTENSION}"));
    std::fs::rename(&part, &path)?;
    let files = files(folder);
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    for (_, size, old) in files {
        if total <= limit {
            break;
        }
        if old != path && std::fs::remove_file(&old).is_ok() {
            total -= size;
        }
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> (Info, Value, Vec<u8>) {
        let info = Info {
            build: "test".into(),
            level: "The Cave".into(),
            gametype: 1,
            players: 1,
            date: 1_700_000_000,
            length_ms: 61_000,
            result: 2,
            slot: 1,
        };
        let room = json!({"map": 3, "configid": "12", "gametype": 1, "numplayers": 1,
            "players": [{"slot": 1, "screenname": "A"}]});
        let tower = json!({"x": 2, "y": 3, "type": 4, "player": 1, "level": 1});
        let mut lines = event_line(1000, "buildingPlaced", &json!({"building": tower}));
        lines.extend(event_line(
            5000,
            "gameSync",
            &json!({"time": 5000, "snapshot": {"towers": [tower]}}),
        ));
        (info, room, lines)
    }

    #[test]
    fn a_replay_reads_back() {
        let (info, room, lines) = sample();
        let bytes = pack(&info, &room, &lines).unwrap();
        let r = unpack(&bytes[..], UNPACKED_LIMIT).unwrap();
        assert_eq!((&r.info, &r.room), (&info, &room));
        assert_eq!(r.events.len(), 2);
        assert_eq!((r.events[1].ms, &*r.events[1].kind), (5000, "gameSync"));
        assert_eq!((info.mode(), info.outcome()), ("Normal", "Won"));
    }

    #[test]
    fn damaged_files_are_refused() {
        let (info, room, lines) = sample();
        let bytes = pack(&info, &room, &lines).unwrap();
        for n in 0..bytes.len() {
            assert!(unpack(&bytes[..n], UNPACKED_LIMIT).is_err(), "cut at {n}");
        }
        let mut old = bytes.clone();
        old[8] = FORMAT + 1;
        assert_eq!(unpack(&old[..], UNPACKED_LIMIT).unwrap_err(), TOO_OLD);
        // Whichever byte of the packed part changes, gzip's header aside,
        // it never reads as a different replay.
        let whole = unpack(&bytes[..], UNPACKED_LIMIT).unwrap();
        for i in 0..bytes.len() {
            let mut bad = bytes.clone();
            bad[i] ^= 0x55;
            if let Ok(r) = unpack(&bad[..], UNPACKED_LIMIT) {
                assert_eq!(r, whole, "byte {i}");
            }
        }
        assert!(unpack(&bytes[..], 100).unwrap_err().contains("too big"));
    }

    #[test]
    fn strange_events_are_refused() {
        let (info, room, _) = sample();
        let far = json!({"building": {"x": 99999, "y": 3, "type": 4, "player": 1, "level": 1}});
        for line in [
            event_line(1, "doSendSnapshot", &json!({})),
            event_line(1, "buildingPlaced", &far),
            event_line(1, "gameSync", &json!({"time": 1})),
            event_line(1, "waveLaunched", &json!([])),
            event_line(LONGEST_MS + 1, "waveLaunched", &json!({})),
            b"nonsense\n".to_vec(),
        ] {
            let bytes = pack(&info, &room, &line).unwrap();
            assert!(unpack(&bytes[..], UNPACKED_LIMIT).is_err());
        }
        let mut lines = event_line(9, "waveLaunched", &json!({}));
        lines.extend(event_line(8, "waveLaunched", &json!({})));
        let bytes = pack(&info, &room, &lines).unwrap();
        assert!(unpack(&bytes[..], UNPACKED_LIMIT).is_err(), "out of order");
        let bytes = pack(&info, &json!({"map": "../x"}), b"").unwrap();
        assert!(unpack(&bytes[..], UNPACKED_LIMIT).is_err(), "bad room");
    }

    #[test]
    fn the_folder_stays_small() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("target/sbreplay-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("notes.txt"), [0; 500]).unwrap();
        for i in 0..4 {
            store(&dir, &format!("{i}"), &[i; 100], 250).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        let names: Vec<_> = list(&dir)
            .into_iter()
            .map(|(p, info)| {
                assert!(info.is_err());
                p.file_stem().unwrap().to_string_lossy().into_owned()
            })
            .collect();
        assert_eq!(names, ["3", "2"]);
        assert!(dir.join("notes.txt").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
