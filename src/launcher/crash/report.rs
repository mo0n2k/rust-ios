/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The text of a crash report, the GitHub link that goes with it, and the
//! few facts about this computer that help.

use super::redact::Redactor;
use crate::Settings;
use std::fs;
use std::path::{Path, PathBuf};

const NEW_ISSUE: &str = "https://github.com/mo0n2k/rust-ios/issues/new?template=crash.yml";
/// Reports kept in the logs folder.
const KEEP: usize = 5;
/// Windows passes a link on to the browser as a command line, which gets
/// unreliable past about 2000 characters.
const MAX_URL: usize = 1800;
/// GitHub takes at most 65536 characters in an issue.
const MAX_REPORT: usize = 58_000;
/// Lines shown of the error and of the log before it.
const ERROR_LINES: usize = 220;
const LOG_LINES: usize = 200;

/// Everything known about a crash, before anything private is taken out.
pub struct Facts<'a> {
    /// "Spice Bandits" or "The launcher".
    pub who: &'a str,
    pub what: &'a str,
    pub fix: Option<&'static str>,
    pub exit: String,
    /// Settings and patches, one per line.
    pub about: &'a str,
    pub log: &'a str,
}

pub struct Report {
    pub text: String,
    /// GitHub's new-issue page with the start filled in.
    pub url: String,
}

/// Splits a log at the first error of the main thread: what came before it,
/// and the error with its backtrace and register dump.
fn split_error(log: &str) -> (&str, &str) {
    let mut at = 0;
    let mut other = None;
    for line in log.split_inclusive('\n') {
        if line.starts_with("thread '") && line.contains("panicked at") {
            if line.starts_with("thread 'main'") {
                return log.split_at(at);
            }
            other.get_or_insert(at);
        } else if line.starts_with("Error: ") || line.starts_with("memory allocation of") {
            return log.split_at(other.unwrap_or(at));
        }
        at += line.len();
    }
    log.split_at(other.unwrap_or(log.len()))
}

/// The error in one line: its message and where in the code it happened.
fn error_line(error: &str) -> String {
    let mut lines = error.lines();
    let first = lines.next().unwrap_or("");
    match first.split_once("panicked at ") {
        Some((_, place)) => {
            let msg = lines.next().unwrap_or("");
            let place = place.trim_end_matches(':').replace('\\', "/");
            format!("{msg} ({place})")
        }
        None => first.trim_start_matches("Error: ").trim_matches('"').into(),
    }
}

fn shorten(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max.saturating_sub(3)).collect();
    format!("{}...", cut.trim_end())
}

pub fn build(facts: &Facts, mut redactor: Redactor) -> Report {
    let log = facts.log.replace(['\r', '\0'], "");
    redactor.learn(&log);
    // Pick whole lines, clean them, and only then cut to size: half a name
    // would no longer be recognised.
    let (before, error) = split_error(&log);
    let skip = before.lines().count().saturating_sub(LOG_LINES);
    let before: String = before.split_inclusive('\n').skip(skip).collect();
    let error: String = error.split_inclusive('\n').take(ERROR_LINES).collect();
    let before = redactor.clean(&before);
    let error = redactor.clean(&error);
    let summary = error_line(&error);
    let find = |key: &str| {
        log.lines()
            .find_map(|l| l.split_once(key).map(|(_, v)| redactor.clean(v.trim())))
    };
    let system = system_name();
    let graphics = find("Driver info: ").unwrap_or_else(|| "not in the log".into());
    let mut text = format!(
        "Spice Launcher crash report\n\nWhat happened: {} crashed. {}\n",
        facts.who, facts.what
    );
    if !summary.is_empty() {
        text += &format!("Error: {}\n", shorten(&summary, 400));
    }
    if let Some(fix) = facts.fix {
        text += &format!("Suggested fix: {fix}\n");
    }
    text += &format!(
        "Exit code: {}\n\nLauncher: {}\nSystem: {system}\nCPU: {}\nGraphics: {graphics}\n",
        facts.exit,
        touchHLE::VERSION.trim(),
        cpu_name(),
    );
    if let Some(v) = find("- Version: ") {
        text += &format!("Game version: {v}\n");
    }
    text += facts.about;
    for (role, what) in [("Host {", "hosting"), ("Client {", "joined a game")] {
        if log.contains(&format!("Multiplayer: {role}")) {
            text += &format!("Multiplayer: {what}\n");
        }
    }
    // Turns the addresses in the backtrace into function names.
    if let Some(v) = find("Code address: ") {
        text += &format!("Code address: {v}\n");
    }

    let tidy = |part: &str| -> Vec<String> {
        let lines = part.trim_matches('\n').lines();
        lines.map(|l| shorten(l, 600)).collect()
    };
    let error = tidy(&error).join("\n");
    if !error.is_empty() {
        text += &format!("\n----- Error -----\n{}\n", shorten(&error, MAX_REPORT / 2));
    }
    // The newest lines that still fit.
    let mut lines = tidy(&before);
    let mut room = MAX_REPORT.saturating_sub(text.chars().count());
    let mut keep = 0;
    for l in lines.iter().rev() {
        let n = l.chars().count() + 1;
        if n > room {
            break;
        }
        room -= n;
        keep += 1;
    }
    let lines = lines.split_off(lines.len() - keep);
    if !lines.is_empty() {
        let title = if error.is_empty() {
            "Log"
        } else {
            "Log before that"
        };
        text += &format!("\n----- {title} -----\n{}\n", lines.join("\n"));
    }

    let reason = if summary.is_empty() {
        facts.what
    } else {
        &summary
    };
    let intro = format!(
        "{} crashed. {}\nError: {}\nLauncher: {}\nSystem: {system}\nGraphics: {}\n",
        facts.who,
        facts.what,
        shorten(
            &if summary.is_empty() {
                facts.exit.clone()
            } else {
                summary.clone()
            },
            300
        ),
        touchHLE::VERSION.trim(),
        shorten(&graphics, 120),
    );
    // Once more over what is really shown and shared.
    Report {
        text: redactor.clean(&text),
        url: issue_url(
            &redactor.clean(&format!("Crash: {}", shorten(reason, 100))),
            &redactor.clean(&intro),
        ),
    }
}

/// Percent-encodes everything but letters, digits and `-_.~`.
pub fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

/// GitHub's new-issue page with the title and the first field filled in.
fn issue_url(title: &str, summary: &str) -> String {
    let mut url = format!("{NEW_ISSUE}&title=");
    let add = |url: &mut String, text: &str, max: usize| {
        for c in text.chars() {
            let e = encode(c.encode_utf8(&mut [0; 4]));
            if url.len() + e.len() > max {
                break;
            }
            *url += &e;
        }
    };
    add(&mut url, title, MAX_URL / 2);
    url += "&summary=";
    add(&mut url, summary, MAX_URL);
    url
}

fn is_report(name: &str) -> bool {
    name.strip_prefix("crash-")
        .and_then(|n| n.strip_suffix(".txt"))
        .is_some_and(|n| n.len() == 15 && n.bytes().all(|b| b.is_ascii_digit() || b == b'-'))
}

/// Saves the report and deletes the oldest ones over the limit.
pub fn save(dir: &Path, text: &str) -> Option<PathBuf> {
    let path = dir.join(format!("crash-{}.txt", crate::save::local_stamp()));
    fs::write(&path, text).ok()?;
    let mut old: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| is_report(&e.file_name().to_string_lossy()))
        .map(|e| e.path())
        .collect();
    old.sort();
    let extra = old.len().saturating_sub(KEEP);
    for p in &old[..extra] {
        let _ = fs::remove_file(p);
    }
    Some(path)
}

/// The settings that can matter for a crash. Picked one by one, so a new
/// setting never gets into reports by accident.
pub fn about(s: &Settings) -> String {
    let on = |b: bool| if b { "on" } else { "off" };
    let patches: Vec<&str> = [
        (s.no_ads, "No ads"),
        (s.skip_intro, "Skip intro movies"),
        (s.unlimited_money, "Unlimited money"),
        (s.unlimited_spells, "Unlimited spells"),
        (s.all_waves, "Play every wave"),
        (s.infinite_range, "Infinite tower range"),
        (s.art_2017, "2017 menu art"),
        (s.offline_fix, "Offline fix"),
        (s.local_server, "Offline levelling"),
        (s.fake_online, "Fake online counts"),
        (s.fake_friends, "Fake friends"),
        (s.diagnostics, "Diagnostics logging"),
    ]
    .iter()
    .filter_map(|(on, name)| on.then_some(*name))
    .collect();
    format!(
        "Settings: HD {}x, texture upscaling {}, window {}, full screen {}, stretch {}, fps limit {}, overlay level {}\n\
         Patches on: {}\n",
        s.render_scale,
        s.texture_upscale,
        s.resolution,
        on(s.fullscreen),
        on(s.stretch),
        s.fps_limit,
        s.fps_level,
        if patches.is_empty() { "none".into() } else { patches.join(", ") },
    )
}

// ---------- this computer ----------

#[cfg(unix)]
fn ask(cmd: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new(cmd).args(args).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !text.is_empty()).then_some(text)
}

fn system_name() -> String {
    let arch = std::env::consts::ARCH;
    #[cfg(windows)]
    {
        #[repr(C)]
        struct OsVersion {
            size: u32,
            major: u32,
            minor: u32,
            build: u32,
            platform: u32,
            service_pack: [u16; 128],
        }
        #[link(name = "ntdll")]
        extern "system" {
            fn RtlGetVersion(v: *mut OsVersion) -> i32;
        }
        let mut v = OsVersion {
            size: std::mem::size_of::<OsVersion>() as u32,
            major: 0,
            minor: 0,
            build: 0,
            platform: 0,
            service_pack: [0; 128],
        };
        // SAFETY: fills in the struct, whose size it is told.
        unsafe { RtlGetVersion(&mut v) };
        let name = if v.build >= 22000 { 11 } else { v.major };
        format!(
            "Windows {name} ({}.{}.{}) {arch}",
            v.major, v.minor, v.build
        )
    }
    #[cfg(target_os = "macos")]
    {
        let v = ask("sw_vers", &["-productVersion"]).unwrap_or_default();
        format!("macOS {v} {arch}")
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let text = fs::read_to_string("/etc/os-release").unwrap_or_default();
        let name = text
            .lines()
            .find_map(|l| l.strip_prefix("PRETTY_NAME="))
            .map_or("Linux", |n| n.trim_matches('"'))
            .to_string();
        let kernel = ask("uname", &["-r"]).unwrap_or_default();
        format!("{name} (Linux {kernel}) {arch}")
    }
}

fn cpu_name() -> String {
    #[cfg(target_arch = "x86_64")]
    {
        // Newer Rust versions made cpuid a safe function.
        #[allow(unused_unsafe)]
        // SAFETY: every 64-bit x86 CPU has cpuid.
        let id = |leaf| unsafe { std::arch::x86_64::__cpuid(leaf) };
        if id(0x8000_0000).eax >= 0x8000_0004 {
            let mut name = Vec::new();
            for leaf in 0x8000_0002..=0x8000_0004u32 {
                let r = id(leaf);
                for x in [r.eax, r.ebx, r.ecx, r.edx] {
                    name.extend(x.to_le_bytes());
                }
            }
            let name = String::from_utf8_lossy(&name).replace('\0', "");
            return name.split_whitespace().collect::<Vec<_>>().join(" ");
        }
    }
    #[cfg(target_os = "macos")]
    if let Some(n) = ask("sysctl", &["-n", "machdep.cpu.brand_string"]) {
        return n;
    }
    #[allow(unreachable_code)]
    std::env::consts::ARCH.into()
}

/// This account's home folders, and the names of the user and computer.
pub fn identity() -> (Vec<PathBuf>, Vec<String>) {
    let homes = ["USERPROFILE", "HOME"]
        .iter()
        .filter_map(std::env::var_os)
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .collect();
    #[allow(unused_mut)]
    let mut names: Vec<String> = [
        "USERNAME",
        "USER",
        "LOGNAME",
        "COMPUTERNAME",
        "USERDOMAIN",
        "HOSTNAME",
    ]
    .iter()
    .filter_map(|k| std::env::var(k).ok())
    .collect();
    #[cfg(unix)]
    {
        let mut buf = [0u8; 256];
        // SAFETY: writes at most the given length.
        if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len() - 1) } == 0 {
            let name = String::from_utf8_lossy(&buf);
            let name = name.trim_end_matches('\0');
            names.extend(name.split('.').next().map(String::from));
            names.push(name.to_string());
        }
    }
    // The name shown in Finder, such as "Someone's MacBook".
    #[cfg(target_os = "macos")]
    names.extend(ask("scutil", &["--get", "ComputerName"]));
    (homes, names)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "@U" stands for the Users folder: the pre-push hook looks for real
    /// home folders, and these made-up ones would stop a push.
    fn sample(log: &str) -> Report {
        let users = |s: &str| s.replace("@U", "Users");
        let facts = Facts {
            who: "Spice Bandits",
            what: "It broke.",
            fix: None,
            exit: "101".into(),
            about: &about(&Settings::default()),
            log: &users(log),
        };
        let r = Redactor::new(
            Path::new(&users(r"C:\@U\wandaz\Spice")),
            &[PathBuf::from(users(r"C:\@U\wandaz"))],
            &["wandaz".into(), "Kikimora".into()],
        );
        build(&facts, r)
    }

    #[test]
    fn a_report_has_what_is_needed_and_nothing_private() {
        let log =
            "touchHLE v1\n- Version: 1.14\ntouchHLE::window: Driver info: OpenGL 4.6 / ACME\n\
            opened C:\\@U\\wandaz\\Spice\\x.ipa from 10.0.0.7\n\
            \n\
            thread 'main' (4580) panicked at src\\objc\\objects.rs:269:77:\n\
            Kikimora broke C:\\@U\\wandaz\\b.txt\n\
            stack backtrace:\n   0: some::function\n";
        let r = sample(log);
        for has in [
            "Error: <hidden> broke <home>\\b.txt (src/objc/objects.rs:269:77)",
            "Graphics: OpenGL 4.6 / ACME",
            "Game version: 1.14",
            "Patches on: No ads, Skip intro movies, Offline fix, Offline levelling",
            "some::function",
            "opened <launcher folder>\\x.ipa from <address>",
            touchHLE::VERSION.trim(),
        ] {
            assert!(r.text.contains(has), "{has:?} missing in:\n{}", r.text);
        }
        for t in [&r.text, &r.url] {
            let t = t.to_lowercase();
            assert!(!t.contains("wandaz") && !t.contains("kikimora") && !t.contains("10.0.0.7"));
        }
        let error = r.text.find("----- Error").unwrap();
        assert!(error < r.text.find("----- Log before").unwrap());
    }

    #[test]
    fn long_logs_stay_within_the_limits() {
        // Names near a cut must not survive in part.
        let line = format!(
            "{}Kikimora ünï\u{1f600} {}\n",
            "x ".repeat(280),
            "y".repeat(700)
        );
        let log = format!(
            "{}\nthread 'main' panicked at src/a.rs:1:1:\n{}\n{}",
            line.repeat(400),
            "Kikimora \u{1f600}&?=# ".repeat(300),
            line.repeat(400)
        );
        let r = sample(&log);
        let n = r.text.chars().count();
        assert!((50_000..60_000).contains(&n), "{n}");
        assert!(!r.text.to_lowercase().contains("kiki"));
        assert!(r.url.len() <= MAX_URL, "{}", r.url.len());
        assert!(r.url.starts_with(NEW_ISSUE) && r.url.contains("&title=Crash%3A%20"));
        assert!(!r.url.contains([' ', '\n', '"', '#']));
        // No half character at the end of either field.
        for field in r.url.split('&').skip(1) {
            let mut bytes = Vec::new();
            for (i, p) in field.split('%').enumerate() {
                let rest = if i == 0 {
                    p
                } else {
                    bytes.push(u8::from_str_radix(&p[..2], 16).unwrap());
                    &p[2..]
                };
                bytes.extend(rest.bytes());
            }
            assert!(String::from_utf8(bytes).is_ok());
        }
    }

    #[test]
    fn only_the_newest_reports_are_kept() {
        let dir = std::env::temp_dir().join(format!("spice-crash-keep-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for i in 0..8 {
            fs::write(dir.join(format!("crash-2020010{i}-000000.txt")), "old").unwrap();
        }
        for other in ["crash-notes.txt", "play-20200101-000000.log"] {
            fs::write(dir.join(other), "mine").unwrap();
        }
        let new = save(&dir, "new").unwrap();
        let mut left: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| is_report(n))
            .collect();
        left.sort();
        assert_eq!(left.len(), KEEP);
        assert_eq!(left[0], "crash-20200104-000000.txt");
        assert_eq!(left[KEEP - 1].as_str(), new.file_name().unwrap());
        for other in ["crash-notes.txt", "play-20200101-000000.log"] {
            assert!(dir.join(other).exists());
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn this_computer_is_described() {
        assert!(system_name().contains(std::env::consts::ARCH));
        assert!(!cpu_name().is_empty());
        identity();
    }
}
