/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Full save editor for Spice Bandits (its NSUserDefaults plist).
//!
//! `load` turns the player data into sections of plain fields; `set` and
//! `bulk` change them. Every write backs up the whole sandbox first and is
//! applied to every player data copy ("AnonymousUserData" and
//! "userData-backup-*"), keeping the binary plist format.
//!
//! How the game stores things (checked against the 1.14 binary):
//! - medals: a dict of index strings (into tower_medals) to a count.
//! - levels: a level setup (configs) opens when its needsunlock tag
//!   expression is met by the unlocks array, and beating it adds its
//!   grantsunlock tag. An expression is a comma list; "!tag" items are all
//!   required and plain items need any one of them (TDPlayer hasUnlock:).
//! - Upgrades yard skills (up_*) store points; the level is found by walking
//!   tower_upgrade_costs.
//! - stats is a JSON-like string with NUL bytes between tokens.

use plist::{Dictionary, Value};
use std::collections::BTreeSet;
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

/// Upgrades yard cost per level when the save has no tower_upgrade_costs.
const UPGRADE_COSTS: [f64; 10] = [1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 3.0, 4.0, 5.0, 6.0];

/// Private ids and tokens: shown, never edited.
const PRIVATE: [&str; 8] = [
    "token",
    "macid",
    "userid",
    "useridn",
    "gamecenterid",
    "facebookid",
    "crystalid",
    "lastUserId",
];

/// Keys shown in the Player section (left out of "Everything else").
const PLAYER_KEYS: [&str; 10] = [
    "screenname",
    "level",
    "xppoints",
    "rank",
    "rank_short",
    "spice",
    "specpoints",
    "money",
    "levelpoints",
    "tonextlevel",
];

const LEVEL_STATES: [&str; 3] = ["Locked", "Unlocked", "Beaten"];

pub const PLAYER: &str = "Player";
pub const MEDALS: &str = "Medals";
pub const LEVELS: &str = "Levels";
pub const UPGRADES: &str = "Upgrades yard";
pub const TOWERS: &str = "Towers";
pub const OUTFITS: &str = "Outfits and items";
pub const STATS: &str = "Stats";
pub const OTHER: &str = "Everything else";

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Toggle(bool),
    Number(f64),
    Text(String),
    Choice { options: Vec<String>, current: usize },
}

#[derive(Clone, Debug)]
pub struct Field {
    pub id: String,
    pub label: String,
    pub detail: String,
    pub kind: Kind,
    pub read_only: bool,
}

#[derive(Clone, Debug)]
pub struct Section {
    pub name: String,
    pub fields: Vec<Field>,
    pub bulk: Vec<String>,
}

// ---------------------------------------------------------------- file access

fn plist_path(sandbox: &Path) -> PathBuf {
    sandbox
        .join("Library")
        .join("Preferences")
        .join(format!("{ID}.plist"))
}

fn is_user_key(k: &str) -> bool {
    k == "AnonymousUserData" || k.starts_with("userData-backup-")
}

pub(crate) fn read_save(sandbox: &Path) -> Result<Dictionary, String> {
    Value::from_file(plist_path(sandbox))
        .map_err(|_| "No save yet: play the game once first.".to_string())?
        .into_dictionary()
        .ok_or_else(|| "The save file is not in the expected format.".to_string())
}

fn write_save(sandbox: &Path, d: Dictionary) -> Result<(), String> {
    Value::Dictionary(d)
        .to_file_binary(plist_path(sandbox))
        .map_err(|e| format!("Could not write the save: {e}"))
}

/// Loads, backs up, applies `f` to the whole plist and writes it back.
fn edit_save(
    sandbox: &Path,
    backups: &Path,
    f: impl FnOnce(&mut Dictionary) -> Result<String, String>,
) -> Result<String, String> {
    let mut d = read_save(sandbox)?;
    if !d.iter().any(|(k, v)| is_user_key(k) && v.as_dictionary().is_some()) {
        return Err("The save has no player data yet.".into());
    }
    // An empty backups path means the caller (apply_all) already backed up.
    if !backups.as_os_str().is_empty() {
        crate::save::backup(sandbox, backups, "editor")?;
    }
    let msg = f(&mut d)?;
    write_save(sandbox, d)?;
    Ok(msg)
}

/// Applies `f` to every player data copy; returns the first copy's message.
fn edit_users(
    sandbox: &Path,
    backups: &Path,
    mut f: impl FnMut(&mut Dictionary) -> Result<String, String>,
) -> Result<String, String> {
    edit_save(sandbox, backups, |d| {
        let mut msg = None;
        for (k, v) in d.iter_mut() {
            if !is_user_key(k) {
                continue;
            }
            if let Some(u) = v.as_dictionary_mut() {
                let m = f(u)?;
                msg.get_or_insert(m);
            }
        }
        Ok(msg.unwrap_or_default())
    })
}

/// The copy shown in the editor: AnonymousUserData, else any backup copy.
pub(crate) fn main_user(d: &Dictionary) -> Option<&Dictionary> {
    d.get("AnonymousUserData")
        .and_then(|v| v.as_dictionary())
        .or_else(|| {
            d.iter()
                .filter(|(k, _)| is_user_key(k))
                .find_map(|(_, v)| v.as_dictionary())
        })
}

// ---------------------------------------------------------------- value helpers

pub(crate) fn num(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Integer(i)) => i
            .as_signed()
            .map(|i| i as f64)
            .or_else(|| i.as_unsigned().map(|u| u as f64))
            .unwrap_or(0.0),
        Some(Value::Real(r)) => *r,
        Some(Value::String(s)) => s.trim().parse().unwrap_or(0.0),
        Some(Value::Boolean(b)) => *b as i64 as f64,
        _ => 0.0,
    }
}

pub(crate) fn text<'a>(d: &'a Dictionary, k: &str) -> &'a str {
    d.get(k).and_then(|v| v.as_string()).unwrap_or("")
}

fn fmt_num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

/// Writes a number keeping the stored type (Integer, Real or String).
fn put_num(u: &mut Dictionary, k: &str, v: f64) {
    let new = match u.get(k) {
        Some(Value::Real(_)) => Value::Real(v),
        Some(Value::String(_)) => Value::String(fmt_num(v)),
        Some(Value::Integer(_)) => Value::Integer((v.round() as i64).into()),
        _ if v.fract() == 0.0 => Value::Integer((v as i64).into()),
        _ => Value::Real(v),
    };
    u.insert(k.into(), new);
}

pub(crate) fn dicts<'a>(u: &'a Dictionary, k: &str) -> impl Iterator<Item = &'a Dictionary> {
    u.get(k)
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_dictionary())
}

fn want_number(v: &Kind) -> Result<f64, String> {
    match v {
        Kind::Number(n) if n.is_finite() => Ok(*n),
        Kind::Text(s) => s
            .trim()
            .parse()
            .map_err(|_| format!("\"{s}\" is not a number.")),
        _ => Err("This field needs a number.".into()),
    }
}

fn want_bool(v: &Kind) -> Result<bool, String> {
    match v {
        Kind::Toggle(b) => Ok(*b),
        _ => Err("This field is an on/off switch.".into()),
    }
}

// ---------------------------------------------------------------- player level

/// Total XP needed to reach level n (same curve as save.rs).
pub fn xp_for_level(n: i64) -> f64 {
    (1..n).map(|k| (10.0 * (k as f64).powf(1.5)).round()).sum()
}

/// The Rank field's value for a player level (a new rank every 5 levels).
pub fn rank_choice(level: i64) -> Kind {
    Kind::Choice {
        options: RANKS
            .iter()
            .map(|(r, _)| {
                let mut r = r.to_string();
                r[..1].make_ascii_uppercase();
                r
            })
            .collect(),
        current: (((level.clamp(1, 999) - 1) / 5) as usize).min(RANKS.len() - 1),
    }
}

pub fn level_for_xp(xp: f64) -> i64 {
    let mut n = 1;
    while n < 999 && xp >= xp_for_level(n + 1) {
        n += 1;
    }
    n
}

/// Sets level, rank and the XP bar from xppoints (mirrors save.rs). A level
/// gained hands out one upgrade point, like the game does.
fn settle_level(u: &mut Dictionary) {
    let xp = num(u.get("xppoints"));
    let old = (num(u.get("level")) as i64).max(1);
    let n = level_for_xp(xp);
    let gained = (n - old).max(0);
    if gained > 0 {
        let sp = num(u.get("specpoints")) + gained as f64;
        put_num(u, "specpoints", sp);
    }
    u.insert("level".into(), Value::Integer(n.into()));
    let (rank, short) = RANKS[(((n - 1) / 5) as usize).min(7)];
    u.insert("rank".into(), Value::String(rank.into()));
    u.insert("rank_short".into(), Value::String(short.into()));
    u.insert("levelpoints".into(), Value::Real(xp - xp_for_level(n)));
    u.insert("tonextlevel".into(), Value::Real(xp_for_level(n + 1) - xp));
}

fn set_player_level(u: &mut Dictionary, target: i64) {
    let target = target.clamp(1, 999);
    let now = num(u.get("level")) as i64;
    u.insert("xppoints".into(), Value::Real(xp_for_level(target)));
    if target < now {
        // Going down: don't let settle_level hand out points.
        u.insert("level".into(), Value::Integer(target.into()));
    }
    settle_level(u);
}

fn set_xp(u: &mut Dictionary, xp: f64) {
    let xp = xp.max(0.0);
    let n = level_for_xp(xp);
    if n < num(u.get("level")) as i64 {
        u.insert("level".into(), Value::Integer(n.into()));
    }
    u.insert("xppoints".into(), Value::Real(xp));
    settle_level(u);
}

// ---------------------------------------------------------------- unlock tags

fn unlocks(u: &Dictionary) -> Vec<String> {
    u.get("unlocks")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_string().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn has_set(u: &Dictionary) -> BTreeSet<String> {
    unlocks(u).into_iter().collect()
}

/// Adds and removes unlock tags, keeping the array's order.
fn change_tags(u: &mut Dictionary, add: &[String], remove: &BTreeSet<String>) {
    let mut list: Vec<String> = unlocks(u)
        .into_iter()
        .filter(|t| !remove.contains(t) || add.contains(t))
        .collect();
    for t in add {
        if !t.is_empty() && !list.contains(t) {
            list.push(t.clone());
        }
    }
    u.insert(
        "unlocks".into(),
        Value::Array(list.into_iter().map(Value::String).collect()),
    );
}

/// The tags named in an unlock expression, without "!" marks.
fn expr_tags(expr: &str) -> Vec<String> {
    expr.split(',')
        .map(|t| t.trim().trim_start_matches('!').to_string())
        .filter(|t| !t.is_empty())
        .collect()
}

/// Whether an unlock expression is met: every "!tag" and any one plain tag.
fn expr_met(expr: &str, have: &BTreeSet<String>) -> bool {
    let expr = expr.trim();
    if expr.is_empty() || have.contains(expr) {
        return true;
    }
    let (mut plain, mut plain_ok) = (false, false);
    for p in expr.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        if let Some(t) = p.strip_prefix('!') {
            if !have.contains(t) {
                return false;
            }
        } else {
            plain = true;
            plain_ok |= have.contains(p);
        }
    }
    !plain || plain_ok
}

/// The fewest tags to add so an expression is met.
fn expr_fill(expr: &str, have: &BTreeSet<String>) -> Vec<String> {
    if expr_met(expr, have) {
        return vec![];
    }
    let mut out = vec![];
    let mut first_plain = None;
    for p in expr.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        match p.strip_prefix('!') {
            Some(t) if !have.contains(t) => out.push(t.to_string()),
            Some(_) => (),
            None => {
                first_plain.get_or_insert(p.to_string());
            }
        }
    }
    let plain_ok = expr
        .split(',')
        .map(str::trim)
        .any(|p| !p.starts_with('!') && have.contains(p));
    if !plain_ok {
        out.extend(first_plain);
    }
    out
}

// ---------------------------------------------------------------- levels

struct Config {
    location: i64,
    gametype: String,
    needs: String,
    grants: String,
}

/// Level setups from configs and offlineConfigs (deduplicated by configid).
fn configs(u: &Dictionary) -> Vec<Config> {
    let mut seen = BTreeSet::new();
    let mut out = vec![];
    for key in ["configs", "offlineConfigs"] {
        for c in dicts(u, key) {
            let id = text(c, "configid").to_string();
            let needs = text(c, "needsunlock").to_string();
            let grants = text(c, "grantsunlock").to_string();
            if !seen.insert((id, needs.clone(), grants.clone())) {
                continue;
            }
            out.push(Config {
                location: num(c.get("location")) as i64,
                gametype: match c.get("gametype") {
                    Some(Value::String(s)) => s.clone(),
                    v => fmt_num(num(v)),
                },
                needs,
                grants,
            });
        }
    }
    out
}

pub(crate) fn mode_name(gametype: &str) -> &'static str {
    match gametype {
        "1" => "Normal",
        "2" => "Multiplayer",
        "3" => "Sudden death",
        "4" => "Co-op",
        "5" => "Camps",
        "6" => "Air attack",
        _ => "Other",
    }
}

/// Locations that have setups, in tower_locations order, with names.
fn locations(u: &Dictionary) -> Vec<(i64, String)> {
    let cfgs = configs(u);
    let used: BTreeSet<i64> = cfgs.iter().map(|c| c.location).collect();
    let mut out: Vec<(i64, String)> = dicts(u, "tower_locations")
        .map(|l| (num(l.get("id")) as i64, text(l, "name").to_string()))
        .filter(|(id, _)| used.contains(id))
        .collect();
    for id in used {
        if !out.iter().any(|(i, _)| *i == id) {
            out.push((id, format!("Location {id}")));
        }
    }
    out
}

pub(crate) fn location_name(u: &Dictionary, id: i64) -> Option<String> {
    dicts(u, "tower_locations")
        .find(|l| num(l.get("id")) as i64 == id)
        .map(|l| text(l, "name").to_string())
}

/// The setups that decide a location's state: the Normal ones, else all.
fn primary(cfgs: &[Config], loc: i64) -> Vec<&Config> {
    let all: Vec<&Config> = cfgs.iter().filter(|c| c.location == loc).collect();
    let normal: Vec<&Config> = all.iter().copied().filter(|c| c.gametype == "1").collect();
    if normal.is_empty() {
        all
    } else {
        normal
    }
}

fn level_state(cfgs: &[Config], loc: i64, have: &BTreeSet<String>) -> usize {
    let p = primary(cfgs, loc);
    if p.iter().any(|c| !c.grants.is_empty() && have.contains(&c.grants)) {
        2
    } else if p.iter().any(|c| expr_met(&c.needs, have)) {
        1
    } else {
        0
    }
}

/// Every place outside location `loc` that reads an unlock tag.
fn tag_users_outside(u: &Dictionary, cfgs: &[Config], loc: i64) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for c in cfgs.iter().filter(|c| c.location != loc) {
        out.extend(expr_tags(&c.needs));
        out.insert(c.needs.clone());
    }
    for s in dicts(u, "shopList") {
        out.extend(expr_tags(text(s, "needsunlock")));
    }
    for s in dicts(u, "tower_dress") {
        out.extend(expr_tags(text(s, "needsunlock")));
    }
    out.extend(expr_tags(text(u, "tower_rate_unlock")));
    out
}

/// Puts one location in a state. Returns false if it could not be fully
/// locked because its tag also opens other content.
fn set_level(u: &mut Dictionary, loc: i64, state: usize) -> bool {
    let cfgs = configs(u);
    let mine: Vec<&Config> = cfgs.iter().filter(|c| c.location == loc).collect();
    let grants: BTreeSet<String> = mine
        .iter()
        .filter(|c| !c.grants.is_empty())
        .map(|c| c.grants.clone())
        .collect();
    let mut have = has_set(u);
    match state {
        2 => {
            let mut add = vec![];
            for c in primary(&cfgs, loc) {
                add.extend(expr_fill(&c.needs, &have));
            }
            add.extend(grants.iter().cloned());
            change_tags(u, &add, &BTreeSet::new());
            true
        }
        1 => {
            let mut add = vec![];
            for c in primary(&cfgs, loc) {
                if !expr_met(&c.needs, &have) {
                    let f = expr_fill(&c.needs, &have);
                    have.extend(f.iter().cloned());
                    add.extend(f);
                }
            }
            // Unbeat it, except tags this location itself needs to open.
            change_tags(u, &add, &grants);
            true
        }
        _ => {
            let others = tag_users_outside(u, &cfgs, loc);
            let mut remove = grants.clone();
            for c in &mine {
                let parts = expr_tags(&c.needs);
                if parts.len() > 1 && !others.contains(&c.needs) {
                    remove.insert(c.needs.clone()); // a whole compound stored as one tag
                }
                for t in parts {
                    if !others.contains(&t) {
                        remove.insert(t);
                    }
                }
            }
            change_tags(u, &[], &remove);
            level_state(&cfgs, loc, &has_set(u)) == 0
        }
    }
}

// ---------------------------------------------------------------- medals

fn grade_name(g: i64) -> &'static str {
    match g {
        3 => "Bronze",
        2 => "Silver",
        1 => "Gold",
        _ => "Special",
    }
}

fn medal_count(u: &Dictionary, i: usize) -> f64 {
    u.get("medals")
        .and_then(|v| v.as_dictionary())
        .map(|m| num(m.get(&i.to_string())))
        .unwrap_or(0.0)
}

/// Sets how many times medal `i` was earned (0 removes it).
fn set_medal_count(u: &mut Dictionary, i: usize, count: i64) {
    let mut m = u
        .get("medals")
        .and_then(|v| v.as_dictionary())
        .cloned()
        .unwrap_or_default();
    let k = i.to_string();
    if count > 0 {
        m.insert(k, Value::Integer(count.into()));
    } else {
        m.remove(&k);
    }
    u.insert("medals".into(), Value::Dictionary(m));
}

fn set_medal(u: &mut Dictionary, i: usize, on: bool) {
    let mut m = u
        .get("medals")
        .and_then(|v| v.as_dictionary())
        .cloned()
        .unwrap_or_default();
    let k = i.to_string();
    if on {
        if num(m.get(&k)) < 1.0 {
            m.insert(k, Value::Integer(1.into()));
        }
    } else {
        m.remove(&k);
    }
    u.insert("medals".into(), Value::Dictionary(m));
}

struct Medal {
    key: String,
    grade: i64,
}

fn medal_defs(u: &Dictionary) -> Vec<Medal> {
    dicts(u, "tower_medals")
        .map(|m| Medal {
            key: text(m, "key").to_string(),
            grade: num(m.get("grade")) as i64,
        })
        .collect()
}

// ---------------------------------------------------------------- upgrades yard

fn upgrade_costs(u: &Dictionary) -> Vec<f64> {
    let Some(d) = u.get("tower_upgrade_costs").and_then(|v| v.as_dictionary()) else {
        return UPGRADE_COSTS.to_vec();
    };
    let mut c: Vec<(i64, f64)> = d
        .iter()
        .filter_map(|(k, v)| Some((k.parse().ok()?, num(Some(v)))))
        .collect();
    c.sort_by_key(|(k, _)| *k);
    if c.is_empty() {
        UPGRADE_COSTS.to_vec()
    } else {
        c.into_iter().map(|(_, v)| v).collect()
    }
}

fn points_to_level(costs: &[f64], points: f64) -> usize {
    let mut sum = 0.0;
    let mut lvl = 0;
    for c in costs {
        if sum + c > points + 1e-9 {
            break;
        }
        sum += c;
        lvl += 1;
    }
    lvl
}

fn level_to_points(costs: &[f64], level: usize) -> f64 {
    costs.iter().take(level).sum()
}

fn upgrade_keys(u: &Dictionary) -> Vec<String> {
    let mut keys: Vec<String> = u
        .get("tower_upgrades")
        .and_then(|v| v.as_dictionary())
        .map(|d| d.keys().cloned().collect())
        .unwrap_or_default();
    for k in u.keys() {
        if k.starts_with("up_") && !keys.contains(k) {
            keys.push(k.clone());
        }
    }
    keys
}

// ---------------------------------------------------------------- stats string

/// (key, value, byte range of the value text) for each stat.
pub(crate) fn parse_stats(s: &str) -> Vec<(String, f64, std::ops::Range<usize>)> {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'"' {
            i += 1;
            continue;
        }
        let Some(end) = s[i + 1..].find('"').map(|e| i + 1 + e) else {
            break;
        };
        let key = s[i + 1..end].to_string();
        let mut j = end + 1;
        while j < b.len() && (b[j] == 0 || b[j] == b' ' || b[j] == b'\t') {
            j += 1;
        }
        if j >= b.len() || b[j] != b':' {
            i = end + 1;
            continue;
        }
        j += 1;
        while j < b.len() && (b[j] == 0 || b[j] == b' ' || b[j] == b'\t') {
            j += 1;
        }
        let start = j;
        while j < b.len() && (b[j].is_ascii_digit() || b"+-.eE".contains(&b[j])) {
            j += 1;
        }
        if let Ok(v) = s[start..j].parse::<f64>() {
            out.push((key, v, start..j));
        }
        i = j.max(end + 1);
    }
    out
}

/// The career counters: text from the old server, or the game's dictionary.
pub(crate) fn stats(u: &Dictionary) -> Vec<(String, f64)> {
    match u.get("stats") {
        Some(Value::Dictionary(d)) => d.iter().map(|(k, v)| (k.clone(), num(Some(v)))).collect(),
        Some(Value::String(s)) => parse_stats(s).into_iter().map(|(k, v, _)| (k, v)).collect(),
        _ => vec![],
    }
}

fn set_stat(u: &mut Dictionary, key: &str, v: f64) -> Result<(), String> {
    if let Some(d) = u.get_mut("stats").and_then(|s| s.as_dictionary_mut()) {
        if !d.contains_key(key) {
            return Err(format!("There is no stat called {key} in this save."));
        }
        put_num(d, key, v);
        return Ok(());
    }
    let s = text(u, "stats").to_string();
    let Some((_, _, r)) = parse_stats(&s).into_iter().find(|(k, _, _)| k == key) else {
        return Err(format!("There is no stat called {key} in this save."));
    };
    let mut new = s[..r.start].to_string();
    new.push_str(&fmt_num(v));
    new.push_str(&s[r.end..]);
    u.insert("stats".into(), Value::String(new));
    Ok(())
}

// ---------------------------------------------------------------- tags for towers and outfits

struct TagItem {
    tag: String,
    label: String,
    detail: String,
}

fn shop_info(u: &Dictionary, tag: &str) -> String {
    for s in dicts(u, "shopList") {
        if text(s, "unlockstring") == tag {
            let mut d = sentence(text(s, "itemdescription"));
            let price = text(s, "pricespice");
            if !price.is_empty() && price != "0" {
                d.push_str(&format!(" Shop price: {price} spice."));
            }
            let lock = text(s, "levellock");
            if !lock.is_empty() && lock != "0" {
                d.push_str(&format!(" Needs player level {lock}."));
            }
            return d.trim().to_string();
        }
    }
    String::new()
}

/// Trims text and ends it with a full stop.
fn sentence(t: &str) -> String {
    let t = t.trim();
    if t.is_empty() || t.ends_with(['.', '!', '?']) {
        t.to_string()
    } else {
        format!("{t}.")
    }
}

fn tower_tags(u: &Dictionary) -> Vec<TagItem> {
    let mut out = vec![];
    for t in dicts(u, "tower_towers") {
        let levels: Vec<&Dictionary> = t
            .get("levels")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_dictionary())
            .collect();
        let family = text(t, "name");
        let line = match family {
            "" => levels.first().map(|l| text(l, "name")).unwrap_or(""),
            n => n,
        };
        for (i, l) in levels.iter().enumerate() {
            let tag = text(l, "unlock");
            if tag.is_empty() || out.iter().any(|x: &TagItem| x.tag == tag) {
                continue;
            }
            let name = text(l, "name");
            let mut detail = format!("{line} line, tier {}. ", i + 1);
            let desc = text(l, "description");
            if !desc.is_empty() {
                detail.push_str(&sentence(desc));
                detail.push(' ');
            }
            detail.push_str(&shop_info(u, tag));
            out.push(TagItem {
                tag: tag.to_string(),
                label: if family.is_empty() || family == name {
                    name.to_string()
                } else {
                    format!("{family}: {name}")
                },
                detail: format!("{} (tag {tag})", detail.trim()),
            });
        }
    }
    // Tower tags only the shop knows about.
    for s in dicts(u, "shopList") {
        let tag = text(s, "unlockstring");
        if text(s, "itemtype") == "1" && !tag.is_empty() && !out.iter().any(|x| x.tag == tag) {
            out.push(TagItem {
                tag: tag.to_string(),
                label: text(s, "itemname").to_string(),
                detail: format!("{} (tag {tag})", shop_info(u, tag)),
            });
        }
    }
    out
}

fn slot_name(slot: &str) -> String {
    match slot {
        "1" => "Body".into(),
        "10" => "Hat".into(),
        s => format!("Slot {s}"),
    }
}

fn outfit_tags(u: &Dictionary) -> Vec<TagItem> {
    let towers: BTreeSet<String> = tower_tags(u).into_iter().map(|t| t.tag).collect();
    let mut level_tags = BTreeSet::new();
    for c in configs(u) {
        level_tags.extend(expr_tags(&c.needs));
        level_tags.extend(expr_tags(&c.grants));
    }
    let mut out: Vec<TagItem> = vec![];
    for x in dicts(u, "tower_dress") {
        for tag in expr_tags(text(x, "needsunlock")) {
            if towers.contains(&tag) || out.iter().any(|o| o.tag == tag) {
                continue;
            }
            let shop = dicts(u, "shopList").find(|s| text(s, "unlockstring") == tag);
            let label = shop
                .map(|s| text(s, "itemname").to_string())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| text(x, "title").to_string());
            out.push(TagItem {
                detail: format!(
                    "Outfit, {}: {}. {} (tag {tag})",
                    slot_name(text(x, "slot")),
                    text(x, "title"),
                    shop_info(u, &tag)
                )
                .replace(". .", ".")
                .replace("  ", " "),
                tag,
                label,
            });
        }
    }
    // Remaining shop tags (items, seasonal sets) that are not levels or towers.
    for s in dicts(u, "shopList") {
        for (tag, what) in [
            (text(s, "unlockstring"), "Unlocked by buying"),
            (text(s, "needsunlock"), "Needed to buy"),
        ] {
            for tag in expr_tags(tag) {
                if towers.contains(&tag) || level_tags.contains(&tag) || out.iter().any(|o| o.tag == tag) {
                    continue;
                }
                let users: Vec<&str> = dicts(u, "shopList")
                    .filter(|s| expr_tags(text(s, "needsunlock")).contains(&tag))
                    .map(|s| text(s, "itemname"))
                    .collect();
                let label = if users.len() > 1 || what == "Needed to buy" {
                    let mut t = tag.clone();
                    if let Some(c) = t.get_mut(0..1) {
                        c.make_ascii_uppercase();
                    }
                    format!("{t} items")
                } else {
                    text(s, "itemname").to_string()
                };
                out.push(TagItem {
                    detail: if what == "Needed to buy" {
                        format!("Opens these shop items: {} (tag {tag})", users.join(", "))
                    } else {
                        format!("{what} {}. (tag {tag})", text(s, "itemname"))
                    },
                    tag,
                    label,
                });
            }
        }
    }
    out
}

// ---------------------------------------------------------------- everything else

fn is_skipped_raw(k: &str) -> bool {
    k.starts_with("tower_")
        || k.starts_with("ad_")
        || k.starts_with("up_")
        || k == "configs"
        || k == "offlineConfigs"
        || k == "stats"
        || PLAYER_KEYS.contains(&k)
}

fn raw_field(id: String, key: &str, v: &Value) -> Option<Field> {
    let kind = match v {
        Value::Boolean(b) => Kind::Toggle(*b),
        Value::Integer(_) | Value::Real(_) => Kind::Number(num(Some(v))),
        Value::String(s) => Kind::Text(s.clone()),
        _ => return None,
    };
    let type_name = match v {
        Value::Boolean(_) => "on/off",
        Value::Integer(_) => "whole number",
        Value::Real(_) => "number",
        _ => "text",
    };
    let private = PRIVATE.contains(&key);
    Some(Field {
        id,
        label: raw_label(key),
        detail: if private {
            format!("Private id, {type_name}, read only.")
        } else {
            format!("Stored as {type_name}.")
        },
        kind,
        read_only: private,
    })
}

/// Plain English names for the raw fields we know; the key otherwise.
fn raw_label(key: &str) -> String {
    if let Some(n) = key.strip_prefix("TutorialType-") {
        return format!("Tutorial tip {n} already shown");
    }
    if let Some(n) = key.strip_prefix("location_touched_") {
        return format!("Map location {n} visited");
    }
    if let Some(m) = key.strip_prefix("MagicLastUseTime_m_") {
        return format!("Last use time of {m} magic");
    }
    let known = match key {
        "lastlocation" | "lastLocation" | "LastLocationVisited" => "Last location played",
        "gift_spice" => "Gift spice amount",
        "specialability" => "Special ability",
        "specialabilitysince" => "Special ability since",
        "lastgamescore" => "Last game score",
        "active" => "Active",
        "timestamp" => "Server timestamp",
        "slot" => "Save slot",
        "xp_delta" => "XP multiplier",
        "room" => "Multiplayer room",
        "show_ads" => "Show ads",
        "firstLoad" => "First start",
        "AnonymousUser" => "Guest player (built-in server logic off)",
        "AnonymousPing" => "Guest ping sent",
        "GameRatedAlertShown" => "Rate the game prompt shown",
        "banditsVersionRated" => "Version rated",
        "lastUserId" => "Last user id",
        "token" => "Login token",
        "macid" => "Device id",
        "userid" | "useridn" => "User id",
        "gamecenterid" => "Game Center id",
        "facebookid" => "Facebook id",
        "crystalid" => "Crystal id",
        _ => "",
    };
    if known.is_empty() {
        key.to_string()
    } else {
        format!("{known} ({key})")
    }
}

fn put_raw(d: &mut Dictionary, key: &str, value: &Kind) -> Result<String, String> {
    let new = match (d.get(key), value) {
        (Some(Value::Boolean(_)), Kind::Toggle(b)) => Value::Boolean(*b),
        (Some(Value::Integer(_)), v) => Value::Integer((want_number(v)?.round() as i64).into()),
        (Some(Value::Real(_)), v) => Value::Real(want_number(v)?),
        (Some(Value::String(_)), Kind::Text(s)) => Value::String(s.clone()),
        (Some(Value::String(_)), Kind::Number(n)) => Value::String(fmt_num(*n)),
        (None, _) => return Err(format!("The save has no field {key}.")),
        _ => return Err(format!("{key} can't take that kind of value.")),
    };
    let shown = match &new {
        Value::Boolean(b) => if *b { "on" } else { "off" }.to_string(),
        Value::String(s) => format!("\"{s}\""),
        v => fmt_num(num(Some(v))),
    };
    d.insert(key.into(), new);
    Ok(format!("{key} is now {shown}."))
}

// ---------------------------------------------------------------- load

pub fn load(sandbox: &Path) -> Result<Vec<Section>, String> {
    let d = read_save(sandbox)?;
    let u = main_user(&d).ok_or("The save has no player data yet.")?;
    let have = has_set(u);
    let mut out = vec![];

    // 1. Player
    let lvl = num(u.get("level")) as i64;
    let rank = text(u, "rank");
    let rank_i = RANKS.iter().position(|(r, _)| *r == rank).unwrap_or(0);
    let f = |id: &str, label: &str, detail: &str, kind: Kind| Field {
        id: format!("player:{id}"),
        label: label.into(),
        detail: detail.into(),
        kind,
        read_only: false,
    };
    let mut player = vec![
        f("screenname", "Player name", "Shown in the career screen.", Kind::Text(text(u, "screenname").into())),
        f(
            "level",
            "Player level",
            "1 to 999. Also sets XP to the start of that level and the rank (a new rank every 5 levels). Going up adds one upgrade point per level.",
            Kind::Number(lvl as f64),
        ),
        f("xppoints", "Experience points (XP)", "Total XP. The level and rank follow it.", Kind::Number(num(u.get("xppoints")))),
        f(
            "rank",
            "Rank",
            "The rank title only; normally it follows the level.",
            Kind::Choice {
                options: RANKS
                    .iter()
                    .map(|(r, _)| {
                        let mut r = r.to_string();
                        r[..1].make_ascii_uppercase();
                        r
                    })
                    .collect(),
                current: rank_i,
            },
        ),
        f("spice", "Spice", "The premium currency, spent in the shop.", Kind::Number(num(u.get("spice")))),
        f("specpoints", "Upgrade points", "Points to spend in the Upgrades yard.", Kind::Number(num(u.get("specpoints")))),
    ];
    if u.contains_key("money") {
        player.push(f("money", "Money", "Stored money value.", Kind::Number(num(u.get("money")))));
    }
    for (k, label) in [("levelpoints", "XP into this level"), ("tonextlevel", "XP to the next level")] {
        if u.contains_key(k) {
            player.push(Field {
                read_only: true,
                ..f(k, label, "Worked out from XP.", Kind::Number(num(u.get(k))))
            });
        }
    }
    out.push(Section { name: PLAYER.into(), fields: player, bulk: vec![] });

    // 2. Medals
    let mut medals = vec![];
    let mut labels: Vec<String> = vec![];
    for (i, m) in dicts(u, "tower_medals").enumerate() {
        let grade = num(m.get("grade")) as i64;
        let mut label = format!("{} ({})", text(m, "name"), grade_name(grade));
        if let Some(loc) = m.get("location").map(|v| num(Some(v)) as i64) {
            if let Some(n) = location_name(u, loc) {
                label.push_str(&format!(" - {n}"));
            }
        }
        if labels.contains(&label) {
            label.push_str(&format!(" #{i}"));
        }
        labels.push(label.clone());
        let mut detail = sentence(text(m, "description"));
        let xp = num(m.get("xp_award"));
        if xp > 0.0 {
            detail.push_str(&format!(" Worth {} XP.", fmt_num(xp)));
        }
        if num(m.get("secret")) > 0.0 {
            detail.push_str(" Secret medal.");
        }
        detail.push_str(" Number of times earned (0 = not earned).");
        medals.push(Field {
            id: format!("medal:{i}"),
            label,
            detail: detail.trim().into(),
            kind: Kind::Number(medal_count(u, i)),
            read_only: false,
        });
    }
    out.push(Section {
        name: MEDALS.into(),
        fields: medals,
        bulk: vec![
            "Bronze for all".into(),
            "Silver and below for all".into(),
            "Every medal (max)".into(),
            "Clear all medals".into(),
        ],
    });

    // 3. Levels
    let cfgs = configs(u);
    let mut levels = vec![];
    for (loc, name) in locations(u) {
        let modes: Vec<String> = cfgs
            .iter()
            .filter(|c| c.location == loc)
            .map(|c| {
                let beaten = !c.grants.is_empty() && have.contains(&c.grants);
                let open = expr_met(&c.needs, &have);
                let st = if beaten { "beaten" } else if open { "open" } else { "locked" };
                format!("{} {st}", mode_name(&c.gametype))
            })
            .collect();
        levels.push(Field {
            id: format!("level:{loc}"),
            label: name,
            detail: format!(
                "Modes: {}. Unlocked opens it (marking the level before it beaten if needed); Beaten wins every mode.",
                modes.join(", ")
            ),
            kind: Kind::Choice {
                options: LEVEL_STATES.iter().map(|s| s.to_string()).collect(),
                current: level_state(&cfgs, loc, &have),
            },
            read_only: false,
        });
    }
    out.push(Section {
        name: LEVELS.into(),
        fields: levels,
        bulk: vec![
            "Unlock all (unbeaten)".into(),
            "Beat all".into(),
            "Lock all but the first".into(),
        ],
    });

    // 4. Upgrades yard
    let costs = upgrade_costs(u);
    let ups = u.get("tower_upgrades").and_then(|v| v.as_dictionary());
    let mut yard = vec![];
    for k in upgrade_keys(u) {
        let meta = ups.and_then(|d| d.get(&k)).and_then(|v| v.as_dictionary());
        let name = meta.map(|m| text(m, "name")).filter(|n| !n.is_empty()).unwrap_or(&k);
        let mut detail = meta.map(|m| text(m, "description").to_string()).unwrap_or_default();
        let pct = meta.and_then(|m| m.get("tower_percent")).map(|v| num(Some(v)).abs());
        detail = detail
            .replace("%@", &pct.map(fmt_num).unwrap_or_else(|| "some".into()))
            .replace("%%", "%");
        if let Some(l) = meta.and_then(|m| m.get("level")) {
            detail.push_str(&format!(" Opens at player level {}.", fmt_num(num(Some(l)))));
        }
        let points = num(u.get(&k));
        detail.push_str(&format!(" Level 0 to {}; stored as {} points.", costs.len(), fmt_num(points)));
        let friends = k == "up_friends";
        if friends {
            detail.push_str(" Set by the number of active friends, read only.");
        }
        yard.push(Field {
            id: format!("up:{k}"),
            label: name.to_string(),
            detail: detail.trim().into(),
            kind: Kind::Number(points_to_level(&costs, points) as f64),
            read_only: friends,
        });
    }
    out.push(Section {
        name: UPGRADES.into(),
        fields: yard,
        bulk: vec!["Max all".into(), "Reset all".into()],
    });

    // 5. Towers, 6. Outfits and items
    for (name, items) in [(TOWERS, tower_tags(u)), (OUTFITS, outfit_tags(u))] {
        out.push(Section {
            name: name.into(),
            fields: items
                .into_iter()
                .map(|t| Field {
                    kind: Kind::Toggle(have.contains(&t.tag)),
                    id: format!("tag:{}", t.tag),
                    label: t.label,
                    detail: t.detail,
                    read_only: false,
                })
                .collect(),
            bulk: vec!["Unlock all".into(), "Lock all".into()],
        });
    }

    // 7. Stats
    out.push(Section {
        name: STATS.into(),
        fields: stats(u)
            .into_iter()
            .map(|(k, v)| Field {
                id: format!("stat:{k}"),
                label: stat_label(&k),
                detail: format!("Career stat {k}. Some medals check these counts."),
                kind: Kind::Number(v),
                read_only: false,
            })
            .collect(),
        bulk: vec![],
    });

    // 8. Everything else
    let mut other = vec![];
    for (k, v) in u.iter() {
        if is_skipped_raw(k) {
            continue;
        }
        other.extend(raw_field(format!("raw:{k}"), k, v));
    }
    for (k, v) in d.iter() {
        if is_user_key(k) {
            continue;
        }
        if let Some(mut f) = raw_field(format!("top:{k}"), k, v) {
            f.detail = format!("Game setting outside the player data. {}", f.detail);
            other.push(f);
        }
    }
    out.push(Section { name: OTHER.into(), fields: other, bulk: vec![] });
    Ok(out)
}

/// "won_games_normal" -> "Won games normal", "GamesWon" -> "Games won".
fn stat_label(k: &str) -> String {
    let mut s = String::new();
    let mut prev_lower = false;
    for c in k.chars() {
        if c == '_' {
            s.push(' ');
            prev_lower = false;
            continue;
        }
        if c.is_ascii_uppercase() && prev_lower {
            s.push(' ');
        }
        prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        s.push(c.to_ascii_lowercase());
    }
    let mut s = s.trim().to_string();
    if let Some(c) = s.get_mut(0..1) {
        c.make_ascii_uppercase();
    }
    s
}

// ---------------------------------------------------------------- set

pub fn set(sandbox: &Path, backups: &Path, id: &str, value: Kind) -> Result<String, String> {
    let (group, key) = id.split_once(':').ok_or_else(|| format!("Unknown field {id}."))?;
    let key = key.to_string();
    match group {
        "player" => set_player(sandbox, backups, &key, value),
        "medal" => {
            let i: usize = key.parse().map_err(|_| format!("Unknown medal {key}."))?;
            let count: i64 = match &value {
                Kind::Number(n) => {
                    if !n.is_finite() || *n < 0.0 {
                        return Err("A medal count can't be negative.".into());
                    }
                    (*n as i64).min(999_999)
                }
                other => i64::from(want_bool(other)?),
            };
            edit_users(sandbox, backups, |u| {
                let n = dicts(u, "tower_medals").count();
                if i >= n {
                    return Err(format!("There is no medal number {i}."));
                }
                if matches!(value, Kind::Number(_)) {
                    set_medal_count(u, i, count);
                } else {
                    set_medal(u, i, count > 0);
                }
                Ok(if count > 0 {
                    format!("Medal {i} earned {count} time(s).")
                } else {
                    format!("Medal {i} removed.")
                })
            })
        }
        "level" => {
            let loc: i64 = key.parse().map_err(|_| format!("Unknown level {key}."))?;
            let state = match &value {
                Kind::Choice { current, .. } if *current < 3 => *current,
                Kind::Number(n) if (0.0..3.0).contains(n) => *n as usize,
                Kind::Text(t) => LEVEL_STATES
                    .iter()
                    .position(|s| s.eq_ignore_ascii_case(t))
                    .ok_or("Pick Locked, Unlocked or Beaten.")?,
                _ => return Err("Pick Locked, Unlocked or Beaten.".into()),
            };
            edit_users(sandbox, backups, |u| {
                let name = location_name(u, loc).unwrap_or_else(|| format!("Level {loc}"));
                if !configs(u).iter().any(|c| c.location == loc) {
                    return Err(format!("{name} has no level setups."));
                }
                let full = set_level(u, loc, state);
                Ok(match (state, full) {
                    (0, false) => format!(
                        "{name}: unbeaten, but it stays open because its unlock also opens other content."
                    ),
                    (0, true) => format!("{name} is now locked."),
                    (1, _) => format!("{name} is now open and not beaten."),
                    _ => format!("{name} is now beaten in every mode."),
                })
            })
        }
        "up" => {
            if key == "up_friends" {
                return Err("Friend Power depends on friends and can't be changed.".into());
            }
            let lvl = want_number(&value)?;
            edit_users(sandbox, backups, |u| {
                let costs = upgrade_costs(u);
                let lvl = (lvl.round().max(0.0) as usize).min(costs.len());
                if !upgrade_keys(u).contains(&key) {
                    return Err(format!("There is no upgrade {key}."));
                }
                let pts = level_to_points(&costs, lvl);
                u.insert(key.clone(), Value::Real(pts));
                Ok(format!("{key} is now level {lvl} ({} points).", fmt_num(pts)))
            })
        }
        "tag" => {
            let on = want_bool(&value)?;
            edit_users(sandbox, backups, |u| {
                if on {
                    change_tags(u, &[key.clone()], &BTreeSet::new());
                } else {
                    change_tags(u, &[], &BTreeSet::from([key.clone()]));
                }
                Ok(format!("{key} {}.", if on { "unlocked" } else { "locked" }))
            })
        }
        "stat" => {
            let v = want_number(&value)?;
            edit_users(sandbox, backups, |u| {
                set_stat(u, &key, v)?;
                Ok(format!("{} is now {}.", stat_label(&key), fmt_num(v)))
            })
        }
        "raw" => {
            if PRIVATE.contains(&key.as_str()) || is_skipped_raw(&key) {
                return Err(format!("{key} can't be changed here."));
            }
            edit_users(sandbox, backups, |u| put_raw(u, &key, &value))
        }
        "top" => {
            if PRIVATE.contains(&key.as_str()) || is_user_key(&key) {
                return Err(format!("{key} can't be changed here."));
            }
            edit_save(sandbox, backups, |d| put_raw(d, &key, &value))
        }
        _ => Err(format!("Unknown field {id}.")),
    }
}

fn set_player(sandbox: &Path, backups: &Path, key: &str, value: Kind) -> Result<String, String> {
    match key {
        "screenname" => {
            let Kind::Text(name) = value else {
                return Err("The player name must be text.".into());
            };
            let name = name.trim().to_string();
            if name.is_empty() {
                return Err("The player name can't be empty.".into());
            }
            edit_users(sandbox, backups, |u| {
                u.insert("screenname".into(), Value::String(name.clone()));
                Ok(format!("Player name is now {name}."))
            })
        }
        "level" => {
            let n = want_number(&value)?.round() as i64;
            edit_users(sandbox, backups, |u| {
                set_player_level(u, n);
                Ok(format!("You are now level {}.", n.clamp(1, 999)))
            })
        }
        "xppoints" => {
            let xp = want_number(&value)?;
            edit_users(sandbox, backups, |u| {
                set_xp(u, xp);
                Ok(format!(
                    "XP is now {} (level {}).",
                    fmt_num(xp.max(0.0)),
                    num(u.get("level")) as i64
                ))
            })
        }
        "rank" => {
            let i = match &value {
                Kind::Choice { current, .. } => *current,
                Kind::Number(n) => *n as usize,
                Kind::Text(t) => RANKS
                    .iter()
                    .position(|(r, _)| r.eq_ignore_ascii_case(t))
                    .ok_or("Unknown rank.")?,
                _ => return Err("Pick a rank.".into()),
            };
            let (rank, short) = *RANKS.get(i).ok_or("Unknown rank.")?;
            edit_users(sandbox, backups, |u| {
                u.insert("rank".into(), Value::String(rank.into()));
                u.insert("rank_short".into(), Value::String(short.into()));
                Ok(format!("Rank is now {rank}."))
            })
        }
        "spice" | "specpoints" | "money" => {
            let v = want_number(&value)?.round().max(0.0);
            let what = match key {
                "spice" => "Spice",
                "specpoints" => "Upgrade points",
                _ => "Money",
            };
            edit_users(sandbox, backups, |u| {
                put_num(u, key, v);
                Ok(format!("{what} is now {}.", fmt_num(v)))
            })
        }
        "levelpoints" | "tonextlevel" => Err("This is worked out from XP; change XP instead.".into()),
        _ => Err(format!("Unknown player field {key}.")),
    }
}

/// Applies several field edits after one backup. Returns how many worked,
/// the last message and the ids that failed, with their errors.
pub fn apply_all(
    sandbox: &Path,
    backups: &Path,
    edits: &[(String, Kind)],
) -> Result<(usize, String, Vec<(String, String)>), String> {
    if edits.is_empty() {
        return Ok((0, String::new(), vec![]));
    }
    let d = read_save(sandbox)?;
    if main_user(&d).is_none() {
        return Err("The save has no player data yet.".into());
    }
    crate::save::backup(sandbox, backups, "editor")?;
    let (mut ok, mut last, mut failed) = (0, String::new(), vec![]);
    for (id, v) in edits {
        match set(sandbox, Path::new(""), id, v.clone()) {
            Ok(m) => {
                ok += 1;
                last = m;
            }
            Err(e) => failed.push((id.clone(), e)),
        }
    }
    Ok((ok, last, failed))
}

// ---------------------------------------------------------------- bulk

pub fn bulk(sandbox: &Path, backups: &Path, section: &str, action: &str) -> Result<String, String> {
    let unknown = || Err(format!("Unknown action \"{action}\" for {section}."));
    match (section, action) {
        (MEDALS, "Bronze for all" | "Silver and below for all" | "Every medal (max)" | "Clear all medals") => {
            edit_users(sandbox, backups, |u| {
                let defs = medal_defs(u);
                let mut keys_grades: std::collections::BTreeMap<&str, usize> = Default::default();
                for m in &defs {
                    *keys_grades.entry(m.key.as_str()).or_default() += 1;
                }
                for (i, m) in defs.iter().enumerate() {
                    let tiered = keys_grades[m.key.as_str()] > 1 && (1..=3).contains(&m.grade);
                    let on = match action {
                        "Every medal (max)" => Some(true),
                        "Clear all medals" => Some(false),
                        // Tier picks only touch medal families with tiers.
                        "Bronze for all" if tiered => Some(m.grade == 3),
                        "Silver and below for all" if tiered => Some(m.grade >= 2),
                        _ => None,
                    };
                    if let Some(on) = on {
                        set_medal(u, i, on);
                    }
                }
                Ok(match action {
                    "Bronze for all" => "Every medal family is now at bronze.",
                    "Silver and below for all" => "Every medal family now has bronze and silver.",
                    "Every medal (max)" => "Every medal is now awarded, every tier.",
                    _ => "All medals removed.",
                }
                .into())
            })
        }
        (LEVELS, "Unlock all (unbeaten)" | "Beat all" | "Lock all but the first") => {
            edit_users(sandbox, backups, |u| {
                let cfgs = configs(u);
                let locs: Vec<i64> = locations(u).into_iter().map(|(l, _)| l).collect();
                match action {
                    "Beat all" => {
                        for l in &locs {
                            set_level(u, *l, 2);
                        }
                        Ok("Every level is now beaten in every mode.".into())
                    }
                    "Unlock all (unbeaten)" => {
                        // Open everything, then unbeat whatever no level needs.
                        let mut add = vec![];
                        let mut have = has_set(u);
                        for l in &locs {
                            for c in primary(&cfgs, *l) {
                                let f = expr_fill(&c.needs, &have);
                                have.extend(f.iter().cloned());
                                add.extend(f);
                            }
                        }
                        let needed: BTreeSet<String> = locs
                            .iter()
                            .flat_map(|l| primary(&cfgs, *l))
                            .flat_map(|c| expr_tags(&c.needs))
                            .collect();
                        let unbeat: BTreeSet<String> = cfgs
                            .iter()
                            .map(|c| c.grants.clone())
                            .filter(|g| !g.is_empty() && !needed.contains(g))
                            .collect();
                        change_tags(u, &add, &unbeat);
                        Ok("Every level is open. A level opens when the one before it is beaten, so those count as beaten.".into())
                    }
                    _ => {
                        let mut remove = BTreeSet::new();
                        for c in &cfgs {
                            remove.insert(c.needs.clone());
                            remove.extend(expr_tags(&c.needs));
                            remove.extend(expr_tags(&c.grants));
                        }
                        // Keep tower, outfit and shop tags.
                        for t in tower_tags(u).into_iter().chain(outfit_tags(u)) {
                            remove.remove(&t.tag);
                        }
                        change_tags(u, &[], &remove);
                        Ok("Every level is locked except the first.".into())
                    }
                }
            })
        }
        (UPGRADES, "Max all" | "Reset all") => edit_users(sandbox, backups, |u| {
            let costs = upgrade_costs(u);
            let pts = if action == "Max all" { level_to_points(&costs, costs.len()) } else { 0.0 };
            for k in upgrade_keys(u) {
                if k != "up_friends" {
                    u.insert(k, Value::Real(pts));
                }
            }
            Ok(if action == "Max all" {
                format!("Every Upgrades yard skill is now level {}.", costs.len())
            } else {
                "Every Upgrades yard skill is back to level 0.".into()
            })
        }),
        (TOWERS | OUTFITS, "Unlock all" | "Lock all") => edit_users(sandbox, backups, |u| {
            let tags: Vec<String> = if section == TOWERS { tower_tags(u) } else { outfit_tags(u) }
                .into_iter()
                .map(|t| t.tag)
                .collect();
            let what = if section == TOWERS { "tower" } else { "outfit and item" };
            if action == "Unlock all" {
                change_tags(u, &tags, &BTreeSet::new());
                Ok(format!("Every {what} is unlocked."))
            } else {
                change_tags(u, &[], &tags.into_iter().collect());
                Ok(format!("Every {what} is locked."))
            }
        }),
        _ => unknown(),
    }
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn s(x: &str) -> Value {
        Value::String(x.into())
    }
    fn dict(items: Vec<(&str, Value)>) -> Value {
        Value::Dictionary(items.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }
    fn cfg(id: &str, loc: &str, gt: &str, needs: &str, grants: &str) -> Value {
        dict(vec![
            ("configid", s(id)),
            ("location", s(loc)),
            ("gametype", s(gt)),
            ("needsunlock", s(needs)),
            ("grantsunlock", s(grants)),
        ])
    }
    fn medal(name: &str, key: &str, grade: f64) -> Value {
        dict(vec![
            ("name", s(name)),
            ("key", s(key)),
            ("grade", Value::Real(grade)),
            ("description", s("Do a thing")),
        ])
    }

    fn user() -> Value {
        dict(vec![
            ("screenname", s("Tester")),
            ("level", Value::Integer(1.into())),
            ("xppoints", Value::Real(0.0)),
            ("rank", s("cadet")),
            ("rank_short", s("cdt")),
            ("spice", Value::Integer(5.into())),
            ("specpoints", Value::Integer(0.into())),
            ("money", s("200")),
            ("token", s("")),
            ("lastgamescore", Value::Real(10.0)),
            ("show_ads", Value::Boolean(true)),
            ("up_range", Value::Real(3.0)),
            ("up_friends", Value::Real(0.0)),
            (
                "tower_upgrades",
                dict(vec![
                    ("up_range", dict(vec![("name", s("Range")), ("description", s("+%@%% range")), ("tower_percent", Value::Real(2.0))])),
                    ("up_friends", dict(vec![("name", s("Friend Power"))])),
                ]),
            ),
            ("stats", s("{\"GamesWon\"\0:1\0,\0\"built_mg\"\0:13\0}\0")),
            ("medals", dict(vec![("1", Value::Integer(1.into()))])),
            (
                "tower_medals",
                Value::Array(vec![
                    medal("Kills in a row", "kills_row", 3.0),
                    medal("Kills in a row", "kills_row", 2.0),
                    medal("Kills in a row", "kills_row", 1.0),
                    medal("Magician", "used_magic", 0.0),
                ]),
            ),
            (
                "tower_locations",
                Value::Array(vec![
                    dict(vec![("id", Value::Real(1.0)), ("name", s("First"))]),
                    dict(vec![("id", Value::Real(2.0)), ("name", s("Second"))]),
                    dict(vec![("id", Value::Real(3.0)), ("name", s("Third"))]),
                ]),
            ),
            (
                "configs",
                Value::Array(vec![
                    cfg("1", "1", "1", "", "a_sp"),
                    cfg("2", "2", "1", "a_sp", "b_sp"),
                    cfg("3", "2", "3", "!a_sp,!b_sp", "b_sd"),
                    cfg("4", "3", "1", "b_sp", "c_sp"),
                ]),
            ),
            (
                "tower_towers",
                Value::Array(vec![dict(vec![
                    ("name", s("Guns")),
                    (
                        "levels",
                        Value::Array(vec![
                            dict(vec![("name", s("Minigun"))]),
                            dict(vec![("name", s("Minigun mk2")), ("unlock", s("T1L2"))]),
                        ]),
                    ),
                ])]),
            ),
            (
                "tower_dress",
                Value::Array(vec![dict(vec![("title", s("Hat")), ("slot", s("10")), ("needsunlock", s("D1S10"))])]),
            ),
            ("unlocks", Value::Array(vec![s("a_sp")])),
        ])
    }

    fn sandbox(name: &str) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("mb-editor-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let sb = root.join("sandbox");
        fs::create_dir_all(sb.join("Library").join("Preferences")).unwrap();
        let top = dict(vec![
            ("AnonymousUserData", user()),
            ("userData-backup-", user()),
            ("TutorialType-3", Value::Boolean(true)),
        ]);
        top.to_file_binary(plist_path(&sb)).unwrap();
        (sb, root.join("backups"))
    }

    fn field<'a>(secs: &'a [Section], id: &str) -> &'a Field {
        secs.iter().flat_map(|s| &s.fields).find(|f| f.id == id).unwrap()
    }

    fn every_user(sb: &Path) -> Vec<Dictionary> {
        read_save(sb)
            .unwrap()
            .into_iter()
            .filter(|(k, _)| is_user_key(k))
            .map(|(_, v)| v.into_dictionary().unwrap())
            .collect()
    }

    #[test]
    fn stats_kept_as_a_dictionary() {
        let counts = Dictionary::from_iter([("GamesWon", Value::Real(2.0))]);
        let mut u = Dictionary::from_iter([("stats", Value::Dictionary(counts))]);
        assert_eq!(stats(&u), [("GamesWon".to_string(), 2.0)]);
        set_stat(&mut u, "GamesWon", 9.0).unwrap();
        assert_eq!(stats(&u), [("GamesWon".to_string(), 9.0)]);
        assert!(set_stat(&mut u, "nope", 1.0).is_err());
    }

    #[test]
    fn loads_sections() {
        let (sb, _) = sandbox("load");
        let secs = load(&sb).unwrap();
        let names: Vec<&str> = secs.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, [PLAYER, MEDALS, LEVELS, UPGRADES, TOWERS, OUTFITS, STATS, OTHER]);
        assert_eq!(field(&secs, "medal:0").label, "Kills in a row (Bronze)");
        assert_eq!(field(&secs, "medal:1").kind, Kind::Number(1.0));
        assert_eq!(field(&secs, "up:up_range").kind, Kind::Number(2.0));
        assert!(field(&secs, "up:up_friends").read_only);
        assert!(field(&secs, "raw:token").read_only);
        assert_eq!(field(&secs, "stat:built_mg").kind, Kind::Number(13.0));
        let state = |id: &str| match &field(&secs, id).kind {
            Kind::Choice { current, .. } => *current,
            _ => 9,
        };
        assert_eq!((state("level:1"), state("level:2"), state("level:3")), (2, 1, 0));
        assert_eq!(field(&secs, "tag:T1L2").label, "Guns: Minigun mk2");
        assert_eq!(field(&secs, "tag:D1S10").kind, Kind::Toggle(false));
        assert_eq!(field(&secs, "top:TutorialType-3").kind, Kind::Toggle(true));
    }

    #[test]
    fn round_trips_edits() {
        let (sb, bk) = sandbox("edit");
        set(&sb, &bk, "medal:0", Kind::Toggle(true)).unwrap();
        set(&sb, &bk, "medal:1", Kind::Toggle(false)).unwrap();
        set(&sb, &bk, "up:up_range", Kind::Number(10.0)).unwrap();
        set(&sb, &bk, "stat:built_mg", Kind::Number(300.0)).unwrap();
        set(&sb, &bk, "player:level", Kind::Number(12.0)).unwrap();
        set(&sb, &bk, "player:money", Kind::Number(999.0)).unwrap();
        set(&sb, &bk, "raw:lastgamescore", Kind::Number(5.0)).unwrap();
        set(&sb, &bk, "top:TutorialType-3", Kind::Toggle(false)).unwrap();
        assert!(set(&sb, &bk, "raw:token", Kind::Text("x".into())).is_err());
        assert!(set(&sb, &bk, "up:up_friends", Kind::Number(3.0)).is_err());
        for u in every_user(&sb) {
            let m = u["medals"].as_dictionary().unwrap();
            assert!(m.contains_key("0") && !m.contains_key("1"));
            assert_eq!(num(u.get("up_range")), 30.0);
            assert_eq!(text(&u, "stats"), "{\"GamesWon\"\0:1\0,\0\"built_mg\"\0:300\0}\0");
            assert_eq!(num(u.get("level")), 12.0);
            assert_eq!(text(&u, "rank"), "major");
            assert_eq!(num(u.get("xppoints")), xp_for_level(12));
            assert_eq!(num(u.get("specpoints")), 11.0);
            assert_eq!(text(&u, "money"), "999");
        }
        let secs = load(&sb).unwrap();
        assert_eq!(field(&secs, "top:TutorialType-3").kind, Kind::Toggle(false));
        assert_eq!(field(&secs, "raw:lastgamescore").kind, Kind::Number(5.0));
        assert!(fs::read_dir(&bk).unwrap().count() >= 1, "backups made");
    }

    #[test]
    fn apply_all_backs_up_once() {
        let (sb, bk) = sandbox("apply");
        let edits = vec![
            ("player:spice".to_string(), Kind::Number(4321.0)),
            ("medal:0".to_string(), Kind::Toggle(true)),
            ("raw:token".to_string(), Kind::Text("x".into())),
        ];
        let (ok, _, failed) = apply_all(&sb, &bk, &edits).unwrap();
        assert_eq!(ok, 2);
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].0, "raw:token");
        assert_eq!(fs::read_dir(&bk).unwrap().count(), 1, "one backup");
        for u in every_user(&sb) {
            assert_eq!(num(u.get("spice")), 4321.0);
            assert!(u["medals"].as_dictionary().unwrap().contains_key("0"));
        }
    }

    #[test]
    fn levels_and_bulk() {
        let (sb, bk) = sandbox("levels");
        let pick = |n| Kind::Choice { options: vec![], current: n };
        set(&sb, &bk, "level:3", pick(1)).unwrap();
        let have = has_set(&every_user(&sb)[0]);
        assert!(have.contains("b_sp") && !have.contains("c_sp"));
        set(&sb, &bk, "level:3", pick(2)).unwrap();
        assert!(has_set(&every_user(&sb)[1]).contains("c_sp"));
        set(&sb, &bk, "level:3", pick(0)).unwrap();
        let have = has_set(&every_user(&sb)[0]);
        assert!(!have.contains("c_sp"));
        // b_sp also opens Second's sudden death, so it stays.
        assert!(have.contains("b_sp"));

        bulk(&sb, &bk, LEVELS, "Beat all").unwrap();
        let secs = load(&sb).unwrap();
        for l in ["level:1", "level:2", "level:3"] {
            assert!(matches!(field(&secs, l).kind, Kind::Choice { current: 2, .. }), "{l}");
        }
        bulk(&sb, &bk, TOWERS, "Unlock all").unwrap();
        bulk(&sb, &bk, LEVELS, "Lock all but the first").unwrap();
        let have = has_set(&every_user(&sb)[0]);
        assert!(have.contains("T1L2") && !have.contains("a_sp"));

        bulk(&sb, &bk, MEDALS, "Silver and below for all").unwrap();
        let u = &every_user(&sb)[0];
        assert_eq!((medal_count(u, 0), medal_count(u, 1), medal_count(u, 2)), (1.0, 1.0, 0.0));
        bulk(&sb, &bk, MEDALS, "Every medal (max)").unwrap();
        assert_eq!(medal_count(&every_user(&sb)[1], 3), 1.0);
        bulk(&sb, &bk, UPGRADES, "Max all").unwrap();
        assert_eq!(num(every_user(&sb)[0].get("up_friends")), 0.0);
        assert!(bulk(&sb, &bk, MEDALS, "Nope").is_err());
    }

    #[test]
    fn unlock_expressions() {
        let have: BTreeSet<String> = ["a", "b"].iter().map(|s| s.to_string()).collect();
        assert!(expr_met("", &have));
        assert!(expr_met("x,a", &have));
        assert!(!expr_met("x,y", &have));
        assert!(expr_met("!a,!b", &have));
        assert!(!expr_met("!a,!c", &have));
        assert_eq!(expr_fill("!a,!c", &have), ["c"]);
        assert_eq!(expr_fill("x,y", &have), ["x"]);
        assert_eq!(points_to_level(&UPGRADE_COSTS, 30.0), 10);
        assert_eq!(points_to_level(&UPGRADE_COSTS, 3.0), 2);
        assert_eq!(level_to_points(&UPGRADE_COSTS, 4), 6.0);
        assert_eq!(stat_label("won_games_normal"), "Won games normal");
        assert_eq!(stat_label("TotalCreepsKilled"), "Total creeps killed");
    }
}
