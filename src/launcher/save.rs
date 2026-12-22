/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Spice Bandits save editing (its NSUserDefaults plist in the sandbox).
//!
//! The game keeps its player data under "AnonymousUserData" and copies of it
//! under "userData-backup-*" keys; every edit is applied to all of them.
//! The XP curve and ranks match src/spice_levels.rs (stand-ins for the dead
//! server).

use plist::{Dictionary, Value};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

const ID: &str = "com.chillingo.spicepirateshd";

const RANKS: [(&str, &str); 8] = [
    ("cadet", "cdt"),
    ("captain", "cpt"),
    ("major", "maj"),
    ("lieutenant colonel", "ltc"),
    ("colonel", "col"),
    ("lieutenant general", "ltg"),
    ("general", "gen"),
    ("admiral", "adm"),
];

/// Total XP needed to reach level n.
pub fn xp_for_level(n: i64) -> f64 {
    (1..n).map(|k| (10.0 * (k as f64).powf(1.5)).round()).sum()
}

pub fn plist_path(sandbox: &Path) -> PathBuf {
    sandbox
        .join("Library")
        .join("Preferences")
        .join(format!("{ID}.plist"))
}

fn is_user_key(k: &str) -> bool {
    k == "AnonymousUserData" || k.starts_with("userData-backup-")
}

fn num(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Integer(i)) => i.as_signed().unwrap_or(0) as f64,
        Some(Value::Real(r)) => *r,
        Some(Value::String(s)) => s.parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

fn load(sandbox: &Path) -> Result<Dictionary, String> {
    let p = plist_path(sandbox);
    Value::from_file(&p)
        .map_err(|_| "No save yet: play the game once first.".to_string())?
        .into_dictionary()
        .ok_or_else(|| "The save file is not in the expected format.".to_string())
}

fn store(sandbox: &Path, d: Dictionary) -> Result<(), String> {
    Value::Dictionary(d)
        .to_file_binary(plist_path(sandbox))
        .map_err(|e| format!("Could not write the save: {e}"))
}

fn users(d: &mut Dictionary) -> impl Iterator<Item = &mut Dictionary> {
    d.iter_mut()
        .filter(|(k, _)| is_user_key(k))
        .filter_map(|(_, v)| v.as_dictionary_mut())
}

/// Sets level, rank and the XP bar from xppoints. Returns levels gained.
fn settle_level(u: &mut Dictionary) -> i64 {
    let xp = num(u.get("xppoints"));
    let old = (num(u.get("level")) as i64).max(1);
    let mut n = 1;
    while xp >= xp_for_level(n + 1) {
        n += 1;
    }
    let gained = (n - old).max(0);
    if gained > 0 {
        let sp = num(u.get("specpoints")) as i64 + gained;
        u.insert("specpoints".into(), Value::Integer(sp.into()));
    }
    u.insert("level".into(), Value::Integer(n.into()));
    let (rank, short) = RANKS[(((n - 1) / 5) as usize).min(7)];
    u.insert("rank".into(), Value::String(rank.into()));
    u.insert("rank_short".into(), Value::String(short.into()));
    u.insert("levelpoints".into(), Value::Real(xp - xp_for_level(n)));
    u.insert("tonextlevel".into(), Value::Real(xp_for_level(n + 1) - xp));
    gained
}

fn strings_for(v: &Value, keys: &[&str], out: &mut BTreeSet<String>) {
    match v {
        Value::Dictionary(d) => {
            for (k, x) in d {
                if keys.contains(&k.as_str()) {
                    if let Some(s) = x.as_string() {
                        if !s.is_empty() {
                            out.insert(s.to_string());
                        }
                    }
                }
                strings_for(x, keys, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| strings_for(x, keys, out)),
        _ => (),
    }
}

fn unlocks(u: &Dictionary) -> BTreeSet<String> {
    u.get("unlocks")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_string().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn level_tags(u: &Dictionary) -> BTreeSet<String> {
    let mut tags = BTreeSet::new();
    if let Some(c) = u.get("configs") {
        strings_for(c, &["grantsunlock"], &mut tags);
    }
    tags
}

/// Config ids of the levels the player has beaten (their unlock is held).
fn beaten_configs(u: &Dictionary) -> Vec<String> {
    let have = unlocks(u);
    u.get("configs")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|c| c.as_dictionary())
        .filter(|c| {
            c.get("grantsunlock")
                .and_then(|v| v.as_string())
                .is_some_and(|g| !g.is_empty() && have.contains(g))
        })
        .filter_map(|c| match c.get("configid") {
            Some(Value::String(s)) => Some(s.clone()),
            Some(v) => Some((num(Some(v)) as i64).to_string()),
            None => None,
        })
        .collect()
}

fn has_star(u: &Dictionary, id: &str) -> bool {
    u.get("earnedStars")
        .and_then(|v| v.as_dictionary())
        .and_then(|d| d.get(id))
        .is_some_and(|v| num(Some(v)) != 0.0)
}

pub struct Info {
    pub name: String,
    pub level: i64,
    pub rank: String,
    pub xp: f64,
    pub spice: i64,
    pub specpoints: i64,
    pub levels_unlocked: usize,
    pub levels_total: usize,
    /// Every level's unlock tag is held.
    pub all_levels: bool,
    /// Every tower, item and outfit tag is unlocked.
    pub all_unlocked: bool,
    /// Every Upgrades yard skill (but Friend Power) is at its top level.
    pub upgrades_maxed: bool,
    pub friends_maxed: bool,
    /// Every beaten level has its star (perfect win) on the map.
    pub all_stars: bool,
}

impl Info {
    /// The player data the game will use at its next start. The game's
    /// first save holds only a "userData-backup-*" copy, so any copy counts.
    pub fn read(sandbox: &Path) -> Option<Info> {
        let d = load(sandbox).ok()?;
        Some(Info::of(newest(&d)?))
    }

    pub fn of(u: &Dictionary) -> Info {
        // Count map locations: one is open when any of its setups needs
        // nothing or needs a tag the player has.
        let have = unlocks(u);
        let mut all = BTreeSet::new();
        let mut open = BTreeSet::new();
        for c in u
            .get("configs")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
        {
            let Some(c) = c.as_dictionary() else { continue };
            let loc = num(c.get("location")) as i64;
            all.insert(loc);
            let need = c
                .get("needsunlock")
                .and_then(|v| v.as_string())
                .unwrap_or("");
            if need.is_empty() || have.contains(need) {
                open.insert(loc);
            }
        }
        Info {
            name: u
                .get("screenname")
                .and_then(|v| v.as_string())
                .unwrap_or("")
                .into(),
            level: num(u.get("level")) as i64,
            rank: u
                .get("rank")
                .and_then(|v| v.as_string())
                .unwrap_or("cadet")
                .into(),
            xp: num(u.get("xppoints")),
            spice: num(u.get("spice")) as i64,
            specpoints: num(u.get("specpoints")) as i64,
            levels_unlocked: open.len(),
            levels_total: all.len(),
            all_levels: level_tags(u).is_subset(&have),
            all_unlocked: {
                let mut every = BTreeSet::new();
                strings_for(
                    &Value::Dictionary(u.clone()),
                    &["grantsunlock", "needsunlock", "unlockstring"],
                    &mut every,
                );
                every.is_subset(&have)
            },
            upgrades_maxed: {
                let keys: Vec<String> = u
                    .get("tower_upgrades")
                    .and_then(|v| v.as_dictionary())
                    .map(|d| d.keys().filter(|k| *k != "up_friends").cloned().collect())
                    .unwrap_or_default();
                !keys.is_empty() && keys.iter().all(|k| num(u.get(k)) >= 30.0)
            },
            friends_maxed: num(u.get("up_friends")) >= 30.0,
            all_stars: {
                let beaten = beaten_configs(u);
                !beaten.is_empty() && beaten.iter().all(|id| has_star(u, id))
            },
        }
    }
}

pub enum Action {
    None,
    LevelBy(i64),
    SetLevel(i64),
    SetName(String),
    SetSpice(i64),
    SetUpgradePoints(i64),
    Spice(i64),
    UpgradePoints(i64),
    UnlockLevels,
    UnlockEverything,
    MaxUpgrades,
    MaxFriendPower,
    StarsOnBeaten,
    Backup,
    RestoreNewest,
    OpenFolder,
    OpenLogs(PathBuf),
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let t = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &t)?;
        } else {
            fs::copy(e.path(), t)?;
        }
    }
    Ok(())
}

/// The save profile the sandbox holds (see profiles.rs): backups sit in
/// `<base>/save-backups`, the sandbox in `<base>/touchHLE_sandbox/<id>`.
fn profile_of(sandbox: &Path, backups: &Path) -> String {
    let id = sandbox.file_name().unwrap_or_default();
    backups
        .parent()
        .map(|base| base.join("profiles").join(id).join("active.txt"))
        .and_then(|p| fs::read_to_string(p).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| crate::profiles::DEFAULT.to_string())
}

/// Copies the whole sandbox into a new, uniquely named backup folder,
/// "<stamp>-<why>@<profile>" (profile names can't hold '@').
pub fn backup(sandbox: &Path, backups: &Path, why: &str) -> Result<PathBuf, String> {
    let base = format!("{}-{why}@{}", local_stamp(), profile_of(sandbox, backups));
    let mut to = backups.join(&base);
    let mut n = 2;
    while to.exists() {
        to = backups.join(format!("{base}-{n}"));
        n += 1;
    }
    copy_dir(sandbox, &to).map_err(|e| format!("Backup failed, nothing changed: {e}"))?;
    Ok(to)
}

/// Brings over the save the game kept in `old_base` (see
/// `dirs::old_mac_dir`), once. It becomes the save when the launcher's folder
/// has none; a save that is already here is never replaced, and the old one
/// goes to the backups, where it can be restored. The old folder is left as it
/// is. Returns what to tell the player.
pub fn adopt_old(old_base: &Path, base: &Path) -> Result<Option<String>, String> {
    let done = base.join(".old-save-adopted");
    let old = old_base.join("touchHLE_sandbox").join(ID);
    if done.exists() || old_base == base || player(&old).is_err() {
        return Ok(None);
    }
    let new = base.join("touchHLE_sandbox").join(ID);
    let backups = base.join("save-backups");
    let to = backups.join(format!(
        "{}-old-folder@{}",
        local_stamp(),
        profile_of(&new, &backups)
    ));
    let err = |e: std::io::Error| format!("Could not bring over your old save: {e}");
    copy_dir(&old, &to).map_err(err)?;
    let text = if player(&new).is_ok() {
        "Your save from the old folder is in the backups (Saves page), ready to restore."
    } else {
        copy_dir(&old, &new).map_err(err)?;
        "Brought over your save from the version before."
    };
    fs::write(&done, "").map_err(err)?;
    Ok(Some(text.into()))
}

/// One backup folder, for the Backups card.
pub struct BackupEntry {
    pub path: PathBuf,
    /// "21 Dec 2026, 10:00:27".
    pub when: String,
    /// What made it, e.g. "Before an in-game reset".
    pub kind: String,
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Splits "<YYYYMMDD-HHMMSS>-<why>[@<profile>]" (a "-<n>" may follow `why`
/// when two backups share a second). None for other folders.
fn parse_backup_name(name: &str) -> Option<(String, String, Option<String>)> {
    let (rest, profile) = match name.rsplit_once('@') {
        Some((r, p)) => (r, Some(p.to_string())),
        None => (name, None),
    };
    let stamp = rest.get(..15)?;
    let b = stamp.as_bytes();
    if !(stamp[..8].bytes().all(|c| c.is_ascii_digit())
        && b[8] == b'-'
        && stamp[9..].bytes().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    let month = stamp[4..6].parse::<usize>().ok()?.checked_sub(1)?;
    let when = format!(
        "{} {} {}, {}:{}:{}",
        stamp[6..8].trim_start_matches('0'),
        MONTHS.get(month)?,
        &stamp[..4],
        &stamp[9..11],
        &stamp[11..13],
        &stamp[13..15]
    );
    let why = rest.get(16..).unwrap_or("");
    let why = why
        .rsplit_once('-')
        .filter(|(_, n)| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
        .map_or(why, |(w, _)| w);
    let kind = match why {
        "manual" => "Made by you".to_string(),
        "auto" => "Before a Debug page change".to_string(),
        "editor" => "Before a save editor change".to_string(),
        "before-restore" => "Before a restore".to_string(),
        "before-sync" => "Before taking a synced save".to_string(),
        "other-computer" => "Not kept: from your other computer".to_string(),
        "old-folder" => "Your save from beta 3".to_string(),
        "auto-before-reset" => "Before an in-game reset".to_string(),
        w => match w.strip_prefix("deleted-") {
            Some(n) => format!("Deleted save \"{n}\""),
            None => w.replace('-', " "),
        },
    };
    Some((when, kind, profile))
}

/// Backups of `profile` (and older ones made before backups named their
/// profile), newest first.
pub fn list_backups(backups: &Path, profile: &str) -> Vec<BackupEntry> {
    let mut v: Vec<(String, BackupEntry)> = fs::read_dir(backups)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let (when, kind, owner) = parse_backup_name(&name)?;
            if owner.is_some_and(|o| o != profile) {
                return None;
            }
            Some((
                name,
                BackupEntry {
                    path: e.path(),
                    when,
                    kind,
                },
            ))
        })
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().map(|(_, e)| e).collect()
}

/// Puts a backup back, after backing up the save as it is now.
pub fn restore(sandbox: &Path, backups: &Path, from: &Path) -> Result<String, String> {
    if !from.is_dir() || from.parent() != Some(backups) {
        return Err("That backup is gone.".into());
    }
    backup(sandbox, backups, "before-restore")?;
    copy_dir(from, sandbox).map_err(|e| format!("Restore failed: {e}"))?;
    let when = from
        .file_name()
        .and_then(|n| parse_backup_name(&n.to_string_lossy()))
        .map(|(w, _, _)| w)
        .unwrap_or_default();
    Ok(format!(
        "Restored the backup from {when}. Your save from before is in the backups too."
    ))
}

pub fn delete_backup(backups: &Path, which: &Path) -> Result<String, String> {
    if which.parent() != Some(backups) {
        return Err("That is not a save backup.".into());
    }
    fs::remove_dir_all(which).map_err(|e| format!("Could not delete the backup: {e}"))?;
    Ok("Deleted the backup.".into())
}

pub fn open(path: &Path) {
    let _ = fs::create_dir_all(path);
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(path).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
}

pub fn apply(sandbox: &Path, backups: &Path, action: Action) -> Result<String, String> {
    match action {
        Action::None => return Ok(String::new()),
        Action::OpenFolder => {
            open(&sandbox.join("Library").join("Preferences"));
            return Ok("Opened the save folder.".into());
        }
        Action::OpenLogs(dir) => {
            open(&dir);
            return Ok("Opened the logs folder.".into());
        }
        Action::Backup => {
            let to = backup(sandbox, backups, "manual")?;
            return Ok(format!("Backed up to {}", to.display()));
        }
        Action::RestoreNewest => {
            let newest = fs::read_dir(backups)
                .map_err(|_| "There are no backups yet.".to_string())?
                .flatten()
                .filter(|e| e.path().is_dir())
                .map(|e| e.path())
                .max()
                .ok_or("There are no backups yet.")?;
            backup(sandbox, backups, "before-restore")?;
            copy_dir(&newest, sandbox).map_err(|e| format!("Restore failed: {e}"))?;
            let name = newest.file_name().unwrap_or_default().to_string_lossy();
            return Ok(format!("Restored the backup from {name}."));
        }
        _ => (),
    }
    let mut d = load(sandbox)?;
    backup(sandbox, backups, "auto")?;
    let mut msg = String::new();
    for u in users(&mut d) {
        match &action {
            Action::SetLevel(_) | Action::LevelBy(_) => {
                let now = num(u.get("level")) as i64;
                let target = match &action {
                    Action::SetLevel(n) => *n,
                    Action::LevelBy(by) => now + by,
                    _ => now,
                }
                .clamp(1, 999);
                let by = &(target - now);
                u.insert("xppoints".into(), Value::Real(xp_for_level(target)));
                if *by < 0 {
                    // Going down: don't let settle_level hand out points.
                    u.insert("level".into(), Value::Integer(target.into()));
                }
                settle_level(u);
                msg = format!("You are now level {target}.");
            }
            Action::SetName(name) => {
                let name = name.trim();
                if name.is_empty() {
                    return Err("The name can't be empty.".into());
                }
                u.insert("screenname".into(), Value::String(name.into()));
                msg = format!("Your name is now {name}.");
            }
            Action::SetSpice(n) => {
                let v = (*n).max(0);
                u.insert("spice".into(), Value::Integer(v.into()));
                msg = format!("Spice is now {v}.");
            }
            Action::SetUpgradePoints(n) => {
                let v = (*n).max(0);
                u.insert("specpoints".into(), Value::Integer(v.into()));
                msg = format!("Upgrade points are now {v}.");
            }
            Action::Spice(n) => {
                let v = num(u.get("spice")) as i64 + n;
                u.insert("spice".into(), Value::Integer(v.into()));
                msg = format!("Spice is now {v}.");
            }
            Action::UpgradePoints(n) => {
                let v = num(u.get("specpoints")) as i64 + n;
                u.insert("specpoints".into(), Value::Integer(v.into()));
                msg = format!("Upgrade points are now {v}.");
            }
            Action::MaxUpgrades => {
                // Upgrades yard: each skill goes to level 10 (the cost table's
                // top). Friend Power counts friends, so it is left alone.
                let keys: Vec<String> = u
                    .get("tower_upgrades")
                    .and_then(|v| v.as_dictionary())
                    .map(|d| d.keys().filter(|k| *k != "up_friends").cloned().collect())
                    .unwrap_or_default();
                for k in keys {
                    u.insert(k, Value::Real(30.0)); // 30 points = level 10 (costs 1,1,2,2,3,3,3,4,5,6)
                }
                msg = "Every Upgrades yard skill is now at its top level.".into();
            }
            Action::MaxFriendPower => {
                // Normally set from the number of active friends; offline it
                // stays whatever the save says.
                u.insert("up_friends".into(), Value::Real(30.0));
                msg = "Friend Power is now at its top level.".into();
            }
            Action::StarsOnBeaten => {
                let beaten = beaten_configs(u);
                let mut stars = u
                    .get("earnedStars")
                    .and_then(|v| v.as_dictionary())
                    .cloned()
                    .unwrap_or_default();
                for id in &beaten {
                    stars.insert(id.clone(), Value::Integer(1.into()));
                }
                u.insert("earnedStars".into(), Value::Dictionary(stars));
                msg = format!("Stars added to {} beaten levels.", beaten.len());
            }
            Action::UnlockLevels | Action::UnlockEverything => {
                let mut have = unlocks(u);
                if matches!(action, Action::UnlockEverything) {
                    strings_for(
                        &Value::Dictionary(u.clone()),
                        &["grantsunlock", "needsunlock", "unlockstring"],
                        &mut have,
                    );
                    msg = "Unlocked every level, tower, item and outfit.".into();
                } else {
                    have.extend(level_tags(u));
                    msg = "Unlocked every level (none marked as beaten).".into();
                }
                u.insert(
                    "unlocks".into(),
                    Value::Array(have.into_iter().map(Value::String).collect()),
                );
            }
            _ => (),
        }
    }
    store(sandbox, d)?;
    Ok(msg)
}

/// The player data the game will use at its next start: the most advanced of
/// the copies in the save (see `sync_before_launch`).
fn newest(d: &Dictionary) -> Option<&Dictionary> {
    d.iter()
        .filter(|(k, _)| is_user_key(k))
        .filter_map(|(_, v)| v.as_dictionary())
        .max_by(|a, b| {
            let score = |u: &Dictionary| (num(u.get("xppoints")), unlocks(u).len());
            score(a).partial_cmp(&score(b)).unwrap_or(std::cmp::Ordering::Equal)
        })
}

/// The player data as the game will see it. Reads only.
pub fn player(sandbox: &Path) -> Result<Dictionary, String> {
    let d = load(sandbox)?;
    let mut u = newest(&d).cloned().ok_or("The save has no player data yet.")?;
    settle_level(&mut u);
    Ok(u)
}

/// Before each launch: the game saves under one key but reads another when
/// offline, so copy the most advanced player data into all of them, turn on
/// the game's built-in server logic (non-anonymous player) and settle the
/// level from XP. Same as claude-live's sync-save.py.
pub fn sync_before_launch(sandbox: &Path) -> Result<(), String> {
    let Ok(mut d) = load(sandbox) else {
        return Ok(()); // First run: nothing to sync yet.
    };
    let Some(best) = newest(&d).cloned() else {
        return Ok(());
    };
    for u in users(&mut d) {
        *u = best.clone();
    }
    d.insert("AnonymousUser".into(), Value::Boolean(false));
    for u in users(&mut d) {
        settle_level(u);
        // Written as text by versions before the fix in spice_levels.rs; the
        // game only reads a dictionary, and would count from zero.
        let counts = match u.get("stats") {
            Some(Value::String(s)) => crate::editor::parse_stats(s),
            _ => vec![],
        };
        if !counts.is_empty() {
            let d = counts.into_iter().map(|(k, v, _)| (k, Value::Real(v))).collect();
            u.insert("stats".into(), Value::Dictionary(d));
        }
    }
    store(sandbox, d)
}

/// Local time as YYYYMMDD-HHMMSS, for file names.
pub fn local_stamp() -> String {
    stamp_at(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    )
}

/// A Unix time as the local HHMMSS.
pub fn local_time(unix: u64) -> String {
    stamp_at(unix)[9..].to_string()
}

/// A Unix time as a local date, e.g. "21 Dec 2026".
pub fn local_date(unix: u64) -> String {
    let s = stamp_at(unix);
    let month = s[4..6].parse::<usize>().unwrap_or(1).clamp(1, 12);
    format!("{} {} {}", s[6..8].trim_start_matches('0'), MONTHS[month - 1], &s[..4])
}

fn stamp_at(unix: u64) -> String {
    // Capped (year 2999) so the C library always has an answer.
    let now = unix.min(32_472_144_000) as libc::time_t;
    // SAFETY: `tm` is plain data that the C library fills in. libc's own
    // definition is used because its size differs between systems.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        #[cfg(windows)]
        libc::localtime_s(&mut tm, &now);
        #[cfg(not(windows))]
        libc::localtime_r(&now, &mut tm);
        tm
    };
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_stamp_is_a_date() {
        let s = local_stamp();
        assert_eq!(s.len(), 15);
        assert_eq!(s.as_bytes()[8], b'-');
        let year: u32 = s[..4].parse().unwrap();
        assert!((2024..2200).contains(&year), "{s}");
        assert!((1..=12).contains(&s[4..6].parse::<u32>().unwrap()), "{s}");
        assert!((1..=31).contains(&s[6..8].parse::<u32>().unwrap()), "{s}");
    }

    #[test]
    fn backup_names() {
        let (when, kind, p) = parse_backup_name("20261221-100027-auto-before-reset@Main").unwrap();
        assert_eq!(when, "21 Dec 2026, 10:00:27");
        assert_eq!(kind, "Before an in-game reset");
        assert_eq!(p.as_deref(), Some("Main"));
        let (when, kind, p) = parse_backup_name("20260105-090102-manual-2").unwrap();
        assert_eq!(when, "5 Jan 2026, 09:01:02");
        assert_eq!(kind, "Made by you");
        assert!(p.is_none());
        assert!(parse_backup_name("notes").is_none());
    }

    #[test]
    fn old_folder_save_is_brought_over_once() {
        let root = std::env::temp_dir().join(format!("rios-old-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (old, base) = (root.join("touchHLE"), root.join("Spice Launcher"));
        let write = |base: &Path, xp: i64| {
            let sandbox = base.join("touchHLE_sandbox").join(ID);
            fs::create_dir_all(sandbox.join("Library/Preferences")).unwrap();
            let mut u = Dictionary::new();
            u.insert("xppoints".into(), xp.into());
            let mut d = Dictionary::new();
            // Offline, the game writes this record but starts from another.
            d.insert("userData-backup-::unknown".into(), Value::Dictionary(u));
            store(&sandbox, d).unwrap();
        };
        let xp = |base: &Path| {
            player(&base.join("touchHLE_sandbox").join(ID)).map(|u| num(u.get("xppoints")))
        };
        fs::create_dir_all(&base).unwrap();
        assert_eq!(adopt_old(&old, &base), Ok(None), "nothing to bring over");

        write(&old, 31);
        assert!(adopt_old(&old, &base).unwrap().is_some());
        assert_eq!(xp(&base), Ok(31.0));
        assert_eq!(xp(&old), Ok(31.0), "the old folder is untouched");
        // Only once: later play is not undone.
        write(&base, 40);
        write(&old, 99);
        assert_eq!(adopt_old(&old, &base), Ok(None));
        assert_eq!(xp(&base), Ok(40.0));

        // A save that is already here stays; the old one goes to the backups.
        fs::remove_file(base.join(".old-save-adopted")).unwrap();
        fs::remove_dir_all(base.join("save-backups")).unwrap();
        assert!(adopt_old(&old, &base).unwrap().is_some());
        assert_eq!(xp(&base), Ok(40.0));
        assert_eq!(list_backups(&base.join("save-backups"), "Main").len(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn list_restore_delete() {
        let base = std::env::temp_dir().join(format!("rios-bk-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let sandbox = base.join("touchHLE_sandbox").join(ID);
        let backups = base.join("save-backups");
        fs::create_dir_all(sandbox.join("Library")).unwrap();
        fs::write(sandbox.join("Library/save"), "old").unwrap();
        let first = backup(&sandbox, &backups, "manual").unwrap();
        assert!(first.to_string_lossy().ends_with("-manual@Main"));
        // Another profile's backup is not listed.
        fs::create_dir_all(backups.join("20200101-000000-manual@Other")).unwrap();
        let list = list_backups(&backups, "Main");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].kind, "Made by you");

        fs::write(sandbox.join("Library/save"), "new").unwrap();
        restore(&sandbox, &backups, &first).unwrap();
        assert_eq!(
            fs::read_to_string(sandbox.join("Library/save")).unwrap(),
            "old"
        );
        let list = list_backups(&backups, "Main");
        assert_eq!(list.len(), 2, "the save from before the restore was kept");
        let before = list.iter().find(|e| e.kind == "Before a restore").unwrap();
        assert_eq!(
            fs::read_to_string(before.path.join("Library/save")).unwrap(),
            "new"
        );

        assert!(delete_backup(&backups, &sandbox).is_err());
        delete_backup(&backups, &first).unwrap();
        assert_eq!(list_backups(&backups, "Main").len(), 1);
        let _ = fs::remove_dir_all(&base);
    }
}
