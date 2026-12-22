/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Seasons: what the player did in Spice Bandits each month, for the ranked
//! ladder and the free season pass. The game writes it at the end of each
//! level, the launcher's Season page reads it.
//!
//! It is one small file in the data folder on this computer. The game's save
//! never changes. Nothing counts on a save marked by [crate::p2p::legit] or
//! while a gameplay hack is on. `check` catches casual edits; like the score
//! cards it can't stop someone determined. A season is a calendar month
//! (UTC), so everybody's starts and ends together.
//!
//! `TOUCHHLE_SEASON=0` and `TOUCHHLE_PASS=0` turn the two off.

use crate::objc::id;
use crate::Environment;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

const FILE: &str = "spice_seasons.json";
const MAX_FILE: u64 = 256 * 1024;
const MAX_MONTHS: usize = 1200;
const MAX_COUNT: u64 = 10_000_000;

/// Ladder points for a multiplayer game. They never go below 0.
pub const WIN: u32 = 25;
pub const LOSS: u32 = 10;

/// Pass XP for a wave, a win, and each of the game's own XP.
pub const WAVE_XP: u64 = 10;
pub const WIN_XP: u64 = 50;
pub const PASS_LEVELS: u32 = 20;
pub const PASS_LEVEL_XP: u64 = 400;

/// Months since year 0.
pub type Season = u32;

/// One season's results.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Month {
    pub points: u32,
    pub wins: u32,
    pub losses: u32,
    pub pass_xp: u64,
}

impl Month {
    fn result(&mut self, won: bool) {
        if won {
            self.wins += 1;
            self.points = self.points.saturating_add(WIN);
        } else {
            self.losses += 1;
            self.points = self.points.saturating_sub(LOSS);
        }
    }

    pub fn played(&self) -> bool {
        self.wins + self.losses > 0
    }

    pub fn pass_level(&self) -> u32 {
        ((self.pass_xp / PASS_LEVEL_XP) as u32).min(PASS_LEVELS)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seasons {
    pub months: BTreeMap<Season, Month>,
    /// The file fails its check. Nothing in it is used.
    pub damaged: bool,
}

impl Seasons {
    pub fn month(&self, s: Season) -> Month {
        self.months.get(&s).copied().unwrap_or_default()
    }
}

/// (year, month 1 to 12, day) of a Unix time.
fn date(secs: u64) -> (u32, u32, u32) {
    // Days in years that start in March, from Howard Hinnant's algorithm.
    let z = secs / 86400 + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    (year as u32, month as u32, day as u32)
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn season_at(secs: u64) -> Season {
    let (y, m, _) = date(secs);
    y * 12 + m - 1
}

/// The season it is now.
pub fn current() -> Season {
    season_at(now())
}

/// Whole days left in this season, today included.
pub fn days_left() -> u32 {
    let (y, m, d) = date(now());
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match m {
        2 => 28 + leap as u32,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    days - d + 1
}

pub fn name(s: Season) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    format!("{} {}", MONTHS[(s % 12) as usize], s / 12)
}

fn parse(text: &str) -> Option<Seasons> {
    let v: Value = serde_json::from_str(text).ok()?;
    let o = v.as_object()?;
    if o.get("check")?.as_str()? != crate::records::checksum("seasons", o) {
        return None;
    }
    let mut out = Seasons::default();
    for (k, m) in o.get("months")?.as_object()?.iter().take(MAX_MONTHS) {
        let n = |f: &str| m.get(f)?.as_u64().filter(|n| *n <= MAX_COUNT);
        let month = Month {
            points: n("points")? as u32,
            wins: n("wins")? as u32,
            losses: n("losses")? as u32,
            pass_xp: n("pass_xp")?,
        };
        out.months.insert(k.parse().ok()?, month);
    }
    Some(out)
}

fn to_text(s: &Seasons) -> String {
    let months: Map<_, _> = s
        .months
        .iter()
        .map(|(k, m)| {
            let v = json!({
                "points": m.points, "wins": m.wins, "losses": m.losses, "pass_xp": m.pass_xp,
            });
            (k.to_string(), v)
        })
        .collect();
    let mut o = Map::new();
    o.insert("version".into(), json!(1));
    o.insert("months".into(), Value::Object(months));
    let check = crate::records::checksum("seasons", &o);
    o.insert("check".into(), json!(check));
    Value::Object(o).to_string()
}

/// What has been played so far (empty when nothing has).
pub fn load(base: &Path) -> Seasons {
    use std::io::Read;
    let mut text = String::new();
    match std::fs::File::open(base.join(FILE)) {
        Err(_) => Seasons::default(),
        Ok(f) => f
            .take(MAX_FILE)
            .read_to_string(&mut text)
            .ok()
            .and_then(|_| parse(&text))
            .unwrap_or(Seasons {
                damaged: true,
                ..Default::default()
            }),
    }
}

fn change(base: &Path, s: Season, f: impl FnOnce(&mut Month)) -> Result<(), String> {
    let path = base.join(FILE);
    let mut all = load(base);
    if all.damaged {
        // Keep the changed file for its owner, but start again.
        let aside = base.join(format!("{FILE}.changed"));
        std::fs::rename(&path, aside).map_err(|e| e.to_string())?;
        all = Seasons::default();
    }
    f(all.months.entry(s).or_default());
    // Written next to it first, so a crash can't leave half a file.
    let tmp = base.join(format!("{FILE}.new"));
    std::fs::write(&tmp, to_text(&all))
        .and_then(|_| std::fs::rename(&tmp, &path))
        .map_err(|e| e.to_string())
}

// ---- in the game ----

/// `-[AchTracker setGameWon:]`, sent once when a level's end screen opens.
static GAME_WON: AtomicU32 = AtomicU32::new(0);
/// CWinLoseScreen::Open(bool), which sends it. (So does -[AchTracker init].)
const END_SCREEN: std::ops::Range<u32> = 0xbca74..0xbf448;

fn on(name: &str) -> bool {
    std::env::var(name).map_or(true, |v| v != "0")
}

pub fn install(objc: &crate::objc::ObjC) {
    if !on("TOUCHHLE_SEASON") && !on("TOUCHHLE_PASS") {
        return;
    }
    if let Some(sel) = objc.lookup_selector("setGameWon:") {
        let mut r = [0u32; 1];
        crate::abi::GuestArg::to_regs(sel, &mut r);
        GAME_WON.store(r[0], Ordering::Relaxed);
    }
}

/// Called for every message send.
pub fn on_message(env: &mut Environment, _receiver: id, bits: u32) {
    if bits == 0 || bits != GAME_WON.load(Ordering::Relaxed) {
        return;
    }
    let regs = env.cpu.regs();
    if !END_SCREEN.contains(&(regs[crate::cpu::Cpu::LR] & !1)) {
        return;
    }
    let won = regs[2] & 0xff != 0;
    let waves = crate::hotkeys::waves(env).map_or(0, |w| w.0.min(w.1));
    let online = crate::p2p::game::in_game() && crate::p2p::game::player_count() > 1;
    add(|m| {
        if online && on("TOUCHHLE_SEASON") {
            m.result(won);
        }
        if on("TOUCHHLE_PASS") {
            m.pass_xp += waves as u64 * WAVE_XP + if won { WIN_XP } else { 0 };
        }
    });
}

/// The XP the game gave for a win.
pub fn match_xp(xp: u64) {
    if GAME_WON.load(Ordering::Relaxed) != 0 && on("TOUCHHLE_PASS") {
        add(|m| m.pass_xp += xp.min(1000));
    }
}

fn add(f: impl FnOnce(&mut Month)) {
    if let Some(why) = crate::records::refused(&crate::p2p::sandbox_dir()) {
        log!("Season: not counted, {}", why);
        return;
    }
    let base = crate::paths::user_data_base_path();
    match change(&base, current(), f) {
        Ok(()) => {
            log!("Season: level counted");
        }
        Err(e) => {
            log!("Season: level not counted: {}", e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(date(0), (1970, 1, 1));
        assert_eq!(date(951_782_400), (2000, 2, 29));
        assert_eq!(date(1_798_761_599), (2026, 12, 31));
        assert_eq!(date(1_798_761_600), (2027, 1, 1));
        let (a, b) = (season_at(1_798_761_599), season_at(1_798_761_600));
        assert_eq!(b, a + 1);
        assert_eq!(
            (name(a), name(b)),
            ("December 2026".into(), "January 2027".into())
        );
        assert!((1..=31).contains(&days_left()));
    }

    #[test]
    fn counts_by_month_and_refuses_an_edited_file() {
        let dir = std::env::temp_dir().join(format!("season-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let _ = std::fs::remove_file(dir.join(FILE));
        change(&dir, 5, |m| m.result(false)).unwrap();
        assert_eq!(load(&dir).month(5).points, 0);
        change(&dir, 5, |m| m.result(true)).unwrap();
        change(&dir, 5, |m| m.result(false)).unwrap();
        change(&dir, 6, |m| m.pass_xp += 2 * PASS_LEVEL_XP + 1).unwrap();
        let s = load(&dir);
        let m = s.month(5);
        assert_eq!((m.points, m.wins, m.losses), (WIN - LOSS, 1, 2));
        assert_eq!((s.month(6).pass_level(), s.month(6).played()), (2, false));
        // Edited by hand: not used, but kept aside.
        let text = std::fs::read_to_string(dir.join(FILE)).unwrap();
        std::fs::write(dir.join(FILE), text.replace("\"wins\":1", "\"wins\":9")).unwrap();
        assert!(load(&dir).damaged && load(&dir).months.is_empty());
        change(&dir, 6, |m| m.result(true)).unwrap();
        assert_eq!(load(&dir).month(6).points, WIN);
        assert!(dir.join(format!("{FILE}.changed")).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
