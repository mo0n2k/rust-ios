/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! A player's statistics, read from a Spice Bandits save. Never writes.
//!
//! ```ignore
//! let s = stats::Stats::read(&sandbox)?;   // a sandbox folder
//! s.name; s.level; s.count("won_games_coop"); s.medals; s.levels;
//! ```
//!
//! Everything comes from the copy of the player data the game itself will use
//! at its next start, plus the records file (`touchHLE::records`) for what the
//! save doesn't keep: medal dates and best scores. `modified` says whether the
//! save carries the permanent mark; show it wherever these numbers appear.

use crate::{editor, save};
use plist::Dictionary;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use touchHLE::records::{self, Best};

#[derive(Clone, Debug)]
pub struct Medal {
    pub name: String,
    pub description: String,
    /// 3 bronze, 2 silver, 1 gold, 0 for medals without tiers.
    pub grade: i64,
    /// Times earned (0: not yet).
    pub times: u64,
    /// How far along a medal that counts something over all games is, and
    /// what it needs. None for "in a single game" medals: the game keeps no
    /// progress for those.
    pub progress: Option<(u64, u64)>,
    /// Unix time it was first earned, if that was seen.
    pub earned_at: Option<u64>,
}

/// One level setup: a place on the map in one mode.
#[derive(Clone, Debug)]
pub struct Level {
    /// The game's `configid`.
    pub id: u32,
    pub place: String,
    /// E.g. "Sudden death" or "Co-op, 3 players".
    pub mode: String,
    pub beaten: bool,
    /// Won perfectly.
    pub star: bool,
    /// Best result since records began.
    pub best: Option<Best>,
}

#[derive(Clone, Debug, Default)]
#[allow(dead_code)] // The Achievements page shows only part of it.
pub struct Stats {
    pub name: String,
    pub level: i64,
    pub rank: String,
    pub xp: u64,
    /// The game's career counters by key: GamesWon, TotalCreepsKilled,
    /// TotalTowersBuild, MoneySpent, won_games_*, built_*, use_*.
    pub counts: BTreeMap<String, u64>,
    /// Each family together, bronze first.
    pub medals: Vec<Medal>,
    /// In map order, then by mode.
    pub levels: Vec<Level>,
    /// The save is marked as modified (save editor or gameplay hacks).
    pub modified: bool,
    /// The records file was changed by hand, so it is not used.
    pub records_damaged: bool,
}

impl Stats {
    pub fn read(sandbox: &Path) -> Result<Stats, String> {
        let u = save::player(sandbox)?;
        let records = records::load(sandbox);
        let counts = editor::stats(&u)
            .into_iter()
            .map(|(k, v)| (k, v as u64))
            .collect();
        Ok(Stats {
            name: editor::text(&u, "screenname").to_string(),
            level: editor::num(u.get("level")) as i64,
            rank: editor::text(&u, "rank").to_string(),
            xp: editor::num(u.get("xppoints")) as u64,
            medals: medals(&u, &counts, &records),
            levels: levels(&u, &records),
            counts,
            modified: touchHLE::p2p::legit::is_marked(sandbox),
            records_damaged: records.damaged,
        })
    }

    /// A career counter (0 when the game hasn't counted it yet).
    pub fn count(&self, key: &str) -> u64 {
        self.counts.get(key).copied().unwrap_or(0)
    }

    pub fn medals_earned(&self) -> usize {
        self.medals.iter().filter(|m| m.times > 0).count()
    }

    pub fn stars(&self) -> usize {
        self.levels.iter().filter(|l| l.star).count()
    }
}

/// `u[key][id]` as a number (these are empty arrays until first used).
fn entry(u: &Dictionary, key: &str, id: &str) -> f64 {
    let d = u.get(key).and_then(|v| v.as_dictionary());
    editor::num(d.and_then(|d| d.get(id)))
}

fn medals(u: &Dictionary, counts: &BTreeMap<String, u64>, r: &records::Records) -> Vec<Medal> {
    let mut families: Vec<&str> = vec![];
    let mut out: Vec<(usize, i64, Medal)> = vec![];
    for (i, m) in editor::dicts(u, "tower_medals").enumerate() {
        let key = editor::text(m, "key");
        let family = families.iter().position(|f| *f == key).unwrap_or_else(|| {
            families.push(key);
            families.len() - 1
        });
        let grade = editor::num(m.get("grade")) as i64;
        let times = entry(u, "medals", &i.to_string()) as u64;
        // What the game compares the count with. The mines medals' own text
        // names other numbers, so say what really counts.
        let need = editor::num(m.get("param")) as u64;
        let mut description = editor::text(m, "description").trim().to_string();
        let named = description
            .split(|c: char| !c.is_ascii_digit())
            .find_map(|n| n.parse().ok());
        let counted = editor::num(m.get("global")) > 0.0 && need > 1;
        if counted && named.is_some_and(|n: u64| n != need) {
            description.push_str(&format!(" (the game gives it at {need})"));
        }
        let medal = Medal {
            name: editor::text(m, "name").to_string(),
            description,
            grade,
            times,
            progress: counted.then(|| (counts.get(key).copied().unwrap_or(0), need)),
            earned_at: r.medals.get(&(i as u32)).copied().filter(|_| times > 0),
        };
        out.push((family, -grade, medal));
    }
    out.sort_by_key(|(family, tier, _)| (*family, *tier));
    out.into_iter().map(|(_, _, m)| m).collect()
}

fn levels(u: &Dictionary, r: &records::Records) -> Vec<Level> {
    let have: BTreeSet<&str> = u
        .get("unlocks")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_string())
        .collect();
    let order: HashMap<i64, usize> = editor::dicts(u, "tower_locations")
        .enumerate()
        .map(|(i, l)| (editor::num(l.get("id")) as i64, i))
        .collect();
    let mut seen = BTreeSet::new();
    let mut out = vec![];
    for c in editor::dicts(u, "configs").chain(editor::dicts(u, "offlineConfigs")) {
        let id = editor::num(c.get("configid")) as u32;
        if !seen.insert(id) {
            continue;
        }
        let place = editor::num(c.get("location")) as i64;
        let kind = editor::num(c.get("gametype")) as i64;
        let players = editor::num(c.get("numplayers")) as i64;
        let mut mode = editor::mode_name(&kind.to_string()).to_string();
        if players > 1 {
            mode.push_str(&format!(", {players} players"));
        }
        let grants = editor::text(c, "grantsunlock");
        let level = Level {
            id,
            place: editor::location_name(u, place).unwrap_or_else(|| format!("Location {place}")),
            mode,
            beaten: !grants.is_empty() && have.contains(grants),
            star: entry(u, "earnedStars", &id.to_string()) != 0.0,
            best: r.levels.get(&id).copied(),
        };
        let at = order.get(&place).copied().unwrap_or(usize::MAX);
        out.push(((at, place, kind, players), level));
    }
    out.sort_by_key(|(k, _)| *k);
    out.into_iter().map(|(_, l)| l).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use plist::Value;

    fn dict(v: Vec<(&str, Value)>) -> Value {
        Value::Dictionary(v.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }

    fn medal(key: &str, grade: f64, param: f64, global: f64, text: &str) -> Value {
        dict(vec![
            ("key", key.into()),
            ("name", key.into()),
            ("grade", Value::Real(grade)),
            ("param", Value::Real(param)),
            ("global", Value::Real(global)),
            ("description", text.into()),
        ])
    }

    fn config(id: &str, place: &str, kind: &str, players: &str, grants: &str) -> Value {
        dict(vec![
            ("configid", id.into()),
            ("location", place.into()),
            ("gametype", kind.into()),
            ("numplayers", players.into()),
            ("grantsunlock", grants.into()),
        ])
    }

    /// A made-up save in a temporary sandbox folder.
    pub fn sandbox(name: &str, stats: Value) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("stats-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let prefs = d.join("Library/Preferences");
        std::fs::create_dir_all(&prefs).unwrap();
        let user = |xp: i64| {
            dict(vec![
                ("screenname", "Tester".into()),
                ("xppoints", Value::Integer(xp.into())),
                ("stats", stats.clone()),
                ("medals", dict(vec![("0", Value::Integer(2.into()))])),
                (
                    "tower_medals",
                    Value::Array(vec![
                        medal("won_games_coop", 1.0, 60.0, 1.0, "Win 60 games"),
                        medal("kills_row", 3.0, 20.0, 0.0, "Kill 20 in a chain"),
                        medal("won_games_coop", 3.0, 10.0, 1.0, "Win 10 games"),
                        medal("use_mines", 3.0, 5.0, 1.0, "Use mines 25 times"),
                    ]),
                ),
                (
                    "tower_locations",
                    Value::Array(vec![
                        dict(vec![("id", Value::Real(9.0)), ("name", "Far".into())]),
                        dict(vec![("id", Value::Real(2.0)), ("name", "Near".into())]),
                    ]),
                ),
                (
                    "configs",
                    Value::Array(vec![
                        config("6", "2", "3", "1", "a"),
                        config("7", "2", "1", "1", "b"),
                        config("8", "9", "4", "3", "c"),
                    ]),
                ),
                ("unlocks", Value::Array(vec!["b".into()])),
                ("earnedStars", dict(vec![("7", Value::Integer(1.into()))])),
            ])
        };
        // The game saves under one key and reads another: the newest counts.
        dict(vec![
            ("AnonymousUserData", user(5)),
            ("userData-backup-", user(50)),
        ])
        .to_file_binary(prefs.join("com.chillingo.spicepirateshd.plist"))
        .unwrap();
        d
    }

    #[test]
    fn reads_both_kinds_of_stats() {
        let as_dict = dict(vec![("won_games_coop", Value::Real(18.0))]);
        for (i, stats) in [as_dict, "{\"won_games_coop\"\0:\0 118}".into()]
            .into_iter()
            .enumerate()
        {
            let d = sandbox(&format!("kinds{i}"), stats);
            let s = Stats::read(&d).unwrap();
            let expected = if i == 0 { 18 } else { 118 };
            assert_eq!(s.count("won_games_coop"), expected);
            assert_eq!(s.count("nothing"), 0);
            assert_eq!((s.name.as_str(), s.xp), ("Tester", 50));
            std::fs::remove_dir_all(&d).unwrap();
        }
    }

    #[test]
    fn medals_and_levels() {
        let d = sandbox("all", dict(vec![("won_games_coop", Value::Real(18.0))]));
        records::level_won(&d, 7, 40).unwrap();
        records::medals_earned(&d, &[0, 2]).unwrap();
        let s = Stats::read(&d).unwrap();
        assert!(!s.modified && !s.records_damaged);
        let order: Vec<_> = s
            .medals
            .iter()
            .map(|m| (m.name.as_str(), m.grade))
            .collect();
        assert_eq!(
            order,
            [
                ("won_games_coop", 3),
                ("won_games_coop", 1),
                ("kills_row", 3),
                ("use_mines", 3)
            ]
        );
        assert_eq!(s.medals[1].progress, Some((18, 60)));
        assert!(s.medals[1].earned_at.is_some());
        // Not in the save (a restored backup): no date either.
        assert!(s.medals[0].earned_at.is_none());
        assert_eq!(s.medals[2].progress, None);
        assert_eq!(
            s.medals[3].description,
            "Use mines 25 times (the game gives it at 5)"
        );
        assert_eq!((s.medals_earned(), s.stars()), (1, 1));
        let order: Vec<_> = s.levels.iter().map(|l| (l.id, l.mode.as_str())).collect();
        assert_eq!(
            order,
            [(8, "Co-op, 3 players"), (7, "Normal"), (6, "Sudden death")]
        );
        let l = &s.levels[1];
        assert!(l.beaten && l.star && l.best.unwrap().score == 40);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn no_save_is_an_error() {
        assert!(Stats::read(Path::new("/no/such/save")).is_err());
    }
}
