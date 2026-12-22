/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Logging and terminal output macros.

use std::fs::File;
use std::sync::LazyLock;

/// Get a handle to the log file. This is only for use by logging macros!
///
/// All the logging macros print to stderr or (on Android) logcat, but this
/// is not convenient for users who aren't accustomed to command-line tools or
/// who don't have access to ADB, so we also write to a log file.
/// With TOUCHHLE_LOG_TIME set, each log line starts with the milliseconds
/// since start (for finding slow spots).
pub fn time_prefix() -> String {
    static START: LazyLock<Option<std::time::Instant>> =
        LazyLock::new(|| std::env::var_os("TOUCHHLE_LOG_TIME").map(|_| std::time::Instant::now()));
    match *START {
        Some(t) => format!("[{:>7}] ", t.elapsed().as_millis()),
        None => String::new(),
    }
}

pub fn get_log_file() -> &'static File {
    static LOG_FILE: LazyLock<File> = LazyLock::new(|| {
        File::create(crate::paths::user_data_base_path().join("touchHLE_log.txt")).unwrap()
    });

    &LOG_FILE
}

/// Players post their logs, and paths in them show the name of their computer
/// account: write the home folder as `~`.
pub fn hide_home(text: String) -> String {
    static HOMES: LazyLock<Vec<String>> = LazyLock::new(|| {
        ["USERPROFILE", "HOME"]
            .iter()
            .filter_map(|k| std::env::var(k).ok())
            .flat_map(|h| home_spellings(&h))
            .collect()
    });
    hide(text, &HOMES)
}

/// A home folder as it may appear in the log: as it is, with forward slashes,
/// and with the backslashes doubled (`{:?}`). None for one as short as `/`.
fn home_spellings(home: &str) -> Vec<String> {
    let home = home.trim_end_matches(['/', '\\']);
    if home.len() < 4 {
        return vec![];
    }
    let mut all = vec![
        home.replace('\\', "\\\\"),
        home.replace('\\', "/"),
        home.to_string(),
    ];
    all.dedup();
    all
}

fn hide(mut text: String, homes: &[String]) -> String {
    for h in homes {
        if text.contains(h.as_str()) {
            text = text.replace(h.as_str(), "~");
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_folder_is_hidden() {
        let win = home_spellings(r"C:\Homes\Jo Smith");
        for t in [
            r"at C:\Homes\Jo Smith\Games\x",
            r#"at "C:\\Homes\\Jo Smith\\Games""#,
            "at C:/Homes/Jo Smith/Games",
        ] {
            let out = hide(t.to_string(), &win);
            assert!(out.contains('~') && !out.contains("Jo Smith"), "{out}");
        }
        let mac = home_spellings("/Users/jo/");
        assert_eq!(
            hide("Base path: /Users/jo/Library/x".into(), &mac),
            "Base path: ~/Library/x"
        );
        assert!(home_spellings("/").is_empty());
    }
}

/// Prints a log message unconditionally. Use this for errors or warnings.
///
/// The message is prefixed with the module path, so it is clear where it comes
/// from.
macro_rules! log {
    ($($arg:tt)+) => {
        echo!("{}: {}", module_path!(), format_args!($($arg)+));
    }
}

/// Same as [log], but silently fails on panic instead of
/// panicking.
macro_rules! log_no_panic {
    ($($arg:tt)+) => {
        echo_no_panic!("{}: {}", module_path!(), format_args!($($arg)+));
    }
}

/// Like [log], but prints the message only if debugging is enabled for the
/// module where it is used. This can be used for verbose things only needed
/// when debugging.
macro_rules! log_dbg {
    ($($arg:tt)+) => {
        if $crate::log::ENABLED_MODULES.contains(&module_path!()) {
            log!($($arg)*);
        }
    }
}

/// Like [log], but messages only log once and cannot have formatting.
/// To be used for log messages that are known to spam the log file (like those
/// logged every frame).
macro_rules! log_once {
    ($msg:literal) => {{
        static LOG_ONCE: std::sync::Once = std::sync::Once::new();
        LOG_ONCE.call_once(|| {
            log!("{} [this log will only be shown once]", $msg);
        });
    }};
}

/// Print a message (with implicit newline). This should be used for all
/// touchHLE output that isn't coming from the app itself.
///
/// Prefer use [log] or [log_dbg] for errors and warnings during emulation.
macro_rules! echo {
    ($($arg:tt)+) => {
        {
            let formatted_str = format!("{}{}", $crate::log::time_prefix(), format!($($arg)+));
            let formatted_str = $crate::log::hide_home(formatted_str);

            #[cfg(target_os = "android")]
            {
                sdl2::log::log(&formatted_str);
            }
            #[cfg(not(target_os = "android"))]
            eprintln!("{}", formatted_str);

            use std::io::Write;
            let mut log_file = $crate::log::get_log_file();
            let _ = log_file.write_all(formatted_str.as_bytes());
            let _ = log_file.write_all(b"\n");
        }
    };
    () => {
        {
            #[cfg(target_os = "android")]
            {
                sdl2::log::log("");
            }
            #[cfg(not(target_os = "android"))]
            eprintln!("");

            use std::io::Write;
            let _ = $crate::log::get_log_file().write_all(b"\n");
        }
    }
}

/// Same as [echo], but silently fails on panic instead of
/// panicking.
macro_rules! echo_no_panic {
    ($($arg:tt)*) => {
        {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                echo!($($arg)*);
            }));
        }
    }
}

/// Put modules to enable [log_dbg] for here, e.g. "touchHLE::mem" to see when
/// memory is allocated and freed.
pub const ENABLED_MODULES: &[&str] = &[];
