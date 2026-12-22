/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Server files page: fills `touchHLE_server_assets/` (the folder touchHLE
//! serves the game's item and level downloads from, see
//! `frameworks/foundation/ns_url_connection.rs`) by downloading them, or by
//! importing a local folder or zip, and can share that folder with friends
//! as a small read-only HTTP mirror.
//!
//! The list of files is read from the user's own copy of the game (the
//! `offline_data.dat` in its bundle names every item and level URL), so no
//! list of the game's content lives in this repository.
//!
//! Downloads use the system's `curl` (built into Windows 10 and later, macOS
//! and most Linux systems), so no HTTP library is needed.

use crate::ui::*;
use std::collections::HashSet;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The folder (next to the launcher, the game's working directory) that
/// touchHLE serves the files from.
pub const DIR: &str = "touchHLE_server_assets";
/// The two folders inside it, and the hosts the game used for each.
const FOLDERS: [(&str, &str); 2] = [
    ("items.tower.on-5.com", "tditems"),
    ("levels.tower.on-5.com", "tdlevels"),
];
/// Mirrors always tried after the game's own URLs. Each serves
/// `<base>/tditems/...` and `<base>/tdlevels/...`.
const BUILTIN_MIRRORS: [(&str, &str); 1] = [("Amazon S3", "https://s3.amazonaws.com")];
/// The optional 2017 menu art folder (touchHLE's `paths::ART_2017_DIR`).
const ART_DIR: &str = "touchHLE_art_2017";
const DEFAULT_PORT: u16 = 8517;
/// Parallel downloads.
const WORKERS: usize = 4;
const TRIES: usize = 2;

// ---------- file list ----------

/// One file the game downloads: where it goes in [DIR] and the URL the game
/// itself used.
#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub rel: String,
    pub original: String,
}

/// Whether `rel` is a safe relative path inside [DIR]: `tditems/...` or
/// `tdlevels/...`, plain name characters only, no empty, `.` or `..` parts,
/// not a `.part` file.
fn safe_rel(rel: &str) -> bool {
    let mut parts = rel.split('/');
    let top = parts.next().unwrap_or("");
    if !FOLDERS.iter().any(|(_, d)| *d == top) {
        return false;
    }
    let rest: Vec<&str> = parts.collect();
    // `.part` files are downloads still in progress.
    !rest.is_empty()
        && !rel.ends_with(".part")
        && rest.iter().all(|p| {
            !p.is_empty()
                && *p != "."
                && *p != ".."
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        })
}

/// Where a game URL's file lives inside [DIR] (same rules as touchHLE's
/// local server).
fn rel_for_url(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))?;
    let rest = rest.split(['?', '#']).next()?;
    let (host, path) = rest.split_once('/')?;
    let host = host.to_ascii_lowercase();
    let rel = if let Some((_, dir)) = FOLDERS.iter().find(|(h, _)| *h == host) {
        format!("{dir}/{path}")
    } else if host == "s3.amazonaws.com" {
        path.to_string()
    } else {
        return None;
    };
    safe_rel(&rel).then_some(rel)
}

/// Every item and level URL named in the game's data (`offline_data.dat`,
/// JSON with `\/`-escaped slashes).
fn assets_in(data: &str) -> Vec<Asset> {
    let text = data.replace("\\/", "/");
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = text[at..].find("http") {
        let start = at + i;
        let end = text[start..]
            .find(|c: char| c == '"' || c.is_whitespace() || c == ',' || c == '\\')
            .map_or(text.len(), |e| start + e);
        let url = &text[start..end];
        if let Some(rel) = rel_for_url(url) {
            if seen.insert(rel.clone()) {
                out.push(Asset {
                    rel,
                    original: url.to_string(),
                });
            }
        }
        at = end.max(start + 4);
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    out
}

/// Reads the file list from the game (an .ipa or an .app folder).
pub fn asset_list(game: &Path) -> Result<Vec<Asset>, String> {
    let is_ipa = game
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ipa"));
    let data = if is_ipa {
        let file = fs::File::open(game).map_err(|e| format!("Could not open the game: {e}"))?;
        let mut zip =
            zip::ZipArchive::new(file).map_err(|e| format!("The .ipa is not readable: {e}"))?;
        let name = (0..zip.len())
            .filter_map(|i| zip.by_index(i).ok().map(|f| f.name().to_string()))
            .find(|n| {
                n.starts_with("Payload/")
                    && n.ends_with(".app/offline_data.dat")
                    && n.matches('/').count() == 2
            })
            .ok_or("This game has no list of server files (offline_data.dat).")?;
        let mut s = String::new();
        zip.by_name(&name)
            .map_err(|e| e.to_string())?
            .read_to_string(&mut s)
            .map_err(|e| format!("Could not read the file list: {e}"))?;
        s
    } else {
        fs::read_to_string(game.join("offline_data.dat"))
            .map_err(|_| "This game has no list of server files (offline_data.dat).".to_string())?
    };
    let list = assets_in(&data);
    if list.is_empty() {
        return Err("The game's data names no server files.".into());
    }
    Ok(list)
}

// ---------- checking files ----------

/// Checks that a downloaded or imported file is whole: PNGs start with the
/// PNG signature, zips open and every entry passes its CRC check.
fn verify(path: &Path, rel: &str) -> Result<(), String> {
    let lower = rel.to_ascii_lowercase();
    if lower.ends_with(".png") {
        let mut head = [0u8; 8];
        fs::File::open(path)
            .and_then(|mut f| f.read_exact(&mut head))
            .map_err(|_| "too short to be a PNG".to_string())?;
        if head != *b"\x89PNG\r\n\x1a\n" {
            return Err("not a PNG picture".into());
        }
    } else if lower.ends_with(".zip") {
        let f = fs::File::open(path).map_err(|e| e.to_string())?;
        let mut zip = zip::ZipArchive::new(f).map_err(|e| format!("broken zip: {e}"))?;
        for i in 0..zip.len() {
            let mut e = zip.by_index(i).map_err(|e| format!("broken zip: {e}"))?;
            // Reading to the end makes the zip crate check the CRC.
            std::io::copy(&mut e, &mut std::io::sink())
                .map_err(|e| format!("broken zip entry: {e}"))?;
        }
    } else if fs::metadata(path).map(|m| m.len()).unwrap_or(0) == 0 {
        return Err("empty file".into());
    }
    Ok(())
}

/// Moves a checked temporary file into place.
fn install(tmp: &Path, dest: &Path) -> Result<(), String> {
    let _ = fs::remove_file(dest);
    fs::rename(tmp, dest).map_err(|e| format!("could not save it: {e}"))
}

fn tmp_for(dest: &Path) -> PathBuf {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    dest.with_file_name(name)
}

// ---------- curl ----------

pub fn curl() -> Command {
    #[cfg(windows)]
    let mut cmd = {
        let sys = Path::new(r"C:\Windows\System32\curl.exe");
        Command::new(if sys.exists() {
            sys.as_os_str()
        } else {
            "curl.exe".as_ref()
        })
    };
    #[cfg(not(windows))]
    let mut cmd = Command::new("curl");
    cmd.args([
        "-s",
        "-S",
        "-L",
        "--max-redirs",
        "5",
        "--proto",
        "=http,https",
        "--connect-timeout",
        "10",
    ])
    .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

/// The size a server reports for `url` (HEAD request).
fn remote_size(url: &str) -> Option<u64> {
    let out = curl()
        .args(["-I", "-f", "--max-time", "20", url])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    // After redirects the last header block counts.
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim()
                .eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse().ok())?
        })
        .last()
}

/// Downloads `url` to `to`. Fails on HTTP errors and cut-off transfers.
fn fetch(url: &str, to: &Path) -> Result<(), String> {
    let out = curl()
        .args(["-f", "--max-time", "900", "-o"])
        .arg(to)
        .arg(url)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("curl could not start: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(msg
            .strip_prefix("curl: ")
            .map(str::to_string)
            .unwrap_or(msg)
            .lines()
            .next()
            .unwrap_or("download failed")
            .to_string())
    }
}

// ---------- background jobs ----------

/// Shared state of a download or import running in the background.
#[derive(Default)]
pub struct Progress {
    pub importing: bool,
    pub total: usize,
    pub done: usize,
    pub fetched: usize,
    pub skipped: usize,
    pub bytes: u64,
    pub current: String,
    pub failed: Vec<(String, String)>,
    pub finished: bool,
    /// For imports: files the game lists that are still missing.
    pub missing: Option<usize>,
    pub note: String,
}

pub struct Job {
    pub progress: Arc<Mutex<Progress>>,
    cancel: Arc<AtomicBool>,
}

impl Job {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    pub fn finished(&self) -> bool {
        self.progress.lock().unwrap().finished
    }
}

/// Base URLs to try for each file after the game's own URL: the built-in
/// mirrors, then the user's.
/// Test hook: TOUCHHLE_ASSET_MIRRORS_ONLY=1 uses only the user's mirrors.
fn file_urls(a: &Asset, custom: &[String]) -> Vec<String> {
    let only_custom = std::env::var("TOUCHHLE_ASSET_MIRRORS_ONLY").is_ok_and(|v| v == "1");
    let mut urls = Vec::new();
    let builtin = BUILTIN_MIRRORS.iter().map(|(_, b)| b.to_string());
    if !only_custom {
        urls.push(a.original.clone());
    }
    let builtin: Vec<String> = if only_custom {
        Vec::new()
    } else {
        builtin.collect()
    };
    for base in builtin.into_iter().chain(custom.iter().cloned()) {
        urls.push(format!("{}/{}", base.trim_end_matches('/'), a.rel));
    }
    urls
}

/// Downloads every file in `list` that is missing or damaged into
/// `root`, trying the sources in order.
pub fn start_download(root: PathBuf, list: Vec<Asset>, custom: Vec<String>) -> Job {
    let progress = Arc::new(Mutex::new(Progress {
        total: list.len(),
        ..Default::default()
    }));
    let cancel = Arc::new(AtomicBool::new(false));
    let list = Arc::new(list);
    let next = Arc::new(AtomicUsize::new(0));
    let live = Arc::new(AtomicUsize::new(WORKERS));
    // Consecutive failures per source, so a dead server is skipped.
    let n_sources = 1 + BUILTIN_MIRRORS.len() + custom.len(); // at most this many
    let strikes: Arc<Vec<AtomicUsize>> =
        Arc::new((0..n_sources).map(|_| AtomicUsize::new(0)).collect());
    let custom = Arc::new(custom);
    for _ in 0..WORKERS {
        let (root, list, next, live) = (root.clone(), list.clone(), next.clone(), live.clone());
        let (progress, cancel, strikes, custom) = (
            progress.clone(),
            cancel.clone(),
            strikes.clone(),
            custom.clone(),
        );
        std::thread::spawn(move || {
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= list.len() || cancel.load(Ordering::Relaxed) {
                    break;
                }
                let a = &list[i];
                progress.lock().unwrap().current = a.rel.clone();
                let r = download_one(&root, a, &custom, &strikes, &cancel);
                let mut p = progress.lock().unwrap();
                p.done += 1;
                match r {
                    Ok(Some(n)) => {
                        p.fetched += 1;
                        p.bytes += n;
                    }
                    Ok(None) => p.skipped += 1,
                    Err(e) => p.failed.push((a.rel.clone(), e)),
                }
            }
            if live.fetch_sub(1, Ordering::AcqRel) == 1 {
                let mut p = progress.lock().unwrap();
                p.current.clear();
                if cancel.load(Ordering::Relaxed) {
                    p.note = "Stopped.".into();
                }
                p.failed.sort();
                p.finished = true;
            }
        });
    }
    Job { progress, cancel }
}

/// Fetches one file. `Ok(None)`: it was already there and whole.
fn download_one(
    root: &Path,
    a: &Asset,
    custom: &[String],
    strikes: &[AtomicUsize],
    cancel: &AtomicBool,
) -> Result<Option<u64>, String> {
    let dest = root.join(&a.rel);
    let urls = file_urls(a, custom);
    if let Ok(meta) = fs::metadata(&dest) {
        if meta.is_file() && verify(&dest, &a.rel).is_ok() {
            // Same size as the server's copy, or no server answers: keep it.
            let remote = urls.iter().find_map(|u| remote_size(u));
            if remote.is_none_or(|n| n == meta.len()) {
                return Ok(None);
            }
        }
    }
    if let Some(dir) = dest.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("could not make the folder: {e}"))?;
    }
    let tmp = tmp_for(&dest);
    let mut last = String::from("no source has it");
    for pass in 0..2 {
        for (s, url) in urls.iter().enumerate() {
            // First pass skips sources that keep failing (unless all do).
            let dead = strikes[s].load(Ordering::Relaxed) >= 4;
            if pass == 0 && dead {
                continue;
            }
            if pass == 1 && !dead {
                continue;
            }
            for _ in 0..TRIES {
                if cancel.load(Ordering::Relaxed) {
                    let _ = fs::remove_file(&tmp);
                    return Err("stopped".into());
                }
                let r = fetch(url, &tmp).and_then(|()| verify(&tmp, &a.rel));
                match r {
                    Ok(()) => {
                        strikes[s].store(0, Ordering::Relaxed);
                        let n = fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);
                        install(&tmp, &dest)?;
                        return Ok(Some(n));
                    }
                    Err(e) => {
                        let _ = fs::remove_file(&tmp);
                        last = e;
                    }
                }
            }
            strikes[s].fetch_add(1, Ordering::Relaxed);
        }
    }
    Err(last)
}

/// Where a path inside an imported folder or zip goes in [DIR]: from its
/// `tditems/` or `tdlevels/` part on.
fn import_rel(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split(['/', '\\']).collect();
    let at = parts
        .iter()
        .position(|p| FOLDERS.iter().any(|(_, d)| d.eq_ignore_ascii_case(p)))?;
    let mut rel = parts[at..].join("/");
    rel.replace_range(..parts[at].len(), &parts[at].to_ascii_lowercase());
    safe_rel(&rel).then_some(rel)
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() => walk(&p, out),
            Ok(t) if t.is_file() => out.push(p),
            _ => (),
        }
    }
}

/// Copies the server files from a folder or a .zip into `root`.
pub fn start_import(root: PathBuf, from: PathBuf, expected: Option<Vec<Asset>>) -> Job {
    let progress = Arc::new(Mutex::new(Progress {
        importing: true,
        ..Default::default()
    }));
    let cancel = Arc::new(AtomicBool::new(false));
    let (p2, c2) = (progress.clone(), cancel.clone());
    std::thread::spawn(move || {
        let r = import(&root, &from, &p2, &c2);
        let mut p = p2.lock().unwrap();
        if let Err(e) = r {
            p.note = e;
        } else if c2.load(Ordering::Relaxed) {
            p.note = "Stopped.".into();
        } else if p.total == 0 {
            p.note = "No tditems or tdlevels files were found there.".into();
        }
        if let Some(list) = expected {
            p.missing = Some(list.iter().filter(|a| !root.join(&a.rel).is_file()).count());
        }
        p.current.clear();
        p.failed.sort();
        p.finished = true;
    });
    Job { progress, cancel }
}

fn import(
    root: &Path,
    from: &Path,
    progress: &Mutex<Progress>,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let mark = |rel: &str, r: Result<Option<u64>, String>| {
        let mut p = progress.lock().unwrap();
        p.done += 1;
        match r {
            Ok(Some(n)) => {
                p.fetched += 1;
                p.bytes += n;
            }
            Ok(None) => p.skipped += 1,
            Err(e) => p.failed.push((rel.to_string(), e)),
        }
    };
    // Already in place and whole, with the same size: nothing to do.
    let same = |dest: &Path, rel: &str, len: u64| {
        fs::metadata(dest).is_ok_and(|m| m.is_file() && m.len() == len) && verify(dest, rel).is_ok()
    };
    if from.is_dir() {
        let mut files = Vec::new();
        walk(from, &mut files);
        let files: Vec<(PathBuf, String)> = files
            .into_iter()
            .filter_map(|f| {
                let inner = f.strip_prefix(from).ok()?.to_string_lossy().into_owned();
                // The folder itself may be tditems or tdlevels.
                let name = from.file_name()?.to_string_lossy().into_owned();
                let rel = import_rel(&inner).or_else(|| import_rel(&format!("{name}/{inner}")))?;
                Some((f, rel))
            })
            .collect();
        progress.lock().unwrap().total = files.len();
        let canon_root = fs::canonicalize(root).ok();
        for (src, rel) in files {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            progress.lock().unwrap().current = rel.clone();
            let dest = root.join(&rel);
            // Importing the folder onto itself.
            if canon_root.is_some() && fs::canonicalize(&src).ok() == fs::canonicalize(&dest).ok() {
                mark(&rel, Ok(None));
                continue;
            }
            let len = fs::metadata(&src).map(|m| m.len()).unwrap_or(0);
            let r = if same(&dest, &rel, len) {
                Ok(None)
            } else {
                (|| {
                    verify(&src, &rel)?;
                    fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
                    let tmp = tmp_for(&dest);
                    fs::copy(&src, &tmp).map_err(|e| format!("could not copy it: {e}"))?;
                    install(&tmp, &dest)?;
                    Ok(Some(len))
                })()
            };
            mark(&rel, r);
        }
        Ok(())
    } else if from.is_file() {
        let file = fs::File::open(from).map_err(|e| format!("Could not open it: {e}"))?;
        let mut zip = zip::ZipArchive::new(file)
            .map_err(|_| "That file is not a zip. Pick a folder or a .zip.".to_string())?;
        let entries: Vec<(usize, String)> = (0..zip.len())
            .filter_map(|i| {
                let e = zip.by_index(i).ok()?;
                if e.is_dir() {
                    return None;
                }
                Some((i, import_rel(e.name())?))
            })
            .collect();
        progress.lock().unwrap().total = entries.len();
        for (i, rel) in entries {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            progress.lock().unwrap().current = rel.clone();
            let dest = root.join(&rel);
            let r = (|| {
                let mut e = zip.by_index(i).map_err(|e| e.to_string())?;
                if same(&dest, &rel, e.size()) {
                    return Ok(None);
                }
                fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
                let tmp = tmp_for(&dest);
                let mut out = fs::File::create(&tmp).map_err(|e| e.to_string())?;
                let n = std::io::copy(&mut e, &mut out);
                drop(out);
                let r = n
                    .map_err(|e| format!("damaged in the zip: {e}"))
                    .and_then(|n| verify(&tmp, &rel).map(|()| n));
                match r {
                    Ok(n) => install(&tmp, &dest).map(|()| Some(n)),
                    Err(e) => {
                        let _ = fs::remove_file(&tmp);
                        Err(e)
                    }
                }
            })();
            mark(&rel, r);
        }
        Ok(())
    } else {
        Err("Nothing is at that path.".into())
    }
}

// ---------- the mirror server ----------

/// This computer's address on the home network (the interface the default
/// route uses). No packet is sent.
pub fn lan_ip() -> Option<IpAddr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("8.8.8.8:80").ok()?;
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_unspecified() && !ip.is_loopback()).then_some(ip)
}

/// Addresses from the home network: private ranges, link-local, loopback.
fn is_local_peer(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() || v.is_loopback() || v.is_link_local(),
        IpAddr::V6(v) => {
            if let Some(v4) = v.to_ipv4_mapped() {
                return is_local_peer(IpAddr::V4(v4));
            }
            v.is_loopback()
                || (v.segments()[0] & 0xfe00) == 0xfc00
                || (v.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

pub struct Mirror {
    stop: Arc<AtomicBool>,
    pub addrs: Vec<SocketAddr>,
    pub internet: bool,
    pub served: Arc<AtomicU64>,
}

impl Drop for Mirror {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Serves `root` read-only over HTTP. Home network mode listens on this
/// computer's LAN address and 127.0.0.1 and refuses peers outside private
/// ranges; Internet mode listens on every interface. Router and firewall
/// settings are never touched.
pub fn start_mirror(root: PathBuf, internet: bool, port: u16) -> Result<Mirror, String> {
    // Tests stay on this PC, or the firewall asks about every new build.
    let local_only = cfg!(test) || touchHLE::p2p::net::local_only();
    let binds: Vec<SocketAddr> = if internet && !local_only {
        vec![SocketAddr::from(([0, 0, 0, 0], port))]
    } else {
        let mut v = vec![SocketAddr::from(([127, 0, 0, 1], port))];
        if let Some(ip) = lan_ip().filter(|_| !local_only) {
            v.insert(0, SocketAddr::new(ip, port));
        }
        v
    };
    let stop = Arc::new(AtomicBool::new(false));
    let served = Arc::new(AtomicU64::new(0));
    let active = Arc::new(AtomicUsize::new(0));
    let mut addrs = Vec::new();
    let mut err = String::new();
    for b in binds {
        let l = match TcpListener::bind(b) {
            Ok(l) => l,
            Err(e) => {
                err = format!("Port {port} is not free ({e}).");
                continue;
            }
        };
        let _ = l.set_nonblocking(true);
        addrs.push(l.local_addr().unwrap_or(b));
        let (root, stop, served, active) =
            (root.clone(), stop.clone(), served.clone(), active.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                match l.accept() {
                    Ok((s, peer)) => {
                        if !internet && !is_local_peer(peer.ip()) {
                            continue;
                        }
                        if active.load(Ordering::Relaxed) >= 32 {
                            let mut s = s;
                            let _ = respond(&mut s, 503, "text/plain", b"busy", false);
                            continue;
                        }
                        active.fetch_add(1, Ordering::Relaxed);
                        let (root, served, active) = (root.clone(), served.clone(), active.clone());
                        std::thread::spawn(move || {
                            let _ = s.set_nonblocking(false);
                            let end = s.try_clone();
                            let _ = handle(s, &root, &served);
                            if let Ok(end) = end {
                                hang_up(end);
                            }
                            active.fetch_sub(1, Ordering::Relaxed);
                        });
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(80)),
                }
            }
        });
    }
    if addrs.is_empty() {
        stop.store(true, Ordering::Relaxed);
        return Err(err);
    }
    Ok(Mirror {
        stop,
        addrs,
        internet,
        served,
    })
}

fn respond(
    s: &mut TcpStream,
    code: u16,
    ctype: &str,
    body: &[u8],
    head: bool,
) -> std::io::Result<()> {
    let reason = match code {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        503 => "Service Unavailable",
        _ => "Error",
    };
    write!(
        s,
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n{}\r\n",
        body.len(),
        if code == 405 { "Allow: GET, HEAD\r\n" } else { "" }
    )?;
    if !head {
        s.write_all(body)?;
    }
    s.flush()
}

/// The file a request path names inside `root`, if it is a served file.
fn resolve(root: &Path, path: &str) -> Option<PathBuf> {
    let rel = path.strip_prefix('/')?;
    if !safe_rel(rel) {
        return None;
    }
    let file = root.join(rel);
    // Refuse anything that leaves the folder through a link.
    let canon = fs::canonicalize(&file).ok()?;
    let canon_root = fs::canonicalize(root).ok()?;
    (canon.starts_with(&canon_root) && canon.is_file()).then_some(file)
}

/// Lines of `<path> <size>` for every served file (what a mirror offers).
fn index(root: &Path) -> String {
    let mut files = Vec::new();
    walk(root, &mut files);
    let mut lines: Vec<String> = files
        .iter()
        .filter_map(|f| {
            let rel = f
                .strip_prefix(root)
                .ok()?
                .to_string_lossy()
                .replace('\\', "/");
            let len = fs::metadata(f).ok()?.len();
            safe_rel(&rel).then(|| format!("{rel} {len}"))
        })
        .collect();
    lines.sort();
    lines.join("\n") + "\n"
}

/// Ends a connection after the reply: says so, then waits a moment for the
/// other side to finish. Closing at once can reset the connection and lose
/// the end of the reply.
fn hang_up(mut s: TcpStream) {
    if s.shutdown(std::net::Shutdown::Write).is_err() {
        return;
    }
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let mut rest = [0u8; 1024];
    for _ in 0..32 {
        if !matches!(s.read(&mut rest), Ok(n) if n > 0) {
            break;
        }
    }
}

fn handle(mut s: TcpStream, root: &Path, served: &AtomicU64) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    s.set_write_timeout(Some(Duration::from_secs(60)))?;
    let mut r = BufReader::new(s.try_clone()?);
    let mut line = String::new();
    r.by_ref().take(2048).read_line(&mut line)?;
    // Drain the headers (bounded).
    let mut total = 0;
    loop {
        let mut h = String::new();
        let n = r.by_ref().take(8192).read_line(&mut h)?;
        total += n;
        if n == 0 || h == "\r\n" || h == "\n" || total > 32 * 1024 {
            break;
        }
    }
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let head = method == "HEAD";
    if method != "GET" && !head {
        return respond(&mut s, 405, "text/plain", b"read only\n", false);
    }
    let path = target.split(['?', '#']).next().unwrap_or("");
    if path == "/" || path == "/index.txt" {
        let body = if path == "/" {
            "touchHLE asset mirror. File list: /index.txt\n".to_string()
        } else {
            index(root)
        };
        return respond(
            &mut s,
            200,
            "text/plain; charset=utf-8",
            body.as_bytes(),
            head,
        );
    }
    let Some(file) = resolve(root, path) else {
        return respond(&mut s, 404, "text/plain", b"not found\n", head);
    };
    let mut f = fs::File::open(&file)?;
    let len = f.metadata()?.len();
    let ctype = if path.ends_with(".png") {
        "image/png"
    } else if path.ends_with(".zip") {
        "application/zip"
    } else {
        "application/octet-stream"
    };
    write!(
        s,
        "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
    )?;
    if !head {
        std::io::copy(&mut f, &mut s)?;
        served.fetch_add(1, Ordering::Relaxed);
    }
    s.flush()
}

// ---------- page settings ----------

/// Settings of this page, in `launcher_assets.txt` next to the launcher.
struct Config {
    mirrors: Vec<String>,
    internet: bool,
    port: u16,
}

impl Config {
    fn path(base: &Path) -> PathBuf {
        base.join("launcher_assets.txt")
    }
    fn load(base: &Path) -> Config {
        let mut c = Config {
            mirrors: Vec::new(),
            internet: false,
            port: DEFAULT_PORT,
        };
        for line in fs::read_to_string(Self::path(base))
            .unwrap_or_default()
            .lines()
        {
            match line.split_once('=') {
                Some(("mirror", v)) => {
                    if let Some(u) = clean_mirror(v) {
                        if !c.mirrors.contains(&u) {
                            c.mirrors.push(u);
                        }
                    }
                }
                Some(("host_mode", v)) => c.internet = v.trim() == "internet",
                Some(("host_port", v)) => {
                    c.port = v
                        .trim()
                        .parse()
                        .ok()
                        .filter(|p| *p >= 1024)
                        .unwrap_or(DEFAULT_PORT)
                }
                _ => (),
            }
        }
        c
    }
    fn save(&self, base: &Path) {
        let mut text = String::from("# Server files page of the touchHLE launcher\n");
        for m in &self.mirrors {
            text += &format!("mirror={m}\n");
        }
        text += &format!(
            "host_mode={}\nhost_port={}\n",
            if self.internet { "internet" } else { "lan" },
            self.port
        );
        let _ = fs::write(Self::path(base), text);
    }
}

/// A mirror base URL as typed: http(s), no spaces or quotes, no trailing /.
fn clean_mirror(s: &str) -> Option<String> {
    let s = s.trim().trim_end_matches('/');
    let rest = s
        .strip_prefix("http://")
        .or_else(|| s.strip_prefix("https://"))?;
    let ok = !rest.is_empty()
        && !rest.starts_with('/')
        && s.chars()
            .all(|c| c.is_ascii_graphic() && !matches!(c, '"' | '\'' | '\\' | '<' | '>' | '`'));
    ok.then(|| s.to_string())
}

fn mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_048_576.0)
}

// ---------- the page ----------

/// Height of the progress card.
pub const JOB_H: i32 = 112;
const ID_PATH: u32 = 7101;
const ID_MIRROR: u32 = 7102;
const ID_PORT: u32 = 7103;
const ID_MODE: u32 = 7104;
const ID_SCROLL: u32 = 7105;

#[derive(Default)]
pub struct Page {
    config: Option<Config>,
    job: Option<Job>,
    mirror: Option<Mirror>,
    /// Files present in the folder and their size (refreshed after jobs).
    present: Option<(usize, u64)>,
    /// Relative paths of the files present, counted with `present`.
    installed: HashSet<String>,
    /// Files in the 2017 art folder (None: no folder), counted with
    /// `present`.
    art_files: Option<usize>,
    /// The game the asset list was read from, and the list.
    list: Option<(PathBuf, Option<Vec<Asset>>)>,
    /// HEAD checks of the Sources rows by URL: None while running.
    probes: Arc<Mutex<std::collections::HashMap<String, Option<bool>>>>,
    /// Height of the page's content last frame (for scrolling).
    content_h: i32,
    inited: bool,
    /// Whole-file check of the listed files that are here: the folder count
    /// and size it ran for, and the damaged files it found (None: running).
    whole: Option<((usize, u64), Arc<Mutex<Option<usize>>>)>,
}

/// How complete the server files are, against the game's own list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Have {
    /// No game in the library to read the list from.
    NoList,
    /// A download or import is running, or the files are being checked.
    Busy,
    /// Files the game lists, how many are missing, and how many damaged.
    Counted {
        listed: usize,
        missing: usize,
        damaged: usize,
    },
}

impl Have {
    pub fn all(self) -> bool {
        matches!(self, Have::Counted { listed, missing: 0, damaged: 0 } if listed > 0)
    }

    /// A short line saying it, and its colour.
    pub fn line(self) -> (String, u32) {
        match self {
            Have::NoList => ("Add the game first: its data lists the files.".into(), muted()),
            Have::Busy => ("Checking the server files...".into(), muted()),
            Have::Counted { listed, .. } if self.all() => {
                (format!("You have all the server files ({listed})"), GOOD)
            }
            Have::Counted { listed, missing, .. } if missing == listed => {
                ("No server files yet".into(), BAD)
            }
            Have::Counted { listed, missing, damaged } => {
                let t = if missing == 0 {
                    format!("{damaged} of {listed} server files are damaged")
                } else if damaged > 0 {
                    format!("{missing} of {listed} server files are missing, {damaged} damaged")
                } else {
                    format!("{missing} of {listed} server files are missing")
                };
                (t, BAD)
            }
        }
    }
}

/// The round mark before a [Have] line: a check when everything is here, a
/// "!" when files are missing, a ring otherwise.
pub fn have_mark(ui: &mut Ui, cx: f32, cy: f32, r: f32, have: Have) {
    let c = &mut ui.canvas;
    match have {
        _ if have.all() => {
            c.circle(cx, cy, r, GOOD);
            let k = on_color(GOOD);
            let s = r / 8.0;
            let t = 1.8 * s.max(1.0);
            c.line(cx - 3.5 * s, cy, cx - 1.0 * s, cy + 3.0 * s, t, k);
            c.line(cx - 1.0 * s, cy + 3.0 * s, cx + 4.0 * s, cy - 3.0 * s, t, k);
        }
        Have::Counted { .. } => {
            c.circle(cx, cy, r, BAD);
            let size = (r * 1.3).max(11.0);
            c.text_centered(
                cx as i32,
                (cy - size / 2.0 - 1.0) as i32,
                size,
                on_color(BAD),
                "!",
                true,
            );
        }
        _ => c.ring(cx, cy, r - 1.0, 1.6, muted()),
    }
}

impl Page {
    fn config(&mut self, base: &Path) -> &mut Config {
        self.config.get_or_insert_with(|| Config::load(base))
    }

    /// True while a download or import runs.
    pub fn busy(&self) -> bool {
        self.job.as_ref().is_some_and(|j| !j.finished())
    }

    /// Files in the server files folder and their total size. Counted again
    /// while a job runs or shows its result.
    pub fn present(&mut self, base: &Path) -> (usize, u64) {
        if self.present.is_none() || self.job.is_some() {
            let root = base.join(DIR);
            let mut files = Vec::new();
            walk(&root, &mut files);
            let files: Vec<_> = files
                .iter()
                .filter(|f| {
                    f.strip_prefix(&root)
                        .is_ok_and(|r| safe_rel(&r.to_string_lossy().replace('\\', "/")))
                })
                .collect();
            self.installed = files
                .iter()
                .filter_map(|f| f.strip_prefix(&root).ok())
                .map(|r| r.to_string_lossy().replace('\\', "/"))
                .collect();
            let art = base.join(ART_DIR);
            self.art_files = art.is_dir().then(|| {
                let mut v = Vec::new();
                walk(&art, &mut v);
                v.len()
            });
            let bytes = files
                .iter()
                .filter_map(|f| fs::metadata(f).ok())
                .map(|m| m.len())
                .sum();
            self.present = Some((files.len(), bytes));
        }
        self.present.unwrap_or_default()
    }

    /// How complete the folder is. Listed files that are here are checked
    /// whole (zips entry by entry) in the background, once per change.
    pub fn have(&mut self, base: &Path, game: Option<&Path>) -> Have {
        let key = self.present(base);
        if self.list(game).is_none() {
            return Have::NoList;
        }
        if self.busy() {
            return Have::Busy;
        }
        let list = self.list.as_ref().and_then(|(_, l)| l.as_ref()).unwrap();
        let here: Vec<String> = list
            .iter()
            .filter(|a| self.installed.contains(&a.rel))
            .map(|a| a.rel.clone())
            .collect();
        let (listed, missing) = (list.len(), list.len() - here.len());
        if self.whole.as_ref().is_none_or(|(k, _)| *k != key) {
            let root = base.join(DIR);
            let slot = Arc::new(Mutex::new(None));
            let s2 = slot.clone();
            std::thread::spawn(move || {
                let bad = here.iter().filter(|r| verify(&root.join(r), r).is_err()).count();
                *s2.lock().unwrap() = Some(bad);
            });
            self.whole = Some((key, slot));
        }
        match *self.whole.as_ref().unwrap().1.lock().unwrap() {
            None => Have::Busy,
            Some(damaged) => Have::Counted {
                listed,
                missing,
                damaged,
            },
        }
    }

    /// How far the running job is (0 to 1).
    pub fn job_fraction(&self) -> Option<f32> {
        let p = self.job.as_ref()?.progress.lock().unwrap();
        (!p.finished && p.total > 0).then(|| p.done as f32 / p.total as f32)
    }

    /// Starts downloading the files `game` lists. Returns a status line.
    pub fn download(&mut self, base: &Path, game: Option<&Path>) -> (bool, String) {
        if self.busy() {
            return (false, "A download or import is already running.".into());
        }
        let Some(g) = game else {
            return (
                false,
                "Add Spice Bandits to the library first: its data lists the files.".into(),
            );
        };
        match asset_list(g) {
            Ok(list) => {
                let n = list.len();
                let mirrors = self.config(base).mirrors.clone();
                self.job = Some(start_download(base.join(DIR), list, mirrors));
                (true, format!("Downloading {n} files..."))
            }
            Err(e) => (false, e),
        }
    }

    /// Starts importing a folder or .zip. Returns a status line.
    pub fn import(&mut self, base: &Path, from: &str, game: Option<&Path>) -> (bool, String) {
        if self.busy() {
            return (false, "A download or import is already running.".into());
        }
        let from = PathBuf::from(from.trim().trim_matches('"'));
        let expected = game.and_then(|g| asset_list(g).ok());
        self.job = Some(start_import(base.join(DIR), from, expected));
        (true, "Importing server files...".into())
    }

    /// The progress card of the running (or last) job, `JOB_H` high.
    pub fn draw_job(&mut self, ui: &mut Ui, x0: i32, iy: i32, colw: i32) {
        let ih = JOB_H;
        ui.canvas.glass_card(x0, iy, colw, ih, CARD_R);
        let mut drop_job = false;
        if let Some(job) = &self.job {
            let p = job.progress.lock().unwrap();
            let frac = if p.total == 0 {
                0.0
            } else {
                p.done as f32 / p.total as f32
            };
            let line1 = if p.finished {
                if p.total == 0 && !p.note.is_empty() {
                    p.note.clone()
                } else {
                    format!(
                        "{} of {} files ok{}",
                        p.done - p.failed.len(),
                        p.total,
                        if p.note.is_empty() {
                            String::new()
                        } else {
                            format!(" \u{00b7} {}", p.note)
                        }
                    )
                }
            } else {
                format!("{} of {} files", p.done, p.total)
            };
            ui.canvas
                .text(x0 + 18, iy + 14, 13.0, text_col(), &line1, true);
            // Bar.
            let (bx, by, bw) = (x0 + 18, iy + 38, colw - 36);
            ui.canvas.round_rect_a(bx, by, bw, 8, 4, field(), 0.95);
            let fw = (bw as f32 * frac).round() as i32;
            if fw > 0 {
                let col = if p.finished && !p.failed.is_empty() {
                    BAD
                } else {
                    accent()
                };
                ui.canvas.round_rect(bx, by, fw.max(8), 8, 4, col);
            }
            let verb = if p.importing { "copied" } else { "downloaded" };
            let line2 = format!(
                "{} {verb} ({}), {} already there, {} failed",
                p.fetched,
                mb(p.bytes),
                p.skipped,
                p.failed.len()
            );
            ui.canvas
                .text(x0 + 18, iy + 56, 12.0, muted(), &line2, false);
            let line3 = if !p.finished {
                p.current.clone()
            } else if let Some((rel, e)) = p.failed.first() {
                format!("{rel}: {e}")
            } else if let Some(m) = p.missing {
                if m == 0 {
                    "Every file the game lists is here.".into()
                } else {
                    format!("{m} files the game lists are still missing.")
                }
            } else {
                "Every file the game lists is here.".into()
            };
            ui.canvas.push_clip(x0 + 14, iy, colw - 28 - 90, ih);
            ui.canvas.text(
                x0 + 18,
                iy + 76,
                12.0,
                if p.finished && !p.failed.is_empty() {
                    BAD
                } else {
                    section_col()
                },
                &line3,
                false,
            );
            ui.canvas.pop_clip();
            let finished = p.finished;
            drop(p);
            let (bx, by) = (x0 + colw - 18 - 80, iy + ih - 40);
            if !finished {
                if ui.pill(bx, by, 80, 28, "Stop", control()) {
                    job.cancel();
                }
            } else if ui.pill(bx, by, 80, 28, "Clear", control()) {
                drop_job = true;
            }
        } else {
            ui.canvas
                .text(x0 + 18, iy + 14, 13.0, text_col(), "Nothing running", true);
            for (i, l) in [
                "Files that are already here and whole are kept.",
                "Zips are checked entry by entry, pictures by",
                "their header. Failed files are retried.",
            ]
            .iter()
            .enumerate()
            {
                ui.canvas
                    .text(x0 + 18, iy + 40 + i as i32 * 18, 12.0, muted(), l, false);
            }
        }
        if drop_job {
            self.job = None;
        }
    }

    /// Draws the page. `game` is the Spice Bandits .ipa or .app from the
    /// library, if there is one. Returns a status line for the launcher.
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        (x0, y0, w, h): (i32, i32, i32, i32),
        base: &Path,
        game: Option<&Path>,
    ) -> Option<(bool, String)> {
        let off = ui.scroll_area(ID_SCROLL, x0, y0, w, h, self.content_h);
        let top = y0 - off;
        let (mut status, bottom) = self.draw_top(ui, (x0, top, w), base, game);
        let end = self.draw_sources(ui, (x0, bottom + 26, w), base, game, &mut status);
        ui.end_scroll_area();
        self.content_h = end - top + 8;
        status
    }

    /// The download, import and hosting cards. Returns the status line and
    /// the lowest y drawn.
    fn draw_top(
        &mut self,
        ui: &mut Ui,
        (x0, y0, w): (i32, i32, i32),
        base: &Path,
        game: Option<&Path>,
    ) -> (Option<(bool, String)>, i32) {
        let root = base.join(DIR);
        let mut status = None;
        let colw = (w - 12) / 2;
        if !self.inited {
            self.inited = true;
            let port = self.config(base).port;
            ui.set_search_text(ID_PORT, &port.to_string());
        }
        let (count, bytes) = self.present(base);

        // ---- left: the files ----
        ui.section(x0, y0, "Game server files");
        let r = ui.card(x0, y0 + 18, colw, 3);
        // What is here: a check when every listed file is, else a warning.
        let state = self.have(base, game);
        let size = if count == 0 { String::new() } else { mb(bytes) };
        let tw = ui.canvas.text_width(13.0, &size, false);
        ui.canvas.text(
            x0 + colw - 18 - tw,
            r + (ROW - 13) / 2,
            13.0,
            muted(),
            &size,
            false,
        );
        have_mark(ui, (x0 + 28) as f32, (r + ROW / 2) as f32, 9.0, state);
        let (line, col) = state.line();
        ui.canvas.push_clip(x0 + 14, r, colw - 28 - tw - 10, ROW);
        ui.canvas
            .row_text(x0 + 46, r, ROW, col, &line, state != Have::Busy);
        ui.canvas.pop_clip();
        let busy = self.busy();
        let label = match self.job_fraction() {
            Some(f) => format!("Downloading... {}%", (f * 100.0) as u32),
            None if count == 0 => "Download game assets (about 120 MB)".to_string(),
            None => "Download game assets".to_string(),
        };
        ui.row(x0, r + ROW, colw, &label, true);
        let (bw, bh) = (104, 30);
        let bcol = if busy || state.all() { control() } else { accent() };
        if ui.pill(
            x0 + colw - 14 - bw,
            r + ROW + (ROW - bh) / 2,
            bw,
            bh,
            if state.all() { "Check" } else { "Download" },
            bcol,
        ) && !busy
        {
            status = Some(self.download(base, game));
        }
        if ui.action_row(x0, r + 2 * ROW, colw, "Open server files folder", true) {
            let _ = fs::create_dir_all(&root);
            crate::save::open(&root);
        }

        // Progress or the last result.
        let py = y0 + 18 + 3 * ROW + 4 + 26;
        let iy = py + 18;
        let ih = JOB_H;
        let importing = self
            .job
            .as_ref()
            .is_some_and(|j| j.progress.lock().unwrap().importing);
        ui.section(x0, py, if importing { "Import" } else { "Download" });
        self.draw_job(ui, x0, iy, colw);

        // Local fallback.
        let ly = iy + ih + 26;
        ui.section(x0, ly, "Use local folder or zip");
        let hint = crate::picker::path_hint();
        let hint_h = ui.canvas.wrap_lines(12.0, hint, colw - 36).len() as i32 * 16;
        let card_h = 108 + hint_h + 6;
        ui.canvas.glass_card(x0, ly + 18, colw, card_h, CARD_R);
        let (path, entered) = ui.path_field(
            ID_PATH,
            x0 + 14,
            ly + 32,
            colw - 28,
            "Path to a folder or .zip",
        );
        // Browse for a zip or a folder; the pick is imported straight away.
        let zip = ui.browse(
            ID_PATH,
            x0 + 14,
            ly + 74,
            84,
            32,
            "Zip...",
            crate::picker::Kind::Zip,
        );
        let dir = ui.browse(
            ID_PATH,
            x0 + 102,
            ly + 74,
            84,
            32,
            "Folder...",
            crate::picker::Kind::Folder,
        );
        let picked = zip.is_some() || dir.is_some();
        let path = crate::picker::clean_path(&zip.or(dir).unwrap_or(path));
        let can = !busy && !path.is_empty();
        let go = ui.pill(
            x0 + colw - 14 - 90,
            ly + 74,
            90,
            32,
            "Import",
            if can { accent() } else { control() },
        );
        ui.canvas
            .text_wrapped(x0 + 18, ly + 116, colw - 36, 12.0, section_col(), hint, 16);
        if (go || entered || picked) && can {
            status = Some(self.import(base, &path, game));
        }

        let cfg = self.config.get_or_insert_with(|| Config::load(base));
        // ---- right: sources and sharing ----
        let rx = x0 + colw + 12;
        ui.section(rx, y0, "Download sources");
        let rows = 2 + cfg.mirrors.len() as i32;
        let r = ui.card(rx, y0 + 18, colw, rows);
        let label = |ui: &mut Ui, y: i32, a: &str, b: &str| {
            ui.canvas.text(rx + 18, y + 7, 13.0, text_col(), a, false);
            ui.canvas.push_clip(rx + 14, y, colw - 28 - 30, ROW);
            ui.canvas.text(rx + 18, y + 25, 11.5, muted(), b, false);
            ui.canvas.pop_clip();
        };
        label(
            ui,
            r,
            "1. The game's own servers",
            "items / levels.tower.on-5.com",
        );
        for (i, (name, url)) in BUILTIN_MIRRORS.iter().enumerate() {
            label(
                ui,
                r + (1 + i as i32) * ROW,
                &format!("{}. {name}", i + 2),
                url,
            );
        }
        let mut remove = None;
        for (i, m) in cfg.mirrors.iter().enumerate() {
            let y = r + (2 + i as i32) * ROW;
            label(ui, y, &format!("{}. Your mirror", i + 3), m);
            let (dx, dy) = (rx + colw - 26, y + ROW / 2);
            let t = ui.hover_t(dx - 10, dy - 10, 20, 20);
            let col = mix(section_col(), BAD, t);
            let (fx, fy) = (dx as f32, dy as f32);
            ui.canvas
                .line(fx - 4.0, fy - 4.0, fx + 4.0, fy + 4.0, 1.5, col);
            ui.canvas
                .line(fx - 4.0, fy + 4.0, fx + 4.0, fy - 4.0, 1.5, col);
            if ui.clicked(dx - 10, dy - 10, 20, 20) {
                remove = Some(i);
            }
        }
        if let Some(i) = remove {
            cfg.mirrors.remove(i);
            cfg.save(base);
        }
        let ay = y0 + 18 + rows * ROW + 4 + 10;
        let (url, entered) =
            ui.path_field(ID_MIRROR, rx, ay, colw - 70, "http://192.168.1.20:8517");
        let add = ui.pill(rx + colw - 62, ay, 62, 30, "Add", control());
        if (add || entered) && !url.trim().is_empty() {
            match clean_mirror(&url) {
                Some(u) if cfg.mirrors.len() >= 4 => {
                    let _ = u;
                    status = Some((false, "Up to four mirrors: remove one first.".to_string()));
                }
                Some(u) => {
                    if !cfg.mirrors.contains(&u) {
                        cfg.mirrors.push(u);
                        cfg.save(base);
                    }
                    ui.set_search_text(ID_MIRROR, "");
                }
                None => {
                    status = Some((
                        false,
                        "A mirror address starts with http:// or https://".to_string(),
                    ))
                }
            }
        }

        // Hosting.
        let hy = ay + 30 + 22;
        ui.section(rx, hy, "Host asset mirror");
        let r = ui.card(rx, hy + 18, colw, 3);
        ui.row(rx, r, colw, "Share my files", true);
        let mut restart = false;
        if ui.toggle(rx, r, colw, self.mirror.is_some()) {
            if self.mirror.is_some() {
                self.mirror = None;
                status = Some((true, "Stopped sharing the server files.".to_string()));
            } else {
                restart = true;
            }
        }
        ui.row(rx, r + ROW, colw, "Reach", true);
        let opts = ["Home network", "Internet"];
        let sw = ui.segmented_width(&opts);
        if let Some(v) = ui.segmented(
            ID_MODE,
            rx + colw - 18 - sw,
            r + ROW + (ROW - SEG_H) / 2,
            &opts,
            cfg.internet as usize,
        ) {
            cfg.internet = v == 1;
            cfg.save(base);
            restart = self.mirror.is_some();
        }
        ui.row(rx, r + 2 * ROW, colw, "Port", true);
        let (pt, entered) =
            ui.path_field(ID_PORT, rx + colw - 18 - 80, r + 2 * ROW + 8, 80, "8517");
        if entered {
            match pt.trim().parse::<u16>() {
                Ok(p) if p >= 1024 => {
                    cfg.port = p;
                    cfg.save(base);
                    restart = self.mirror.is_some();
                }
                _ => {
                    status = Some((false, "Pick a port from 1024 to 65535.".to_string()));
                    ui.set_search_text(ID_PORT, &cfg.port.to_string());
                }
            }
        }
        if restart {
            self.mirror = None;
            match start_mirror(root.clone(), cfg.internet, cfg.port) {
                Ok(m) => {
                    status = Some((true, "Sharing the server files.".to_string()));
                    self.mirror = Some(m);
                }
                Err(e) => status = Some((false, e)),
            }
        }
        // What to give friends, and the warning.
        let ty = hy + 18 + 3 * ROW + 4 + 12;
        let mut lines: Vec<(String, u32, bool)> = Vec::new();
        let lan = lan_ip().map_or("this computer's address".to_string(), |ip| ip.to_string());
        if let Some(m) = &self.mirror {
            let port = m.addrs.first().map_or(cfg.port, |a| a.port());
            lines.push((
                format!("Friends at home: http://{lan}:{port}"),
                text_col(),
                true,
            ));
            if m.internet {
                lines.push((
                    format!("Over the internet: http://<your public IP>:{port}"),
                    text_col(),
                    true,
                ));
                lines.push((
                    format!("once port {port} is forwarded on your router."),
                    muted(),
                    false,
                ));
            }
            lines.push((
                format!("{} files sent so far.", m.served.load(Ordering::Relaxed)),
                muted(),
                false,
            ));
        } else {
            lines.push((
                "Off. Friends add your address as a mirror.".into(),
                muted(),
                false,
            ));
        }
        if cfg.internet {
            lines.push((
                "Internet mode shows your IP address to whoever".into(),
                BAD,
                false,
            ));
            lines.push((
                "connects and shares the game developer's files.".into(),
                BAD,
                false,
            ));
            lines.push((
                "The launcher never opens router or firewall ports.".into(),
                muted(),
                false,
            ));
        } else {
            lines.push((
                "Only devices on your home network can connect.".into(),
                muted(),
                false,
            ));
            lines.push((
                "Sharing hands out the game developer's files.".into(),
                muted(),
                false,
            ));
        }
        for (i, (l, c, b)) in lines.iter().enumerate() {
            ui.canvas.text(rx + 2, ty + i as i32 * 18, 12.0, *c, l, *b);
        }
        let bottom = (ly + 18 + card_h).max(ty + lines.len() as i32 * 18);
        (status, bottom)
    }

    /// The asset list of `game`, read once per game.
    fn list(&mut self, game: Option<&Path>) -> Option<&Vec<Asset>> {
        let g = game?;
        if self.list.as_ref().is_none_or(|(p, _)| p != g) {
            self.list = Some((g.to_path_buf(), asset_list(g).ok()));
        }
        self.list.as_ref()?.1.as_ref()
    }

    /// Starts a HEAD check of `url` in the background (once per URL) and
    /// returns its result so far: None while it runs.
    fn probe(&mut self, url: &str) -> Option<bool> {
        let map = self.probes.clone();
        let mut m = map.lock().unwrap();
        if let Some(r) = m.get(url) {
            return *r;
        }
        m.insert(url.to_string(), None);
        let (map, url) = (self.probes.clone(), url.to_string());
        std::thread::spawn(move || {
            let ok = curl()
                .args(["-I", "-f", "-o", "-", "--max-time", "15", &url])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            map.lock().unwrap().insert(url, Some(ok));
        });
        None
    }

    /// The Sources card: where every downloaded file comes from, with
    /// clickable addresses and how many of each source's files are listed
    /// and installed. Returns the lowest y drawn.
    fn draw_sources(
        &mut self,
        ui: &mut Ui,
        (x0, y0, w): (i32, i32, i32),
        base: &Path,
        game: Option<&Path>,
        status: &mut Option<(bool, String)>,
    ) -> i32 {
        let list = self.list(game).cloned().unwrap_or_default();
        let have = |a: &&Asset| self.installed.contains(&a.rel);
        // Files whose own URL is on `host`, and all files in `folder`.
        let by_host = |host: &str| -> Vec<&Asset> {
            list.iter()
                .filter(|a| {
                    a.original
                        .split("://")
                        .nth(1)
                        .is_some_and(|r| r.starts_with(&format!("{host}/")))
                })
                .collect()
        };
        let in_folder = |dir: &str| -> Vec<&Asset> {
            list.iter()
                .filter(|a| a.rel.starts_with(&format!("{dir}/")))
                .collect()
        };
        let counts = |v: &[&Asset]| -> Option<(usize, usize)> {
            (!list.is_empty()).then(|| (v.len(), v.iter().filter(|a| have(a)).count()))
        };
        let all: Vec<&Asset> = list.iter().collect();
        let mut rows: Vec<Source> = Vec::new();
        for (host, dir) in FOLDERS {
            let files = by_host(host);
            rows.push(Source {
                name: format!(
                    "Original {} server",
                    if dir == "tditems" { "item" } else { "level" }
                ),
                holds: if dir == "tditems" {
                    "Costume items and previews: the game's own URLs".into()
                } else {
                    "Level ZIPs: the game's own URLs".into()
                },
                link: Link::Url(format!("http://{host}/")),
                counts: counts(&files),
                probe: files.first().map(|a| a.original.clone()),
                tag: None,
            });
        }
        for (_, b) in BUILTIN_MIRRORS {
            for (_, dir) in FOLDERS {
                let files = in_folder(dir);
                let direct = list
                    .iter()
                    .filter(|a| a.rel.starts_with(dir) && a.original.contains("s3.amazonaws.com"))
                    .count();
                rows.push(Source {
                    name: format!("Amazon S3 {dir}"),
                    holds: if dir == "tditems" {
                        format!("Costume items and previews; {direct} game URLs point here")
                    } else {
                        "Level ZIPs (same names as the level server)".into()
                    },
                    link: Link::Url(format!("{b}/{dir}/")),
                    counts: counts(&files),
                    probe: files.first().map(|a| format!("{b}/{}", a.rel)),
                    tag: None,
                });
            }
        }
        let cfg = self.config.get_or_insert_with(|| Config::load(base));
        for m in &cfg.mirrors {
            rows.push(Source {
                name: "Your mirror".into(),
                holds: "Added by you: tditems/ and tdlevels/".into(),
                link: Link::Url(format!("{m}/")),
                counts: counts(&all),
                probe: all.first().map(|a| format!("{m}/{}", a.rel)),
                tag: None,
            });
        }
        if let Some(mr) = &self.mirror {
            let port = mr.addrs.first().map_or(cfg.port, |a| a.port());
            let lan = lan_ip().map_or("127.0.0.1".to_string(), |ip| ip.to_string());
            rows.push(Source {
                name: "Your local mirror".into(),
                holds: "This PC sharing touchHLE_server_assets".into(),
                link: Link::Url(format!("http://{lan}:{port}/index.txt")),
                counts: counts(&all),
                probe: None,
                tag: Some(("Sharing", GOOD)),
            });
        }
        let art = base.join(ART_DIR);
        rows.push(Source {
            name: "2017 menu art".into(),
            holds: "Art from a later game version; you supply it, no download".into(),
            link: Link::Folder(art.clone()),
            counts: None,
            probe: None,
            tag: Some(("Not on the list", muted())),
        });
        let art_files = self.art_files;

        // Probe results (started once per URL).
        let results: Vec<Option<Option<bool>>> = rows
            .iter()
            .map(|r| r.probe.clone())
            .collect::<Vec<_>>()
            .into_iter()
            .map(|p| p.map(|u| self.probe(&u)))
            .collect();

        ui.section(x0, y0, "Sources");
        let rh = 50;
        let cy = y0 + 18;
        ui.canvas
            .glass_card(x0, cy, w, rows.len() as i32 * rh + 4, CARD_R);
        let right = 200;
        for (i, (src, res)) in rows.iter().zip(&results).enumerate() {
            let y = cy + 2 + i as i32 * rh;
            if i > 0 {
                ui.canvas
                    .fill_rect_a(x0 + 14, y, w - 28, 1, line_col(), 0.7);
            }
            // Name and what it holds.
            ui.canvas.push_clip(x0 + 14, y, w - 28 - right, rh);
            let nw = ui
                .canvas
                .text(x0 + 18, y + 8, 13.0, text_col(), &src.name, true);
            ui.canvas
                .text(x0 + 18 + nw + 10, y + 9, 12.0, muted(), &src.holds, false);
            // The address: click to open it.
            let shown = match &src.link {
                Link::Url(u) => u.clone(),
                Link::Folder(_) => format!("{ART_DIR}/ (open folder)"),
            };
            let uw = ui.canvas.text_width(12.0, &shown, false);
            let (ux, uy) = (x0 + 18, y + 27);
            let hov = ui.hover(ux, uy - 2, uw, 17);
            let col = if hov {
                mix(accent(), 0xffffff, 0.3)
            } else {
                accent()
            };
            ui.canvas.text(ux, uy, 12.0, col, &shown, false);
            if hov {
                ui.canvas.fill_rect(ux, uy + 15, uw, 1, col);
            }
            ui.canvas.pop_clip();
            if ui.clicked(ux, uy - 2, uw, 17) {
                match &src.link {
                    Link::Url(u) => {
                        open_url(u);
                        *status = Some((true, format!("Opened {u}")));
                    }
                    Link::Folder(p) => {
                        crate::save::open(p);
                        *status = Some((true, "Opened the 2017 art folder.".into()));
                    }
                }
            }
            // Counts and status on the right.
            let line = match (&src.link, src.counts) {
                (Link::Folder(_), _) => match art_files {
                    Some(n) => format!("{n} files in the folder"),
                    None => "No folder yet".into(),
                },
                (_, Some((n, k))) => format!("{n} listed, {k} installed"),
                (_, None) => "Add the game to count files".into(),
            };
            let lw = ui.canvas.text_width(12.0, &line, false);
            ui.canvas
                .text(x0 + w - 18 - lw, y + 8, 12.0, text_col(), &line, false);
            let tag = match (src.tag, res) {
                (Some(t), _) => Some(t),
                (None, Some(None)) => Some(("Checking", muted())),
                (None, Some(Some(true))) => Some(("Online", GOOD)),
                (None, Some(Some(false))) => Some(("No answer", BAD)),
                (None, None) => None,
            };
            if let Some((t, c)) = tag {
                let tw = ui.canvas.text_width(11.0, t, true) + 14;
                ui.small_tag(x0 + w - 18 - tw, y + 26, t, c);
            }
        }
        let ny = cy + rows.len() as i32 * rh + 4 + 12;
        let notes = [
            "The game files and art are not part of this launcher or its source code.",
            "The game's data names the original servers; the launcher tries them, then S3, then mirrors.",
        ];
        for (i, n) in notes.iter().enumerate() {
            ui.canvas
                .text(x0 + 2, ny + i as i32 * 18, 12.0, muted(), n, false);
        }
        ny + notes.len() as i32 * 18
    }
}

/// Where a Sources row's address leads.
enum Link {
    Url(String),
    Folder(PathBuf),
}

/// One row of the Sources card.
struct Source {
    name: String,
    holds: String,
    link: Link,
    /// Files from this source on the asset list, and how many are installed
    /// (None without the game's list).
    counts: Option<(usize, usize)>,
    /// A file URL checked with a HEAD request for the Online tag.
    probe: Option<String>,
    /// A fixed tag instead of the check.
    tag: Option<(&'static str, u32)>,
}

/// Opens an http(s) address in the default browser.
/// Test hook: TOUCHHLE_LAUNCHER_OPEN_LOG=<file> writes the address there
/// instead.
pub fn open_url(url: &str) {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return;
    }
    if let Some(f) = std::env::var_os("TOUCHHLE_LAUNCHER_OPEN_LOG") {
        let _ = fs::write(f, url);
        return;
    }
    #[cfg(windows)]
    let _ = Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn();
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = Command::new("xdg-open").arg(url).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_map_to_folders() {
        assert_eq!(
            rel_for_url("http://items.tower.on-5.com/previews/hero_body_0.png").as_deref(),
            Some("tditems/previews/hero_body_0.png")
        );
        assert_eq!(
            rel_for_url("http://levels.tower.on-5.com/13.zip?x=1").as_deref(),
            Some("tdlevels/13.zip")
        );
        assert_eq!(
            rel_for_url("https://s3.amazonaws.com/tdlevels/13.zip").as_deref(),
            Some("tdlevels/13.zip")
        );
        assert_eq!(rel_for_url("http://s3.amazonaws.com/other/13.zip"), None);
        assert_eq!(rel_for_url("http://items.tower.on-5.com/../x.png"), None);
        assert_eq!(rel_for_url("http://example.com/tditems/x.png"), None);
        assert!(!safe_rel("tdlevels/1.zip.part"));
    }

    #[test]
    fn list_from_game_data() {
        let data = r#"{"a":"http:\/\/items.tower.on-5.com\/hero_hat_1.png","b":["http:\/\/levels.tower.on-5.com\/7.zip","http:\/\/levels.tower.on-5.com\/7.zip"],"c":"http:\/\/bit.ly\/x"}"#;
        let list = assets_in(data);
        let rels: Vec<&str> = list.iter().map(|a| a.rel.as_str()).collect();
        assert_eq!(rels, ["tditems/hero_hat_1.png", "tdlevels/7.zip"]);
        assert_eq!(list[1].original, "http://levels.tower.on-5.com/7.zip");
    }

    #[test]
    fn import_paths() {
        assert_eq!(
            import_rel("backup/TDItems/a.png").as_deref(),
            Some("tditems/a.png")
        );
        assert_eq!(
            import_rel(r"x\tdlevels\1.zip").as_deref(),
            Some("tdlevels/1.zip")
        );
        assert_eq!(import_rel("tdlevels/../1.zip"), None);
        assert_eq!(import_rel("other/1.zip"), None);
    }

    #[test]
    fn mirror_addresses() {
        assert_eq!(
            clean_mirror(" http://192.168.1.5:8517/ ").as_deref(),
            Some("http://192.168.1.5:8517")
        );
        assert_eq!(clean_mirror("ftp://x"), None);
        assert_eq!(clean_mirror("http://"), None);
        assert_eq!(clean_mirror("http://a b"), None);
    }

    #[test]
    fn server_serves_only_the_folder() {
        let dir = std::env::temp_dir().join(format!("thle-mirror-test-{}", std::process::id()));
        let root = dir.join("root");
        fs::create_dir_all(root.join("tditems")).unwrap();
        fs::write(root.join("tditems/a.png"), b"\x89PNG\r\n\x1a\nxx").unwrap();
        fs::write(dir.join("secret.txt"), b"no").unwrap();
        let m = start_mirror(root.clone(), false, 0).unwrap();
        let addr = *m.addrs.iter().find(|a| a.ip().is_loopback()).unwrap();
        let get = |req: &str| {
            let mut s = TcpStream::connect(addr).unwrap();
            s.write_all(req.as_bytes()).unwrap();
            let mut out = String::new();
            let mut buf = Vec::new();
            s.read_to_end(&mut buf).unwrap();
            out.push_str(&String::from_utf8_lossy(&buf));
            out
        };
        let ok = get("GET /tditems/a.png HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(ok.starts_with("HTTP/1.1 200"), "{ok}");
        assert!(ok.contains("Content-Length: 10"));
        let head = get("HEAD /tditems/a.png HTTP/1.1\r\n\r\n");
        assert!(head.starts_with("HTTP/1.1 200") && !head.contains("PNG"));
        for bad in [
            "GET /../secret.txt HTTP/1.1\r\n\r\n",
            "GET /tditems/../../secret.txt HTTP/1.1\r\n\r\n",
            "GET /tditems/ HTTP/1.1\r\n\r\n",
            "GET /tditems/%2e%2e/secret.txt HTTP/1.1\r\n\r\n",
        ] {
            assert!(get(bad).starts_with("HTTP/1.1 404"), "{bad}");
        }
        assert!(get("PUT /tditems/a.png HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 405"));
        assert!(get("GET /index.txt HTTP/1.1\r\n\r\n").ends_with("tditems/a.png 10\n"));
        drop(m);
        let _ = fs::remove_dir_all(&dir);
    }
}
