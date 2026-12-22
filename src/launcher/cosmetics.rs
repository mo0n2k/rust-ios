/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The Cosmetics page: makes, picks and shares looks (`touchHLE::looks`) for
//! the player's character. The preview is made from the player's own copy of
//! the game and the server files, with the same code the game uses.

use crate::picker::Kind;
use crate::profile::{self, Piece, Profile};
use crate::ui::*;
use crate::{App, SPICE};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use touchHLE::looks::{self, Colour, Look, Picture, PARTS, WHOLE};

const LIST_ID: u32 = 7601;
const PART_ID: u32 = 7602;
const NAME_ID: u32 = 7603;
const PICTURE_ID: u32 = 7604;
const IMPORT_ID: u32 = 7605;
const SHARE_ID: u32 = 7606;
/// Sliders: hue, saturation, brightness, then a picture's three.
const SLIDER_ID: u32 = 7610;
/// Side of the pictures the preview is made of.
const SIDE: u32 = 256;
const MAX_FILE: u64 = 8 * 1024 * 1024;

/// A game picture at the preview's size, or None when it can't be found.
type Sheet = Option<Vec<u8>>;

#[derive(Default)]
pub struct Page {
    pub read: bool,
    looks: Vec<(String, Look)>,
    /// The file name of the look worn and edited, if any.
    active: Option<String>,
    look: Look,
    /// Changed since it was saved.
    pub dirty: bool,
    /// Index into [PARTS].
    part: usize,
    worn: Vec<Piece>,
    sheets: HashMap<String, Sheet>,
    preview: Option<Img>,
    /// Delete was clicked once.
    sure: bool,
}

/// The slot number of a profile's outfit piece.
fn slot(piece: &Piece) -> u8 {
    piece.file.as_deref().and_then(looks::part_of).unwrap_or(12)
}

/// Draws `top` over `out`, both premultiplied.
fn over(out: &mut [u8], top: &[u8]) {
    for (d, s) in out.chunks_exact_mut(4).zip(top.chunks_exact(4)) {
        let keep = 255 - s[3] as u32;
        for k in 0..4 {
            d[k] = (s[k] as u32 + (d[k] as u32 * keep + 127) / 255).min(255) as u8;
        }
    }
}

/// Reads a file the player picked, up to `most` bytes.
fn read_picked(path: &str, most: u64) -> Result<Vec<u8>, String> {
    let mut v = vec![];
    std::fs::File::open(path)
        .and_then(|f| f.take(most + 1).read_to_end(&mut v))
        .map_err(|e| format!("Could not read the file: {e}"))?;
    if v.len() as u64 > most {
        return Err("The file is too big.".into());
    }
    Ok(v)
}

impl Page {
    fn load(&mut self, base: &Path, sandbox: &Path) {
        self.read = true;
        self.sure = false;
        self.looks = looks::list(base);
        self.active = looks::active(base).filter(|a| self.looks.iter().any(|l| l.0 == *a));
        let look = self
            .looks
            .iter()
            .find(|l| Some(&l.0) == self.active.as_ref());
        self.look = look.map(|l| l.1.clone()).unwrap_or_default();
        self.worn = Profile::read(sandbox).map(|p| p.outfit).unwrap_or_default();
        if self.worn.is_empty() {
            // No save yet: the character everyone starts with.
            for file in ["hero_body_0.png", "hero_eyes_0.png"] {
                self.worn.push(Piece {
                    slot: String::new(),
                    name: String::new(),
                    file: Some(file.into()),
                    covers: false,
                });
            }
        }
        self.sheets.clear();
        self.preview = None;
    }

    fn draw_preview(&mut self, base: &Path, game: Option<&Path>) -> Img {
        let empty = vec![0u8; (SIDE * SIDE * 4) as usize];
        let mut out = empty.clone();
        // The parts drawn, back to front, as in the game.
        let mut parts: Vec<(u8, Option<String>)> = if self.look.pictures.contains_key(&WHOLE) {
            vec![(1, None)]
        } else {
            self.worn
                .iter()
                .map(|p| (slot(p), p.file.clone()))
                .collect()
        };
        const ORDER: [u8; 11] = [1, 2, 3, 5, 6, 9, 11, 12, 7, 8, 10];
        let costume = self.worn.iter().any(|p| p.covers);
        for part in self.look.pictures.keys().filter(|p| **p != WHOLE) {
            // A costume hides clothes, but not what is held or tied on.
            let shown = !costume || matches!(part, 3 | 7 | 8 | 9 | 11);
            if shown && !parts.iter().any(|p| p.0 == *part) {
                parts.push((*part, None));
            }
        }
        parts.sort_by_key(|p| ORDER.iter().position(|o| *o == p.0));
        for (part, file) in parts {
            let mut px = match file {
                Some(f) => {
                    let sheet = self.sheets.entry(f).or_insert_with_key(|f| {
                        looks::clothes(base, f, SIDE).or_else(|| {
                            let (size, px) = profile::sheet(base, game, f)?;
                            Some(looks::shrink(&px, size, SIDE))
                        })
                    });
                    match sheet {
                        Some(px) => px.clone(),
                        None => continue,
                    }
                }
                None => empty.clone(),
            };
            self.look.dress(part, &mut px, SIDE);
            over(&mut out, &px);
        }
        Img::from_premultiplied((SIDE, SIDE), &out)
    }

    fn changed(&mut self) {
        self.dirty = true;
        self.preview = None;
    }
}

impl App {
    /// Saves a look as a new one and wears it. One that is there already is
    /// worn again.
    pub(crate) fn wear_new_look(&mut self, look: &Look) -> Result<(), String> {
        self.save_look();
        let old = looks::list(&self.base).into_iter().find(|l| l.1 == *look);
        let file = match old {
            Some((file, _)) => file,
            None => looks::save(&self.base, look, None)?,
        };
        looks::set_active(&self.base, Some(&file))?;
        self.cosmetics.read = false;
        Ok(())
    }

    /// Writes the look being edited, if it changed.
    fn save_look(&mut self) {
        let p = &mut self.cosmetics;
        if !std::mem::take(&mut p.dirty) {
            return;
        }
        let Some(file) = p.active.clone() else {
            return;
        };
        if let Some(l) = p.looks.iter_mut().find(|l| l.0 == file) {
            l.1 = p.look.clone();
        }
        if let Err(e) = looks::save(&self.base, &self.cosmetics.look, Some(&file)) {
            self.set_status(false, e);
        }
    }

    pub(crate) fn draw_cosmetics(&mut self, ui: &mut Ui, (x, y, w, h): (i32, i32, i32, i32)) {
        if self.settings.for_play().extras.get("custom_looks") == 0 {
            ui.card(x, y, w, 2);
            let t = "Custom looks are off. Turn them on in Extras.";
            ui.canvas.text(x + 18, y + 24, 14.0, text_col(), t, true);
            let t = "In Original mode they are always off.";
            ui.canvas.text(x + 18, y + 52, 12.5, muted(), t, false);
            return;
        }
        let base = self.base.clone();
        if !self.cosmetics.read {
            self.cosmetics.load(&base, &self.sandbox(SPICE));
        }
        let (lw, pw, gap) = (172, 220, 12);
        let mw = w - lw - pw - 2 * gap;
        self.draw_look_list(ui, (x, y, lw, h));
        if self.cosmetics.active.is_some() {
            self.draw_look_parts(ui, (x + lw + gap, y, mw));
        } else {
            let mx = x + lw + gap;
            ui.section(mx, y, "Colours");
            ui.canvas.glass_card(mx, y + 18, mw, 110, CARD_R);
            let t = "You wear the game's own outfit. Make a new look to change its colours or add your own pictures. The game's files and your save stay as they are.";
            ui.canvas
                .text_wrapped(mx + 18, y + 36, mw - 36, 13.0, muted(), t, 19);
        }
        self.draw_look_preview(ui, (x + w - pw, y, pw));
        // Once the mouse is up, so a drag doesn't write on every step.
        if !ui.mouse_down {
            self.save_look();
        }
    }

    fn draw_look_list(&mut self, ui: &mut Ui, (x, y, w, h): (i32, i32, i32, i32)) {
        const ITEM: i32 = 40;
        ui.section(x, y, "Looks");
        let lh = h - 18 - 2 * 42;
        ui.canvas.glass_card(x, y + 18, w, lh, CARD_R);
        let n = self.cosmetics.looks.len() as i32 + 1;
        let off = ui.scroll_area(LIST_ID, x, y + 22, w, lh - 8, n * ITEM);
        let mut pick = None;
        for i in 0..n {
            let ry = y + 22 + i * ITEM - off;
            let look = (i > 0).then(|| &self.cosmetics.looks[i as usize - 1]);
            let on = look.map(|l| &l.0) == self.cosmetics.active.as_ref();
            let name = look.map_or("The game's own".into(), |l| touchHLE::lang::raw(&l.1.name));
            let name = crate::editor_page::elide(&ui.canvas, 13.5, &name, on, w - 36);
            if ui.highlight(x + 6, ry + 2, w - 12, ITEM - 4, 8, on) && !on {
                pick = Some(look.map(|l| l.0.clone()));
            }
            ui.canvas.text(x + 18, ry + 11, 13.5, text_col(), &name, on);
        }
        ui.end_scroll_area();
        let by = y + h - 76;
        if ui.pill(x, by, w, 34, "New look", accent()) {
            let look = Look {
                name: format!("Look {n}"),
                ..Default::default()
            };
            match looks::save(&self.base, &look, None) {
                Ok(file) => pick = Some(Some(file)),
                Err(e) => self.set_status(false, e),
            }
        }
        if let Some(path) = ui.browse(IMPORT_ID, x, by + 42, w, 34, "Import a look", Kind::Look) {
            let done = read_picked(&path, looks::MAX_LOOK as u64)
                .and_then(|b| looks::import_look(&b))
                .and_then(|look| self.wear_new_look(&look).map(|_| look.name));
            match done {
                Ok(name) => self.set_status(true, format!("Now wearing \"{name}\"")),
                Err(e) => self.set_status(false, e),
            }
        }
        if let Some(file) = pick {
            self.save_look();
            if let Err(e) = looks::set_active(&self.base, file.as_deref()) {
                self.set_status(false, e);
            }
            self.cosmetics.read = false;
        }
    }

    fn draw_look_parts(&mut self, ui: &mut Ui, (x, y, w): (i32, i32, i32)) {
        let p = &mut self.cosmetics;
        ui.section(x, y, "Colours");
        let mut ry = ui.card(x, y + 18, w, 6);
        ui.row(x, ry, w, "Part", true);
        let names: Vec<String> = PARTS.iter().map(|p| p.1.to_string()).collect();
        if let Some(i) = ui.combo(PART_ID, x, ry, w, &names, p.part) {
            p.part = i;
        }
        ry += ROW;
        let part = PARTS[p.part].0;
        let mut c = p.look.colour(part);
        let old = c;
        ui.row(x, ry, w, "Colour", true);
        let t = format!("{}°", c.hue);
        let now = ((c.hue + 180) / 5) as usize;
        if let Some(i) = ui.slider(SLIDER_ID, x, ry, w, 73, now, &t) {
            c.hue = i as i16 * 5 - 180;
        }
        ry += ROW;
        for (k, (label, v)) in [
            ("Strength", &mut c.saturation),
            ("Brightness", &mut c.brightness),
        ]
        .into_iter()
        .enumerate()
        {
            ui.row(x, ry, w, label, true);
            let t = format!("{v}%");
            let id = SLIDER_ID + 1 + k as u32;
            if let Some(i) = ui.slider(id, x, ry, w, 41, *v as usize / 5, &t) {
                *v = i as u8 * 5;
            }
            ry += ROW;
        }
        ui.row(x, ry, w, "Paint it in one colour", true);
        if ui.toggle(x, ry, w, c.paint) {
            c.paint = !c.paint;
        }
        ry += ROW;
        if c != old {
            p.look.colours.insert(part, c);
            p.changed();
        }
        let own = p.look.colours.contains_key(&part);
        let (label, stock) = match (part, own) {
            (WHOLE, _) => ("Back to the game's colours", !own),
            (_, true) => ("Same as everything else", false),
            _ => ("Keep the game's colours", old == Colour::default()),
        };
        if ui.action_row(x, ry, w, label, !stock) && !stock {
            if own {
                p.look.colours.remove(&part);
            } else {
                p.look.colours.insert(part, Colour::default());
            }
            p.changed();
        }
        ry += ROW + 18;

        // A picture of the player's own.
        ui.section(x, ry, "Your own picture");
        let has = p.look.pictures.contains_key(&part);
        ui.canvas
            .glass_card(x, ry + 18, w, if has { 60 + 3 * ROW } else { 116 }, CARD_R);
        ry += 30;
        let bw = (w - 36 - 10) / 2;
        let label = if has { "Change PNG" } else { "Choose a PNG" };
        let mut said = None;
        if let Some(path) = ui.browse(PICTURE_ID, x + 18, ry, bw, 34, label, Kind::Image) {
            match read_picked(&path, MAX_FILE).and_then(|b| Picture::import(&b)) {
                Ok(pic) => {
                    p.look.pictures.insert(part, pic);
                    p.changed();
                }
                Err(e) => said = Some(e),
            }
        }
        if has && ui.pill(x + 28 + bw, ry, bw, 34, "Remove", control()) {
            p.look.pictures.remove(&part);
            p.changed();
        }
        ry += 42;
        if let Some(pic) = p.look.pictures.get_mut(&part).filter(|_| has) {
            let mut moved = false;
            for (k, (label, low, steps, unit)) in [
                ("Size", 10, 59, "%"),
                ("Left or right", -256, 65, ""),
                ("Up or down", -256, 65, ""),
            ]
            .into_iter()
            .enumerate()
            {
                let step = if k == 0 { 5 } else { 8 };
                ui.row(x, ry, w, label, true);
                let t = format!("{}{unit}", pic.place[k]);
                let now = ((pic.place[k] - low) / step).max(0) as usize;
                let id = SLIDER_ID + 3 + k as u32;
                if let Some(i) = ui.slider(id, x, ry, w, steps, now, &t) {
                    pic.place[k] = low + i as i16 * step;
                    moved = true;
                }
                ry += ROW;
            }
            if moved {
                p.changed();
            }
        } else {
            let t = if part == WHOLE {
                "Replaces the whole character. A 512 by 512 picture with a see-through background fits best."
            } else {
                "Worn instead of the game's. A 512 by 512 picture stays where it is, others are placed for you."
            };
            ui.canvas
                .text_wrapped(x + 18, ry + 4, w - 36, 12.0, muted(), t, 17);
        }
        if let Some(e) = said {
            self.set_status(false, e);
        }
    }

    fn draw_look_preview(&mut self, ui: &mut Ui, (x, y, w): (i32, i32, i32)) {
        ui.section(x, y, "Preview");
        ui.canvas.glass_card(x, y + 18, w, w, CARD_R);
        if self.cosmetics.preview.is_none() {
            let game = self.games.iter().find(|g| g.bundle_id == SPICE);
            let game: Option<PathBuf> = game.map(|g| g.path.clone());
            let img = self.cosmetics.draw_preview(&self.base, game.as_deref());
            self.cosmetics.preview = Some(img);
        }
        if self.cosmetics.sheets.values().all(|s| s.is_none())
            && !self.cosmetics.look.pictures.contains_key(&WHOLE)
        {
            let t = "Add the game first to see your character here.";
            ui.canvas
                .text_wrapped(x + 18, y + 90, w - 36, 13.0, muted(), t, 19);
        } else if let Some(img) = &self.cosmetics.preview {
            ui.canvas.blit(img, x + 8, y + 26, w - 16, w - 16);
        }
        let mut ty = y + 18 + w + 14;
        if self.cosmetics.active.is_some() {
            ui.canvas.glass_card(x, ty, w, ROW, CARD_R);
            ui.row(x, ty, w, "Name", true);
            let name = self.cosmetics.look.name.clone();
            if let Some(n) = ui.name_field(NAME_ID, x, ty, w, &name, true) {
                let n = looks::clean_name(&n);
                if !n.is_empty() {
                    self.cosmetics.look.name = n;
                    self.cosmetics.dirty = true;
                }
            }
            ty += ROW + 10;
            let bw = (w - 10) / 2;
            if let Some(dir) = ui.browse(SHARE_ID, x, ty, bw, 34, "Share", Kind::Folder) {
                match self.share_look(Path::new(&dir)) {
                    Ok(name) => self.set_status(true, format!("Saved as {name}")),
                    Err(e) => self.set_status(false, e),
                }
            }
            let (label, col) = match self.cosmetics.sure {
                true => ("Really delete?", BAD),
                false => ("Delete", control()),
            };
            if ui.pill(x + bw + 10, ty, bw, 34, label, col) {
                if std::mem::replace(&mut self.cosmetics.sure, true) {
                    self.delete_look();
                }
            }
            ty += 46;
        }
        let t = "In multiplayer others see your colours on the game's outfit. Your own pictures stay on this computer. Changes show the next time you start the game.";
        ui.canvas.text_wrapped(x, ty, w, 11.5, muted(), t, 16);
    }

    /// Writes the look into a folder, without replacing anything there.
    fn share_look(&mut self, dir: &Path) -> Result<String, String> {
        self.save_look();
        let bytes = looks::export_look(&self.cosmetics.look)?;
        let stem = self.cosmetics.active.clone().unwrap_or_default();
        let stem = stem.trim_end_matches(".spicelook").to_string();
        for n in 1..1000 {
            let end = if n == 1 {
                String::new()
            } else {
                format!(" ({n})")
            };
            let name = format!("{stem}{end}.{}", looks::EXTENSION);
            let new = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(dir.join(&name));
            match new {
                Ok(mut f) => {
                    return std::io::Write::write_all(&mut f, &bytes)
                        .map(|_| name)
                        .map_err(|e| format!("Could not save it: {e}"));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(format!("Could not save it: {e}")),
            }
        }
        Err("There are too many files with that name.".into())
    }

    fn delete_look(&mut self) {
        let Some(file) = self.cosmetics.active.take() else {
            return;
        };
        self.cosmetics.dirty = false;
        let gone = looks::set_active(&self.base, None).and_then(|_| {
            std::fs::remove_file(looks::folder(&self.base).join(&file))
                .map_err(|e| format!("Could not delete it: {e}"))
        });
        if let Err(e) = gone {
            self.set_status(false, e);
        }
        self.cosmetics.read = false;
    }
}
