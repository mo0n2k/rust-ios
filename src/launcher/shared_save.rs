/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `.spicesave`: a player's progress in a small JSON file, to share.
//!
//! It holds progress only. The player's name and ids, and everything the
//! save copies from the game itself (levels, towers, texts), stay out. Taking
//! one in always makes a new save profile: the game's own new player, from
//! the player's copy of the game, with this progress put on it.

use crate::news::clean;
use crate::{editor, premade, save};
use plist::{Dictionary, Value};
use serde_json::{json, Map, Value as Json};
use std::path::Path;

pub const EXT: &str = "spicesave";
pub const MAX_BYTES: u64 = 256 * 1024;
const VERSION: u64 = 1;
const MAX_NAME: usize = 32;
const MAX_ENTRIES: usize = 2000;
const MAX_KEY: usize = 48;
const MAX_NUMBER: f64 = 1e9;

/// Single numbers ("up_..." upgrades too).
const NUMBERS: [&str; 5] = [
    "xppoints",
    "spice",
    "specpoints",
    "specialability",
    "lastlocation",
];
/// Lists of name and number.
const TABLES: [&str; 4] = ["stats", "medals", "earnedStars", "dress"];

#[derive(Clone, Debug, PartialEq)]
pub struct Shared {
    pub name: String,
    pub author: String,
    /// Only what [progress] lets through.
    player: Map<String, Json>,
}

fn key_ok(k: &str) -> bool {
    (1..=MAX_KEY).contains(&k.len()) && k.bytes().all(|b| (b' '..=b'~').contains(&b))
}

fn upgrade(k: &str) -> bool {
    k.starts_with("up_") && k.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
}

/// The checked progress in `v`, or None if something in it is out of place.
fn progress(v: &Json) -> Option<Map<String, Json>> {
    let number = |v: &Json| {
        v.as_f64()
            .filter(|n| (0.0..=MAX_NUMBER).contains(n))
            .map(|n| json!(n))
    };
    let mut out = Map::new();
    for (k, v) in v.as_object()? {
        let checked = if NUMBERS.contains(&k.as_str()) || (upgrade(k) && k.len() <= MAX_KEY) {
            number(v)?
        } else if TABLES.contains(&k.as_str()) {
            let t = v.as_object().filter(|t| t.len() <= MAX_ENTRIES)?;
            let t: Option<Map<String, Json>> = t
                .iter()
                .map(|(k, v)| Some((key_ok(k).then(|| k.clone())?, number(v)?)))
                .collect();
            Json::Object(t?)
        } else if k == "unlocks" {
            let list = v.as_array().filter(|l| l.len() <= MAX_ENTRIES)?;
            if !list.iter().all(|t| t.as_str().is_some_and(key_ok)) {
                return None;
            }
            v.clone()
        } else {
            return None;
        };
        out.insert(k.clone(), checked);
    }
    out.contains_key("xppoints").then_some(out)
}

impl Shared {
    pub fn parse(bytes: &[u8]) -> Result<Shared, String> {
        let bad = || "This is not a shared save file.".to_string();
        if bytes.len() as u64 > MAX_BYTES {
            return Err("This file is too big for a save.".into());
        }
        let v: Json = serde_json::from_slice(bytes).map_err(|_| bad())?;
        let text = |k: &str| v.get(k).and_then(Json::as_str);
        if text("format") != Some(EXT) {
            return Err(bad());
        }
        match v.get("version").and_then(Json::as_u64) {
            Some(VERSION) => (),
            Some(n) if n > VERSION => {
                return Err("This save needs a newer launcher. Update first.".into())
            }
            _ => return Err(bad()),
        }
        let name = clean(text("name").unwrap_or(""), MAX_NAME, false);
        if name.is_empty() {
            return Err("This save has no name.".into());
        }
        Ok(Shared {
            name,
            author: clean(text("author").unwrap_or(""), MAX_NAME, false),
            player: v
                .get("player")
                .and_then(progress)
                .ok_or("Something in this save file is out of place.")?,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let v = json!({ "format": EXT, "version": VERSION, "name": self.name,
            "author": self.author, "player": self.player });
        let mut out = v.to_string().into_bytes();
        out.push(b'\n');
        out
    }

    /// The progress in the save being played.
    pub fn from_sandbox(sandbox: &Path, name: &str, author: &str) -> Result<Shared, String> {
        let shared = Shared {
            name: name.into(),
            author: author.into(),
            player: progress_of(&save::player(sandbox)?),
        };
        // What the launcher would refuse later must not leave it either.
        Shared::parse(&shared.to_bytes()).map_err(|_| "This save can't be shared.".to_string())
    }

    /// Puts the progress on the new player in a save folder (premade.rs).
    pub fn apply(&self, dir: &Path) -> Result<(), String> {
        premade::edit(dir, |d| {
            for u in premade::users(d) {
                for (k, v) in &self.player {
                    // Upgrades this game doesn't have are left out.
                    if upgrade(k) && !u.contains_key(k) {
                        continue;
                    }
                    u.insert(k.clone(), to_plist(v));
                }
                let xp = self.player["xppoints"].as_f64().unwrap_or(0.0);
                let level = editor::level_for_xp(xp);
                u.insert("level".into(), Value::Real(level as f64));
            }
            Ok(())
        })
    }
}

fn to_plist(v: &Json) -> Value {
    match v {
        Json::Object(o) => {
            Value::Dictionary(o.iter().map(|(k, v)| (k.clone(), to_plist(v))).collect())
        }
        Json::Array(a) => Value::Array(a.iter().map(to_plist).collect()),
        Json::String(s) => Value::String(s.clone()),
        // The game writes every number as a real.
        v => Value::Real(v.as_f64().unwrap_or(0.0)),
    }
}

/// Copies the progress out of a player's data; anything odd is left out.
fn progress_of(u: &Dictionary) -> Map<String, Json> {
    let number = |v: &Value| {
        premade::num(v)
            .filter(|n| n.is_finite())
            .map(|n| json!(n.clamp(0.0, MAX_NUMBER)))
    };
    let mut out = Map::new();
    for (k, v) in u {
        let value = match k.as_str() {
            k if NUMBERS.contains(&k) || upgrade(k) => number(v),
            // The game sometimes writes its counters as text.
            "stats" if v.as_string().is_some() => {
                let counts = editor::parse_stats(v.as_string().unwrap_or(""));
                let t: Map<String, Json> = counts
                    .into_iter()
                    .filter_map(|(k, n, _)| Some((k, number(&Value::Real(n))?)))
                    .collect();
                Some(Json::Object(t))
            }
            k if TABLES.contains(&k) => v.as_dictionary().map(|t| {
                let t = t.iter().filter(|(k, _)| key_ok(k));
                Json::Object(
                    t.filter_map(|(k, v)| Some((k.clone(), number(v)?)))
                        .collect(),
                )
            }),
            "unlocks" => v.as_array().map(|l| {
                let tags = l.iter().filter_map(Value::as_string).filter(|t| key_ok(t));
                Json::Array(tags.map(|t| json!(t)).collect())
            }),
            _ => None,
        };
        if let Some(value) = value {
            out.insert(k.clone(), value);
        }
    }
    out.entry("xppoints").or_insert(json!(0.0));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player() -> Dictionary {
        Dictionary::from_iter([
            ("xppoints", Value::String("250".into())),
            ("spice", Value::Real(40.0)),
            ("up_range", Value::Integer(3.into())),
            ("screenname", Value::String("Secret Name".into())),
            ("macid", Value::String("00:11".into())),
            ("token", Value::String("abc".into())),
            ("tower_rate_url", Value::String("https://x".into())),
            (
                "unlocks",
                Value::Array(vec![Value::String("tut".into()), Value::Real(1.0)]),
            ),
            (
                "stats",
                Value::Dictionary(Dictionary::from_iter([("GamesWon", Value::Real(7.0))])),
            ),
            ("earnedStars", Value::Array(vec![])),
        ])
    }

    fn shared() -> Shared {
        Shared {
            name: "Story".into(),
            author: "Pat".into(),
            player: progress_of(&player()),
        }
    }

    #[test]
    fn holds_progress_and_nothing_personal() {
        let s = shared();
        let text = String::from_utf8(s.to_bytes()).unwrap();
        for private in ["Secret", "screenname", "macid", "token", "http"] {
            assert!(!text.contains(private), "{private}");
        }
        assert_eq!(Shared::parse(text.as_bytes()), Ok(s.clone()));
        assert_eq!(s.player["unlocks"], json!(["tut"]));
        assert_eq!(s.player["stats"], json!({ "GamesWon": 7.0 }));
        assert!(!s.player.contains_key("earnedStars"), "an empty list");
    }

    #[test]
    fn refuses_what_does_not_belong() {
        let with = |k: &str, v: Json| {
            let mut s = shared();
            s.player.insert(k.into(), v);
            Shared::parse(&s.to_bytes())
        };
        assert!(with("up_range", json!(5)).is_ok());
        assert!(with("spice", json!(-1)).is_err());
        assert!(with("spice", json!(1e300)).is_err());
        assert!(with("spice", json!("lots")).is_err());
        assert!(with("tower_promo_url", json!("https://x")).is_err());
        assert!(with("stats", json!({ "a": { "b": 1 } })).is_err());
        assert!(with("unlocks", json!([["deep"]])).is_err());
        assert!(with("unlocks", json!(vec!["x"; MAX_ENTRIES + 1])).is_err());
        assert!(Shared::parse(b"{\"format\":\"spicesave\"}").is_err());
    }
}
