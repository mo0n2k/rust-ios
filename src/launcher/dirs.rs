/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Where the launcher keeps the player's files.
//!
//! The Windows and Linux downloads are portable: settings, saves, games and
//! logs sit next to the launcher. A macOS app bundle can't be written to
//! (moving, signing or quarantining it would break the saves), so there, and
//! wherever the launcher's own folder is read-only, a per-user folder is used.

use std::path::{Path, PathBuf};

const APP: &str = "Spice Launcher";

fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The emulator, which always ships next to the launcher.
pub fn emulator() -> PathBuf {
    exe_dir().join(if cfg!(windows) {
        "touchHLE.exe"
    } else {
        "touchHLE"
    })
}

pub fn in_app_bundle(dir: &Path) -> bool {
    dir.ends_with("Contents/MacOS")
}

fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".write-test-{}", std::process::id()));
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

fn user_dir() -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let base = if cfg!(windows) {
        env("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local/share")))
    };
    Some(base?.join(APP))
}

/// Where the game kept its files on a Mac up to beta 3: not the launcher's
/// folder, so the launcher never saw the save. See [crate::save::adopt_old].
pub fn old_mac_dir() -> Option<PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let home = std::env::var_os("HOME").filter(|v| !v.is_empty())?;
    Some(PathBuf::from(home).join("Library/Application Support/touchhle.org/touchHLE"))
}

/// The folder with settings, saves, games, server files, logs and backups.
pub fn data_dir() -> PathBuf {
    let here = exe_dir();
    if !in_app_bundle(&here) && writable(&here) {
        return here;
    }
    match user_dir() {
        Some(dir) if std::fs::create_dir_all(&dir).is_ok() => dir,
        _ => here,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_unless_in_a_bundle_or_read_only() {
        assert!(in_app_bundle(Path::new(
            "/Applications/Spice Launcher.app/Contents/MacOS"
        )));
        assert!(!in_app_bundle(Path::new("/home/player/SpiceLauncher")));
        assert!(writable(&std::env::temp_dir()));
        assert!(!writable(Path::new("/no/such/folder")));
        // Tests run from a writable build folder.
        assert_eq!(data_dir(), exe_dir());
        assert!(user_dir().is_none_or(|d| d.ends_with(APP)));
    }
}
