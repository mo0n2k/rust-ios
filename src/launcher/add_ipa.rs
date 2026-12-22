/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Adding a game to the library from a typed, pasted, picked or dropped
//! path: clean the path, check the file, copy it into the games folder.
//! The setup guide, the Library page and drag and drop all use this.

use crate::picker;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

/// Checks the file `raw` names, ready to copy. Errors say what is wrong.
pub fn check(raw: &str) -> Result<PathBuf, String> {
    picker::check_ipa(&picker::clean_path(raw))
}

/// Copies a checked .ipa into the games folder `dir` and returns the copy.
pub fn copy_into(src: &Path, dir: &Path) -> Result<PathBuf, String> {
    let name = src.file_name().ok_or("That path has no file name.")?;
    fs::create_dir_all(dir)
        .map_err(|e| format!("Could not make the games folder {}: {e}", dir.display()))?;
    let dest = dir.join(name);
    if fs::canonicalize(&dest).ok() != fs::canonicalize(src).ok() {
        let tmp = dir.join(format!("{}.part", name.to_string_lossy()));
        fs::copy(src, &tmp)
            .map_err(|e| format!("Could not copy it into {}: {e}", dir.display()))?;
        let _ = fs::remove_file(&dest);
        fs::rename(&tmp, &dest).map_err(|e| format!("Could not finish the copy: {e}"))?;
    }
    Ok(dest)
}

#[cfg(test)]
/// The whole job in one call: check, then copy. Used by the tests; the
/// launcher runs the copy on a thread with [Adder].
pub fn add(raw: &str, dir: &Path) -> Result<PathBuf, String> {
    copy_into(&check(raw)?, dir)
}

/// A copy running in the background for the Library page and drag and drop.
#[derive(Default)]
pub struct Adder {
    job: Option<Receiver<Result<PathBuf, String>>>,
}

impl Adder {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// Checks `raw` now (so mistakes show at once) and copies it in the
    /// background.
    pub fn start(&mut self, raw: &str, dir: PathBuf) -> Result<(), String> {
        if self.busy() {
            return Err("Still copying the last game.".into());
        }
        let src = check(raw)?;
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(copy_into(&src, &dir));
        });
        self.job = Some(rx);
        Ok(())
    }

    /// The result, once the copy is done.
    pub fn poll(&mut self) -> Option<Result<PathBuf, String>> {
        let r = self.job.as_ref()?.try_recv().ok()?;
        self.job = None;
        Some(r)
    }
}

impl crate::App {
    /// An .ipa from the Library page or dropped on the window: start
    /// copying it, or say what is wrong.
    pub(crate) fn add_game(&mut self, raw: &str) {
        let dir = self.base.join(&self.settings.apps_dir);
        match self.adder.start(raw, dir) {
            Ok(()) => self.set_status(true, "Copying the game..."),
            Err(e) => self.set_status(false, e),
        }
    }

    /// Call every frame: finishes a copy started by [Self::add_game].
    pub(crate) fn poll_add_game(&mut self) {
        let Some(r) = self.adder.poll() else { return };
        match r {
            Ok(dest) => {
                self.games = crate::scan_games(&self.base, &self.settings.apps_dir);
                self.backdrop_for = None;
                match self.games.iter().find(|g| g.path == dest) {
                    Some(g) => {
                        let name = g.name.clone();
                        self.settings.selected = dest.to_string_lossy().into();
                        self.settings.save(&self.base);
                        self.set_status(true, format!("Added {name} to the library."));
                    }
                    None => self.set_status(false, "Copied, but that file is not a readable game."),
                }
                self.refresh_profiles();
                self.refresh_save();
            }
            Err(e) => self.set_status(false, e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// A tiny .ipa: a zip with Payload/X.app/Info.plist.
    fn dummy_ipa(path: &Path) {
        let mut z = zip::ZipWriter::new(fs::File::create(path).unwrap());
        let o = zip::write::FileOptions::default();
        z.start_file("Payload/X.app/Info.plist", o).unwrap();
        z.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>test.dummy</string>
<key>CFBundleName</key><string>Dummy</string>
<key>CFBundleDisplayName</key><string>Dummy</string>
<key>CFBundleExecutable</key><string>X</string>
<key>CFBundleShortVersionString</key><string>1.0</string>
</dict></plist>"#,
        )
        .unwrap();
        z.finish().unwrap();
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("sl-add-ipa-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn adds_from_every_kind_of_path_and_the_library_finds_it() {
        let root = tmp("ok");
        let src_dir = root.join("My Downloads ü");
        fs::create_dir_all(&src_dir).unwrap();
        let src = src_dir.join("Spice Bändits 1.14.ipa");
        dummy_ipa(&src);
        let s = src.to_string_lossy().to_string();
        let url = format!(
            "file://{}{}",
            if s.starts_with('/') { "" } else { "/" },
            s.replace('\\', "/").replace(' ', "%20")
        );
        let base = root.join("base");
        for raw in [s.clone(), format!("\"{s}\"\n"), format!("  {s}  "), url] {
            let dest =
                add(&raw, &base.join("touchHLE_apps")).unwrap_or_else(|e| panic!("{raw}: {e}"));
            assert!(dest.is_file());
            let games = crate::scan_games(&base, "touchHLE_apps");
            assert!(
                games
                    .iter()
                    .any(|g| g.path == dest && g.bundle_id == "test.dummy"),
                "{raw}"
            );
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn says_what_is_wrong() {
        let root = tmp("bad");
        let dir = root.join("games");
        let p = |n: &str| root.join(n).to_string_lossy().to_string();
        assert!(add(&p("missing.ipa"), &dir)
            .unwrap_err()
            .starts_with("No file at"));
        assert!(add(&root.to_string_lossy(), &dir)
            .unwrap_err()
            .contains("is a folder"));
        fs::write(root.join("x.ipa.zip"), b"PK\x03\x04").unwrap();
        assert!(add(&p("x.ipa.zip"), &dir).unwrap_err().contains(".ipa.zip"));
        fs::write(root.join("x.txt"), b"hi").unwrap();
        assert!(add(&p("x.txt"), &dir).unwrap_err().contains("not an .ipa"));
        fs::write(root.join("x.ipa"), b"not a zip").unwrap();
        assert!(add(&p("x.ipa"), &dir).unwrap_err().contains("not a zip"));
        // Upper-case extensions are fine.
        dummy_ipa(&root.join("UP.IPA"));
        assert!(add(&p("UP.IPA"), &dir).is_ok());
        let _ = fs::remove_dir_all(&root);
    }
}
