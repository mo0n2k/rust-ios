//! The Discord status switch on the Settings page. The game itself talks to
//! Discord (src/presence.rs); the launcher only turns it on.

use crate::ui::*;
use crate::App;

/// Tells the game to show the status.
pub const ENV: &str = "TOUCHHLE_DISCORD";

impl App {
    pub fn draw_discord(&mut self, ui: &mut Ui, x: i32, y: i32, w: i32) {
        let available = touchHLE::presence::available();
        ui.section(x, y, "Discord");
        let r = ui.card(x, y + 18, w, 1);
        ui.row(x, r, w, "Show what I'm playing", available);
        if available && ui.toggle(x, r, w, self.settings.discord) {
            self.settings.discord = !self.settings.discord;
            self.settings.save(&self.base);
        }
        let note = if available {
            "Other people on Discord can see your level and wave."
        } else {
            "Not available in this version yet."
        };
        ui.canvas
            .text(x + 2, y + 18 + ROW + 8, 12.0, section_col(), note, false);
    }
}
