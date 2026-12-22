/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Score cards: a small file with a player's name and scores, to compare with
//! friends. There is no server behind it.
//!
//! A card's check catches damage and casual edits. Anyone who reads this
//! source can forge one, so cards are only ever called "unverified".
//! Cards from others are untrusted input: size, shape and every number are
//! limited, and the name is reduced to plain letters, digits and spaces.

use crate::stats::Stats;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

const MAX_FILE: u64 = 64 * 1024;
const MAX_CARDS: usize = 50;
const MAX_LEVELS: usize = 1000;
const MAX_NUMBER: u64 = 10_000_000;

/// The total rows of a card, in the order they are shown: (key, label).
pub const TOTALS: [(&str, &str); 3] = [
    ("medals", "Medals earned"),
    ("stars", "Stars"),
    ("wins", "Games won"),
];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    pub name: String,
    /// In the order of `TOTALS`.
    pub totals: [u64; 3],
    /// Level setup id to best score.
    pub levels: BTreeMap<u32, u64>,
}

/// Where cards from friends go: <launcher folder>/score-cards.
pub fn folder(base: &Path) -> PathBuf {
    base.join("score-cards")
}

/// Your own exported card, kept apart from the friends' cards.
fn own_folder(base: &Path) -> PathBuf {
    folder(base).join("my card")
}

impl Card {
    pub fn of(s: &Stats) -> Card {
        let name = crate::profiles::clean_name(&s.name);
        Card {
            name: if name.is_empty() {
                "Player".into()
            } else {
                name
            },
            totals: [
                s.medals_earned() as u64,
                s.stars() as u64,
                s.count("GamesWon"),
            ],
            levels: s
                .levels
                .iter()
                .filter_map(|l| Some((l.id, l.best?.score)))
                .collect(),
        }
    }

    fn to_text(&self) -> String {
        let mut o = Map::new();
        o.insert("spice_score_card".into(), json!(1));
        o.insert("name".into(), json!(self.name));
        for ((key, _), n) in TOTALS.iter().zip(self.totals) {
            o.insert(key.to_string(), json!(n));
        }
        let levels: Map<_, _> = self
            .levels
            .iter()
            .map(|(k, v)| (k.to_string(), json!(v)))
            .collect();
        o.insert("levels".into(), Value::Object(levels));
        let check = touchHLE::records::checksum("card", &o);
        o.insert("check".into(), json!(check));
        serde_json::to_string_pretty(&Value::Object(o)).unwrap_or_default()
    }

    /// Reads a card's text. The error says what is wrong with it.
    pub fn parse(text: &str) -> Result<Card, &'static str> {
        const BAD: &str = "it has values no card has";
        let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|_| "not a score card")?;
        let o = v.as_object().ok_or("not a score card")?;
        match o.get("spice_score_card").map(Value::as_u64) {
            Some(Some(1)) => (),
            Some(Some(_)) => return Err("made by another launcher version"),
            _ => return Err("not a score card"),
        }
        let check = touchHLE::records::checksum("card", o);
        if o.get("check").and_then(Value::as_str) != Some(check.as_str()) {
            return Err("changed or damaged since it was exported");
        }
        let number = |v: Option<&Value>| v.and_then(Value::as_u64).filter(|n| *n <= MAX_NUMBER);
        let raw = o.get("name").and_then(Value::as_str).ok_or(BAD)?;
        let name = crate::profiles::clean_name(raw);
        if name.is_empty() {
            return Err(BAD);
        }
        let mut card = Card {
            name,
            ..Default::default()
        };
        for ((key, _), n) in TOTALS.iter().zip(&mut card.totals) {
            *n = number(o.get(*key)).ok_or(BAD)?;
        }
        let levels = o.get("levels").and_then(Value::as_object).ok_or(BAD)?;
        if levels.len() > MAX_LEVELS {
            return Err(BAD);
        }
        for (id, score) in levels {
            let id = id.parse().map_err(|_| BAD)?;
            card.levels.insert(id, number(Some(score)).ok_or(BAD)?);
        }
        Ok(card)
    }
}

/// Writes your card and returns the folder it is in. Only for legit saves.
pub fn export(base: &Path, s: &Stats) -> Result<PathBuf, String> {
    if s.modified {
        return Err("This save is marked as modified, so it can't export a score card.".into());
    }
    if s.records_damaged {
        return Err("The records file was changed by hand, so there is no card to export.".into());
    }
    let card = Card::of(s);
    let dir = own_folder(base);
    std::fs::create_dir_all(&dir)
        .and_then(|_| {
            std::fs::write(
                dir.join(format!("{} score card.json", card.name)),
                card.to_text(),
            )
        })
        .map_err(|e| format!("Could not write the score card: {e}"))?;
    Ok(dir)
}

fn read(path: &Path) -> Result<Card, &'static str> {
    // Not a link, a device or anything else that could stall the launcher.
    let ok = std::fs::symlink_metadata(path).map_err(|_| "can't be read")?;
    if !ok.is_file() {
        return Err("not a normal file");
    }
    let mut text = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_FILE + 1).read_to_end(&mut text))
        .map_err(|_| "can't be read")?;
    if text.len() as u64 > MAX_FILE {
        return Err("too big for a score card");
    }
    Card::parse(std::str::from_utf8(&text).map_err(|_| "not a score card")?)
}

/// The friends' cards in the folder by name, and the files that were refused
/// with the reason. A file changed later is simply read again.
pub fn friends(base: &Path) -> (Vec<Card>, Vec<(String, &'static str)>) {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder(base))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        })
        .collect();
    files.sort();
    files.truncate(200);
    let (mut cards, mut refused) = (vec![], vec![]);
    for p in files {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        let name = name.chars().filter(|c| !c.is_control()).take(60).collect();
        if cards.len() == MAX_CARDS {
            refused.push((name, "only 50 cards fit"));
            break;
        }
        match read(&p) {
            Ok(c) => cards.push(c),
            Err(e) => refused.push((name, e)),
        }
    }
    cards.sort_by_key(|c| c.name.to_lowercase());
    (cards, refused)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card() -> Card {
        Card {
            name: "Pat".into(),
            totals: [12, 3, 40],
            levels: [(6, 120), (7, 300)].into(),
        }
    }

    /// A card with a valid check around any content, as a forger would make.
    fn forged(change: impl FnOnce(&mut Map<String, Value>)) -> String {
        let mut o: Map<String, Value> = serde_json::from_str(&card().to_text()).unwrap();
        change(&mut o);
        let check = touchHLE::records::checksum("card", &o);
        o.insert("check".into(), json!(check));
        Value::Object(o).to_string()
    }

    #[test]
    fn round_trip_holds_only_name_and_scores() {
        let text = card().to_text();
        assert_eq!(Card::parse(&text), Ok(card()));
        // Reformatted by an editor or mail program: still fine.
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(Card::parse(&format!("\u{feff}{v}\r\n")), Ok(card()));
        let mut keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "check",
                "levels",
                "medals",
                "name",
                "spice_score_card",
                "stars",
                "wins"
            ]
        );
    }

    #[test]
    fn edits_are_caught() {
        let text = card().to_text();
        for (from, to) in [
            ("300", "301"),
            ("Pat", "Tap"),
            ("\"6\"", "\"9\""),
            ("12", "78"),
        ] {
            assert!(text.contains(from));
            assert!(Card::parse(&text.replacen(from, to, 1)).is_err(), "{from}");
        }
    }

    #[test]
    fn hostile_content_is_refused_or_cleaned() {
        let deep = "[".repeat(50_000);
        for t in [
            "",
            "null",
            "[]",
            "{}",
            "\0",
            &deep,
            "{\"spice_score_card\":\"1\"}",
        ] {
            assert!(Card::parse(t).is_err());
        }
        let bad: [(&str, Value); 10] = [
            ("medals", json!(-1)),
            ("medals", json!(1.5)),
            ("medals", json!("9")),
            ("stars", json!(u64::MAX)),
            ("wins", Value::Null),
            ("name", json!("\u{202e}\u{0}\n")),
            ("name", json!(7)),
            ("levels", json!([1, 2])),
            ("levels", json!({"../../x": 1})),
            ("levels", json!({"6": 99_999_999_999u64})),
        ];
        for (k, v) in bad {
            let t = forged(|o| {
                o.insert(k.into(), v.clone());
            });
            assert!(Card::parse(&t).is_err(), "{k} {v}");
        }
        let many: Map<_, _> = (0..1001).map(|i| (i.to_string(), json!(1))).collect();
        assert!(Card::parse(&forged(|o| drop(o.insert("levels".into(), many.into())))).is_err());
        // A nasty name is cleaned, and extra fields are ignored.
        let t = forged(|o| {
            o.insert(
                "name".into(),
                json!(format!("<b>\u{202e}Eve\n{}", "x".repeat(500))),
            );
            o.insert("run".into(), json!("calc.exe"));
        });
        let c = Card::parse(&t).unwrap();
        assert!(c.name.starts_with("bEvexx") && c.name.len() == 24);
        assert!(Card::parse(&forged(|o| drop(
            o.insert("spice_score_card".into(), json!(2))
        )))
        .unwrap_err()
        .contains("version"));
    }

    #[test]
    fn export_and_folder() {
        let base = std::env::temp_dir().join(format!("cards-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let mut s = Stats {
            name: "../Me/..\\x".into(),
            ..Default::default()
        };
        let dir = export(&base, &s).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        // Your own card is not one of the friends'.
        assert_eq!(friends(&base), (vec![], vec![]));
        s.modified = true;
        assert!(export(&base, &s).is_err());
        s.modified = false;
        s.records_damaged = true;
        assert!(export(&base, &s).is_err());

        let f = folder(&base);
        std::fs::write(f.join("pat.JSON"), card().to_text()).unwrap();
        std::fs::write(f.join("big.json"), vec![b' '; MAX_FILE as usize + 1]).unwrap();
        std::fs::write(f.join("binary.json"), [0xff, 0xfe, 0]).unwrap();
        std::fs::write(f.join("notes.txt"), "hello").unwrap();
        std::fs::create_dir(f.join("dir.json")).unwrap();
        let (cards, refused) = friends(&base);
        assert_eq!(cards, [card()]);
        let names: Vec<_> = refused.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["big.json", "binary.json", "dir.json"]);
        std::fs::remove_dir_all(&base).unwrap();
    }
}
