/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Pre-made saves: new save profiles that start from a ready-made player.
//!
//! Each one is built in code, never copied from anyone's game: first the
//! save the game makes on its first start (first_save.rs, from the app's
//! own `offline_data.dat`), then the entry's `apply` changes it with the
//! save editor's functions. To add one, add a [Premade] to [PREMADE].
//!
//! The menu also makes plain new saves ("Add new save"), which the game
//! fills in itself on its first start.

use crate::profiles::{clean_name, Profiles};
use crate::ui::*;
use crate::{editor, App, SPICE};
use plist::{Dictionary, Value};
use std::fs;
use std::path::{Path, PathBuf};

const ID: &str = "com.chillingo.spicepirateshd";
const ID_NAME: u32 = 7401;

/// One ready-made save.
pub struct Premade {
    pub name: &'static str,
    /// One line for the menu.
    pub about: &'static str,
    /// Progress was changed: the save gets the "modified" mark (it can't
    /// join legit-only multiplayer rooms).
    pub modified: bool,
    /// Changes the new player in a save folder (a sandbox copy).
    pub apply: fn(&Path) -> Result<(), String>,
}

pub const PREMADE: &[Premade] = &[
    Premade {
        name: "Tutorial skipped",
        about: "A new player with the tutorial level beaten, so Desert Freighter is open.",
        modified: false,
        apply: tutorial_skipped,
    },
    Premade {
        name: "Maxed out",
        about:
            "Level 50 admiral, every level beaten, every tower, outfit and upgrade, lots of spice.",
        modified: true,
        apply: maxed_out,
    },
];

/// Winning the tutorial level (location 1, config 1) adds this unlock tag;
/// Desert Freighter's first level needs it, and the game only starts the
/// tutorial for a player without it.
pub const TUTORIAL_TAG: &str = "tut";

fn tutorial_skipped(dir: &Path) -> Result<(), String> {
    edit(dir, |d| {
        for u in users(d) {
            let mut list = u
                .get("unlocks")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            if !list.iter().any(|v| v.as_string() == Some(TUTORIAL_TAG)) {
                list.push(Value::String(TUTORIAL_TAG.into()));
            }
            u.insert("unlocks".into(), Value::Array(list));
        }
        Ok(())
    })
}

fn maxed_out(dir: &Path) -> Result<(), String> {
    let none = Path::new(""); // no backup: the folder is brand new
    for (section, action) in [
        (editor::LEVELS, "Beat all"),
        (editor::TOWERS, "Unlock all"),
        (editor::OUTFITS, "Unlock all"),
        (editor::UPGRADES, "Max all"),
    ] {
        editor::bulk(dir, none, section, action)?;
    }
    for (field, n) in [
        ("player:level", 50.0),
        ("player:spice", 99_999.0),
        ("player:specpoints", 999.0),
    ] {
        editor::set(dir, none, field, editor::Kind::Number(n))?;
    }
    locations_seen(dir)
}

/// Every location counts as seen on the map, so it doesn't play the
/// "new location" animation for each one.
pub(crate) fn locations_seen(dir: &Path) -> Result<(), String> {
    edit(dir, |d| {
        let ids: Vec<Value> = d
            .iter()
            .filter(|(k, _)| is_user_key(k))
            .find_map(|(_, u)| u.as_dictionary()?.get("tower_locations"))
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(|l| l.as_dictionary()?.get("id").and_then(num))
            .map(|id| Value::Integer((id as i64).into()))
            .collect();
        d.insert("OldUnlockedLocations".into(), Value::Array(ids));
        Ok(())
    })
}

// ---------- building a save ----------

fn plist_path(dir: &Path) -> PathBuf {
    dir.join("Library")
        .join("Preferences")
        .join(format!("{ID}.plist"))
}

pub(crate) fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Real(r) => Some(*r),
        Value::Integer(i) => i.as_signed().map(|i| i as f64),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn is_user_key(k: &str) -> bool {
    k == "AnonymousUserData" || k.starts_with("userData-backup-")
}

pub(crate) fn users(d: &mut Dictionary) -> impl Iterator<Item = &mut Dictionary> {
    d.iter_mut()
        .filter(|(k, _)| is_user_key(k))
        .filter_map(|(_, v)| v.as_dictionary_mut())
}

pub(crate) fn edit(
    dir: &Path,
    f: impl FnOnce(&mut Dictionary) -> Result<(), String>,
) -> Result<(), String> {
    let mut d = Value::from_file(plist_path(dir))
        .ok()
        .and_then(|v| v.into_dictionary())
        .ok_or("The new save could not be read back.")?;
    f(&mut d)?;
    Value::Dictionary(d)
        .to_file_binary(plist_path(dir))
        .map_err(|e| format!("Could not write the save: {e}"))
}

/// Writes a pre-made save into an empty save folder: the save the game makes
/// on its first start (first_save.rs), then the entry's changes.
pub fn build(game: &Path, dir: &Path, which: &Premade) -> Result<(), String> {
    crate::first_save::create(dir, game)?;
    (which.apply)(dir)
}

/// Makes a new save profile called `name`: empty (the game starts a new
/// player in it), or from `which`. Never touches an existing save.
pub fn create(
    game: &Path,
    p: &Profiles,
    name: &str,
    which: Option<&Premade>,
) -> Result<String, String> {
    let Some(which) = which else {
        p.create(name, false)?;
        return Ok(format!("Made \"{}\": a fresh start.", clean_name(name)));
    };
    let name = create_from(game, p, name, which.modified, |dir| build(game, dir, which))?;
    Ok(format!("Made \"{name}\" from the {} save.", which.name))
}

/// Makes a new save profile that `build` fills, and gives its name. Never
/// touches an existing save.
pub fn create_from(
    game: &Path,
    p: &Profiles,
    name: &str,
    modified: bool,
    build: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<String, String> {
    // Read the game's data first, so a missing game makes no empty profile.
    crate::first_save::new_player(game)?;
    p.create(name, false)?;
    let name = clean_name(name);
    let dir = p.save_folder(&name);
    let built = build(&dir).and_then(|_| {
        if modified {
            touchHLE::p2p::legit::mark(&dir).map_err(|e| format!("Could not mark the save: {e}"))
        } else {
            Ok(())
        }
    });
    if let Err(e) = built {
        // Only the folder made just now.
        let _ = fs::remove_dir_all(&dir);
        return Err(e);
    }
    Ok(name)
}

// ---------- the menu ----------

/// The open menu.
pub struct Menu {
    /// Show the list of pre-made saves (else: a plain new save).
    list: bool,
    pick: usize,
    filled: bool,
    msg: Option<(bool, String)>,
}

impl Menu {
    /// The pre-made saves list.
    pub fn premade() -> Menu {
        Menu {
            list: true,
            pick: 0,
            filled: false,
            msg: None,
        }
    }

    /// Just a name for a new, empty save.
    pub fn new_save() -> Menu {
        Menu {
            list: false,
            ..Menu::premade()
        }
    }
}

impl App {
    pub(crate) fn spice_game(&self) -> Option<PathBuf> {
        self.selected()
            .filter(|g| g.bundle_id == SPICE)
            .or_else(|| self.games.iter().find(|g| g.bundle_id == SPICE))
            .map(|g| g.path.clone())
    }

    /// Draws the open menu over the window.
    pub(crate) fn draw_premade(&mut self, ui: &mut Ui) {
        let Some(mut m) = self.premade.take() else {
            return;
        };
        let (w, h) = (crate::W as i32, crate::H as i32);
        let rows = if m.list { PREMADE.len() as i32 } else { 0 };
        let mw = 540;
        let mh = 74 + rows * 58 + if m.list { 12 } else { 0 } + 70 + 30 + 64;
        let (x, y) = (w / 2 - mw / 2, h / 2 - mh / 2);
        ui.canvas.glass_window(0, 0, w, h, 14, 0);
        ui.canvas.round_rect(x, y, mw, mh, 14, popup_bg());
        let title = if m.list {
            "Pre-made saves"
        } else {
            "Add new save"
        };
        ui.canvas
            .text(x + 24, y + 22, 18.0, text_col(), title, true);
        let sub = if m.list {
            "Each one makes a new save. Your other saves are not changed."
        } else {
            "A fresh start: the game makes a new player in it."
        };
        ui.canvas.text(x + 24, y + 50, 12.5, muted(), sub, false);

        let mut ry = y + 78;
        if m.list {
            for (i, s) in PREMADE.iter().enumerate() {
                let sel = i == m.pick;
                ui.highlight(x + 16, ry, mw - 32, 52, 8, sel);
                if sel {
                    ui.canvas
                        .circle((x + 32) as f32, ry as f32 + 26.0, 4.0, accent());
                }
                ui.canvas
                    .text(x + 46, ry + 8, 14.0, text_col(), s.name, true);
                if s.modified {
                    let nw = ui.canvas.text_width(14.0, s.name, true);
                    ui.small_tag(x + 46 + nw + 10, ry + 8, "Modified", BAD);
                }
                ui.canvas.push_clip(x + 40, ry, mw - 72, 52);
                ui.canvas
                    .text(x + 46, ry + 29, 12.0, muted(), s.about, false);
                ui.canvas.pop_clip();
                if ui.clicked(x + 16, ry, mw - 32, 52) {
                    // An unchanged suggested name follows the pick.
                    if ui.search_text(ID_NAME) == PREMADE[m.pick].name {
                        ui.set_search_text(ID_NAME, s.name);
                    }
                    m.pick = i;
                    m.msg = None;
                }
                ry += 58;
            }
            ry += 12;
        }

        // The name.
        if !m.filled {
            m.filled = true;
            let p = if m.list { PREMADE[m.pick].name } else { "" };
            ui.set_search_text(ID_NAME, p);
        }
        ui.canvas.text(
            x + 24,
            ry,
            12.0,
            section_col(),
            "Name of the new save",
            false,
        );
        let (name, entered) = ui.path_field(ID_NAME, x + 24, ry + 18, mw - 48, "e.g. Story");
        ry += 18 + 30 + 14;
        let warn = m.list && PREMADE[m.pick].modified;
        let (col, line) = match &m.msg {
            Some((ok, t)) => (if *ok { GOOD } else { BAD }, t.clone()),
            None if warn => (
                BAD,
                "It is marked as modified: it can't join legit-only multiplayer rooms.".into(),
            ),
            None => (
                muted(),
                "You switch to it straight away. The game must be closed.".into(),
            ),
        };
        ui.canvas.push_clip(x + 20, ry, mw - 40, 20);
        ui.canvas.text(x + 24, ry, 12.0, col, &line, false);
        ui.canvas.pop_clip();

        let by = y + mh - 52;
        let cancel = ui.escape
            || ui.pill(
                x + mw - 24 - 130 - 12 - 100,
                by,
                100,
                34,
                "Cancel",
                control(),
            );
        let go = ui.pill(x + mw - 24 - 130, by, 130, 34, "Create", accent());
        if cancel {
            ui.escape = true;
            return;
        }
        if go || entered {
            let which = m.list.then(|| &PREMADE[m.pick]);
            match self.make_save(&name, which) {
                Ok(msg) => {
                    if let Some(st) = self.setup.as_mut() {
                        st.saved_name(msg);
                    }
                    return;
                }
                Err(e) => m.msg = Some((false, e)),
            }
        }
        self.premade = Some(m);
    }

    /// Creates the save and switches to it.
    fn make_save(&mut self, name: &str, which: Option<&Premade>) -> Result<String, String> {
        if self.child.is_some() {
            return Err("Close the game first.".into());
        }
        if name.trim().is_empty() {
            return Err("Type a name for the save first.".into());
        }
        let game = self
            .spice_game()
            .ok_or("Add Spice Bandits to the library first.")?;
        let p = self
            .profiles()
            .ok_or("Add Spice Bandits to the library first.")?;
        let made = create(&game, &p, name, which)?;
        let to = clean_name(name);
        let r = p.switch(&to).map(|_| format!("{made} You play on it now."));
        if r.is_ok() {
            // The save's own mark comes along; put back the other copy too.
            touchHLE::p2p::legit::heal(&self.sandbox(SPICE));
        }
        // Shows the result in the status line and reloads the save lists.
        self.profile_result(r.clone());
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DATA: &str = r#"{"initial":true,"userData":{
        "level":"1","xppoints":"0","spice":"0","specpoints":"0","slot":"0",
        "unlocks":[],"lastlocation":54,"stats":{"GamesWon":1},
        "tower_locations":[{"id":1,"name":"Tutorial"},{"id":2,"name":"Desert Freighter"}],
        "configs":[
            {"configid":"1","location":"1","gametype":"1","needsunlock":"","grantsunlock":"tut"},
            {"configid":"8","location":"2","gametype":"1","needsunlock":"tut","grantsunlock":"mo1_sp"}
        ]}}"#;

    /// A test folder with a game (.app folder) holding DATA.
    fn folder(name: &str) -> (PathBuf, PathBuf) {
        let d = std::env::temp_dir().join(format!("rios-premade-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let game = d.join("Game.app");
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join("offline_data.dat"), DATA).unwrap();
        (d, game)
    }

    fn user(dir: &Path) -> Dictionary {
        let d = Value::from_file(plist_path(dir))
            .unwrap()
            .into_dictionary()
            .unwrap();
        d.iter()
            .find(|(k, _)| is_user_key(k))
            .and_then(|(_, v)| v.as_dictionary())
            .unwrap()
            .clone()
    }

    #[test]
    fn tutorial_skipped_only_adds_the_tag() {
        let (d, game) = folder("tut");
        let dir = d.join("save");
        build(&game, &dir, &PREMADE[0]).unwrap();
        let u = user(&dir);
        assert_eq!(
            u.get("unlocks"),
            Some(&Value::Array(vec![Value::String("tut".into())]))
        );
        assert_eq!(u.get("level"), Some(&Value::String("1".into())));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn maxed_out() {
        let (d, game) = folder("max");
        let dir = d.join("save");
        build(&game, &dir, &PREMADE[1]).unwrap();
        let u = user(&dir);
        assert_eq!(num(u.get("level").unwrap()), Some(50.0));
        assert_eq!(num(u.get("spice").unwrap()), Some(99_999.0));
        let tags: Vec<_> = u
            .get("unlocks")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_string())
            .collect();
        assert!(
            tags.contains(&"tut") && tags.contains(&"mo1_sp"),
            "{tags:?}"
        );
        let _ = fs::remove_dir_all(&d);
    }

    /// A shared save on the game's new player, as add_save in workshop.rs.
    #[test]
    fn shared_progress_becomes_a_working_save() {
        let (d, game) = folder("shared");
        let dir = d.join("save");
        crate::first_save::create(&dir, &game).unwrap();
        let text = br#"{"format":"spicesave","version":1,"name":"Story","player":{
            "xppoints":1e6,"spice":12,"up_other":4,"unlocks":["tut"],"stats":{"GamesWon":9}}}"#;
        let shared = crate::shared_save::Shared::parse(text).unwrap();
        shared.apply(&dir).unwrap();
        locations_seen(&dir).unwrap();
        let u = user(&dir);
        assert_eq!(u.get("spice"), Some(&Value::Real(12.0)));
        assert!(num(u.get("level").unwrap()).unwrap() > 1.0);
        assert!(!u.contains_key("up_other"), "not in this game");
        assert!(u.contains_key("tower_locations"), "the game's own data stays");
        // Shared again, it is the same progress.
        let again = crate::shared_save::Shared::from_sandbox(&dir, "Story", "").unwrap();
        for part in ["\"spice\":12.0", "\"GamesWon\":9.0", "[\"tut\"]"] {
            let text = String::from_utf8(again.to_bytes()).unwrap();
            assert!(text.contains(part), "{part} in {text}");
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn never_overwrites_a_save() {
        let (base, game) = folder("prof");
        let sandbox = base.join("sandbox");
        fs::create_dir_all(&sandbox).unwrap();
        let p = Profiles::new(&base, ID, sandbox);
        create(&game, &p, "Skip", Some(&PREMADE[0])).unwrap();
        assert!(create(&game, &p, "skip", Some(&PREMADE[0])).is_err());
        assert!(create(&game, &p, "Main", None).is_err());
        assert!(plist_path(&p.save_folder("Skip")).is_file());
        let _ = fs::remove_dir_all(&base);
    }
}
