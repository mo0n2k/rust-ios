/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Invite links: `rust-ios://join/<address>:<port>`. This file reads and
//! makes them, tells the system to open them with this launcher (only when
//! the player turns that on), and passes one on to a launcher that is open
//! already. What the player sees is in `links_page.rs`.
//!
//! A link can come from any web page or chat, so nothing in it is trusted: it
//! holds an address and nothing else, anything unusual makes the whole link
//! invalid, and all it can do is make the launcher ask.

use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use touchHLE::p2p::{net, proto};

const START: &str = "rust-ios://join/";
/// Long enough for real names, short enough to be read in full when asked.
const MAX_HOST: usize = 50;
const FILE: &str = "launcher_links.txt";
/// Held while a launcher is open, so a second one can tell.
const LOCK: &str = "launcher_open.lock";
/// A link for the launcher that is open.
const INBOX: &str = "launcher_link_in.txt";
const INBOX_LIFE: Duration = Duration::from_secs(30);

// ---- links ----

/// Meant to be one of our links, right or wrong.
pub fn is_link(text: &str) -> bool {
    let t = text.trim().as_bytes();
    let scheme = &START.as_bytes()[..9]; // "rust-ios:"
    t.len() >= 9 && t[..9].eq_ignore_ascii_case(scheme)
}

/// The address in a link, as `host:port`.
pub fn read(link: &str) -> Result<String, &'static str> {
    const WRONG: &str = "This is not a working invite link. Ask for it again.";
    let t = link.trim();
    let (start, rest) = t.split_at_checked(START.len()).ok_or(WRONG)?;
    if !start.eq_ignore_ascii_case(START) {
        return Err(WRONG);
    }
    // Browsers may add a slash.
    let address = rest.strip_suffix('/').unwrap_or(rest);
    let (_, port) = address.rsplit_once(':').ok_or(WRONG)?;
    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
        return Err(WRONG);
    }
    clean(address, 0).map_err(|_| WRONG)
}

/// A link to a game at `address` (`host` or `host:port`).
pub fn make(address: &str, game_port: u16) -> Result<String, &'static str> {
    clean(address, game_port).map(|a| format!("{START}{a}"))
}

/// `host[:port]` checked and written one way.
fn clean(address: &str, default_port: u16) -> Result<String, &'static str> {
    const WRONG: &str = "Use an IP or a name, like 203.0.113.7 or 203.0.113.7:8518";
    let a = address.trim();
    let ok = |c: char| c.is_ascii_alphanumeric() || ".-:[]".contains(c);
    if !a.chars().all(ok) {
        return Err(WRONG);
    }
    let bare_v6 = a.parse::<std::net::Ipv6Addr>().is_ok();
    let has_port = !bare_v6
        && a.rsplit_once(':')
            .is_some_and(|(_, p)| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    let (host, port) = proto::parse_address(a).ok_or(WRONG)?;
    let port = if has_port { port } else { default_port };
    // Below 1024 are a PC's system services, never a game.
    if port < 1024 {
        return Err("The port in the address must be 1024 or higher.");
    }
    if host.len() > MAX_HOST {
        return Err("This address is too long.");
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        let ip = ip.to_canonical();
        let nowhere = match ip {
            IpAddr::V4(v) => v.octets()[0] == 0 || v.is_broadcast() || v.is_multicast(),
            IpAddr::V6(v) => v.is_unspecified() || v.is_multicast(),
        };
        // Test runs join games on their own PC.
        if nowhere || (ip.is_loopback() && !net::local_only()) {
            return Err("Nobody can join at this address.");
        }
        return Ok(std::net::SocketAddr::new(ip, port).to_string());
    }
    // Brackets are for IPv6 only.
    if a.contains(['[', ']']) {
        return Err(WRONG);
    }
    let labels: Vec<&str> = host.split('.').collect();
    let good = |l: &&str| {
        !l.is_empty()
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    let last = labels.last().unwrap_or(&"").to_ascii_lowercase();
    // Some systems read names such as 2130706433 or 0x7f.1 as an IP.
    let number = last.bytes().all(|b| b.is_ascii_digit()) || last.starts_with("0x");
    if !labels.iter().all(good) || number || last == "localhost" {
        return Err(WRONG);
    }
    Ok(format!("{}:{port}", host.to_ascii_lowercase()))
}

/// The link the system started the launcher with. Any other arguments and it
/// isn't from the command we registered, so it is ignored.
pub fn from_args(args: &[String]) -> Option<&str> {
    match args {
        [_, flag, link] if flag == "--link" => Some(link),
        _ => None,
    }
}

// ---- a launcher that is open already ----

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn AllowSetForegroundWindow(process: u32) -> i32;
}

/// Tells other launcher starts that this one is open, and takes their links.
pub struct Door {
    base: PathBuf,
    held: Option<fs::File>,
    looked: Instant,
}

impl Door {
    pub fn new(base: &Path) -> Door {
        let mut d = Door {
            base: base.to_path_buf(),
            held: None,
            looked: Instant::now(),
        };
        d.hold();
        d
    }

    /// True if another launcher has the lock. The system lets go of it when
    /// a launcher closes or crashes.
    fn hold(&mut self) -> bool {
        if self.held.is_some() {
            return false;
        }
        let mut o = fs::OpenOptions::new();
        let f = o.write(true).create(true).truncate(false);
        let Ok(f) = f.open(self.base.join(LOCK)) else {
            return false;
        };
        match f.try_lock() {
            Ok(()) => {
                self.held = Some(f);
                false
            }
            Err(fs::TryLockError::WouldBlock) => true,
            Err(_) => false,
        }
    }

    /// Hands a link to the launcher that is open. False if there is none.
    pub fn hand_over(&mut self, link: &str) -> bool {
        // Only a good link is worth writing down; the other side checks too.
        if read(link).is_err() || !self.hold() {
            return false;
        }
        let tmp = self.base.join(format!("{INBOX}.{}", std::process::id()));
        let done = fs::write(&tmp, link.trim())
            .and_then(|()| fs::rename(&tmp, self.base.join(INBOX)))
            .is_ok();
        let _ = fs::remove_file(&tmp);
        // Windows only lets the program in front pass the front on.
        #[cfg(windows)]
        unsafe {
            AllowSetForegroundWindow(u32::MAX); // Any program.
        }
        done
    }

    /// A link another start left here. Looks twice a second at most.
    pub fn take(&mut self) -> Option<String> {
        if self.looked.elapsed() < Duration::from_millis(500) {
            return None;
        }
        self.looked = Instant::now();
        // The launcher that had the lock may have closed since.
        self.hold();
        self.held.as_ref()?;
        let path = self.base.join(INBOX);
        let meta = fs::symlink_metadata(&path).ok()?;
        let fresh = meta
            .modified()
            .ok()
            .is_some_and(|t| t.elapsed().map_or(true, |e| e < INBOX_LIFE));
        let text = (fresh && meta.is_file() && meta.len() <= 200)
            .then(|| fs::read_to_string(&path).ok())
            .flatten();
        let _ = fs::remove_file(&path);
        text
    }
}

// ---- the player's choices ----

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Config {
    /// Links open this launcher. Off until the player turns it on.
    pub open: bool,
    /// The address typed for the player's own link.
    pub address: String,
}

impl Config {
    pub fn load(base: &Path) -> Config {
        let mut c = Config::default();
        let text = fs::read_to_string(base.join(FILE)).unwrap_or_default();
        for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
            match k {
                "open" => c.open = v == "1",
                "address" => c.address = v.chars().take(80).collect(),
                _ => {}
            }
        }
        c
    }

    pub fn save(&self, base: &Path) -> Result<(), String> {
        let text = format!("open={}\naddress={}\n", self.open as u8, self.address);
        fs::write(base.join(FILE), text).map_err(|e| format!("Could not save this: {e}."))
    }
}

/// For the crash reporter to take out of its reports.
pub fn private_words(base: &Path) -> Vec<String> {
    let a = Config::load(base).address;
    let host = proto::parse_address(&a).map(|x| x.0);
    let words = [Some(a), host].into_iter().flatten();
    words.filter(|w| !w.is_empty()).collect()
}

// ---- telling the system ----

/// Turns opening links on or off for this user account, without admin rights.
pub fn register(on: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("Could not find the launcher: {e}."))?;
    system::register(&exe, on)
}

/// Whether the system still opens links with this copy of the launcher.
pub fn registered() -> bool {
    std::env::current_exe().is_ok_and(|exe| system::registered(&exe))
}

/// Windows: a key under the player's own classes, HKCU\Software\Classes.
#[cfg(windows)]
mod system {
    use std::path::Path;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        RegDeleteTreeW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
    };

    const KEY: &str = r"Software\Classes\rust-ios";
    const COMMAND: &str = r"Software\Classes\rust-ios\shell\open\command";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    pub fn command(exe: &Path) -> String {
        // A path can't hold quotes on Windows.
        format!("\"{}\" --link \"%1\"", exe.display())
    }

    fn set(key: &str, name: &str, value: &str) -> Result<(), String> {
        let (key, name, value) = (wide(key), wide(name), wide(value));
        let bytes = value.len() as u32 * 2;
        // Makes the key if it isn't there.
        let e = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                value.as_ptr().cast(),
                bytes,
            )
        };
        if e == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!("Windows did not allow it (error {e})."))
        }
    }

    pub fn register(exe: &Path, on: bool) -> Result<(), String> {
        if on {
            set(KEY, "", "URL:Rust iOS invite")?;
            set(KEY, "URL Protocol", "")?;
            return set(COMMAND, "", &command(exe));
        }
        // Another copy of the launcher may have it by now.
        if !registered(exe) {
            return Ok(());
        }
        match unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(KEY).as_ptr()) } {
            ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
            e => Err(format!("Windows did not allow it (error {e}).")),
        }
    }

    pub fn registered(exe: &Path) -> bool {
        let mut buf = [0u16; 1024];
        let mut bytes = std::mem::size_of_val(&buf) as u32;
        let e = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                wide(COMMAND).as_ptr(),
                wide("").as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                buf.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        let len = (bytes as usize / 2).saturating_sub(1).min(buf.len());
        e == ERROR_SUCCESS && String::from_utf16_lossy(&buf[..len]) == command(exe)
    }
}

/// macOS: the app bundle says it opens these links (CFBundleURLTypes in
/// dev-scripts/package-release.sh), which can't change while it runs. So the
/// switch decides what the launcher does with a link it gets.
#[cfg(target_os = "macos")]
mod system {
    use std::path::Path;

    pub fn register(exe: &Path, on: bool) -> Result<(), String> {
        if on && !registered(exe) {
            return Err("Only the app from the download can open links.".into());
        }
        Ok(())
    }

    pub fn registered(exe: &Path) -> bool {
        exe.parent().is_some_and(crate::dirs::in_app_bundle)
    }
}

/// Linux: a .desktop file in the player's own applications folder.
#[cfg(any(test, not(any(windows, target_os = "macos"))))]
#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
mod desktop {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    const NAME: &str = "rust-ios-link.desktop";
    const MIME: &str = "x-scheme-handler/rust-ios";

    pub fn entry(exe: &Path) -> Result<String, String> {
        let exe = exe
            .to_str()
            .filter(|p| !p.chars().any(|c| c.is_control() || "\"`$\\".contains(c)))
            .ok_or("Move the launcher to a folder with a simpler name first.")?;
        // A % starts a field code, so a real one is doubled.
        let exe = exe.replace('%', "%%");
        Ok(format!(
            "[Desktop Entry]\nType=Application\nName=Rust iOS invite links\n\
             Exec=\"{exe}\" --link %u\nMimeType={MIME};\nNoDisplay=true\nTerminal=false\n"
        ))
    }

    fn folder(var: &str, home: &str) -> Option<PathBuf> {
        let set = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
        set(var)
            .map(PathBuf::from)
            .or_else(|| set("HOME").map(|h| PathBuf::from(h).join(home)))
    }

    fn apps() -> Result<PathBuf, String> {
        let data = folder("XDG_DATA_HOME", ".local/share");
        Ok(data.ok_or("There is no home folder.")?.join("applications"))
    }

    fn run(program: &str, args: &[&str]) -> bool {
        let mut c = Command::new(program);
        c.args(args).stdin(Stdio::null());
        c.stdout(Stdio::null()).stderr(Stdio::null());
        c.status().is_ok_and(|s| s.success())
    }

    pub fn write_to(apps: &Path, exe: &Path, on: bool) -> Result<(), String> {
        let file = apps.join(NAME);
        if on {
            let text = entry(exe)?;
            return fs::create_dir_all(apps)
                .and_then(|()| fs::write(&file, text))
                .map_err(|e| format!("Could not write {NAME}: {e}."));
        }
        // Another copy of the launcher may have it by now.
        if !is_ours(apps, exe) {
            return Ok(());
        }
        fs::remove_file(&file).map_err(|e| format!("Could not remove {NAME}: {e}."))
    }

    pub fn is_ours(apps: &Path, exe: &Path) -> bool {
        let text = fs::read_to_string(apps.join(NAME)).ok();
        text.is_some() && text == entry(exe).ok()
    }

    /// Takes out the line `xdg-mime default` added.
    pub fn forget(list: &str) -> String {
        let ours = format!("{MIME}={NAME}");
        let keep = |l: &&str| l.trim().trim_end_matches(';') != ours;
        list.split_inclusive('\n').filter(keep).collect()
    }

    pub fn register(exe: &Path, on: bool) -> Result<(), String> {
        let apps = apps()?;
        write_to(&apps, exe, on)?;
        run("update-desktop-database", &[&apps.to_string_lossy()]);
        if on {
            if !run("xdg-mime", &["default", NAME, MIME]) {
                let _ = write_to(&apps, exe, false);
                return Err("Your desktop did not accept it (xdg-mime is needed).".into());
            }
        } else if let Some(p) = folder("XDG_CONFIG_HOME", ".config") {
            let p = p.join("mimeapps.list");
            if let Ok(old) = fs::read_to_string(&p) {
                let new = forget(&old);
                if new != old {
                    let _ = fs::write(&p, new);
                }
            }
        }
        Ok(())
    }

    pub fn registered(exe: &Path) -> bool {
        apps().is_ok_and(|a| is_ours(&a, exe))
    }
}
#[cfg(not(any(windows, target_os = "macos")))]
use desktop as system;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_round_trip() {
        for (address, link) in [
            ("203.0.113.7", "rust-ios://join/203.0.113.7:8518"),
            (" 203.0.113.7:9000 ", "rust-ios://join/203.0.113.7:9000"),
            ("Play.Example.org", "rust-ios://join/play.example.org:8518"),
            ("2001:db8::1", "rust-ios://join/[2001:db8::1]:8518"),
            ("[2001:db8::1]:9000", "rust-ios://join/[2001:db8::1]:9000"),
        ] {
            assert_eq!(make(address, 8518).as_deref(), Ok(link));
            let back = read(link).unwrap();
            assert_eq!(link, format!("{START}{back}"));
            assert!(is_link(link));
            // What browsers and chats may do to it.
            let changed = format!(" {}/\n", link.replace("rust-ios", "RUST-IOS"));
            assert_eq!(read(&changed).unwrap(), back);
        }
    }

    #[test]
    fn strange_links_are_refused() {
        for rest in [
            "",
            "/",
            "203.0.113.7",
            "203.0.113.7:",
            "203.0.113.7:80",
            "203.0.113.7:99999",
            "203.0.113.7:+8518",
            "203.0.113.7:8518/more",
            "203.0.113.7:8518//",
            "203.0.113.7:8518?x=1",
            "203.0.113.7:8518#x",
            "user@203.0.113.7:8518",
            "203.0.113.7%3A8518",
            "203.0.113.7:8518\" --other \"",
            "a b:8518",
            "a\nb:8518",
            "../../x:8518",
            "tcp://203.0.113.7:8518",
            "0.0.0.0:8518",
            "255.255.255.255:8518",
            "224.0.0.1:8518",
            "2130706433:8518",
            "0x7f.1:8518",
            "0x7f000001:8518",
            "127.1:8518",
            "a..b:8518",
            "-a.b:8518",
            ".:8518",
            "[::]:8518",
            "[ff02::1]:8518",
            "2001:db8::1",
            "[2001:db8::1]",
            "[x]:8518",
            "[]:8518",
            "\u{440}\u{430}.example:8518",
        ] {
            assert!(read(&format!("{START}{rest}")).is_err(), "{rest:?}");
        }
        let long = format!("{START}{}.example:8518", "a".repeat(60));
        assert!(read(&long).is_err());
        for t in [
            "",
            "rust-ios:",
            "rust-ios://start/203.0.113.7:8518",
            "\u{e9}",
        ] {
            assert!(read(t).is_err());
        }
        assert!(
            !is_link("rust-io")
                && !is_link("https://x")
                && !is_link("\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}")
        );
        if !net::local_only() {
            for host in ["127.0.0.1", "[::1]", "[::ffff:127.0.0.1]", "localhost"] {
                assert!(read(&format!("{START}{host}:8518")).is_err(), "{host}");
            }
        }
    }

    #[test]
    fn only_our_own_command_line_counts() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(from_args(&args(&["x", "--link", "y"])), Some("y"));
        for a in [
            &["x"][..],
            &["x", "--link"],
            &["x", "y"],
            &["x", "--link", "y", "z"],
        ] {
            assert_eq!(from_args(&args(a)), None);
        }
    }

    #[test]
    fn a_second_start_hands_its_link_over() {
        let dir = std::env::temp_dir().join(format!("links-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let link = "rust-ios://join/203.0.113.7:8518";
        let mut first = Door::new(&dir);
        assert!(!first.hand_over(link), "nobody else is open");
        let mut second = Door::new(&dir);
        assert!(!second.hand_over("rust-ios://join/junk"));
        assert!(second.hand_over(link));
        let now = |d: &mut Door| {
            d.looked = Instant::now() - Duration::from_secs(1);
            d.take()
        };
        assert_eq!(now(&mut second), None, "not for the one that left it");
        assert_eq!(now(&mut first).as_deref(), Some(link));
        assert_eq!(now(&mut first), None, "only once");
        fs::write(dir.join(INBOX), "x".repeat(5000)).unwrap();
        assert_eq!(now(&mut first), None);
        assert!(!dir.join(INBOX).exists());
        // The first one closes: the second takes over.
        drop(first);
        assert_eq!(now(&mut second), None);
        assert!(second.held.is_some());
        let c = Config {
            open: true,
            address: "203.0.113.7".into(),
        };
        assert!(!Config::load(&dir).open, "off until turned on");
        c.save(&dir).unwrap();
        assert_eq!(Config::load(&dir), c);
        drop(second);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// In a temporary folder: a test never registers anything.
    #[test]
    fn desktop_file_comes_and_goes() {
        let dir = std::env::temp_dir().join(format!("links-apps-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let exe = Path::new("/home/player/100% fun/touchHLE-launcher");
        let text = desktop::entry(exe).unwrap();
        assert!(text.contains("Exec=\"/home/player/100%% fun/touchHLE-launcher\" --link %u\n"));
        assert!(desktop::entry(Path::new("/x\nExec=evil")).is_err());
        assert!(desktop::entry(Path::new("/x\"y")).is_err());
        desktop::write_to(&dir, exe, true).unwrap();
        assert!(desktop::is_ours(&dir, exe));
        // Another copy of the launcher leaves it alone.
        let other = Path::new("/opt/launcher");
        desktop::write_to(&dir, other, false).unwrap();
        assert!(desktop::is_ours(&dir, exe) && !desktop::is_ours(&dir, other));
        desktop::write_to(&dir, exe, false).unwrap();
        assert!(!desktop::is_ours(&dir, exe));
        fs::remove_dir_all(&dir).unwrap();
        let list = "[Default Applications]\ntext/html=a.desktop\n\
                    x-scheme-handler/rust-ios=rust-ios-link.desktop\n";
        assert_eq!(
            desktop::forget(list),
            "[Default Applications]\ntext/html=a.desktop\n"
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_command_is_quoted() {
        let exe = Path::new(r"C:\My games\touchHLE-launcher.exe");
        assert_eq!(
            system::command(exe),
            r#""C:\My games\touchHLE-launcher.exe" --link "%1""#
        );
        assert!(!system::registered(exe));
    }
}
