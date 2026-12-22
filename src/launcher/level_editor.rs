/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The "Custom levels" page (Extras): the player's levels, a level editor on
//! the game's own maps, and Play. The file format and its checks are in
//! [touchHLE::custom_levels], reading and writing in level_files.rs, and the
//! emulator plays the level (`TOUCHHLE_CUSTOM_LEVEL`). Nothing here changes
//! the game's files or the save.

use crate::editor_page::elide;
use crate::level_files::{self as files, GameFiles};
use crate::textedit::EditEv;
use crate::ui::*;
use crate::{App, SPICE};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use touchHLE::custom_levels::{self as cl, Base, Group, Hex, Level, Map, Pos, Wave};
use touchHLE::lang::raw;

const ID_LIST: u32 = 2400;
const ID_MAPS: u32 = 2401;
const ID_IMPORT: u32 = 2402;
const ID_RENAME: u32 = 2403;
const ID_TAB: u32 = 2404;
const ID_TOOL: u32 = 2405;
const ID_WAVES: u32 = 2406;
const ID_GROUPS: u32 = 2407;
const ID_TYPE: u32 = 2408;
const ID_NAME: u32 = 2409;
const ID_MONEY: u32 = 2410;
const ID_PAUSE: u32 = 2411;
const ID_HEALTH: u32 = 2412;
/// The health box of a base: this plus the base.
const ID_BASE_HP: u32 = 2420;

const NOTE: &str = "Custom levels never change your story progress, medals or XP.";
/// Row height in the lists.
const LH: i32 = 40;
/// Steps kept for Undo.
const UNDO: usize = 200;
const TOOLS: [&str; 6] = ["Block", "Open", "No towers", "Entrance", "Base", "Erase"];
const TOOL_HELP: [&str; 6] = [
    "Obstacles stop enemies and towers. New ones show as palm trees in the game.",
    "Enemies walk here and towers can stand here.",
    "Enemies walk here, but no towers.",
    "Where enemies come in. They take the shortest way to a base.",
    "What the player defends. Click a base to change it.",
    "Click to take something away. A right click always does this.",
];

type Area = (i32, i32, i32, i32);

/// What a button asks of the launcher.
pub enum Act {
    Say(bool, String),
    Play(PathBuf, String),
}

/// A map and its picture, for one size on screen.
struct View {
    key: (i64, i32, i32),
    map: Map,
    img: Img,
    size: (i32, i32),
}

struct Editor {
    path: PathBuf,
    level: Level,
    saved: Level,
    undo: Vec<Level>,
    redo: Vec<Level>,
    /// The mouse is painting hexes: all of it is one step.
    stroke: bool,
    tab: usize,
    tool: usize,
    base: Option<usize>,
    wave: usize,
    /// Back was pressed with changes: ask first.
    leaving: bool,
    /// What stops it from being played. None: look again.
    problems: Option<Vec<String>>,
}

impl Editor {
    fn new(path: PathBuf, level: Level) -> Editor {
        Editor {
            path,
            saved: level.clone(),
            level,
            undo: Vec::new(),
            redo: Vec::new(),
            stroke: false,
            tab: 0,
            tool: 0,
            base: None,
            wave: 0,
            leaving: false,
            problems: None,
        }
    }

    /// Changes the level as one step for Undo.
    fn edit(&mut self, change: impl FnOnce(&mut Level)) {
        let before = self.level.clone();
        change(&mut self.level);
        if self.level != before {
            if !self.stroke {
                self.undo.push(before);
                if self.undo.len() > UNDO {
                    self.undo.remove(0);
                }
            }
            self.redo.clear();
            self.changed();
        }
    }

    fn changed(&mut self) {
        self.problems = None;
        self.base = self.base.filter(|&b| b < self.level.bases.len());
        self.wave = self.wave.min(self.level.waves.len().saturating_sub(1));
    }

    fn step(&mut self, back: bool) {
        let (from, to) = match back {
            true => (&mut self.undo, &mut self.redo),
            false => (&mut self.redo, &mut self.undo),
        };
        if let Some(l) = from.pop() {
            to.push(std::mem::replace(&mut self.level, l));
            self.changed();
        }
    }

    /// Uses a tool on a hex. Says why it can't.
    fn use_tool(&mut self, tool: usize, at: Pos, map: &Map) -> Option<&'static str> {
        let base = self.level.bases.iter().position(|b| b.at == at);
        let entrance = self.level.entrances.iter().position(|&e| e == at);
        match tool {
            0..=2 => {
                let hex = [Hex::Blocked, Hex::Open, Hex::NoTowers][tool];
                let same = map.stock(at) == hex.flags();
                let known = self.level.hexes.iter().any(|h| h.0 == at);
                if !same && !known && self.level.hexes.len() >= cl::MAX_HEXES {
                    return Some("That is the most hexes a level can change.");
                }
                self.edit(|l| {
                    let old = l.hexes.iter().position(|h| h.0 == at);
                    match (old, same) {
                        (Some(i), true) => drop(l.hexes.remove(i)),
                        (Some(i), false) => l.hexes[i].1 = hex,
                        (None, false) => l.hexes.push((at, hex)),
                        (None, true) => (),
                    }
                });
            }
            3 if base.is_some() => return Some("There is a base on this hex."),
            3 if entrance.is_none() => {
                if self.level.entrances.len() >= cl::MAX_ENTRANCES {
                    return Some("A level can have at most 8 entrances.");
                }
                self.edit(|l| l.entrances.push(at));
            }
            4 if entrance.is_some() => return Some("There is an entrance on this hex."),
            4 if base.is_some() => self.base = base,
            4 => {
                if self.level.bases.len() >= cl::MAX_BASES {
                    return Some("A level can have at most 8 bases.");
                }
                let look = self.level.bases.last().map_or(4, |b| b.look);
                self.edit(|l| l.bases.push(Base { at, hp: 100, look }));
                self.base = Some(self.level.bases.len() - 1);
            }
            5 => {
                if let Some(i) = base {
                    self.base = None;
                    self.edit(|l| drop(l.bases.remove(i)));
                } else if let Some(i) = entrance {
                    self.edit(|l| remove_entrance(l, i));
                } else {
                    self.edit(|l| l.hexes.retain(|h| h.0 != at));
                }
            }
            _ => (),
        }
        None
    }
}

/// Takes an entrance away. Enemies that used it take the others in turn.
fn remove_entrance(l: &mut Level, i: usize) {
    l.entrances.remove(i);
    let i = i as i64;
    for g in l.waves.iter_mut().flat_map(|w| &mut w.groups) {
        if g.entrance == i {
            g.entrance = cl::ANY_ENTRANCE;
        } else if g.entrance > i {
            g.entrance -= 1;
        }
    }
}

#[derive(Default)]
enum Mode {
    #[default]
    List,
    New,
    Edit(Box<Editor>),
}

#[derive(Default)]
pub struct Page {
    mode: Mode,
    /// The levels in the folder. None: read them again.
    levels: Option<Vec<(PathBuf, Level)>>,
    sel: usize,
    new_sel: usize,
    renaming: bool,
    deleting: bool,
    /// The player's game, and the file it was read from.
    game: Option<(PathBuf, Result<GameFiles, String>)>,
    view: Option<Result<View, ((i64, i32, i32), String)>>,
    enemies: HashMap<i64, Option<Img>>,
}

impl Page {
    fn files(&mut self) -> Option<&mut GameFiles> {
        self.game.as_mut()?.1.as_mut().ok()
    }

    fn levels(&mut self, base: &Path) -> &[(PathBuf, Level)] {
        self.levels.get_or_insert_with(|| files::list(base))
    }

    /// Adds a level to the folder and picks it.
    pub(crate) fn add(&mut self, base: &Path, mut level: Level) -> Result<PathBuf, String> {
        level.name = files::free_name(&level.name, self.levels(base));
        let path = files::add(base, &level)?;
        self.levels = None;
        self.sel = self
            .levels(base)
            .iter()
            .position(|l| l.0 == path)
            .unwrap_or(0);
        Ok(path)
    }

    /// Adds a level file from anywhere.
    fn import(&mut self, base: &Path, path: &str) -> Act {
        let level = files::read(Path::new(path));
        match level.and_then(|l| self.add(base, l.clone()).map(|_| l.name)) {
            Ok(name) => Act::Say(true, format!("Added {name}.")),
            Err(e) => Act::Say(false, e),
        }
    }

    /// Makes [Self::view] the picture of `map`, as large as fits.
    fn show(&mut self, map: i64, w: i32, h: i32) {
        let key = (map, w, h);
        let have = match &self.view {
            Some(Ok(v)) => v.key,
            Some(Err((k, _))) => *k,
            None => (0, 0, 0),
        };
        if have == key {
            return;
        }
        let Some(game) = self.files() else { return };
        self.view = Some(match game.map(map) {
            Ok(m) => {
                let (mw, mh) = (m.pixels.0 as f32, m.pixels.1 as f32);
                let s = (w as f32 / mw).min(h as f32 / mh);
                let size = ((mw * s) as i32, (mh * s) as i32);
                let img = game.picture(map, &m, size.0.max(1) as u32, size.1.max(1) as u32);
                Ok(View {
                    key,
                    map: m,
                    img,
                    size,
                })
            }
            Err(e) => Err((key, e)),
        });
    }

    fn enemy(&mut self, id: i64) -> Option<&Img> {
        if !self.enemies.contains_key(&id) {
            let img = self.files()?.enemy_picture(id);
            self.enemies.insert(id, img);
        }
        self.enemies.get(&id)?.as_ref()
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(
        &mut self,
        ui: &mut Ui,
        area: Area,
        base: &Path,
        sandbox: &Path,
        game: Option<&Path>,
    ) -> Option<Act> {
        let (x, y, w, _) = area;
        let Some(game) = game else {
            ui.canvas.text_wrapped(
                x,
                y + 10,
                w,
                14.0,
                muted(),
                "Add Spice Bandits on the Library page first.",
                20,
            );
            return None;
        };
        if self.game.as_ref().is_none_or(|g| g.0 != game) {
            self.game = Some((game.into(), GameFiles::open(base, sandbox, game)));
            self.view = None;
            self.enemies.clear();
        }
        if let Some((_, Err(e))) = &self.game {
            let e = e.clone();
            ui.canvas.text_wrapped(x, y + 10, w, 14.0, BAD, &e, 20);
            return None;
        }
        // A level file dropped on the window; others are for the Library.
        let level_file = |f: &String| f.to_lowercase().ends_with(&format!(".{}", cl::EXTENSION));
        let dropped = match ui.dropped.as_ref().is_some_and(level_file) {
            true => ui.dropped.take(),
            false => None,
        };
        match std::mem::take(&mut self.mode) {
            Mode::List => match dropped.or_else(|| ui.picked(ID_IMPORT)) {
                Some(f) => Some(self.import(base, &f)),
                None => self.draw_list(ui, area, base),
            },
            Mode::New => self.draw_new(ui, area, base),
            Mode::Edit(ed) => self.draw_editor(ui, area, *ed),
        }
    }

    // ---------- the list ----------

    fn draw_list(&mut self, ui: &mut Ui, (x, y, w, h): Area, base: &Path) -> Option<Act> {
        if ui.pill(x, y, 104, 32, "New level", accent()) {
            self.mode = Mode::New;
            return None;
        }
        if ui.pill(x + 112, y, 88, 32, "Import", control()) {
            ui.open_picker(ID_IMPORT, crate::picker::Kind::Level);
        }
        if ui.pill(x + 208, y, 116, 32, "Open folder", control()) {
            crate::save::open(&base.join(files::DIR));
        }
        let (ty, lw) = (y + 44, w * 45 / 100);
        ui.canvas.text(x, ty, 12.0, section_col(), NOTE, false);
        let top = ty + 24;
        let lh = y + h - top;
        let names: Vec<(String, String)> = {
            let levels: Vec<_> = self.levels(base).iter().map(|l| l.1.clone()).collect();
            let places = self.files().map(|f| &f.places);
            levels
                .into_iter()
                .map(|l| {
                    let place = places.and_then(|p| p.iter().find(|p| p.map == l.map));
                    let place = place.map_or("Unknown map", |p| p.name.as_str());
                    let n = l.waves.len();
                    let waves = if n == 1 { "wave" } else { "waves" };
                    (l.name, format!("{place}, {n} {waves}"))
                })
                .collect()
        };
        ui.canvas.glass_card(x, top, lw, lh, CARD_R);
        if names.is_empty() {
            let text = "No levels yet. Make a new one, or drop a level file on this window.";
            ui.canvas
                .text_wrapped(x + 16, top + 16, lw - 32, 13.0, muted(), text, 19);
            return None;
        }
        self.sel = self.sel.min(names.len() - 1);
        let row = 50;
        let off = ui.scroll_area(ID_LIST, x, top + 4, lw, lh - 8, names.len() as i32 * row);
        for (i, (name, about)) in names.iter().enumerate() {
            let ry = top + 4 + i as i32 * row - off;
            if ui.highlight(x + 4, ry, lw - 16, row - 2, 7, i == self.sel) {
                self.sel = i;
                (self.renaming, self.deleting) = (false, false);
            }
            let name = elide(&ui.canvas, 14.0, &raw(name), true, lw - 48);
            ui.canvas
                .text(x + 18, ry + 7, 14.0, text_col(), &name, true);
            let about = elide(&ui.canvas, 12.0, about, false, lw - 48);
            ui.canvas
                .text(x + 18, ry + 27, 12.0, muted(), &about, false);
        }
        ui.end_scroll_area();

        // The picked level.
        let (px, pw) = (x + lw + 14, w - lw - 14);
        let sel = self.sel;
        let (path, level) = self.levels(base)[sel].clone();
        ui.canvas.glass_card(px, top, pw, lh, CARD_R);
        let (ix, iw) = (px + 14, pw - 28);
        self.show(level.map, iw, 210);
        let problem = match &self.view {
            Some(Ok(v)) => {
                let vx = ix + (iw - v.size.0) / 2;
                draw_map(ui, v, &level, vx, top + 14, None, None);
                cl::problems(&level, &v.map).into_iter().next()
            }
            Some(Err((_, e))) => {
                let e = e.clone();
                ui.canvas.text_wrapped(ix, top + 80, iw, 13.0, BAD, &e, 19);
                Some(e)
            }
            None => None,
        };
        let mut by = top + 240;
        if self.renaming {
            if ui.escape {
                self.renaming = false;
            } else if let Some(name) = ui.text_field(ID_RENAME, ix, by, iw, "New name, then Enter")
            {
                self.renaming = false;
                let name = cl::clean_name(&name);
                if !name.is_empty() {
                    let done = files::write(&path, &Level { name, ..level });
                    self.levels = None;
                    let all = self.levels(base);
                    self.sel = all.iter().position(|l| l.0 == path).unwrap_or(0);
                    return done.err().map(|e| Act::Say(false, e));
                }
            }
            return None;
        }
        if self.deleting {
            let ask = "Delete this level? This can't be undone.";
            ui.canvas.text(ix, by, 14.0, text_col(), ask, false);
            if ui.pill(ix, by + 28, 90, 32, "Delete", BAD) {
                self.deleting = false;
                self.levels = None;
                return Some(match std::fs::remove_file(&path) {
                    Ok(()) => Act::Say(true, format!("Deleted {}.", level.name)),
                    Err(e) => Act::Say(false, format!("Could not delete it: {e}")),
                });
            }
            if ui.pill(ix + 98, by + 28, 80, 32, "Keep", control()) || ui.escape {
                self.deleting = false;
            }
            return None;
        }
        let bw = (iw - 8) / 2;
        let play = if problem.is_none() {
            accent()
        } else {
            control()
        };
        if ui.pill(ix, by, bw, 34, "Play", play) {
            return Some(match problem {
                Some(p) => Act::Say(false, p),
                None => Act::Play(path, level.name),
            });
        }
        if ui.pill(ix + bw + 8, by, bw, 34, "Edit", control()) {
            self.mode = Mode::Edit(Box::new(Editor::new(path, level)));
            return None;
        }
        by += 42;
        let bw = (iw - 16) / 3;
        if ui.pill(ix, by, bw, 32, "Duplicate", control()) {
            return self.add(base, level).err().map(|e| Act::Say(false, e));
        }
        if ui.pill(ix + bw + 8, by, bw, 32, "Rename", control()) {
            self.renaming = true;
            ui.focus_text(ID_RENAME, &level.name);
        }
        if ui.pill(ix + 2 * (bw + 8), by, bw, 32, "Delete", control()) {
            self.deleting = true;
        }
        by += 44;
        let file = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let share = format!("To share it, send the file {file} from the levels folder.");
        by += ui
            .canvas
            .text_wrapped(ix, by, iw, 12.0, muted(), &share, 17)
            .max(34);
        if let Some(p) = problem {
            ui.canvas.text_wrapped(ix, by + 6, iw, 12.0, BAD, &p, 17);
        }
        None
    }

    fn draw_new(&mut self, ui: &mut Ui, (x, y, w, h): Area, base: &Path) -> Option<Act> {
        let game = self.files()?;
        if game.places.is_empty() {
            return Some(Act::Say(false, "Your game has no maps to build on.".into()));
        }
        let names: Vec<String> = game.places.iter().map(|p| p.name.clone()).collect();
        self.new_sel = self.new_sel.min(names.len() - 1);
        ui.canvas
            .text(x, y + 6, 14.0, text_col(), "Choose a map to build on", true);
        if ui.pill(x + w - 90, y, 90, 32, "Cancel", control()) || ui.escape {
            return None;
        }
        let (top, lw) = (y + 44, 220);
        let lh = h - 44;
        ui.canvas.glass_card(x, top, lw, lh, CARD_R);
        let off = ui.scroll_area(ID_MAPS, x, top + 4, lw, lh - 8, names.len() as i32 * 32);
        for (i, name) in names.iter().enumerate() {
            let ry = top + 4 + i as i32 * 32 - off;
            if ui.highlight(x + 4, ry, lw - 16, 30, 6, i == self.new_sel) {
                self.new_sel = i;
            }
            let name = elide(&ui.canvas, 13.0, name, false, lw - 44);
            ui.canvas
                .text(x + 16, ry + 8, 13.0, text_col(), &name, false);
        }
        ui.end_scroll_area();
        let (px, pw) = (x + lw + 14, w - lw - 14);
        let sel = self.new_sel;
        let game = self.files()?;
        let money = game.money;
        let place = &game.places[sel];
        let level = files::starter(place, place.name.clone(), money);
        self.mode = Mode::New;
        self.show(level.map, pw, lh - 60);
        match &self.view {
            Some(Ok(v)) => {
                let (size, vx) = (v.size, px + (pw - v.size.0) / 2);
                draw_map(ui, v, &level, vx, top, None, None);
                if ui.pill(
                    px + pw - 130,
                    top + size.1 + 12,
                    130,
                    34,
                    "Use this map",
                    accent(),
                ) {
                    match self.add(base, level) {
                        Ok(path) => {
                            let sel = self.sel;
                            let level = self.levels(base)[sel].1.clone();
                            self.mode = Mode::Edit(Box::new(Editor::new(path, level)));
                        }
                        Err(e) => return Some(Act::Say(false, e)),
                    }
                }
            }
            Some(Err((_, e))) => {
                let e = e.clone();
                ui.canvas.text_wrapped(px, top + 20, pw, 13.0, BAD, &e, 19);
            }
            None => (),
        }
        None
    }

    // ---------- the editor ----------

    fn draw_editor(&mut self, ui: &mut Ui, area: Area, mut ed: Editor) -> Option<Act> {
        let (x, y, w, h) = area;
        if !ui.typing() {
            for e in &ui.edits {
                if let EditEv::Key {
                    name,
                    shift,
                    cmd: true,
                } = e
                {
                    match name.as_str() {
                        "Z" | "z" => ed.step(!shift),
                        "Y" | "y" => ed.step(false),
                        _ => (),
                    }
                }
            }
        }
        // The size the map is drawn at does not matter to the checks.
        let body = (x, y + 80, w, h - 80 - 42);
        self.show(ed.level.map, w, body.3 - 46);
        if ed.problems.is_none() {
            ed.problems = Some(match &self.view {
                Some(Ok(v)) => cl::problems(&ed.level, &v.map),
                Some(Err((_, e))) => vec![e.clone()],
                None => vec!["This map can't be read.".into()],
            });
        }
        let dirty = ed.level != ed.saved;
        if ed.leaving {
            let ask = "Save your changes to this level?";
            ui.canvas.text(x, y + 8, 14.0, text_col(), ask, true);
            let save = ui.pill(x + w - 292, y, 84, 32, "Save", accent());
            let discard = ui.pill(x + w - 200, y, 100, 32, "Discard", control());
            if ui.pill(x + w - 92, y, 92, 32, "Go back", control()) || ui.escape {
                ed.leaving = false;
            } else if save || discard {
                let done = if save {
                    files::write(&ed.path, &ed.level)
                } else {
                    Ok(())
                };
                self.levels = None;
                if let Err(e) = done {
                    self.mode = Mode::Edit(Box::new(ed));
                    return Some(Act::Say(false, e));
                }
                return None;
            }
        } else {
            if ui.pill(x, y, 72, 32, "Back", control()) {
                if !dirty {
                    self.levels = None;
                    return None;
                }
                ed.leaving = true;
            }
            let name = elide(&ui.canvas, 15.0, &raw(&ed.level.name), true, w - 84 - 340);
            let end = ui.canvas.text(x + 84, y + 8, 15.0, text_col(), &name, true);
            if dirty {
                ui.canvas.circle(
                    end.max(x + 84) as f32 + 10.0,
                    y as f32 + 16.0,
                    3.0,
                    accent(),
                );
            }
            let (undo, redo) = (!ed.undo.is_empty(), !ed.redo.is_empty());
            let button = |ui: &mut Ui, i: i32, label: &str, on: bool, col: u32| {
                ui.pill(
                    x + w - 80 * i,
                    y,
                    72,
                    32,
                    label,
                    if on { col } else { field() },
                ) && on
            };
            if button(ui, 4, "Undo", undo, control()) {
                ed.step(true);
            }
            if button(ui, 3, "Redo", redo, control()) {
                ed.step(false);
            }
            let save = button(ui, 2, "Save", dirty, control());
            let play = button(ui, 1, "Play", true, accent());
            if save || play {
                let problem = ed.problems.as_ref().and_then(|p| p.first().cloned());
                let act = match files::write(&ed.path, &ed.level) {
                    Err(e) => Act::Say(false, e),
                    Ok(()) => {
                        ed.saved = ed.level.clone();
                        match problem {
                            _ if save => Act::Say(true, "Saved the level.".into()),
                            Some(p) => Act::Say(false, p),
                            None => Act::Play(ed.path.clone(), ed.level.name.clone()),
                        }
                    }
                };
                self.mode = Mode::Edit(Box::new(ed));
                return Some(act);
            }
        }
        if let Some(t) = ui.segmented(ID_TAB, x, y + 44, &["Map", "Waves", "Level"], ed.tab) {
            ed.tab = t;
        }
        let said = match ed.tab {
            0 => self.draw_map_tab(ui, body, &mut ed),
            1 => {
                self.draw_waves_tab(ui, body, &mut ed);
                None
            }
            _ => {
                draw_level_tab(ui, body, &mut ed);
                None
            }
        };
        // What is left to do.
        let by = y + h - 34;
        match ed.problems.as_deref() {
            Some([]) => {
                ui.canvas.circle(x as f32 + 5.0, by as f32 + 8.0, 3.5, GOOD);
                ui.canvas
                    .text(x + 16, by, 13.0, muted(), "Ready to play", false);
            }
            Some(list) => {
                ui.canvas.circle(x as f32 + 5.0, by as f32 + 8.0, 3.5, BAD);
                let more = match list.len() {
                    1 => String::new(),
                    n => format!(" And {} more.", n - 1),
                };
                let text = format!("{}{more}", list[0]);
                ui.canvas.text(x + 16, by, 13.0, muted(), &text, false);
            }
            None => (),
        }
        self.mode = Mode::Edit(Box::new(ed));
        said.map(|s| Act::Say(false, s.into()))
    }

    fn draw_map_tab(
        &mut self,
        ui: &mut Ui,
        (x, y, w, h): Area,
        ed: &mut Editor,
    ) -> Option<&'static str> {
        let tw = ui.segmented_width(&TOOLS);
        if let Some(t) = ui.segmented(ID_TOOL, x + w - tw, y - 36, &TOOLS, ed.tool) {
            ed.tool = t;
            ed.base = None;
        }
        let mut said = None;
        let mut over = None;
        if let Some(Ok(v)) = &self.view {
            let vx = x + (w - v.size.0) / 2;
            let (mx, my) = ui.mouse;
            if ui.hover(vx, y, v.size.0, v.size.1) {
                let to = |m: i32, size: i32, full: i64| m as i64 * full / size.max(1) as i64;
                over = v.map.hex_at((
                    to(mx - vx, v.size.0, v.map.pixels.0),
                    to(my - y, v.size.1, v.map.pixels.1),
                ));
            }
            let click = ui.clicked(vx, y, v.size.0, v.size.1);
            if ed.stroke && !ui.mouse_down && !click {
                ed.stroke = false;
                // Painted nothing new: no step.
                if ed.undo.last() == Some(&ed.level) {
                    ed.undo.pop();
                }
            }
            if let Some(at) = over {
                if ui.right_clicked(vx, y, v.size.0, v.size.1) {
                    said = ed.use_tool(5, at, &v.map);
                } else if click {
                    let steps = ed.undo.len();
                    let before = ed.level.clone();
                    said = ed.use_tool(ed.tool, at, &v.map);
                    // The rest of a drag belongs to this step.
                    if ed.tool <= 2 && ui.mouse_down {
                        if ed.undo.len() == steps && ed.level == before {
                            ed.undo.push(before);
                        }
                        ed.stroke = true;
                    }
                } else if ed.stroke && ui.mouse_down && ed.tool <= 2 {
                    said = ed.use_tool(ed.tool, at, &v.map);
                }
            }
            draw_map(ui, v, &ed.level, vx, y, over, ed.base);
        } else if let Some(Err((_, e))) = &self.view {
            let e = e.clone();
            ui.canvas.text_wrapped(x, y + 20, w, 13.0, BAD, &e, 19);
        }
        // Under the map: the picked base, or what the tool does.
        let ry = y + h - 44;
        if let Some((i, b)) = ed
            .base
            .and_then(|i| Some((i, ed.level.bases.get(i)?.clone())))
        {
            ui.canvas
                .row_text(x, ry, ROW, text_col(), &format!("Base {}", i + 1), true);
            ui.canvas
                .row_text(x + 80, ry, ROW, muted(), "Health", false);
            let id = ID_BASE_HP + i as u32;
            if let Some(hp) = ui.number_field(id, x + 130, ry, 210, &b.hp.to_string(), true) {
                let hp = hp.parse().unwrap_or(b.hp).clamp(1, cl::MAX_BASE_HP);
                ed.edit(|l| l.bases[i].hp = hp);
            }
            let look = format!("Look {} of {}", b.look + 1, cl::BASE_LOOKS);
            let d = stepper(ui, x + 350, ry + 9, 170, &look);
            if d != 0 {
                ed.edit(|l| l.bases[i].look = (b.look + d).rem_euclid(cl::BASE_LOOKS));
            }
            if ui.pill(x + w - 90, ry + 8, 90, 30, "Remove", control()) {
                ed.base = None;
                ed.edit(|l| drop(l.bases.remove(i)));
            }
        } else {
            ui.canvas
                .row_text(x, ry, ROW, section_col(), TOOL_HELP[ed.tool], false);
        }
        said
    }

    fn draw_waves_tab(&mut self, ui: &mut Ui, (x, y, w, h): Area, ed: &mut Editor) {
        // The waves.
        let lw = 200;
        let lh = h - 76;
        ui.canvas.glass_card(x, y, lw, lh, CARD_R);
        let count = ed.level.waves.len();
        let off = ui.scroll_area(ID_WAVES, x, y + 4, lw, lh - 8, count as i32 * 34);
        for i in 0..count {
            let ry = y + 4 + i as i32 * 34 - off;
            if ui.highlight(x + 4, ry, lw - 16, 32, 6, i == ed.wave) {
                ed.wave = i;
            }
            let wave = &ed.level.waves[i];
            let n: i64 = wave
                .groups
                .iter()
                .filter(|g| g.enemy != 0)
                .map(|g| g.count)
                .sum();
            let kind = kind_name(&wave.kind);
            let c = &mut ui.canvas;
            c.text(
                x + 16,
                ry + 8,
                13.0,
                text_col(),
                &format!("Wave {}", i + 1),
                true,
            );
            c.text(
                x + 84,
                ry + 9,
                12.0,
                muted(),
                &format!("{kind}, {n}"),
                false,
            );
        }
        ui.end_scroll_area();
        let i = ed.wave;
        let bw = (lw - 8) / 2;
        let by = y + lh + 8;
        if ui.pill(x, by, bw, 30, "Add", accent()) && count < cl::MAX_WAVES {
            let first = Group {
                enemy: 1,
                count: 8,
                entrance: cl::ANY_ENTRANCE,
            };
            let new = Wave {
                kind: "chain".into(),
                delay: 1000,
                groups: vec![first],
            };
            let at = if count == 0 { 0 } else { i + 1 };
            ed.edit(|l| l.waves.insert(at, new));
            ed.wave = at;
        }
        let has = count > 0;
        if ui.pill(x + bw + 8, by, bw, 30, "Copy", control()) && has && count < cl::MAX_WAVES {
            ed.edit(|l| l.waves.insert(i + 1, l.waves[i].clone()));
            ed.wave = i + 1;
        }
        let bw = (lw - 16) / 3;
        let by = by + 36;
        if ui.pill(x, by, bw, 30, "Up", control()) && i > 0 {
            ed.edit(|l| l.waves.swap(i, i - 1));
            ed.wave = i - 1;
        }
        if ui.pill(x + bw + 8, by, bw, 30, "Down", control()) && i + 1 < count {
            ed.edit(|l| l.waves.swap(i, i + 1));
            ed.wave = i + 1;
        }
        if ui.pill(x + 2 * (bw + 8), by, bw, 30, "Delete", control()) && has {
            ed.edit(|l| drop(l.waves.remove(i)));
        }

        // The picked wave.
        let (gx, gw) = (x + lw + 14, w - lw - 14);
        let i = ed.wave;
        let Some(wave) = ed.level.waves.get(i).cloned() else {
            ui.canvas
                .text(gx, y + 10, 14.0, muted(), "Add a wave to start.", false);
            return;
        };
        let kinds: Vec<&str> = cl::WAVE_TYPES.iter().map(|t| t.1).collect();
        let kind = cl::WAVE_TYPES
            .iter()
            .position(|t| t.0 == wave.kind)
            .unwrap_or(0);
        if let Some(k) = ui.segmented(ID_TYPE, gx, y, &kinds, kind) {
            ed.edit(|l| l.waves[i].kind = cl::WAVE_TYPES[k].0.into());
        }
        let gap = format!("{:.1} s apart", wave.delay as f32 / 1000.0);
        let d = stepper(ui, gx + gw - 160, y - 2, 160, &gap);
        if d != 0 {
            let delay = (wave.delay + d * 100).clamp(cl::ENEMY_DELAY.0, cl::ENEMY_DELAY.1);
            ed.edit(|l| l.waves[i].delay = delay);
        }

        // Its enemies, in the order they come.
        const CELL: i32 = 38;
        let per_row = (gw / CELL).max(1);
        let kinds = self.files().map_or(0, |f| f.enemies.len()) as i32 + 1;
        let palette = (kinds + per_row - 1) / per_row * CELL + 24;
        let (ly, lh) = (y + 34, h - 34 - palette - 6);
        ui.canvas.glass_card(gx, ly, gw, lh, CARD_R);
        let n = wave.groups.len();
        let off = ui.scroll_area(ID_GROUPS, gx, ly + 2, gw, lh - 4, n as i32 * LH);
        let mut change: Option<Box<dyn FnOnce(&mut Vec<Group>)>> = None;
        for (k, g) in wave.groups.iter().enumerate() {
            let ry = ly + 2 + k as i32 * LH - off;
            if ry + LH < ly || ry > ly + lh {
                continue;
            }
            let name = match g.enemy {
                0 => "Gap".to_string(),
                id => self.enemy_name(id),
            };
            if let Some(img) = self.enemy(g.enemy).filter(|_| g.enemy != 0) {
                fit(&mut ui.canvas, img, gx + 10, ry + 4, 32);
            }
            let name = elide(&ui.canvas, 13.0, &name, false, gw - 336);
            ui.canvas
                .text(gx + 50, ry + 12, 13.0, text_col(), &name, false);
            let right = gx + gw - 18;
            if ui.pill(right - 28, ry + 6, 28, 28, "x", control()) {
                change = Some(Box::new(move |l| {
                    l.remove(k);
                }));
            }
            if ui.pill(right - 74, ry + 6, 40, 28, "Up", control()) && k > 0 {
                change = Some(Box::new(move |l| l.swap(k, k - 1)));
            }
            let d = stepper(ui, right - 180, ry + 6, 98, &g.count.to_string());
            if d != 0 {
                let room = (cl::MAX_WAVE_LENGTH - wave.len()) as i64;
                let count = (g.count + d).clamp(1, g.count + room.max(0));
                change = Some(Box::new(move |l| l[k].count = count));
            }
            if g.enemy != 0 {
                let label = match g.entrance {
                    cl::ANY_ENTRANCE => "All entrances".to_string(),
                    e => format!("Entrance {}", e + 1),
                };
                let (ex, ew) = (right - 286, 98);
                let t = ui.hover_t(ex, ry + 6, ew, 28);
                ui.canvas
                    .round_rect(ex, ry + 6, ew, 28, 6, mix(field(), card_hover(), t));
                ui.canvas
                    .text_centered(ex + ew / 2, ry + 13, 12.0, text_col(), &label, false);
                if ui.clicked(ex, ry + 6, ew, 28) {
                    let many = ed.level.entrances.len() as i64;
                    let next = if g.entrance + 1 >= many {
                        cl::ANY_ENTRANCE
                    } else {
                        g.entrance + 1
                    };
                    change = Some(Box::new(move |l| l[k].entrance = next));
                }
            }
        }
        ui.end_scroll_area();
        if n == 0 {
            let text = "Click an enemy below to add it.";
            ui.canvas.text(gx + 16, ly + 14, 13.0, muted(), text, false);
        }

        // Every enemy, to add.
        let py = ly + lh + 6;
        let ids: Vec<i64> = self
            .files()
            .map(|f| f.enemies.iter().map(|e| e.id).chain([0]).collect())
            .unwrap_or_default();
        let mut help = format!(
            "{} of {} places used. Click an enemy to add it.",
            wave.len(),
            cl::MAX_WAVE_LENGTH
        );
        for (k, id) in ids.into_iter().enumerate() {
            let k = k as i32;
            let (cx, cy) = (gx + k % per_row * CELL, py + 22 + k / per_row * CELL);
            let s = CELL - 4;
            let t = ui.hover_t(cx, cy, s, s);
            ui.canvas
                .round_rect(cx, cy, s, s, 6, mix(field(), card_hover(), t));
            if id == 0 {
                ui.canvas
                    .text_centered(cx + s / 2, cy + 10, 11.0, muted(), "Gap", false);
            } else if let Some(img) = self.enemy(id) {
                fit(&mut ui.canvas, img, cx + 3, cy + 3, s - 6);
            }
            if ui.hover(cx, cy, s, s) {
                help = match id {
                    0 => "A gap: nobody comes for a moment.".into(),
                    _ => self.enemy_about(id),
                };
            }
            if ui.clicked(cx, cy, s, s) && wave.len() < cl::MAX_WAVE_LENGTH {
                let count = if id == 0 { 1 } else { 5 };
                let count = count.min((cl::MAX_WAVE_LENGTH - wave.len()) as i64);
                change = Some(Box::new(move |l| match l.last_mut() {
                    Some(g) if g.enemy == id => g.count += count,
                    _ => l.push(Group {
                        enemy: id,
                        count,
                        entrance: cl::ANY_ENTRANCE,
                    }),
                }));
            }
        }
        ui.canvas
            .text(gx, py + 2, 12.0, section_col(), &help, false);
        if let Some(change) = change {
            ed.edit(|l| change(&mut l.waves[i].groups));
        }
    }

    fn enemy_name(&mut self, id: i64) -> String {
        let enemy = self
            .files()
            .and_then(|f| f.enemies.iter().find(|e| e.id == id));
        enemy.map_or(format!("Enemy {id}"), |e| e.name.clone())
    }

    fn enemy_about(&mut self, id: i64) -> String {
        let enemy = self
            .files()
            .and_then(|f| f.enemies.iter().find(|e| e.id == id));
        enemy.map_or(String::new(), |e| {
            let flies = if e.flies { ", flies" } else { "" };
            format!("{}, {:.0} health{flies}", e.name, e.hp)
        })
    }
}

fn kind_name(kind: &str) -> &'static str {
    cl::WAVE_TYPES
        .iter()
        .find(|t| t.0 == kind)
        .map_or("", |t| t.1)
}

fn draw_level_tab(ui: &mut Ui, (x, y, w, _): Area, ed: &mut Editor) {
    let l = ed.level.clone();
    let r = ui.card(x, y, w, 4);
    ui.row(x, r, w, "Name", true);
    if let Some(name) = ui.name_field(ID_NAME, x, r, w, &l.name, true) {
        let name = cl::clean_name(&name);
        if !name.is_empty() {
            ed.edit(|l| l.name = name);
        }
    }
    ui.row(x, r + ROW, w, "Starting money", true);
    if let Some(v) = ui.number_field(ID_MONEY, x, r + ROW, w, &l.money.to_string(), true) {
        let v = v.parse().unwrap_or(l.money).clamp(0, cl::MAX_MONEY);
        ed.edit(|l| l.money = v);
    }
    ui.row(x, r + 2 * ROW, w, "Seconds between waves", true);
    let secs = (l.wave_delay / 1000).to_string();
    if let Some(v) = ui.number_field(ID_PAUSE, x, r + 2 * ROW, w, &secs, true) {
        let v = v
            .parse::<i64>()
            .unwrap_or(l.wave_delay / 1000)
            .saturating_mul(1000);
        ed.edit(|l| l.wave_delay = v.clamp(cl::WAVE_DELAY.0, cl::WAVE_DELAY.1));
    }
    // -90% to +300% in tens. A level from elsewhere may be past the end.
    ui.row(x, r + 3 * ROW, w, "Enemy health", true);
    let at = ((l.enemy_health + 90) / 10).clamp(0, 39) as usize;
    let shown = format!("{:+}%", l.enemy_health);
    if let Some(i) = ui.slider(ID_HEALTH, x, r + 3 * ROW, w, 40, at, &shown) {
        // A drag on the slider is one step.
        ed.edit(|l| l.enemy_health = i as i64 * 10 - 90);
        ed.stroke = true;
    }
    if !ui.mouse_down {
        ed.stroke = false;
    }
    let about = "Players use the towers they own. The game's levels have no list of allowed \
                 towers, so a level can't choose them. Items you use in a custom level stay \
                 yours. Nothing you do in one is saved.";
    let ty = r + 4 * ROW + 18;
    let end = ty + ui.canvas.text_wrapped(x, ty, w, 13.0, muted(), about, 19);
    ui.canvas
        .text(x, end.max(ty + 38) + 8, 13.0, muted(), NOTE, false);
}

/// "-  text  +", 28 high. Returns -1, 0 or 1.
fn stepper(ui: &mut Ui, x: i32, y: i32, w: i32, text: &str) -> i64 {
    let less = ui.pill(x, y, 28, 28, "-", control());
    let more = ui.pill(x + w - 28, y, 28, 28, "+", control());
    ui.canvas
        .text_centered(x + w / 2, y + 7, 13.0, text_col(), text, false);
    more as i64 - less as i64
}

/// Draws a picture in the middle of a square, as large as fits.
fn fit(c: &mut Canvas, img: &Img, x: i32, y: i32, size: i32) {
    let (w, h) = img.size();
    let s = size as f32 / w.max(h).max(1) as f32;
    let (w, h) = ((w as f32 * s) as i32, (h as f32 * s) as i32);
    c.blit(
        img,
        x + (size - w) / 2,
        y + (size - h) / 2,
        w.max(1),
        h.max(1),
    );
}

/// The map with the level on it.
fn draw_map(
    ui: &mut Ui,
    v: &View,
    level: &Level,
    x: i32,
    y: i32,
    over: Option<Pos>,
    base: Option<usize>,
) {
    let (w, h) = v.size;
    let s = w as f32 / v.map.pixels.0 as f32;
    let c = &mut ui.canvas;
    c.push_clip(x, y, w, h);
    c.blit(&v.img, x, y, w, h);
    let at = |p: Pos| {
        let (px, py) = v.map.center(p);
        (x as f32 + px as f32 * s, y as f32 + py as f32 * s)
    };
    let corners = v.map.corners().map(|(a, b)| (a * s, b * s));
    let fill = |c: &mut Canvas, p: Pos, col: u32, alpha: f32| {
        let (cx, cy) = at(p);
        // Half as wide as the flat top at the top, and widest in the middle.
        let (flat, tip, half) = (corners[0].0, corners[1].0, corners[2].1);
        for row in (cy - half) as i32 + 1..(cy + half) as i32 {
            let t = 1.0 - ((row as f32 - cy).abs() / half).min(1.0);
            let r = flat + (tip - flat) * t;
            c.fill_rect_a((cx - r) as i32, row, (2.0 * r) as i32, 1, col, alpha);
        }
    };
    let outline = |c: &mut Canvas, p: Pos, col: u32, thick: f32| {
        let (cx, cy) = at(p);
        for i in 0..6 {
            let (a, b) = (corners[i], corners[(i + 1) % 6]);
            c.line(cx + a.0, cy + a.1, cx + b.0, cy + b.1, thick, col);
        }
    };
    for i in 0..v.map.w * v.map.h {
        let p = (i % v.map.w, i / v.map.w);
        match v.map.cell(level, p) {
            (false, _) => fill(c, p, BAD, 0.22),
            (true, false) => fill(c, p, GOLD, 0.22),
            _ => (),
        }
    }
    for h in &level.hexes {
        let col = match h.1 {
            Hex::Blocked => BAD,
            Hex::Open => GOOD,
            Hex::NoTowers => GOLD,
        };
        outline(c, h.0, col, 1.6);
    }
    let r = (corners[2].1 * 0.75).max(6.0);
    let mark = |c: &mut Canvas, p: Pos, col: u32, text: &str, picked: bool| {
        let (cx, cy) = at(p);
        c.circle(cx, cy, r + if picked { 4.0 } else { 1.5 }, text_col());
        c.circle(cx, cy, r, col);
        let size = (r * 1.2).max(9.0);
        c.text_centered(
            cx as i32,
            (cy - size / 2.0) as i32 - 1,
            size,
            on_color(col),
            text,
            true,
        );
    };
    for (i, &e) in level.entrances.iter().enumerate() {
        mark(c, e, BAD, &(i + 1).to_string(), false);
    }
    for (i, b) in level.bases.iter().enumerate() {
        mark(c, b.at, accent(), "B", base == Some(i));
    }
    if let Some(p) = over {
        outline(c, p, text_col(), 2.0);
    }
    c.pop_clip();
}

impl App {
    pub(crate) fn draw_levels(&mut self, ui: &mut Ui, area: Area, running: bool) {
        let game = self
            .games
            .iter()
            .find(|g| g.bundle_id == SPICE)
            .map(|g| g.path.clone());
        let (base, sandbox) = (self.base.clone(), self.sandbox(SPICE));
        match self.levels.draw(ui, area, &base, &sandbox, game.as_deref()) {
            Some(Act::Say(ok, text)) => self.set_status(ok, text),
            Some(Act::Play(..)) if running => self.set_status(false, "Close the game first."),
            Some(Act::Play(..)) if self.settings.original => self.set_status(
                false,
                "Original mode is on. Turn it off in Settings to play custom levels.",
            ),
            Some(Act::Play(path, name)) => self.play_level(&path, &name, game),
            None => (),
        }
    }

    /// Starts the game with a custom level.
    fn play_level(&mut self, path: &Path, name: &str, game: Option<PathBuf>) {
        if !self.settings.offline_fix {
            self.set_status(
                false,
                "Turn on Offline fix on the Debug page to play custom levels.",
            );
            return;
        }
        if let Some(g) = game {
            self.settings.selected = g.to_string_lossy().into_owned();
        }
        self.mp_env = vec![
            (cl::ENV, path.to_string_lossy().into_owned()),
            ("TOUCHHLE_SKIP_MOVIES", "1".into()),
        ];
        self.launch();
        if self.child.is_some() {
            self.set_status(
                true,
                format!("Starting {name}. It opens by itself after loading."),
            );
        } else if self.modification.is_none() {
            // It did not start: a later Play is for the stock game.
            self.mp_env.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor() -> (Editor, Map) {
        let cells = "<c><w>1</w><b>1</b><p>0</p></c>".repeat(16);
        let xml = format!(
            "<xml><hex_offset_x>0</hex_offset_x><hex_offset_y>0</hex_offset_y><hex_width>4\
             </hex_width><hex_height>4</hex_height><hex_base>44</hex_base><hex_side>22\
             </hex_side><hex_h>62</hex_h><width_pixels>400</width_pixels><height_pixels>400\
             </height_pixels><hex_grid>{cells}</hex_grid></xml>"
        );
        let place = files::Place {
            map: 1,
            name: String::new(),
            entrances: vec![(0, 0), (3, 0)],
            bases: vec![],
        };
        let level = files::starter(&place, "A".into(), 100);
        (
            Editor::new(PathBuf::new(), level),
            Map::parse(xml.as_bytes()).unwrap(),
        )
    }

    #[test]
    fn undo_and_redo() {
        let (mut ed, map) = editor();
        let start = ed.level.clone();
        ed.use_tool(0, (1, 1), &map);
        ed.stroke = true;
        ed.use_tool(0, (1, 2), &map);
        ed.stroke = false;
        ed.use_tool(4, (2, 2), &map);
        let end = ed.level.clone();
        assert_eq!((end.hexes.len(), end.bases.len()), (2, 1));
        ed.step(true);
        ed.step(true);
        assert_eq!(ed.level, start);
        ed.step(true);
        ed.step(false);
        ed.step(false);
        assert_eq!(ed.level, end);
        // The stock hex again: nothing to remember.
        ed.use_tool(1, (1, 1), &map);
        assert_eq!(ed.level.hexes.len(), 1);
        assert!(ed.redo.is_empty());
    }

    #[test]
    fn waves_follow_their_entrances() {
        let (mut ed, map) = editor();
        ed.level.waves[0].groups[0].entrance = 0;
        ed.level.waves[1].groups[0].entrance = 1;
        ed.use_tool(5, (0, 0), &map);
        assert_eq!(ed.level.entrances, vec![(3, 0)]);
        assert_eq!(ed.level.waves[0].groups[0].entrance, cl::ANY_ENTRANCE);
        assert_eq!(ed.level.waves[1].groups[0].entrance, 0);
    }
}
