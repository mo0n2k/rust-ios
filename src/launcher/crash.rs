/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Crash reporter: notices that the game (or, at the next start, the
//! launcher itself) crashed, says so in plain words, and builds a report the
//! player can copy or take to GitHub. Nothing is ever sent from here: the
//! button opens a filled-in page in the browser, and the player sends it.
//!
//! `redact.rs` takes private things out before a report is shown or saved.

mod redact;
mod report;
mod watch;

use crate::ui::*;
use crate::{App, Settings};
use redact::Redactor;
use report::{Facts, Report};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::ExitStatus;

pub use report::encode;
pub use watch::test_hook;

/// A launcher crash is written here and read at the next start.
const LAUNCHER_CRASH: &str = "launcher-crash.tmp";
const SCROLL_ID: u32 = 1960;

// ---------- what happened ----------

/// How the game's process ended.
#[derive(Clone, Copy, Debug, Default)]
struct Exit {
    code: Option<i32>,
    /// The signal that ended it (macOS and Linux).
    signal: Option<i32>,
}

impl From<ExitStatus> for Exit {
    fn from(s: ExitStatus) -> Exit {
        #[cfg(unix)]
        let signal = std::os::unix::process::ExitStatusExt::signal(&s);
        #[cfg(not(unix))]
        let signal = None;
        Exit {
            code: s.code(),
            signal,
        }
    }
}

impl Exit {
    fn text(&self) -> String {
        match (self.signal, self.code) {
            (Some(s), _) => format!("signal {s}"),
            // Windows errors are known by their hex code.
            (_, Some(c)) if c < 0 => format!("{:#010x}", c as u32),
            (_, Some(c)) => c.to_string(),
            _ => "unknown".into(),
        }
    }
}

/// Says in one line what went wrong, or None when the game ended normally.
/// `stopped`: the player pressed Stop game.
fn what_happened(exit: Exit, log: &str, stopped: bool) -> Option<String> {
    if stopped || exit.code == Some(0) {
        return None;
    }
    // Something may still go wrong while closing, but the player asked for it.
    if log.contains("User requested quit, exiting.") {
        return None;
    }
    let panicked = log.contains("panicked at");
    let failed = log.lines().any(|l| l.starts_with("Error: "));
    let out_of_memory = log.contains("memory allocation of");
    let ran_out = "The computer ran out of memory for the game.";
    let aborted = "The emulator hit a serious error and shut itself down.";
    let crashed = "The emulator itself crashed.";
    if let Some(s) = exit.signal {
        return Some(
            match s {
                // Asked to end: logging out, Ctrl+C, `kill`.
                1 | 2 | 15 => return None,
                // Force Quit on macOS. On Linux it is also how the system
                // ends a program that uses too much memory.
                9 if cfg!(target_os = "macos") => return None,
                9 => "The system stopped the game, usually because memory ran out.",
                _ if out_of_memory => ran_out,
                6 => aborted,
                _ => crashed,
            }
            .into(),
        );
    }
    Some(match exit.code? as u32 {
        // Ctrl+C, logging out or shutting down.
        0xC000_013A | 0x4001_0004 | 0xC000_026B => return None,
        _ if out_of_memory => ran_out.into(),
        0xC000_0135 | 0xC000_0139 | 0xC000_007B | 127 => {
            "The game could not start: a system file it needs is missing.".into()
        }
        _ if panicked => "The emulator hit an error it could not recover from.".into(),
        0xC000_0409 | 3 => aborted.into(),
        0xC000_0000.. => crashed.into(),
        _ if failed => "The game could not start.".into(),
        // Ended from Task Manager: that leaves code 1 and nothing in the log.
        1 if cfg!(windows) && !log.contains("App called exit()") => return None,
        _ => format!("The game closed by itself with error {}.", exit.text()),
    })
}

/// Known causes: any of the texts in the log or the exit code, and the fix.
const FIXES: &[(&[&str], &str)] = &[
    (
        &[
            "Could not open app bundle",
            "Application bundle error",
            "is not a directory or an IPA file",
        ],
        "The game file is missing or damaged. Copy your Spice Bandits 1.14 IPA into the games folder again.",
    ),
    (
        &[
            "The executable is encrypted",
            "Executable is not for an ARM CPU",
            "Executable is not 32-bit",
            "No supported architecture in the fat binary",
            "patch: unexpected code, not applied",
        ],
        "This is not the stock Spice Bandits 1.14 IPA. Help > Bring your own IPA shows how to check yours.",
    ),
    (
        &["Couldn't create OpenGL ES 1.1 context"],
        "The graphics driver is too old: the game needs OpenGL 2.1. Install the newest driver for your graphics card.",
    ),
    (
        &["memory allocation of", "exit code signal 9"],
        "Close other programs, or lower HD rendering and Texture upscaling on the Settings page.",
    ),
    (
        &["Could not find large enough chunk to"],
        "The game filled its own memory, which can happen after a long session. Start it again.",
    ),
    (
        &["Could not open OpenAL device", "Could not open OpenAL context"],
        "No sound output was found. Connect or switch on speakers or headphones, then start the game again.",
    ),
    (
        &[
            "bundled font file",
            "This might indicate that files needed by touchHLE are missing",
        ],
        "Some of the launcher's files are missing or damaged. Unpack the whole download again into the same folder.",
    ),
    (
        &[
            "Could not create documents",
            "Could not create cache",
            "panicked at src\\log.rs",
            "panicked at src/log.rs",
        ],
        "The launcher's folder can't be written to. Move it somewhere like your Documents folder, and check the disk isn't full.",
    ),
    (
        &[
            "exit code 127",
            "exit code 0xc0000135",
            "exit code 0xc0000139",
            "exit code 0xc000007b",
        ],
        "Unpack the whole download again, and install your system's updates.",
    ),
    (
        // A message sent to a freed or class-less object: always an emulator bug.
        &["orig_class != nil"],
        "This is a bug in the launcher, not your PC. Please send a report with Report on GitHub.",
    ),
    (
        &["exit code 0xc0000005", "exit code signal 11"],
        "Turn off overlays such as RivaTuner, Steam or Discord, and update your graphics driver.",
    ),
    (
        &["Terminating app due to uncaught exception"],
        "If it happens every time, go back to an earlier save: Debug > Restore newest backup.",
    ),
];

fn likely_fix(log: &str, exit: Exit) -> Option<&'static str> {
    let exit = format!("exit code {}", exit.text());
    let fits = |sign: &&str| {
        if sign.starts_with("exit code") {
            **sign == exit
        } else {
            log.contains(*sign)
        }
    };
    FIXES
        .iter()
        .find(|(signs, _)| signs.iter().any(fits))
        .map(|(_, fix)| *fix)
}

/// The log's start and end: with Diagnostics logging it can be very large.
fn read_log(path: &Path) -> String {
    const HEAD: u64 = 64 * 1024;
    const TAIL: u64 = 1024 * 1024;
    let read = || -> std::io::Result<String> {
        let mut f = fs::File::open(path)?;
        let len = f.metadata()?.len();
        let mut buf = Vec::new();
        if len <= HEAD + TAIL {
            f.read_to_end(&mut buf)?;
            return Ok(String::from_utf8_lossy(&buf).into_owned());
        }
        (&mut f).take(HEAD).read_to_end(&mut buf)?;
        let head = String::from_utf8_lossy(&buf).into_owned();
        buf.clear();
        f.seek(SeekFrom::Start(len - TAIL))?;
        f.read_to_end(&mut buf)?;
        let tail = String::from_utf8_lossy(&buf);
        // Never half a line: half a private path would not be recognised.
        let head = head.rsplit_once('\n').map_or("", |(h, _)| h);
        let tail = tail.split_once('\n').map_or("", |(_, t)| t);
        Ok(format!("{head}\n[...]\n{tail}"))
    };
    read().unwrap_or_default()
}

// ---------- in the launcher ----------

/// The game being played.
struct Run {
    log: PathBuf,
    about: String,
    /// The name used and address joined, from the multiplayer page.
    words: Vec<String>,
    stopped: bool,
}

struct Popup {
    title: String,
    what: String,
    fix: Option<&'static str>,
    report: Report,
    dir: PathBuf,
    /// The report as it fits the window; made on the first draw.
    lines: Vec<String>,
    note: Option<(bool, &'static str)>,
}

#[derive(Default)]
pub struct State {
    run: Option<Run>,
    popup: Option<Popup>,
    /// Bring a minimised launcher back: there is something to read.
    pub raise: bool,
}

impl State {
    pub fn open(&self) -> bool {
        self.popup.is_some()
    }

    /// The game has started and writes to `log`.
    pub fn game_started(&mut self, log: &Path, settings: &Settings, mp: &[(&'static str, String)]) {
        self.run = Some(Run {
            log: log.to_path_buf(),
            about: report::about(settings),
            words: mp
                .iter()
                .filter(|(k, _)| matches!(*k, "TOUCHHLE_MP_JOIN" | "TOUCHHLE_MP_NAME"))
                .map(|(_, v)| v.clone())
                .collect(),
            stopped: false,
        });
    }

    /// The player pressed Stop game.
    pub fn stop_pressed(&mut self) {
        if let Some(r) = &mut self.run {
            r.stopped = true;
        }
    }

    fn show(&mut self, facts: &Facts, redactor: Redactor, dir: PathBuf) {
        let report = report::build(facts, redactor);
        report::save(&dir, &report.text);
        self.popup = Some(Popup {
            title: format!("{} crashed", facts.who),
            what: facts.what.to_string(),
            fix: facts.fix,
            report,
            dir,
            lines: Vec::new(),
            note: None,
        });
        self.raise = true;
    }
}

/// Puts `text` on the clipboard; false when that fails.
/// Test hook: TOUCHHLE_LAUNCHER_COPY_LOG=<file> writes it there instead.
fn copy(text: &str) -> bool {
    if let Some(f) = std::env::var_os("TOUCHHLE_LAUNCHER_COPY_LOG") {
        return fs::write(f, text).is_ok();
    }
    let Ok(c) = std::ffi::CString::new(text) else {
        return false;
    };
    // SAFETY: a valid C string, and SDL's video runs as long as the window.
    unsafe { sdl2::sys::SDL_SetClipboardText(c.as_ptr()) == 0 }
}

/// Breaks `text` into lines at most `w` pixels wide, so all of it can be read.
fn wrap(c: &Canvas, text: &str, size: f32, w: i32) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.replace('\t', "    ");
        let mut rest = line.as_str();
        while c.text_width(size, rest, false) > w {
            // The most characters that fit, then back to a space if it's near.
            let ends: Vec<usize> = rest.char_indices().map(|(i, _)| i).skip(1).collect();
            if ends.is_empty() {
                break;
            }
            let fits = ends.partition_point(|&i| c.text_width(size, &rest[..i], false) <= w);
            let cut = ends[fits.max(1) - 1];
            let cut = match rest[..cut].rfind(' ') {
                Some(s) if s > cut / 2 => s + 1,
                _ => cut,
            };
            out.push(rest[..cut].trim_end().to_string());
            rest = &rest[cut..];
        }
        out.push(rest.to_string());
    }
    out
}

impl App {
    fn redactor(&self, extra: &[String]) -> Redactor {
        let (homes, mut words) = report::identity();
        words.extend(extra.iter().cloned());
        words.extend(self.save_info.iter().map(|i| i.name.clone()));
        words.extend(self.prof_names.iter().cloned());
        words.extend(crate::multiplayer::private_words(&self.base));
        words.extend(crate::real_friends::private_words(&self.base));
        words.extend(crate::links::private_words(&self.base));
        Redactor::new(&self.base, &homes, &words)
    }

    /// Call at start: reports a crash of the launcher's last run, and keeps
    /// an eye on this one.
    pub fn check_launcher_crash(&mut self) {
        let dir = self.base.join(&self.settings.log_dir);
        let _ = fs::create_dir_all(&dir);
        let file = dir.join(LAUNCHER_CRASH);
        if let Ok(log) = fs::read(&file) {
            let _ = fs::remove_file(&file);
            let facts = Facts {
                who: "The launcher",
                what: "It hit an error last time and had to close.",
                fix: None,
                exit: "unknown".into(),
                about: &report::about(&self.settings),
                log: &String::from_utf8_lossy(&log),
            };
            let redactor = self.redactor(&[]);
            self.crash.show(&facts, redactor, dir);
        }
        watch::start(file);
    }

    /// The game ended. Opens the popup and returns true if that was a crash.
    pub fn game_ended(&mut self, status: ExitStatus, name: &str) -> bool {
        let Some(run) = self.crash.run.take() else {
            return false;
        };
        let exit = Exit::from(status);
        let log = if status.success() {
            String::new()
        } else {
            read_log(&run.log)
        };
        let Some(what) = what_happened(exit, &log, run.stopped) else {
            return false;
        };
        let facts = Facts {
            who: name,
            what: &what,
            fix: likely_fix(&log, exit),
            exit: exit.text(),
            about: &run.about,
            log: &log,
        };
        let redactor = self.redactor(&run.words);
        let dir = run.log.parent().map(Path::to_path_buf).unwrap_or_default();
        self.crash.show(&facts, redactor, dir);
        true
    }

    pub fn draw_crash(&mut self, ui: &mut Ui) {
        const NO_COPY: (bool, &str) = (
            false,
            "Could not copy it. The report is also in the logs folder, as the newest crash file.",
        );
        let Some(p) = &mut self.crash.popup else {
            return;
        };
        let (w, h) = (crate::W as i32, crate::H as i32);
        ui.canvas.glass_window(0, 0, w, h, crate::PANEL_R, 0);
        let (pw, ph) = (720, 600);
        let (x, y) = ((w - pw) / 2, (h - ph) / 2);
        let (ix, iw) = (x + 24, pw - 48);
        ui.canvas.round_rect(x, y, pw, ph, 14, popup_bg());
        ui.canvas.text(ix, y + 22, 18.0, text_col(), &p.title, true);
        ui.canvas.text(ix, y + 54, 14.0, text_col(), &p.what, false);
        let mut ty = y + 82;
        let advice = match p.fix {
            Some(fix) => format!("Likely fix: {fix}"),
            None => "There is no known fix for this yet. A report helps to get it fixed.".into(),
        };
        for l in wrap(&ui.canvas, &advice, 13.0, iw) {
            ui.canvas.text(ix, ty, 13.0, muted(), &l, false);
            ty += 20;
        }

        // The whole report, exactly as it would be shared.
        ty += 8;
        ui.canvas
            .text(ix, ty, 12.0, section_col(), "The report", true);
        ui.canvas.text(
            ix + 76,
            ty,
            12.0,
            muted(),
            "Names, folders and addresses are taken out. Nothing is sent unless you do it.",
            false,
        );
        ty += 22;
        const LH: i32 = 16;
        let bh = y + ph - 100 - ty;
        ui.canvas.round_rect(ix, ty, iw, bh, 8, field());
        if p.lines.is_empty() {
            p.lines = wrap(&ui.canvas, &p.report.text, 11.0, iw - 40);
        }
        let content = p.lines.len() as i32 * LH + 16;
        let off = ui.scroll_area(SCROLL_ID, ix, ty + 1, iw, bh - 2, content);
        for (i, l) in p.lines.iter().enumerate() {
            let ly = ty + 9 + i as i32 * LH - off;
            if ly > ty - LH && ly < ty + bh {
                ui.canvas.text_raw(ix + 12, ly, 11.0, text_col(), l, false);
            }
        }
        ui.end_scroll_area();

        if let Some((ok, note)) = p.note {
            let ny = y + ph - 84;
            let col = if ok { GOOD } else { BAD };
            ui.canvas.circle(ix as f32 + 4.0, ny as f32 + 8.0, 3.5, col);
            ui.canvas.text(ix + 14, ny, 13.0, muted(), note, false);
        }
        let by = y + ph - 54;
        if ui.pill(ix, by, 160, 34, "Report on GitHub", accent()) {
            p.note = Some(if copy(&p.report.text) {
                (
                    true,
                    "The report is copied. Paste it into the page that opened, then submit it there.",
                )
            } else {
                NO_COPY
            });
            crate::assets::open_url(&p.report.url);
        }
        if ui.pill(ix + 172, by, 120, 34, "Copy report", control()) {
            p.note = Some(if copy(&p.report.text) {
                (true, "Copied.")
            } else {
                NO_COPY
            });
        }
        if ui.pill(ix + 304, by, 150, 34, "Open logs folder", control()) {
            crate::save::open(&p.dir);
        }
        if ui.escape || ui.pill(ix + iw - 100, by, 100, 34, "Close", control()) {
            self.crash.popup = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exit(code: i64) -> Exit {
        Exit {
            code: Some(code as i32),
            signal: None,
        }
    }

    fn signal(s: i32) -> Exit {
        Exit {
            code: None,
            signal: Some(s),
        }
    }

    const PANIC: &str = "\nthread 'main' (1) panicked at src\\a.rs:1:2:\nboom\n";

    #[test]
    fn normal_ends_are_not_crashes() {
        assert!(what_happened(exit(0), "", false).is_none());
        // Stop game ends the process with an error code on every system.
        assert!(what_happened(exit(1), PANIC, true).is_none());
        assert!(what_happened(signal(9), "", true).is_none());
        // Closed by the player, even if closing went wrong.
        let closed = format!("User requested quit, exiting.\n{PANIC}");
        assert!(what_happened(exit(101), &closed, false).is_none());
        // Logging out and Ctrl+C.
        for code in [0xC000_013A, 0x4001_0004, 0xC000_026B] {
            assert!(what_happened(exit(code), "", false).is_none());
        }
        for s in [1, 2, 15] {
            assert!(what_happened(signal(s), "", false).is_none());
        }
        #[cfg(windows)]
        assert!(what_happened(exit(1), "some log\n", false).is_none());
    }

    #[test]
    fn crashes_are_noticed() {
        let is = |e: Exit, log: &str, text: &str| {
            let got = what_happened(e, log, false).expect("a crash");
            assert!(got.contains(text), "{got}");
        };
        is(exit(101), PANIC, "could not recover");
        is(exit(0xC000_0409), PANIC, "could not recover");
        is(
            exit(1),
            "Error: \"Could not open app bundle: x\"\n",
            "could not start",
        );
        is(exit(1), "App called exit(), exiting.\n", "error 1");
        is(exit(7), "", "error 7");
        is(exit(0xC000_0005), "", "itself crashed");
        is(exit(0xC000_0409), "", "serious error");
        is(
            exit(0xC000_0409),
            "memory allocation of 99 bytes failed\n",
            "memory",
        );
        is(exit(0xC000_0135), "", "missing");
        is(signal(6), "", "serious");
        is(signal(11), "", "itself crashed");
    }

    #[test]
    fn fixes_match_the_emulators_own_messages() {
        let fix = |log: &str| likely_fix(log, exit(101)).unwrap_or("");
        assert!(fix("Error: \"Could not open app bundle: x\"").contains("missing or damaged"));
        assert!(fix("The executable is encrypted. touchHLE can't").contains("stock"));
        assert!(fix("Couldn't create OpenGL ES 1.1 context!").contains("driver"));
        assert!(fix("memory allocation of 5 bytes failed").contains("Close other"));
        assert_eq!(fix("called `Option::unwrap()` on a `None` value"), "");
        let freed =
            "panicked at src\\objc\\messages.rs:222:5:\nassertion failed: orig_class != nil";
        assert!(likely_fix(freed, exit(0xC000_0005))
            .unwrap()
            .contains("bug in the launcher"));
        let fix = |code: i64| likely_fix("", exit(code)).unwrap_or("");
        assert!(fix(0xC000_0005).contains("overlays"));
        assert!(fix(127).contains("Unpack"));
        assert_eq!(fix(12), "");
        // The texts that come from the emulator must still be in its code.
        let src = [
            include_str!("../lib.rs"),
            include_str!("../mach_o.rs"),
            include_str!("../environment.rs"),
            include_str!("../gles.rs"),
            include_str!("../mem.rs"),
            include_str!("../audio/openal.rs"),
            include_str!("../font.rs"),
            include_str!("../fs.rs"),
            include_str!("../fs/bundle.rs"),
            include_str!("../frameworks/foundation/ns_assertion_handler.rs"),
            include_str!("../objc/messages.rs"),
        ];
        for sign in FIXES.iter().flat_map(|(signs, _)| *signs) {
            let outside = ["exit code", "memory allocation", "panicked at"];
            if !outside.iter().any(|o| sign.starts_with(o)) {
                assert!(src.iter().any(|s| s.contains(sign)), "{sign:?} is gone");
            }
        }
    }

    #[test]
    fn a_huge_log_is_read_from_both_ends() {
        let path = std::env::temp_dir().join(format!("spice-crash-log-{}", std::process::id()));
        let line = "D:\\wandaz\\some\\file.txt was opened\n";
        fs::write(&path, format!("first\n{}last\n", line.repeat(60_000))).unwrap();
        let log = read_log(&path);
        let _ = fs::remove_file(&path);
        assert!(log.starts_with("first\n") && log.ends_with("last\n"));
        assert!(log.len() < 1_200_000);
        for l in log.lines() {
            assert!(
                ["first", "last", "[...]", line.trim_end()].contains(&l),
                "{l}"
            );
        }
    }
}
