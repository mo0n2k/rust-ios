//! "Only legit players": a save changed by the save editor or a gameplay
//! hack carries a permanent mark, and hosts can turn such players away.
//! The mark is a keyed hash kept in two places, so restoring an old save or
//! deleting one copy doesn't clear it. Cosmetic changes never mark a save.
//! This is a deterrent among friends, not anti-cheat: the source is public.

use sha1::{Digest, Sha1};
use std::path::{Path, PathBuf};

const ID: &str = "com.chillingo.spicepirateshd";
const SAVE_KEY: &str = "TDLastRenderHint";

fn key() -> Vec<u8> {
    // Not a secret worth hiding; it just keeps the values from being
    // obvious. Built at runtime so it isn't one string in the binary.
    (0u8..24).map(|i| i.wrapping_mul(37).wrapping_add(91) ^ 0x5a).collect()
}

fn hash(parts: &[&[u8]]) -> String {
    let mut h = Sha1::new();
    h.update(key());
    for p in parts {
        h.update([0u8]);
        h.update(p);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn save_tag() -> String {
    hash(&[b"save", b"modified"])
}

fn identity(sandbox: &Path) -> String {
    let p = sandbox.canonicalize().unwrap_or_else(|_| sandbox.to_path_buf());
    let s = p.to_string_lossy().to_string();
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

fn plist_path(sandbox: &Path) -> PathBuf {
    sandbox.join("Library").join("Preferences").join(format!("{ID}.plist"))
}

/// A per-user cache folder outside the game's folder.
fn outside_dir() -> Option<PathBuf> {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let base = if cfg!(windows) {
        env("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|p| p.join("Library").join("Caches"))
    } else {
        env("XDG_CACHE_HOME").or_else(|| env("HOME").map(|p| p.join(".cache")))
    };
    base.map(|p| p.join("touchHLE").join("ShaderCache"))
}

fn outside_file(sandbox: &Path) -> Option<(PathBuf, String)> {
    let id = identity(sandbox);
    let name = hash(&[b"where", id.as_bytes()]);
    let value = hash(&[b"copy", id.as_bytes()]);
    Some((outside_dir()?.join(&name[..24]), value))
}

fn in_save(sandbox: &Path) -> bool {
    let Ok(v) = plist::Value::from_file(plist_path(sandbox)) else {
        return false;
    };
    v.as_dictionary()
        .and_then(|d| d.get(SAVE_KEY))
        .and_then(|v| v.as_string())
        .is_some_and(|s| s == save_tag())
}

fn in_outside(sandbox: &Path) -> bool {
    outside_file(sandbox)
        .and_then(|(p, v)| std::fs::read_to_string(p).ok().map(|s| s.trim() == v))
        .unwrap_or(false)
}

/// True when this save was changed by the save editor or a gameplay hack.
pub fn is_marked(sandbox: &Path) -> bool {
    in_save(sandbox) || in_outside(sandbox)
}

fn write_outside(sandbox: &Path) -> Result<(), String> {
    let (p, v) = outside_file(sandbox).ok_or("no cache folder")?;
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(p, v).map_err(|e| e.to_string())
}

fn write_in_save(sandbox: &Path) -> Result<(), String> {
    let path = plist_path(sandbox);
    let Ok(v) = plist::Value::from_file(&path) else {
        // No save yet: the outside copy is enough, `heal` adds this later.
        return Ok(());
    };
    let mut d = v.into_dictionary().ok_or("unexpected save format")?;
    d.insert(SAVE_KEY.into(), plist::Value::String(save_tag()));
    plist::Value::Dictionary(d)
        .to_file_binary(&path)
        .map_err(|e| e.to_string())
}

/// Marks the save. Call only while the game is not running.
pub fn mark(sandbox: &Path) -> Result<(), String> {
    let a = write_outside(sandbox);
    let b = write_in_save(sandbox);
    a.and(b)
}

/// If either copy of the mark exists, puts back the other one.
pub fn heal(sandbox: &Path) {
    if is_marked(sandbox) {
        let _ = mark(sandbox);
    }
}

/// Removes the outside copy a test's temporary folder left behind.
#[cfg(test)]
pub(crate) fn forget_for_test(sandbox: &Path) {
    if let Some((p, _)) = outside_file(sandbox) {
        let _ = std::fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mark_survives_restoring_the_save() {
        let dir = std::env::temp_dir().join(format!("legit-test-{}", std::process::id()));
        let prefs = dir.join("Library").join("Preferences");
        std::fs::create_dir_all(&prefs).unwrap();
        let mut d = plist::Dictionary::new();
        d.insert("AnonymousUser".into(), plist::Value::Boolean(false));
        plist::Value::Dictionary(d.clone()).to_file_binary(plist_path(&dir)).unwrap();
        assert!(!is_marked(&dir));
        mark(&dir).unwrap();
        assert!(in_save(&dir) && is_marked(&dir));
        // An old unmarked save put back: still marked through the copy.
        plist::Value::Dictionary(d).to_file_binary(plist_path(&dir)).unwrap();
        assert!(!in_save(&dir) && is_marked(&dir));
        heal(&dir);
        assert!(in_save(&dir));
        if let Some((p, _)) = outside_file(&dir) {
            let _ = std::fs::remove_file(p);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
