/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! What the Spice Bandits save doesn't keep: when each medal was earned and
//! the best result on each level. The game writes it (`spice_levels.rs`), the
//! launcher's Achievements page reads it.
//!
//! It is one JSON file in the save's sandbox folder, outside the folders the
//! game sees, so save profiles and backups carry it along. Results are only
//! kept for legit play: not for a save marked by [crate::p2p::legit] and not
//! while a gameplay hack is on. `check` catches accidental and casual edits;
//! the source is public, so it can't stop someone determined.

use serde_json::{json, Map, Value};
use sha1::{Digest, Sha1};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const FILE: &str = "spice-launcher-records.json";

/// Switches that make a win worthless as a record.
const HACKS: [&str; 4] = [
    "TOUCHHLE_UNLIMITED_MONEY",
    "TOUCHHLE_UNLIMITED_SPELLS",
    "TOUCHHLE_ALL_WAVES",
    "TOUCHHLE_INFINITE_RANGE",
];

/// The best result on one level setup, since records began.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Best {
    /// XP earned in the match, the number the game sent to its leaderboards.
    pub score: u64,
    /// Unix time of the best score.
    pub at: u64,
    pub wins: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Records {
    /// Medal index (into the save's `tower_medals`) to the Unix time it was
    /// first earned. Medals from before records began are missing.
    pub medals: BTreeMap<u32, u64>,
    /// Level setup (`configid`) to its best result.
    pub levels: BTreeMap<u32, Best>,
    /// The file fails its check. Nothing in it is used.
    pub damaged: bool,
}

/// Fingerprint of a JSON object without its `check` field.
pub fn checksum(kind: &str, object: &Map<String, Value>) -> String {
    // Sorted by hand: serde_json's own order depends on its features.
    fn put(h: &mut Sha1, v: &Value) {
        match v {
            Value::Object(m) => {
                let sorted: BTreeMap<_, _> = m.iter().collect();
                h.update(b"{");
                for (k, v) in sorted {
                    h.update(Value::from(k.as_str()).to_string());
                    put(h, v);
                }
                h.update(b"}");
            }
            v => h.update(format!("{v};")),
        }
    }
    let mut h = Sha1::new();
    h.update(format!("spice-launcher {kind}\n"));
    let mut body = object.clone();
    body.remove("check");
    put(&mut h, &Value::Object(body));
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn path(sandbox: &Path) -> PathBuf {
    sandbox.join(FILE)
}

fn parse(text: &str) -> Option<Records> {
    let v: Value = serde_json::from_str(text).ok()?;
    let o = v.as_object()?;
    if o.get("check")?.as_str()? != checksum("records", o) {
        return None;
    }
    let mut r = Records::default();
    for (k, at) in o.get("medals")?.as_object()? {
        r.medals.insert(k.parse().ok()?, at.as_u64()?);
    }
    for (k, b) in o.get("levels")?.as_object()? {
        let n = |f: &str| b.get(f).and_then(Value::as_u64);
        let best = Best {
            score: n("score")?,
            at: n("at")?,
            wins: n("wins")?,
        };
        r.levels.insert(k.parse().ok()?, best);
    }
    Some(r)
}

/// The records of the save in `sandbox` (empty when there are none yet).
pub fn load(sandbox: &Path) -> Records {
    match std::fs::read(path(sandbox)) {
        Ok(bytes) => std::str::from_utf8(&bytes)
            .ok()
            .and_then(parse)
            .unwrap_or(Records {
                damaged: true,
                ..Default::default()
            }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Records::default(),
        Err(_) => Records {
            damaged: true,
            ..Default::default()
        },
    }
}

fn store(sandbox: &Path, r: &Records) -> Result<(), String> {
    let medals: Map<_, _> = r
        .medals
        .iter()
        .map(|(k, v)| (k.to_string(), json!(v)))
        .collect();
    let levels: Map<_, _> = r
        .levels
        .iter()
        .map(|(k, b)| {
            (
                k.to_string(),
                json!({"score": b.score, "at": b.at, "wins": b.wins}),
            )
        })
        .collect();
    let mut o = Map::new();
    o.insert("version".into(), json!(1));
    o.insert("medals".into(), Value::Object(medals));
    o.insert("levels".into(), Value::Object(levels));
    let check = checksum("records", &o);
    o.insert("check".into(), json!(check));
    let text = serde_json::to_string_pretty(&Value::Object(o)).map_err(|e| e.to_string())?;
    // Written next to it first, so a crash can't leave half a file.
    let (to, tmp) = (path(sandbox), sandbox.join(format!("{FILE}.new")));
    std::fs::write(&tmp, text)
        .and_then(|_| std::fs::rename(&tmp, &to))
        .map_err(|e| e.to_string())
}

fn update(sandbox: &Path, change: impl FnOnce(&mut Records)) -> Result<(), String> {
    let mut r = load(sandbox);
    if r.damaged {
        // Keep the changed file for its owner, but start again.
        let aside = sandbox.join(format!("{FILE}.changed"));
        std::fs::rename(path(sandbox), aside).map_err(|e| e.to_string())?;
        r = Records::default();
    }
    change(&mut r);
    store(sandbox, &r)
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Notes that these medals were earned for the first time just now.
pub fn medals_earned(sandbox: &Path, medals: &[u32]) -> Result<(), String> {
    let at = now();
    update(sandbox, |r| {
        r.medals.extend(medals.iter().map(|&m| (m, at)))
    })
}

/// Why nothing in the open level is the player's own progress, if so. For
/// everything that counts: records, medals, endless waves, seasons, the pass.
pub fn not_progress() -> Option<&'static str> {
    if crate::p2p::watch::watching() {
        Some("this game is only watched")
    } else if crate::custom_play::active() {
        Some("this is a custom level")
    } else {
        None
    }
}

/// Why wins on this save don't count as records at the moment, if they don't.
pub fn refused(sandbox: &Path) -> Option<&'static str> {
    if let Some(why) = not_progress() {
        Some(why)
    } else if HACKS
        .iter()
        .any(|k| std::env::var(k).is_ok_and(|v| v == "1"))
    {
        Some("a gameplay hack is on")
    } else if crate::p2p::legit::is_marked(sandbox) {
        Some("this save is marked as modified")
    } else {
        None
    }
}

/// Counts a win on level setup `config`. Returns true for a new best score.
pub fn level_won(sandbox: &Path, config: u32, score: u64) -> Result<bool, String> {
    if let Some(why) = refused(sandbox) {
        return Err(why.into());
    }
    let mut best = false;
    update(sandbox, |r| {
        let first = !r.levels.contains_key(&config);
        let b = r.levels.entry(config).or_default();
        b.wins += 1;
        if first || score > b.score {
            (b.score, b.at) = (score, now());
            best = true;
        }
    })?;
    Ok(best)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("records-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn keeps_the_best_and_counts_wins() {
        let d = folder("best");
        assert_eq!(load(&d), Records::default());
        assert_eq!(level_won(&d, 6, 120), Ok(true));
        assert_eq!(level_won(&d, 6, 90), Ok(false));
        assert_eq!(level_won(&d, 6, 300), Ok(true));
        medals_earned(&d, &[3, 28]).unwrap();
        let r = load(&d);
        assert!(!r.damaged);
        assert_eq!((r.levels[&6].score, r.levels[&6].wins), (300, 3));
        assert!(r.medals[&28] > 1_700_000_000);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn an_edited_file_is_not_used_but_kept() {
        let d = folder("edited");
        level_won(&d, 6, 120).unwrap();
        let text = std::fs::read_to_string(path(&d)).unwrap();
        std::fs::write(path(&d), text.replace("120", "999")).unwrap();
        let r = load(&d);
        assert!(r.damaged && r.levels.is_empty());
        level_won(&d, 7, 50).unwrap();
        let r = load(&d);
        assert!(!r.damaged && r.levels.len() == 1);
        assert!(d.join(format!("{FILE}.changed")).is_file());
        for junk in ["", "{}", "[]", "{\"check\":1}", "\u{0}"] {
            std::fs::write(path(&d), junk).unwrap();
            assert!(load(&d).damaged, "{junk:?}");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_marked_save_records_no_results() {
        let d = folder("marked");
        crate::p2p::legit::mark(&d).unwrap();
        assert!(level_won(&d, 6, 120).is_err());
        assert!(load(&d).levels.is_empty());
        // Its own medal dates still work: they never leave the page.
        medals_earned(&d, &[1]).unwrap();
        assert_eq!(load(&d).medals.len(), 1);
        crate::p2p::legit::forget_for_test(&d);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
