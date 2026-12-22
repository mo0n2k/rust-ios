/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Save sync: carries a save between a player's computers through a folder
//! that OneDrive, iCloud Drive, Dropbox or the like already syncs. This file
//! has the rules and the files; `sync_page.rs` runs them and asks the player.
//!
//! Every computer writes only its own file, so two of them never write the
//! same one: `<folder>/Rust iOS saves/<save name>/<computer id>.save`. A file
//! has the whole save, a checksum, and the save's history: for every computer,
//! the number of its last version that went into this save (a version vector).
//! That tells a newer save from one that split off, without trusting clocks.
//!
//! [decide] takes a save by itself only when it continues the one here and has
//! at least as much XP. Everything else is a question.

use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Our folder in the one the player chose.
const FOLDER: &str = "Rust iOS saves";
const MAGIC: &str = "RUST-IOS-SAVE 1 ";
/// Larger than any real save.
const MOST: u64 = 64 << 20;
/// The game says it is still open this often, and is believed for this long.
pub const BEAT: Duration = Duration::from_secs(5 * 60);
const BEAT_LIFE: u64 = 15 * 60;

/// For every computer, the last of its versions a save has in it.
pub type Versions = BTreeMap<String, u64>;

/// A file of a save: its path with '/' between the parts, and what is in it.
type File = (String, Vec<u8>);

/// Whether a save with history `a` has everything one with `b` has.
fn covers(a: &Versions, b: &Versions) -> bool {
    b.iter().all(|(d, n)| a.get(d).is_some_and(|m| m >= n))
}

fn merge(a: &mut Versions, b: &Versions) {
    for (d, n) in b {
        let e = a.entry(d.clone()).or_default();
        *e = (*n).max(*e);
    }
}

/// What the player needs to tell two saves apart.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Summary {
    pub level: i64,
    pub xp: f64,
    pub player: String,
    /// When it was last played, Unix time. Only ever shown.
    pub played: u64,
}

/// The save on this computer.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Local {
    pub hash: String,
    pub summary: Summary,
    files: Vec<File>,
}

/// A save in the folder.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Snapshot {
    /// The computer that wrote it: its id and its name.
    pub device: String,
    pub computer: String,
    pub versions: Versions,
    pub save: Local,
}

/// The save this computer and the folder last agreed on.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Known {
    pub versions: Versions,
    pub hash: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Step {
    /// There is no save anywhere.
    Nothing,
    /// The folder has this computer's save.
    Same,
    /// This computer's save is the newest: put it in the folder.
    Send,
    /// This one from the folder is newer.
    Take(usize),
    /// Both changed: the player picks this computer's or this one.
    Ask(usize),
}

/// What to do, and the history of the save on this computer: `known`'s, and
/// that of every save in the folder that is the same.
pub fn decide(local: Option<&Local>, known: &Known, found: &[Snapshot]) -> (Step, Versions) {
    let furthest = |list: &[usize]| {
        let key = |i: usize| (found[i].save.summary.xp, found[i].save.summary.played);
        list.iter().copied().max_by(|&a, &b| {
            let (a, b) = (key(a), key(b));
            a.0.total_cmp(&b.0).then(a.1.cmp(&b.1))
        })
    };
    // Leave out what another save in the folder continues.
    let heads: Vec<usize> = (0..found.len())
        .filter(|&i| {
            !found
                .iter()
                .any(|o| o.versions != found[i].versions && covers(&o.versions, &found[i].versions))
        })
        .collect();
    let Some(local) = local else {
        return match furthest(&heads) {
            Some(i) => (Step::Take(i), known.versions.clone()),
            None => (Step::Nothing, known.versions.clone()),
        };
    };
    let mut versions = known.versions.clone();
    let mut unchanged = local.hash == known.hash;
    // The same history with something else in it means that two computers
    // think they are the same one (a copied launcher folder).
    let unseen = |s: &Snapshot, versions: &Versions| {
        !covers(versions, &s.versions)
            || (s.versions == known.versions && s.save.hash != known.hash)
    };
    for &i in &heads {
        if found[i].save.hash == local.hash && unseen(&found[i], &known.versions) {
            merge(&mut versions, &found[i].versions);
            unchanged = true;
        }
    }
    let other: Vec<usize> = heads
        .iter()
        .copied()
        .filter(|&i| found[i].save.hash != local.hash && unseen(&found[i], &versions))
        .collect();
    if let Some(i) = furthest(&other) {
        let s = &found[i];
        let newer = unchanged && s.versions != versions && covers(&s.versions, &versions);
        let step = if newer && s.save.summary.xp >= local.summary.xp {
            Step::Take(i)
        } else {
            Step::Ask(i)
        };
        return (step, versions);
    }
    let there = found
        .iter()
        .any(|s| s.save.hash == local.hash && covers(&s.versions, &versions));
    (if there { Step::Same } else { Step::Send }, versions)
}

/// What this computer knows afterwards when a save from the folder was taken,
/// or was turned down (`keep`). Turning one down makes the save here the newer
/// one, so it is sent and the other computer follows.
pub fn settled(versions: Versions, s: &Snapshot) -> Known {
    let mut versions = versions;
    merge(&mut versions, &s.versions);
    Known {
        versions,
        hash: s.save.hash.clone(),
    }
}

// ---- the save on this computer ----

fn sha(parts: &[&[u8]]) -> String {
    let mut h = Sha1::new();
    for p in parts {
        h.update((p.len() as u64).to_le_bytes());
        h.update(p);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn hash_files(files: &[File]) -> String {
    let parts: Vec<&[u8]> = files
        .iter()
        .flat_map(|(p, d)| [p.as_bytes(), d.as_slice()])
        .collect();
    sha(&parts)
}

/// Folders that stay on each computer: the game empties or remakes them.
const STAY: [&str; 2] = ["tmp", "Library/Caches"];

fn gather(dir: &Path, at: &str, out: &mut Vec<File>, size: &mut u64) -> Result<(), String> {
    let err = |e: std::io::Error| format!("Could not read your save: {e}");
    for e in fs::read_dir(dir).map_err(err)? {
        let e = e.map_err(err)?;
        // The system's own droppings.
        let Ok(name) = e.file_name().into_string() else {
            continue;
        };
        if name == ".DS_Store" || name == "desktop.ini" || name == "Thumbs.db" {
            continue;
        }
        let path = if at.is_empty() {
            name
        } else {
            format!("{at}/{name}")
        };
        let kind = e.file_type().map_err(err)?;
        if kind.is_dir() {
            if !STAY.contains(&path.as_str()) {
                gather(&e.path(), &path, out, size)?;
            }
        } else if kind.is_file() {
            *size += e.metadata().map_err(err)?.len();
            if *size > MOST {
                return Err("Your save is too large to sync.".into());
            }
            out.push((path, fs::read(e.path()).map_err(err)?));
        }
    }
    Ok(())
}

fn unix(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Reads the save in the game's folder. None when the game has none yet.
pub fn read_local(sandbox: &Path) -> Result<Option<Local>, String> {
    let main = crate::save::plist_path(sandbox);
    let played = match fs::metadata(&main) {
        Ok(m) => m.modified().map_or(0, unix),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Could not read your save: {e}")),
    };
    let mut files = Vec::new();
    gather(sandbox, "", &mut files, &mut 0)?;
    files.sort();
    let info = crate::save::Info::read(sandbox);
    Ok(Some(Local {
        hash: hash_files(&files),
        summary: Summary {
            level: info.as_ref().map_or(1, |i| i.level),
            xp: info.as_ref().map_or(0.0, |i| i.xp),
            player: info.map_or(String::new(), |i| i.name),
            played,
        },
        files,
    }))
}

/// A path from a save file, if it stays inside the folder it is put in.
fn safe(path: &str) -> Option<PathBuf> {
    let bad = |c: char| c == '\\' || c == ':' || c.is_control();
    let p = PathBuf::from(path);
    let plain = p.components().all(|c| matches!(c, Component::Normal(_)));
    (!path.is_empty() && plain && !path.contains(bad)).then_some(p)
}

fn unpack(files: &[File], to: &Path) -> Result<(), String> {
    let err = |e: std::io::Error| format!("Could not write the save: {e}");
    let _ = fs::remove_dir_all(to);
    fs::create_dir_all(to).map_err(err)?;
    for (path, data) in files {
        let p = to.join(safe(path).ok_or("The save has a file name that is not allowed.")?);
        fs::create_dir_all(p.parent().unwrap()).map_err(err)?;
        fs::write(p, data).map_err(err)?;
    }
    Ok(())
}

/// Puts a save from the folder in the game's folder, after a backup of the one
/// there. Any failure leaves the save as it was.
pub fn take(s: &Snapshot, sandbox: &Path, backups: &Path, work: &Path) -> Result<(), String> {
    if sandbox.exists() {
        crate::save::backup(sandbox, backups, "before-sync")?;
    }
    let staging = work.join("incoming");
    unpack(&s.save.files, &staging)?;
    for dir in STAY {
        if sandbox.join(dir).is_dir() {
            crate::profiles::replace_dir(&sandbox.join(dir), &staging.join(dir))?;
        }
    }
    // Look once more at what is really on the disk before it replaces a save.
    if read_local(&staging)?.is_none_or(|l| l.hash != s.save.hash) {
        return Err("The save from the folder was not written correctly.".into());
    }
    if let Some(up) = sandbox.parent() {
        fs::create_dir_all(up).map_err(|e| e.to_string())?;
    }
    crate::profiles::replace_dir(&staging, sandbox)?;
    let _ = fs::remove_dir_all(&staging);
    Ok(())
}

/// Keeps a save that was turned down with the backups.
pub fn keep_other(s: &Snapshot, backups: &Path, profile: &str) -> Result<(), String> {
    let base = format!("{}-other-computer", crate::save::local_stamp());
    let mut to = backups.join(format!("{base}@{profile}"));
    let mut n = 2;
    while to.exists() {
        to = backups.join(format!("{base}-{n}@{profile}"));
        n += 1;
    }
    unpack(&s.save.files, &to)
}

// ---- files in the folder ----

impl Snapshot {
    fn to_bytes(&self) -> Vec<u8> {
        let s = &self.save;
        let head = json!({
            "device": self.device,
            "computer": self.computer,
            "versions": self.versions,
            "hash": s.hash,
            "level": s.summary.level,
            "xp": s.summary.xp,
            "player": s.summary.player,
            "played": s.summary.played,
            "files": s.files.iter().map(|(p, d)| json!([p, d.len()])).collect::<Vec<_>>(),
        });
        let mut body = head.to_string().into_bytes();
        body.push(b'\n');
        let mut z = flate2::write::ZlibEncoder::new(body, flate2::Compression::default());
        for (_, data) in &s.files {
            z.write_all(data).unwrap(); // Into memory: can't fail.
        }
        let body = z.finish().unwrap();
        let mut out = format!("{MAGIC}{}\n", sha(&[&body])).into_bytes();
        out.extend(body);
        out
    }

    fn from_bytes(bytes: &[u8]) -> Option<Snapshot> {
        let line = |b: &[u8]| b.iter().position(|&c| c == b'\n');
        let i = line(bytes)?;
        let sum = std::str::from_utf8(&bytes[..i]).ok()?.strip_prefix(MAGIC)?;
        let body = &bytes[i + 1..];
        if sha(&[body]) != sum {
            return None;
        }
        let i = line(body)?;
        let head: Value = serde_json::from_slice(&body[..i]).ok()?;
        let text = |k: &str| Some(head.get(k)?.as_str()?.to_string());
        let mut data = Vec::new();
        flate2::read::ZlibDecoder::new(&body[i + 1..])
            .take(MOST + 1)
            .read_to_end(&mut data)
            .ok()?;
        let mut rest = data.as_slice();
        let mut files = Vec::new();
        for f in head.get("files")?.as_array()? {
            let (path, n) = (f.get(0)?.as_str()?, f.get(1)?.as_u64()? as usize);
            safe(path)?;
            if n > rest.len() {
                return None;
            }
            files.push((path.to_string(), rest[..n].to_vec()));
            rest = &rest[n..];
        }
        let hash = text("hash")?;
        if !rest.is_empty() || hash_files(&files) != hash {
            return None;
        }
        Some(Snapshot {
            device: text("device")?,
            computer: text("computer")?,
            versions: versions_of(head.get("versions")?)?,
            save: Local {
                hash,
                summary: Summary {
                    level: head.get("level")?.as_i64()?,
                    xp: head.get("xp")?.as_f64()?,
                    player: text("player")?,
                    played: head.get("played")?.as_u64()?,
                },
                files,
            },
        })
    }
}

fn versions_of(v: &Value) -> Option<Versions> {
    v.as_object()?
        .iter()
        .map(|(k, n)| Some((k.clone(), n.as_u64()?)))
        .collect()
}

/// Where a save is in the folder the player chose.
pub fn place(folder: &Path, profile: &str) -> PathBuf {
    folder.join(FOLDER).join(profile)
}

/// What is in the folder for one save.
#[derive(Default, Debug)]
pub struct Scan {
    pub found: Vec<Snapshot>,
    /// A reason not to trust this list yet.
    pub problem: Option<String>,
    /// Another computer that has the game open.
    pub playing: Option<String>,
}

const NOT_READY: &str =
    "A save in the folder has not arrived completely. Check that your sync app is running, then try again.";

/// Looks at the folder. Slow when the sync app has to download first.
pub fn scan(folder: &Path, profile: &str, me: &str, now: u64) -> Scan {
    let mut out = Scan::default();
    if !folder.is_dir() {
        out.problem = Some("The sync folder was not found.".into());
        return out;
    }
    let entries = match fs::read_dir(place(folder, profile)) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return out,
        Err(e) => {
            out.problem = Some(format!("Could not read the sync folder: {e}"));
            return out;
        }
    };
    for e in entries {
        let Ok(e) = e else {
            out.problem = Some(NOT_READY.into());
            continue;
        };
        let name = e.file_name().to_string_lossy().into_owned();
        // An older macOS leaves this in place of a file it has not downloaded.
        if name.ends_with(".save.icloud") {
            #[cfg(target_os = "macos")]
            let _ = std::process::Command::new("brctl")
                .arg("download")
                .arg(e.path())
                .status();
            out.problem = Some(NOT_READY.into());
        } else if let Some(who) = name.strip_suffix(".playing") {
            let open = fs::read(e.path())
                .ok()
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                .filter(|v| {
                    v["at"]
                        .as_u64()
                        .is_some_and(|t| t.abs_diff(now) < BEAT_LIFE)
                });
            if let Some(v) = open.filter(|_| who != me) {
                out.playing = Some(v["computer"].as_str().unwrap_or("another computer").into());
            }
        } else if let Some(who) = name.strip_suffix(".save") {
            let fits = e.metadata().is_ok_and(|m| m.len() <= MOST);
            match fs::read(e.path()).ok().filter(|_| fits) {
                Some(b) => match Snapshot::from_bytes(&b) {
                    Some(s) => out.found.push(s),
                    // Our own is simply written again.
                    None if who == me => {}
                    None => out.problem = Some(NOT_READY.into()),
                },
                None => out.problem = Some(NOT_READY.into()),
            }
        }
    }
    // The same order on every computer.
    out.found.sort_by(|a, b| a.device.cmp(&b.device));
    out
}

/// Writes a file whole or not at all, and reads it back before it counts.
fn write_whole(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let err = |e: std::io::Error| format!("Could not write to the sync folder: {e}");
    let tmp = path.with_extension(format!("{}.tmp", new_device()));
    let write = || -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()
    };
    let done = write().map_err(err).and_then(|()| {
        if fs::read(&tmp).map_err(err)? != bytes {
            return Err("The sync folder did not keep the save correctly.".to_string());
        }
        // A sync app may have the old file open for a moment.
        for _ in 0..10 {
            if fs::rename(&tmp, path).is_ok() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        fs::rename(&tmp, path).map_err(err)
    });
    if done.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    done
}

/// Puts this computer's save in the folder as its next version. `versions` is
/// its history until now. Gives what this computer then knows.
pub fn send(
    folder: &Path,
    profile: &str,
    (device, computer): (&str, &str),
    local: Local,
    mut versions: Versions,
) -> Result<Known, String> {
    if !folder.is_dir() {
        return Err("The sync folder was not found.".into());
    }
    let dir = place(folder, profile);
    fs::create_dir_all(&dir).map_err(|e| format!("Could not write to the sync folder: {e}"))?;
    *versions.entry(device.to_string()).or_default() += 1;
    let s = Snapshot {
        device: device.into(),
        computer: computer.into(),
        versions,
        save: local,
    };
    write_whole(&dir.join(format!("{device}.save")), &s.to_bytes())?;
    Ok(Known {
        versions: s.versions,
        hash: s.save.hash,
    })
}

/// Tells the other computers whether the game is open here.
pub fn mark_playing(folder: &Path, profile: &str, (device, computer): (&str, &str), open: bool) {
    let path = place(folder, profile).join(format!("{device}.playing"));
    if !open {
        let _ = fs::remove_file(path);
    } else if folder.is_dir() && fs::create_dir_all(path.parent().unwrap()).is_ok() {
        let text = json!({"computer": computer, "at": unix(SystemTime::now())});
        let _ = fs::write(path, text.to_string());
    }
}

// ---- what this computer remembers ----

/// `save-sync/state.json` in the launcher's folder.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct State {
    pub on: bool,
    pub folder: String,
    pub device: String,
    pub computer: String,
    /// Which computer and launcher folder `device` is for.
    machine: String,
    pub saves: BTreeMap<String, Known>,
}

fn new_device() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

impl State {
    /// Loads it. A launcher folder that was copied or moved gets a new id, as
    /// two computers with one id would write the same file.
    pub fn load(work: &Path, computer: String) -> State {
        let machine = format!("{computer}|{}", work.display());
        let mut s = fs::read(work.join("state.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| {
                let text = |k: &str| Some(v.get(k)?.as_str()?.to_string());
                let mut saves = BTreeMap::new();
                for (name, k) in v.get("saves")?.as_object()? {
                    let known = Known {
                        versions: versions_of(k.get("versions")?)?,
                        hash: k.get("hash")?.as_str()?.to_string(),
                    };
                    saves.insert(name.clone(), known);
                }
                Some(State {
                    on: v.get("on")?.as_bool()?,
                    folder: text("folder")?,
                    device: text("device")?,
                    computer: String::new(),
                    machine: text("machine")?,
                    saves,
                })
            })
            .unwrap_or_default();
        if s.device.is_empty() || s.machine != machine {
            s.device = new_device();
            s.machine = machine;
        }
        s.computer = computer;
        s
    }

    pub fn save(&self, work: &Path) -> Result<(), String> {
        let saves: serde_json::Map<String, Value> = self
            .saves
            .iter()
            .map(|(name, k)| {
                let known = json!({"versions": k.versions, "hash": k.hash});
                (name.clone(), known)
            })
            .collect();
        let v = json!({
            "on": self.on, "folder": self.folder, "device": self.device,
            "machine": self.machine, "saves": saves,
        });
        fs::create_dir_all(work).map_err(|e| e.to_string())?;
        write_whole(&work.join("state.json"), v.to_string().as_bytes())
            .map_err(|_| "Could not save the sync settings.".to_string())
    }

    pub fn known(&self, profile: &str) -> Known {
        self.saves.get(profile).cloned().unwrap_or_default()
    }

    /// Before sending: another computer with this one's id wrote a save that
    /// is not in the one here. It must not be overwritten, so be a new one.
    pub fn check_device(&mut self, profile: &str, versions: &Versions, found: &[Snapshot]) {
        let known = self.known(profile);
        let clash = |s: &Snapshot| {
            s.device == self.device
                && (!covers(versions, &s.versions)
                    || (s.versions == known.versions && s.save.hash != known.hash))
        };
        if found.iter().any(clash) {
            self.device = new_device();
        }
    }
}

/// This computer's name, as its owner knows it.
pub fn computer_name() -> String {
    let ask = |cmd: &str, args: &[&str]| {
        let out = std::process::Command::new(cmd).args(args).output().ok()?;
        String::from_utf8(out.stdout)
            .ok()
            .filter(|s| !s.trim().is_empty())
    };
    let name = if cfg!(windows) {
        std::env::var("COMPUTERNAME").ok()
    } else if cfg!(target_os = "macos") {
        // A Mac's host name can change with the network it is on.
        ask("scutil", &["--get", "ComputerName"])
    } else {
        std::fs::read_to_string("/etc/hostname")
            .ok()
            .or_else(|| ask("hostname", &[]))
    };
    let name = name.unwrap_or_default();
    let name = name.trim();
    if name.is_empty() {
        "This computer".into()
    } else {
        name.into()
    }
}

/// Folders on this computer that a sync app looks after: (its name, folder).
/// Slow when a network drive does not answer.
pub fn suggestions() -> Vec<(String, PathBuf)> {
    let var = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let mut all: Vec<(String, PathBuf)> = Vec::new();
    let home = var(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    for k in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        all.extend(var(k).map(|p| ("OneDrive".into(), p)));
    }
    for k in ["LOCALAPPDATA", "APPDATA", "HOME"] {
        // Dropbox writes down where its folder is.
        let info = var(k).map(|d| d.join(if k == "HOME" { ".dropbox" } else { "Dropbox" }));
        let info = info.and_then(|d| fs::read(d.join("info.json")).ok());
        let v = info.and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        for account in v
            .iter()
            .filter_map(Value::as_object)
            .flat_map(|o| o.values())
        {
            let path = account["path"].as_str();
            all.extend(path.map(|p| ("Dropbox".into(), p.into())));
        }
    }
    if let Some(home) = &home {
        if cfg!(target_os = "macos") {
            let docs = home.join("Library/Mobile Documents/com~apple~CloudDocs");
            all.push(("iCloud Drive".into(), docs));
            let list = fs::read_dir(home.join("Library/CloudStorage"));
            for e in list.into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                let app = name.split('-').next().unwrap_or("").to_string();
                match app.as_str() {
                    "GoogleDrive" => all.push(("Google Drive".into(), e.path().join("My Drive"))),
                    "OneDrive" | "Dropbox" | "Box" => all.push((app, e.path())),
                    _ => {}
                }
            }
        }
        for (name, dir) in [
            ("OneDrive", "OneDrive"),
            ("Dropbox", "Dropbox"),
            ("iCloud Drive", "iCloudDrive"),
            ("Google Drive", "Google Drive/My Drive"),
            ("Google Drive", "My Drive"),
            ("Nextcloud", "Nextcloud"),
            ("Syncthing", "Sync"),
        ] {
            all.push((name.into(), home.join(dir)));
        }
    }
    if cfg!(windows) {
        // Google Drive is a drive of its own.
        for d in 'D'..='Z' {
            all.push(("Google Drive".into(), format!("{d}:\\My Drive").into()));
        }
    }
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    for (name, p) in all {
        if p.is_dir() && !out.iter().any(|(_, o)| *o == p) {
            out.push((name, p));
        }
    }
    out
}

// ---- is the game open here ----

/// The game locks this file while it runs (`TOUCHHLE_SAVE_LOCK`), also when
/// the launcher that started it is gone.
pub fn lock_file(work: &Path) -> PathBuf {
    work.join("game.lock")
}

pub fn game_is_open(work: &Path) -> bool {
    let Ok(f) = fs::OpenOptions::new().write(true).open(lock_file(work)) else {
        return false;
    };
    matches!(f.try_lock(), Err(fs::TryLockError::WouldBlock))
}

#[cfg(test)]
#[path = "sync_tests.rs"]
mod tests;
