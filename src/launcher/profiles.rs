/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Save profiles: several save games per app, side by side.
//!
//! The game always plays from its sandbox folder. Each profile is a stored
//! copy of that folder in `profiles/<bundle id>/<name>/`, and
//! `profiles/<bundle id>/active.txt` names the profile the sandbox currently
//! holds. Switching stores the sandbox into the active profile, then copies
//! the chosen profile into the sandbox. Only switch while the game is closed.

use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT: &str = "Main";

pub struct Profiles {
    dir: PathBuf,
    sandbox: PathBuf,
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let t = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &t)?;
        } else {
            fs::copy(e.path(), t)?;
        }
    }
    Ok(())
}

/// Replaces `to` with a copy of `from` (via a temporary folder, so a failed
/// copy leaves `to` untouched). A missing `from` gives an empty folder.
pub fn replace_dir(from: &Path, to: &Path) -> Result<(), String> {
    let tmp = to.with_extension("copying");
    let _ = fs::remove_dir_all(&tmp);
    if from.exists() {
        copy_dir(from, &tmp).map_err(|e| format!("Copy failed, nothing changed: {e}"))?;
    } else {
        fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    }
    if to.exists() {
        let old = to.with_extension("old");
        let _ = fs::remove_dir_all(&old);
        fs::rename(to, &old).map_err(|e| format!("Could not move the old save: {e}"))?;
        if let Err(e) = fs::rename(&tmp, to) {
            let _ = fs::rename(&old, to);
            return Err(format!("Could not swap saves: {e}"));
        }
        let _ = fs::remove_dir_all(&old);
    } else {
        fs::rename(&tmp, to).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Profile names become folder names, so keep them simple.
pub fn clean_name(s: &str) -> String {
    let s: String = s
        .chars()
        .filter(|c| c.is_alphanumeric() || " -_'!.".contains(*c))
        .take(24)
        .collect();
    s.trim().trim_matches('.').to_string()
}

impl Profiles {
    pub fn new(base: &Path, bundle_id: &str, sandbox: PathBuf) -> Profiles {
        Profiles {
            dir: base.join("profiles").join(bundle_id),
            sandbox,
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    pub fn active(&self) -> String {
        fs::read_to_string(self.dir.join("active.txt"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT.to_string())
    }

    fn set_active(&self, name: &str) -> Result<(), String> {
        fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        fs::write(self.dir.join("active.txt"), name).map_err(|e| e.to_string())
    }

    /// All profile names, active one included, sorted.
    pub fn list(&self) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| !n.ends_with(".copying") && !n.ends_with(".old"))
            .collect();
        let active = self.active();
        if !v.contains(&active) {
            v.push(active);
        }
        v.sort_by_key(|n| n.to_lowercase());
        v
    }

    /// Where a profile's save is now: the sandbox for the active one, else
    /// its stored copy. For reading only.
    pub fn save_folder(&self, name: &str) -> PathBuf {
        if name == self.active() {
            self.sandbox.clone()
        } else {
            self.path(name)
        }
    }

    /// Stores the sandbox into the active profile.
    pub fn store_active(&self) -> Result<(), String> {
        replace_dir(&self.sandbox, &self.path(&self.active()))
    }

    /// Switches the sandbox to another profile.
    pub fn switch(&self, to: &str) -> Result<String, String> {
        let active = self.active();
        if to == active {
            return Ok(format!("Already playing on \"{to}\"."));
        }
        self.store_active()?;
        replace_dir(&self.path(to), &self.sandbox)?;
        self.set_active(to)?;
        Ok(format!("Now playing on \"{to}\"."))
    }

    /// A new profile: a copy of the current save, or a fresh start.
    pub fn create(&self, name: &str, copy_current: bool) -> Result<String, String> {
        let name = clean_name(name);
        if name.is_empty() {
            return Err("Type a name for the save first.".into());
        }
        if self.list().iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            return Err(format!("There is already a save called \"{name}\"."));
        }
        if copy_current {
            replace_dir(&self.sandbox, &self.path(&name))?;
            Ok(format!("Made \"{name}\" as a copy of this save."))
        } else {
            fs::create_dir_all(self.path(&name)).map_err(|e| e.to_string())?;
            Ok(format!("Made \"{name}\": a fresh start. Switch to it to play."))
        }
    }

    /// A new profile from a backup folder (a copy of a sandbox).
    pub fn import(&self, name: &str, from: &Path) -> Result<String, String> {
        let name = clean_name(name);
        if self.path(&name).exists() || name == self.active() {
            return Err(format!("There is already a save called \"{name}\"."));
        }
        replace_dir(from, &self.path(&name))?;
        Ok(format!("Made \"{name}\" from a backup."))
    }

    pub fn rename(&self, from: &str, to: &str) -> Result<String, String> {
        let to = clean_name(to);
        if to.is_empty() {
            return Err("Type the new name first.".into());
        }
        if self.list().iter().any(|n| n.eq_ignore_ascii_case(&to) && n != from) {
            return Err(format!("There is already a save called \"{to}\"."));
        }
        if self.path(from).exists() {
            fs::rename(self.path(from), self.path(&to)).map_err(|e| e.to_string())?;
        }
        if self.active() == from {
            self.set_active(&to)?;
        }
        Ok(format!("Renamed \"{from}\" to \"{to}\"."))
    }

    /// Deletes a stored profile (never the one being played), keeping a copy
    /// in the backups folder.
    pub fn delete(&self, name: &str, backups: &Path) -> Result<String, String> {
        if name == self.active() {
            return Err("Switch to another save before deleting this one.".into());
        }
        let p = self.path(name);
        if p.exists() {
            let keep = backups.join(format!("{}-deleted-{}", crate::save::local_stamp(), name));
            replace_dir(&p, &keep)?;
            fs::remove_dir_all(&p).map_err(|e| e.to_string())?;
        }
        Ok(format!("Deleted \"{name}\" (a copy is in the save backups)."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_copy_rename_delete() {
        let base = std::env::temp_dir().join(format!("rios-prof-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let sandbox = base.join("sandbox");
        fs::create_dir_all(sandbox.join("Library")).unwrap();
        fs::write(sandbox.join("Library/save"), "story").unwrap();
        let p = Profiles::new(&base, "game", sandbox.clone());
        assert_eq!(p.active(), DEFAULT);
        p.create("Max level", true).unwrap();
        p.create("Fresh", false).unwrap();
        assert!(p.create("max LEVEL", true).is_err());
        p.switch("Max level").unwrap();
        fs::write(sandbox.join("Library/save"), "maxed").unwrap();
        p.switch("Fresh").unwrap();
        assert!(!sandbox.join("Library/save").exists());
        p.switch(DEFAULT).unwrap();
        assert_eq!(fs::read_to_string(sandbox.join("Library/save")).unwrap(), "story");
        p.switch("Max level").unwrap();
        assert_eq!(fs::read_to_string(sandbox.join("Library/save")).unwrap(), "maxed");
        p.rename("Max level", "Max").unwrap();
        assert_eq!(p.active(), "Max");
        assert!(p.delete("Max", &base.join("bk")).is_err());
        p.delete("Fresh", &base.join("bk")).unwrap();
        assert_eq!(p.list(), vec!["Main".to_string(), "Max".to_string()]);
        let _ = fs::remove_dir_all(&base);
    }
}
