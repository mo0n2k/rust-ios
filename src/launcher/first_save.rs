/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The save a brand-new Spice Bandits player starts with, so the Debug page
//! works before the game has ever run.
//!
//! On its first start the game reads the new player's data from the app's
//! `offline_data.dat` (JSON; see `spice_levels.rs`) and stores it under
//! "userData-backup-::unknown", every number as a real. This builds the
//! same save from the same file, so the game takes it as the new player it
//! would have made, and the tutorial still plays (its flags are separate
//! keys, not set here).

use plist::{Dictionary, Value};
use std::fs;
use std::io::Read;
use std::path::Path;

const ID: &str = "com.chillingo.spicepirateshd";
/// The copy the game writes on its first start, and the user id it saves.
const USER_KEY: &str = "userData-backup-::unknown";
const USER_ID: &str = "::unknown";

fn to_plist(v: serde_json::Value) -> Value {
    use serde_json::Value as J;
    match v {
        J::Null => Value::String(String::new()),
        J::Bool(b) => Value::Boolean(b),
        J::Number(n) => Value::Real(n.as_f64().unwrap_or(0.0)),
        J::String(s) => Value::String(s),
        J::Array(a) => Value::Array(a.into_iter().map(to_plist).collect()),
        J::Object(o) => Value::Dictionary(o.into_iter().map(|(k, v)| (k, to_plist(v))).collect()),
    }
}

/// The app's offline_data.dat, from an .ipa or an unpacked .app folder.
fn offline_data(game: &Path) -> Result<Vec<u8>, String> {
    const NAME: &str = "offline_data.dat";
    let missing = || "The game's new player data was not found.".to_string();
    let mut bytes = Vec::new();
    if game.is_dir() {
        return fs::read(game.join(NAME)).map_err(|_| missing());
    }
    let file = fs::File::open(game).map_err(|_| missing())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|_| missing())?;
    let name = zip
        .file_names()
        .find(|n| {
            n.strip_prefix("Payload/")
                .and_then(|r| r.split_once(".app/"))
                .is_some_and(|(_, rest)| rest == NAME)
        })
        .map(String::from)
        .ok_or_else(missing)?;
    zip.by_name(&name)
        .map_err(|_| missing())?
        .read_to_end(&mut bytes)
        .map_err(|_| missing())?;
    Ok(bytes)
}

/// A new player's data, as the game saves it on its first start.
pub fn new_player(game: &Path) -> Result<Dictionary, String> {
    let bad = || "The game's new player data is not in the expected format.".to_string();
    let json: serde_json::Value =
        serde_json::from_slice(&offline_data(game)?).map_err(|_| bad())?;
    match json.get("userData").cloned().map(to_plist) {
        Some(Value::Dictionary(u)) => Ok(u),
        _ => Err(bad()),
    }
}

/// Writes the new player's save if the sandbox has none yet. Returns true
/// when it made one.
pub fn create(sandbox: &Path, game: &Path) -> Result<bool, String> {
    let prefs = sandbox.join("Library").join("Preferences");
    let path = prefs.join(format!("{ID}.plist"));
    if path.exists() {
        return Ok(false);
    }
    let u = new_player(game)?;
    let mut d = Dictionary::new();
    d.insert(USER_KEY.into(), Value::Dictionary(u));
    d.insert("lastUserId".into(), Value::String(USER_ID.into()));
    d.insert("AnonymousUser".into(), Value::Boolean(true));
    fs::create_dir_all(&prefs).map_err(|e| format!("Could not make the save: {e}"))?;
    Value::Dictionary(d)
        .to_file_binary(&path)
        .map_err(|e| format!("Could not make the save: {e}"))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_player_save_from_an_app_folder() {
        let dir = std::env::temp_dir().join(format!("first-save-{}", std::process::id()));
        let app = dir.join("Tower.app");
        let sandbox = dir.join("sandbox");
        fs::create_dir_all(&app).unwrap();
        fs::write(
            app.join("offline_data.dat"),
            r#"{"initial":true,"userData":{"level":1,"spice":0,"screenname":"New",
               "unlocks":[],"tower_upgrades":{"up_range":{"a":2}},"show_ads":true}}"#,
        )
        .unwrap();
        assert!(create(&sandbox, &app).unwrap());
        assert!(!create(&sandbox, &app).unwrap(), "an existing save is kept");
        let info = crate::save::Info::read(&sandbox).expect("the Debug page reads it");
        assert_eq!((info.level, info.spice, info.name.as_str()), (1, 0, "New"));
        let d = Value::from_file(
            sandbox
                .join("Library/Preferences")
                .join(format!("{ID}.plist")),
        )
        .unwrap()
        .into_dictionary()
        .unwrap();
        let u = d.get(USER_KEY).unwrap().as_dictionary().unwrap();
        assert_eq!(
            u.get("level"),
            Some(&Value::Real(1.0)),
            "numbers are reals, as the game writes"
        );
        assert_eq!(u.get("show_ads"), Some(&Value::Boolean(true)));
        let _ = fs::remove_dir_all(&dir);
    }
}
