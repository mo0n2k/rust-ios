/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Updates: asks GitHub for a newer release and, when the player says yes,
//! downloads, checks and installs it. The windows are in `updater_page.rs`.
//!
//! Everything happens in a work folder next to the installed files (so moving
//! a file into place is a rename on one disk):
//!
//! ```text
//! launcher-update/lock        held while an update runs
//!                 download    the release file
//!                 new/        unpacked and checked, not installed yet
//!                 old/        the files that were replaced
//!                 state.txt   written before the first file is moved
//!                 notes.md    release notes, shown after the restart
//! ```
//!
//! The launcher itself is replaced last. So whichever launcher starts next can
//! tell what happened: the new version means the update is complete, the old
//! one means it was cut short, and `recover` puts the old files back.

use crate::dirs;
use std::cmp::Ordering;
use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// The version of this launcher.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "mo0n2k/rust-ios";
const SUMS: &str = "SHA256SUMS.txt";
/// The app's name in the macOS download.
const APP: &str = "Spice Launcher.app";
/// Far above any real release: stops a broken archive filling the disk.
const MAX_UNPACKED: u64 = 1 << 30;

// ---------- versions ----------

/// A semantic version, such as 1.0.0 or 1.0.0-beta.2.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    nums: [u64; 3],
    pre: Vec<String>,
}

impl Version {
    pub fn parse(s: &str) -> Option<Version> {
        let (nums, pre) = match s.split_once('-') {
            Some((n, p)) => (n, p.split('.').map(String::from).collect()),
            None => (s, Vec::new()),
        };
        let nums: Vec<u64> = nums
            .split('.')
            .map(|n| n.parse().ok())
            .collect::<Option<_>>()?;
        let v = Version {
            nums: nums.try_into().ok()?,
            pre,
        };
        let ok = v.pre.iter().all(|p| {
            !p.is_empty()
                && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && !(p.len() > 1 && p.starts_with('0') && number(p).is_some())
        });
        // Only the normal spelling: a tag goes into addresses and file names.
        (ok && v.to_string() == s).then_some(v)
    }
    pub fn is_beta(&self) -> bool {
        !self.pre.is_empty()
    }
}

fn number(s: &str) -> Option<u64> {
    if s.bytes().all(|b| b.is_ascii_digit()) {
        s.parse().ok()
    } else {
        None
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let [a, b, c] = self.nums;
        write!(f, "{a}.{b}.{c}")?;
        if self.is_beta() {
            write!(f, "-{}", self.pre.join("."))?;
        }
        Ok(())
    }
}

impl Ord for Version {
    fn cmp(&self, o: &Version) -> Ordering {
        let part = |a: &String, b: &String| match (number(a), number(b)) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => a.cmp(b),
        };
        // 1.0.0 is newer than every 1.0.0-something.
        self.nums
            .cmp(&o.nums)
            .then(o.is_beta().cmp(&self.is_beta()))
            .then_with(|| {
                self.pre
                    .iter()
                    .zip(&o.pre)
                    .map(|(a, b)| part(a, b))
                    .find(|c| c.is_ne())
                    .unwrap_or(self.pre.len().cmp(&o.pre.len()))
            })
    }
}
impl PartialOrd for Version {
    fn partial_cmp(&self, o: &Version) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

// ---------- which release ----------

/// This system's name in the release files (see
/// dev-scripts/package-release.sh). None: there is no download for it.
pub fn target() -> Option<&'static str> {
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        // The Intel build under Rosetta: move to the native one.
        let out = Command::new("/usr/sbin/sysctl")
            .args(["-n", "hw.optional.arm64"])
            .stderr(Stdio::null())
            .output();
        if out.is_ok_and(|o| o.stdout.trim_ascii() == b"1") {
            return Some("macOS-arm64");
        }
    }
    target_for(std::env::consts::OS, std::env::consts::ARCH)
}

fn target_for(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("windows", "x86_64") => Some("Windows-x64"),
        ("macos", "aarch64") => Some("macOS-arm64"),
        ("macos", "x86_64") => Some("macOS-x64"),
        ("linux", "x86_64") => Some("Linux-x64"),
        _ => None,
    }
}

fn folder_name(version: &Version, target: &str) -> String {
    format!("SpiceLauncher-v{version}-{target}")
}

fn file_name(version: &Version, target: &str) -> String {
    let ext = if target.starts_with("Linux") {
        "tar.gz"
    } else {
        "zip"
    };
    format!("{}.{ext}", folder_name(version, target))
}

/// A newer release the player can install.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub version: Version,
    pub notes: String,
    /// Download size in bytes.
    pub size: u64,
    /// None: no download for this system, so it can only be done by hand.
    pub target: Option<&'static str>,
}

impl Offer {
    pub fn page(&self) -> String {
        format!("https://github.com/{REPO}/releases/tag/v{}", self.version)
    }
}

/// The newest release in GitHub's answer that is newer than `installed`.
fn pick(
    json: &str,
    installed: &Version,
    betas: bool,
    target: Option<&'static str>,
) -> Result<Option<Offer>, String> {
    let bad = "GitHub's answer couldn't be read. Try again later.";
    let list: serde_json::Value = serde_json::from_str(json).map_err(|_| bad)?;
    let list = list.as_array().ok_or(bad)?;
    let yes = |r: &serde_json::Value, k: &str| r[k].as_bool() == Some(true);
    Ok(list
        .iter()
        .filter(|r| !yes(r, "draft"))
        .filter_map(|r| {
            let version = Version::parse(r["tag_name"].as_str()?.strip_prefix('v')?)?;
            if version <= *installed || (!betas && (version.is_beta() || yes(r, "prerelease"))) {
                return None;
            }
            let size_of = |name: &str| {
                let files = r["assets"].as_array()?;
                let file = files.iter().find(|a| a["name"].as_str() == Some(name))?;
                file["size"].as_u64()
            };
            let size = match target {
                // Still uploading, or not made for this system: not offered.
                Some(t) => {
                    size_of(SUMS)?;
                    size_of(&file_name(&version, t))?
                }
                None => 0,
            };
            Some(Offer {
                notes: r["body"].as_str().unwrap_or_default().to_string(),
                version,
                size,
                target,
            })
        })
        .max_by(|a, b| a.version.cmp(&b.version)))
}

// ---------- talking to GitHub ----------

/// Where releases come from. Only tests (and builds with the `updater-test`
/// feature, which releases don't use) can make one that isn't GitHub.
#[derive(Clone)]
pub struct Source {
    api: String,
    web: String,
    local_test: bool,
}

const NO_CURL: &str = "The system's curl is missing.";

impl Source {
    pub fn new() -> Source {
        #[cfg(feature = "updater-test")]
        if let Ok(base) = std::env::var("TOUCHHLE_UPDATE_BASE") {
            return Source::local(&base);
        }
        Source {
            api: "https://api.github.com".into(),
            web: "https://github.com".into(),
            local_test: false,
        }
    }
    #[cfg(any(test, feature = "updater-test"))]
    fn local(base: &str) -> Source {
        assert!(base.starts_with("http://127.0.0.1:"));
        Source {
            api: base.into(),
            web: base.into(),
            local_test: true,
        }
    }
    /// The address of a file in this repo's release. Built here, never taken
    /// from GitHub's answer.
    fn file(&self, version: &Version, name: &str) -> String {
        format!("{}/{REPO}/releases/download/v{version}/{name}", self.web)
    }
    /// GitHub sends downloads on to its own file servers, and nowhere else.
    fn allowed(&self, url: &str) -> bool {
        if self.local_test {
            return true;
        }
        let host = url
            .strip_prefix("https://")
            .and_then(|u| u.split(['/', '?', '#']).next())
            .unwrap_or_default();
        matches!(host, "github.com" | "api.github.com") || host.ends_with(".githubusercontent.com")
    }
    /// The system's curl. `-q` ignores the player's own curl settings, which
    /// could switch certificate checks off. Nothing about the player or the
    /// installed version is sent.
    fn curl(&self) -> Command {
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
        let proto = if self.local_test { "=http" } else { "=https" };
        cmd.args(["-q", "-s", "-S", "-L", "--max-redirs", "5"])
            .args(["--proto", proto, "--proto-redir", proto])
            .args(["--connect-timeout", "10", "-A", "SpiceLauncher"])
            .args(["-w", "\n%{http_code} %{url_effective}"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        no_window(&mut cmd);
        cmd
    }
    /// Checks how curl ended. Returns what came before its `-w` line.
    fn answer(&self, code: Option<i32>, out: &[u8]) -> Result<String, String> {
        match code {
            Some(0) => (),
            Some(18) => return Err("The download was cut off.".into()),
            Some(23) => return Err("The download couldn't be saved. Is the disk full?".into()),
            Some(35 | 51 | 58 | 60 | 77 | 83 | 90 | 91) => {
                return Err("Couldn't make a secure connection to GitHub.".into())
            }
            _ => return Err("Couldn't reach GitHub. Check your internet connection.".into()),
        }
        let out = String::from_utf8_lossy(out);
        let (body, last) = out.rsplit_once('\n').unwrap_or_default();
        let (status, url) = last.split_once(' ').unwrap_or_default();
        if !self.allowed(url) {
            return Err("The answer came from somewhere other than GitHub.".into());
        }
        match status {
            "200" => Ok(body.to_string()),
            "403" | "429" => {
                Err("GitHub is limiting checks from your network. Try again in an hour.".into())
            }
            "404" => Err("GitHub doesn't have that file.".into()),
            s => Err(format!("GitHub answered with an error ({s}).")),
        }
    }
    fn text(&self, url: &str) -> Result<String, String> {
        let out = self
            .curl()
            .args(["--max-time", "30", "--max-filesize", "8000000", url])
            .output()
            .map_err(|_| NO_CURL)?;
        self.answer(out.status.code(), &out.stdout)
    }
    /// Asks for the newest release. None: this version is the newest.
    pub fn check(&self, installed: &Version, betas: bool) -> Result<Option<Offer>, String> {
        let url = format!("{}/repos/{REPO}/releases?per_page=30", self.api);
        pick(&self.text(&url)?, installed, betas, target())
    }
    fn download(
        &self,
        url: &str,
        to: &Path,
        size: u64,
        cancel: &AtomicBool,
        progress: &dyn Fn(u64),
    ) -> Result<(), String> {
        let mut child = self
            .curl()
            // Gives up when it stalls, not when the connection is just slow.
            .args(["--speed-limit", "1000", "--speed-time", "60", "-o"])
            .arg(to)
            .arg(url)
            .spawn()
            .map_err(|_| NO_CURL)?;
        let have = || fs::metadata(to).map_or(0, |m| m.len());
        let status = loop {
            if let Ok(Some(s)) = child.try_wait() {
                break s;
            }
            let stop = if cancel.load(Relaxed) {
                "The update was stopped."
            } else if have() > size {
                "The download is bigger than it should be."
            } else {
                progress(have());
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            let _ = child.kill();
            let _ = child.wait();
            return Err(stop.into());
        };
        let mut out = Vec::new();
        if let Some(mut s) = child.stdout.take() {
            let _ = s.read_to_end(&mut out);
        }
        self.answer(status.code(), &out)?;
        match have().cmp(&size) {
            Ordering::Equal => Ok(()),
            Ordering::Less => Err("The download was cut off.".into()),
            Ordering::Greater => Err("The download is bigger than it should be.".into()),
        }
    }
}

fn no_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

// ---------- SHA-256 ----------

#[rustfmt::skip]
const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

fn sha256_block(h: &mut [u32; 8], block: &[u8]) {
    let mut w = [0u32; 64];
    for (w, b) in w.iter_mut().zip(block.chunks_exact(4)) {
        *w = u32::from_be_bytes(b.try_into().unwrap());
    }
    for i in 16..64 {
        let (a, b) = (w[i - 15], w[i - 2]);
        let s0 = a.rotate_right(7) ^ a.rotate_right(18) ^ (a >> 3);
        let s1 = b.rotate_right(17) ^ b.rotate_right(19) ^ (b >> 10);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
    }
    let mut v = *h;
    for i in 0..64 {
        let (a, e) = (v[0], v[4]);
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & v[5]) ^ (!e & v[6]);
        let t1 = v[7]
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(K[i])
            .wrapping_add(w[i]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & v[1]) ^ (a & v[2]) ^ (v[1] & v[2]);
        let t2 = s0.wrapping_add(maj);
        v = [
            t1.wrapping_add(t2),
            a,
            v[1],
            v[2],
            v[3].wrapping_add(t1),
            e,
            v[5],
            v[6],
        ];
    }
    for (h, v) in h.iter_mut().zip(v) {
        *h = h.wrapping_add(v);
    }
}

/// The SHA-256 of a stream, in lowercase hex.
pub(crate) fn sha256(mut r: impl Read) -> io::Result<String> {
    let mut h = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut total = 0u64;
    let mut buf = Vec::new();
    loop {
        // Whole blocks until the end, wherever the reads happen to stop.
        buf.clear();
        let n = r.by_ref().take(1 << 16).read_to_end(&mut buf)?;
        total += n as u64;
        let last = n < 1 << 16;
        if last {
            buf.push(0x80);
            while buf.len() % 64 != 56 {
                buf.push(0);
            }
            buf.extend((total * 8).to_be_bytes());
        }
        for b in buf.chunks_exact(64) {
            sha256_block(&mut h, b);
        }
        if last {
            return Ok(h.iter().map(|v| format!("{v:08x}")).collect());
        }
    }
}

/// The checksum `sha256sum` wrote for `name`. It must be listed exactly once.
fn listed_sum(sums: &str, name: &str) -> Option<String> {
    let mut found = sums.lines().filter_map(|l| {
        let (hash, file) = l.trim_end().split_once(' ')?;
        let file = file.strip_prefix([' ', '*']).unwrap_or(file);
        (file == name).then(|| hash.to_ascii_lowercase())
    });
    let hash = found.next()?;
    let ok = hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit());
    (ok && found.next().is_none()).then_some(hash)
}

// ---------- unpacking ----------

fn exe(name: &str, target: &str) -> String {
    if target.starts_with("Windows") {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

/// An entry's path inside the release folder, "" for the folder itself.
/// Refuses anything that could end up outside it, on any system.
fn inside<'a>(name: &'a str, folder: &str) -> Option<&'a str> {
    let rel = name.strip_prefix(folder)?;
    if rel.is_empty() || rel == "/" {
        return Some("");
    }
    let rel = rel.strip_prefix('/')?;
    let rel = rel.strip_suffix('/').unwrap_or(rel);
    rel.split('/')
        .all(|p| {
            !p.is_empty()
                && !p.ends_with(['.', ' ']) // covers "." and ".." too
                && !p.contains(['\\', ':', '*', '?', '"', '<', '>', '|'])
                && !p.chars().any(char::is_control)
        })
        .then_some(rel)
}

/// Whether a release may contain this file: the list in
/// dev-scripts/package-release.sh. Settings, saves, games and other player
/// files can't be on it.
fn expected(rel: &str, target: &str) -> bool {
    let (dir, file) = rel.split_once('/').unwrap_or(("", rel));
    let flat = !file.contains('/');
    let mac = target.starts_with("macOS");
    match dir {
        "" if rel == "INSTALL.txt" => true,
        "licenses" => flat,
        // The whole app is replaced, and holds no player files.
        APP => mac,
        "touchHLE_dylibs" | "touchHLE_fonts" => flat && !mac,
        "" if !mac => {
            rel == "touchHLE_default_options.txt"
                || rel == exe("touchHLE", target)
                || rel == exe("touchHLE-launcher", target)
                || (target.starts_with("Linux")
                    && matches!(rel, "spice-launcher.desktop" | "spice-launcher.png"))
        }
        _ => false,
    }
}

/// Writes the entries of an archive, checking each one first.
struct Unpacker<'a> {
    folder: String,
    target: &'a str,
    into: &'a Path,
    /// Bytes it may still write.
    left: u64,
    seen: HashSet<String>,
    files: Vec<String>,
}

impl Unpacker<'_> {
    fn entry(&mut self, name: &str, dir: bool, mode: u32, r: impl Read) -> Result<(), String> {
        let rel = inside(name, &self.folder)
            .ok_or_else(|| format!("The download has a file with a bad path: {name:?}"))?;
        if dir {
            return Ok(());
        }
        if !expected(rel, self.target) {
            return Err(format!("The download has an unexpected file: {rel}"));
        }
        // Windows and macOS ignore case, so names that differ only in case clash.
        if !self.seen.insert(rel.to_lowercase()) {
            return Err(format!("The download has a file twice: {rel}"));
        }
        let cant = |e: io::Error| format!("Couldn't unpack {rel}: {e}");
        let path = self.into.join(rel);
        fs::create_dir_all(path.parent().unwrap()).map_err(cant)?;
        let mut f = fs::File::create_new(&path).map_err(cant)?;
        let n = io::copy(&mut r.take(self.left + 1), &mut f).map_err(cant)?;
        self.left = self
            .left
            .checked_sub(n)
            .ok_or("The download unpacks to far too much.")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let program = matches!(
                rel.rsplit('/').next(),
                Some("touchHLE" | "touchHLE-launcher")
            );
            let runs = program || mode & 0o100 != 0;
            let mode = if runs { 0o755 } else { 0o644 };
            f.set_permissions(fs::Permissions::from_mode(mode))
                .map_err(cant)?;
        }
        #[cfg(not(unix))]
        let _ = mode;
        f.sync_all().map_err(cant)?;
        self.files.push(rel.to_string());
        Ok(())
    }

    fn zip(&mut self, file: fs::File) -> Result<(), String> {
        let bad = |e| format!("The download is broken: {e}");
        let mut zip = zip::ZipArchive::new(file).map_err(bad)?;
        for i in 0..zip.len() {
            let e = zip.by_index(i).map_err(bad)?;
            let (name, dir) = (e.name().to_string(), e.is_dir());
            let mode = e.unix_mode().unwrap_or(0o644);
            if !dir && !matches!(mode & 0o170000, 0 | 0o100000) {
                return Err(format!("The download has a link in it: {name:?}"));
            }
            self.entry(&name, dir, mode, e)?;
        }
        Ok(())
    }

    /// A plain tar reader: files and folders only, which is all a release has.
    fn tar(&mut self, mut r: impl Read) -> Result<(), String> {
        let bad = || "The download is broken.".to_string();
        loop {
            let mut h = [0u8; 512];
            r.read_exact(&mut h).map_err(|_| bad())?;
            if h.iter().all(|b| *b == 0) {
                return Ok(());
            }
            let text = |a: usize, b: usize| {
                let s = &h[a..b];
                let end = s.iter().position(|c| *c == 0).unwrap_or(s.len());
                std::str::from_utf8(&s[..end]).map_err(|_| bad())
            };
            let octal = |a, b| u64::from_str_radix(text(a, b)?.trim(), 8).map_err(|_| bad());
            let sum: u64 = (0..512)
                .map(|i| u64::from(if (148..156).contains(&i) { b' ' } else { h[i] }))
                .sum();
            if sum != octal(148, 156)? {
                return Err(bad());
            }
            let (mode, size) = (octal(100, 108)? as u32, octal(124, 136)?);
            let mut name = text(0, 100)?.to_string();
            // POSIX tar keeps the start of a long path separately.
            if &h[257..263] == b"ustar\0" && h[345] != 0 {
                name = format!("{}/{name}", text(345, 500)?);
            }
            let dir = match h[156] {
                b'0' | 0 => false,
                b'5' => true,
                _ => return Err(format!("The download has a link in it: {name:?}")),
            };
            let mut body = r.by_ref().take(size);
            self.entry(&name, dir, mode, &mut body)?;
            if body.limit() > 0 {
                return Err(bad());
            }
            let pad = size.next_multiple_of(512) - size;
            io::copy(&mut r.by_ref().take(pad), &mut io::sink()).map_err(|_| bad())?;
        }
    }
}

/// Unpacks a release file into the empty folder `into`. Returns its files.
fn unpack(
    file: &Path,
    version: &Version,
    target: &str,
    into: &Path,
) -> Result<Vec<String>, String> {
    let f = fs::File::open(file).map_err(|e| e.to_string())?;
    let mut u = Unpacker {
        folder: folder_name(version, target),
        target,
        into,
        left: MAX_UNPACKED,
        seen: HashSet::new(),
        files: Vec::new(),
    };
    if target.starts_with("Linux") {
        u.tar(flate2::read::GzDecoder::new(io::BufReader::new(f)))?;
    } else {
        u.zip(f)?;
    }
    let bin = if target.starts_with("macOS") {
        format!("{APP}/Contents/MacOS/")
    } else {
        String::new()
    };
    for name in ["touchHLE", "touchHLE-launcher"] {
        let name = format!("{bin}{}", exe(name, target));
        if !u.files.contains(&name) {
            return Err(format!("The download has no {name}."));
        }
    }
    Ok(u.files)
}

// ---------- the installed copy ----------

/// Why an update didn't happen.
#[derive(Debug, PartialEq)]
pub enum Fail {
    /// The launcher can't do it here: explain how to do it by hand.
    ByHand(String),
    /// A game is running. The update is ready and can be tried again.
    GameRunning,
    Other(String),
}

/// Where this copy of the launcher is.
#[derive(Clone, Debug)]
pub struct Install {
    launcher: PathBuf,
    /// The folder the files (or the macOS app) are in.
    root: PathBuf,
    /// The macOS app itself.
    app: Option<PathBuf>,
    work: PathBuf,
}

impl Install {
    pub fn find() -> Option<Install> {
        Install::at(&std::env::current_exe().ok()?, target()?)
    }

    fn at(launcher: &Path, target: &str) -> Option<Install> {
        // A renamed launcher wouldn't be replaced by the new one.
        if launcher.file_name()?.to_str()? != exe("touchHLE-launcher", target) {
            return None;
        }
        let dir = launcher.parent()?;
        let (root, app, work) = if target.starts_with("macOS") {
            if !dirs::in_app_bundle(dir) {
                return None;
            }
            let app = dir.parent()?.parent()?;
            let root = app.parent()?;
            (root, Some(app.to_path_buf()), ".spice-launcher-update")
        } else {
            (dir, None, "launcher-update")
        };
        Some(Install {
            launcher: launcher.to_path_buf(),
            work: root.join(work),
            root: root.to_path_buf(),
            app,
        })
    }

    fn state(&self) -> PathBuf {
        self.work.join("state.txt")
    }

    /// Whether someone is playing on the emulator next to this launcher, even
    /// if another launcher window started it.
    fn game_running(&self) -> bool {
        let emulator = self
            .launcher
            .with_file_name(exe("touchHLE", target().unwrap_or("")));
        if cfg!(target_os = "macos") {
            let out = Command::new("/bin/ps").args(["-axo", "comm="]).output();
            return out.is_ok_and(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .any(|l| Path::new(l.trim()) == emulator)
            });
        }
        // Windows and Linux don't let anyone write to a running program.
        // Opening it changes nothing.
        match fs::OpenOptions::new().write(true).open(emulator) {
            Err(e) if cfg!(windows) => e.raw_os_error() == Some(32),
            Err(e) => e.kind() == io::ErrorKind::ExecutableFileBusy,
            Ok(_) => false,
        }
    }

    fn lock(&self) -> io::Result<fs::File> {
        let f = fs::File::create(self.work.join("lock"))?;
        f.try_lock()?;
        Ok(f)
    }

    /// Opens the installed launcher again. Call it when this one has nothing
    /// left to write.
    pub fn restart(&self) {
        let mut cmd = match &self.app {
            Some(app) => {
                let mut c = Command::new("/usr/bin/open");
                c.arg("-n").arg(app);
                c
            }
            None => Command::new(&self.launcher),
        };
        let _ = cmd.current_dir(&self.root).spawn();
    }
}

/// A checked update, waiting to be put in place.
pub struct Ready {
    install: Install,
    from: Version,
    to: Version,
    /// Paths relative to both `new` and the install folder, launcher last.
    files: Vec<String>,
    _lock: fs::File,
}

/// Downloads, checks and unpacks an update. Changes nothing outside the work
/// folder. `try_out` starts the new launcher to see that it works here.
pub fn prepare(
    source: &Source,
    install: Option<Install>,
    from: &Version,
    offer: &Offer,
    cancel: &AtomicBool,
    progress: &dyn Fn(&'static str, u64),
    try_out: bool,
) -> Result<Ready, Fail> {
    let (Some(install), Some(target)) = (install, offer.target) else {
        return Err(Fail::ByHand(
            "The launcher can't update this copy by itself.".into(),
        ));
    };
    let cant = |_| {
        Fail::ByHand(format!(
            "The launcher isn't allowed to change the files in {}.",
            install.root.display()
        ))
    };
    // The release files are swapped in this folder, so a file must be
    // creatable here. The work folder may be left from an earlier try, so
    // making it alone proves nothing.
    let probe = install.root.join(format!(".update-probe-{}", std::process::id()));
    fs::write(&probe, b"").map_err(cant)?;
    let _ = fs::remove_file(&probe);
    fs::create_dir_all(&install.work).map_err(cant)?;
    let lock = install
        .lock()
        .map_err(|_| Fail::Other("Another launcher window is updating already.".into()))?;
    // Clearing the folder would lose files that still have to be put back.
    let unfinished = State::read(&install.state());
    if unfinished.is_some_and(|s| !s.seen && s.to != from.to_string()) {
        return Err(Fail::Other(
            "The last update has to be undone first. Restart the launcher.".into(),
        ));
    }
    let ready = (|| {
        clear(&install.work).map_err(|e| format!("Couldn't clear the last update: {e}"))?;
        let name = file_name(&offer.version, target);
        let sums = source.text(&source.file(&offer.version, SUMS))?;
        let sum = listed_sum(&sums, &name).ok_or("This release has no checksum for the file.")?;
        let file = install.work.join("download");
        let url = source.file(&offer.version, &name);
        source.download(&url, &file, offer.size, cancel, &|n| {
            progress("Downloading", n)
        })?;
        progress("Checking", offer.size);
        let got = fs::File::open(&file)
            .and_then(sha256)
            .map_err(|e| e.to_string())?;
        if got != sum {
            return Err("The download doesn't match its checksum, so it wasn't used.".into());
        }
        progress("Unpacking", offer.size);
        let new = install.work.join("new");
        let mut files = unpack(&file, &offer.version, target, &new)?;
        let _ = fs::remove_file(&file);
        if install.app.is_some() {
            files = vec![APP.into()];
        }
        // The launcher goes last: see the top of this file.
        files.sort_by_key(|f| match f.trim_end_matches(".exe") {
            "touchHLE-launcher" => 2,
            "touchHLE" => 1,
            _ => 0,
        });
        if try_out {
            progress("Testing", offer.size);
            test_new(&new, target, &offer.version)?;
        }
        fs::write(install.work.join("notes.md"), &offer.notes).map_err(|e| e.to_string())?;
        if cancel.load(Relaxed) {
            return Err("The update was stopped.".into());
        }
        Ok::<_, String>(files)
    })();
    match ready {
        Ok(files) => Ok(Ready {
            install,
            from: from.clone(),
            to: offer.version.clone(),
            files,
            _lock: lock,
        }),
        Err(e) => {
            drop(lock);
            let _ = fs::remove_dir_all(&install.work);
            Err(Fail::Other(e))
        }
    }
}

/// Empties the work folder, except for the lock (which is in use).
fn clear(work: &Path) -> io::Result<()> {
    for e in fs::read_dir(work)? {
        let e = e?;
        if e.file_type()?.is_dir() {
            fs::remove_dir_all(e.path())?;
        } else if e.file_name() != "lock" {
            fs::remove_file(e.path())?;
        }
    }
    Ok(())
}

/// Starts the new launcher with `--version`: it must run on this computer and
/// be the version the release says it is.
fn test_new(new: &Path, target: &str, version: &Version) -> Result<(), String> {
    let bad = "The new version doesn't start on this computer, so it wasn't installed.";
    let launcher = if target.starts_with("macOS") {
        let app = new.join(APP);
        let signed = Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&app)
            .stderr(Stdio::null())
            .status();
        if !signed.is_ok_and(|s| s.success()) {
            return Err("The new app's signature is broken, so it wasn't installed.".into());
        }
        app.join("Contents/MacOS/touchHLE-launcher")
    } else {
        new.join(exe("touchHLE-launcher", target))
    };
    let mut cmd = Command::new(launcher);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    no_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|_| bad)?;
    let start = Instant::now();
    while child.try_wait().map_err(|_| bad)?.is_none() {
        // Slow only when a virus scanner looks at the new file first.
        if start.elapsed() > Duration::from_secs(60) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(bad.into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let out = child.wait_with_output().map_err(|_| bad)?;
    if !out.status.success() {
        return Err(bad.into());
    }
    if String::from_utf8_lossy(&out.stdout).trim() != version.to_string() {
        return Err("The download is a different version than it says.".into());
    }
    Ok(())
}

// ---------- putting it in place ----------

/// One file (or the macOS app) to replace.
struct Unit {
    new: PathBuf,
    dest: PathBuf,
    old: PathBuf,
    /// The installed version has this file.
    replaces: bool,
}

fn there(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

impl Unit {
    /// `replaces`: None looks whether the file is there now.
    fn new(install: &Install, rel: &str, replaces: Option<bool>) -> Unit {
        let dest = install
            .app
            .clone()
            .unwrap_or_else(|| install.root.join(rel));
        Unit {
            new: install.work.join("new").join(rel),
            old: install.work.join("old").join(rel),
            replaces: replaces.unwrap_or_else(|| there(&dest)),
            dest,
        }
    }

    fn replace(&self) -> io::Result<()> {
        let folder = self.dest.parent().unwrap();
        fs::create_dir_all(folder)?;
        // A linked folder would put the file somewhere else.
        if fs::symlink_metadata(folder)?.is_symlink() {
            return Err(io::Error::other("its folder is a link"));
        }
        if !self.replaces {
            return fs::rename(&self.new, &self.dest);
        }
        fs::create_dir_all(self.old.parent().unwrap())?;
        if self.new.is_dir() {
            if swap_folders(&self.new, &self.dest) {
                // `new` holds the old app now.
                let _ = fs::rename(&self.new, &self.old);
                return Ok(());
            }
        } else if fs::hard_link(&self.dest, &self.old).is_ok() {
            // With a second name on the old file, the new one can take its
            // place in one step, even over a running program on Windows.
            if fs::rename(&self.new, &self.dest).is_ok() {
                return Ok(());
            }
            fs::remove_file(&self.old)?;
        }
        // Disks without links: two steps, with nothing there in between.
        fs::rename(&self.dest, &self.old)?;
        fs::rename(&self.new, &self.dest).inspect_err(|_| {
            let _ = fs::rename(&self.old, &self.dest);
        })
    }

    /// Puts the old file back, however far `replace` got. Safe to repeat.
    fn undo(&self) -> io::Result<()> {
        let (new, dest) = (there(&self.new), there(&self.dest));
        if !self.replaces {
            return if dest && !new {
                fs::rename(&self.dest, &self.new)
            } else {
                Ok(())
            };
        }
        if !there(&self.old) || (new && dest) {
            return Ok(()); // Never replaced, or already put back.
        }
        if dest && self.old.is_dir() {
            fs::rename(&self.dest, &self.new)?;
        }
        fs::rename(&self.old, &self.dest)
    }
}

/// Exchanges two folders in one step, where macOS can.
fn swap_folders(a: &Path, b: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        use std::ffi::{c_char, c_int, c_uint, CString};
        use std::os::unix::ffi::OsStrExt;
        unsafe extern "C" {
            fn renamex_np(from: *const c_char, to: *const c_char, flags: c_uint) -> c_int;
        }
        let c = |p: &Path| CString::new(p.as_os_str().as_bytes());
        if let (Ok(a), Ok(b)) = (c(a), c(b)) {
            // SAFETY: both are valid C strings for the whole call.
            return unsafe { renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) == 0 };
        }
    }
    let _ = (a, b);
    false
}

fn undo_all(units: &[Unit]) -> io::Result<()> {
    let mut result = Ok(());
    for u in units.iter().rev() {
        if let Err(e) = u.undo() {
            result = Err(e);
        }
    }
    result
}

impl Ready {
    /// Replaces the installed files. If anything fails, the old ones are put
    /// back and the error says so. Returns what to restart.
    pub fn install(&self) -> Result<Install, Fail> {
        if self.install.game_running() {
            return Err(Fail::GameRunning);
        }
        self.swap(&mut |_| Ok(()))?;
        Ok(self.install.clone())
    }

    /// `step` is called before each file, so tests can make one fail.
    fn swap(&self, step: &mut dyn FnMut(usize) -> io::Result<()>) -> Result<(), Fail> {
        let units = self
            .write_state()
            .map_err(|e| Fail::Other(format!("Couldn't start the update: {e}")))?;
        for (i, u) in units.iter().enumerate() {
            let Err(e) = step(i).and_then(|()| u.replace()) else {
                continue;
            };
            let what = format!("Couldn't replace {} ({e}).", self.files[i]);
            if let Err(e) = undo_all(&units) {
                // Kept, so the next start tries again.
                return Err(Fail::Other(format!(
                    "{what} Putting the old files back failed too ({e}). They are in {}",
                    self.install.work.join("old").display()
                )));
            }
            let _ = fs::remove_file(self.install.state());
            return Err(Fail::ByHand(format!(
                "{what} The old version is still in place."
            )));
        }
        Ok(())
    }

    /// Writes down what is about to happen, so `recover` can undo it.
    fn write_state(&self) -> io::Result<Vec<Unit>> {
        let mut state = format!("from={}\nto={}\n", self.from, self.to);
        let mut units = Vec::new();
        for f in &self.files {
            let u = Unit::new(&self.install, f, None);
            state += &format!("{}={f}\n", if u.replaces { "replace" } else { "add" });
            units.push(u);
        }
        // Only a file with its last line counts: see `State::read`.
        state += "end\n";
        let mut f = fs::File::create(self.install.state())?;
        f.write_all(state.as_bytes())?;
        f.sync_all()?;
        Ok(units)
    }
}

struct State {
    to: String,
    seen: bool,
    /// (path, whether it replaced a file)
    files: Vec<(String, bool)>,
}

impl State {
    fn read(path: &Path) -> Option<State> {
        let text = fs::read_to_string(path).ok()?;
        let mut s = State {
            to: String::new(),
            seen: false,
            files: Vec::new(),
        };
        let mut end = false;
        for l in text.lines() {
            match l.split_once('=') {
                Some(("to", v)) => s.to = v.into(),
                Some(("replace", v)) => s.files.push((v.into(), true)),
                Some(("add", v)) => s.files.push((v.into(), false)),
                _ if l == "end" => end = true,
                _ if l == "seen" => s.seen = true,
                _ => (),
            }
        }
        end.then_some(s)
    }
}

/// What the last update left behind.
#[derive(Debug, PartialEq)]
pub enum Last {
    Nothing,
    /// This is the first start of the new version. Its release notes.
    Updated(String),
    /// It was cut short, and the old files are back.
    Undone,
    /// It was cut short, and putting the old files back failed.
    Broken(String),
}

/// Call at every start. Finishes or undoes an update, and clears away the
/// previous version once the new one has started before.
pub fn recover(install: &Install, running: &Version) -> Last {
    if !install.work.is_dir() {
        return Last::Nothing;
    }
    // Another window is updating right now: leave it alone.
    let Ok(lock) = install.lock() else {
        return Last::Nothing;
    };
    let mut last = Last::Nothing;
    if let Some(s) = State::read(&install.state()).filter(|s| !s.seen) {
        if s.to == running.to_string() {
            let marked = fs::OpenOptions::new()
                .append(true)
                .open(install.state())
                .and_then(|mut f| f.write_all(b"seen\n"));
            if marked.is_ok() {
                let notes = fs::read_to_string(install.work.join("notes.md"));
                return Last::Updated(notes.unwrap_or_default());
            }
        } else {
            let units: Vec<Unit> = s
                .files
                .iter()
                .map(|(f, r)| Unit::new(install, f, Some(*r)))
                .collect();
            last = match undo_all(&units) {
                Ok(()) => Last::Undone,
                // Keep the files for another try.
                Err(e) => return Last::Broken(e.to_string()),
            };
        }
    }
    drop(lock);
    let _ = fs::remove_dir_all(&install.work);
    last
}

#[cfg(test)]
#[path = "updater_tests.rs"]
mod tests;
