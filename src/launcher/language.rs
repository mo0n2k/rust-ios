/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The language picker, on the Settings page and the first setup page.
//! The translating itself is in src/lang.rs.

use crate::ui::*;
use crate::App;
use touchHLE::lang::{self, LANGUAGES};

const COMBO_ID: u32 = 1990;

impl App {
    /// The picker in a card of its own, `w` wide.
    pub(crate) fn draw_language(&mut self, ui: &mut Ui, x: i32, y: i32, w: i32) {
        ui.section(x, y, "Language");
        let r = ui.card(x, y + 18, w, 1);
        ui.row(x, r, w, "Language", true);
        // Only what this computer has the letters for.
        let shown: Vec<_> = LANGUAGES.iter().filter(|l| l.available()).collect();
        let mut names = vec!["Automatic".to_string()];
        names.extend(shown.iter().map(|l| lang::raw(l.name)));
        let set = &self.settings.language;
        let cur = shown
            .iter()
            .position(|l| l.code == set)
            .map_or(0, |i| i + 1);
        if let Some(i) = ui.combo(COMBO_ID, x, r, w, &names, cur) {
            let code = i.checked_sub(1).map_or("", |i| shown[i].code);
            self.settings.language = code.into();
            self.settings.save(&self.base);
            lang::set(code);
        }
    }
}
