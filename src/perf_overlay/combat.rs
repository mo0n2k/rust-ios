/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Extras for the fight in a level of Spice Bandits HD 1.14: [damage]
//! numbers, [towers] stats and [endless] mode. All off unless asked for.
//!
//! [update] reads the game every frame; [pictures] hands what to show to
//! [crate::gles::present].

mod damage;
pub mod endless;
mod towers;

use super::{font, text_width, Canvas, Picture};
use crate::hotkeys::{self, read_u32};
use crate::mem::MutPtr;
use crate::Environment;

/// CRoom: 0 while the level runs, 1 once it is lost, 2 once it is won.
const ROOM_END: u32 = 0x2f0;
/// CRoom: the level's clock in ms. It follows the game speed.
const ROOM_CLOCK: u32 = 0x35c;
/// CRoom: CWinLoseScreen, whose first word is 0 fading in, 1 open, 2 closing
/// and 3 closed.
const ROOM_WIN_SCREEN: u32 = 0x384;

/// Whether an extra is on. They are off unless the launcher sets them.
fn on(name: &str) -> bool {
    hotkeys::enabled() && std::env::var(name).is_ok_and(|v| !v.is_empty() && v != "0")
}

/// The words of a std::vector, or nothing if it doesn't look like one.
fn vector(env: &Environment, at: u32) -> Vec<u32> {
    let (begin, end) = (read_u32(env, at), read_u32(env, at + 4));
    if begin == 0 || end < begin || end - begin > 4 * 4096 {
        return Vec::new();
    }
    (begin..end).step_by(4).map(|a| read_u32(env, a)).collect()
}

fn float(env: &Environment, at: u32) -> f32 {
    f32::from_bits(read_u32(env, at))
}

/// Puts new code in the game, if the old code is what it should be.
fn swap_code(env: &mut Environment, at: u32, from: &[u16], to: &[u16]) -> bool {
    let ptr = |i: usize| MutPtr::<u16>::from_bits(at + 2 * i as u32);
    if (0..from.len()).any(|i| env.mem.read(ptr(i)) != from[i]) {
        return false;
    }
    for (i, &half) in to.iter().enumerate() {
        env.mem.write(ptr(i), half);
    }
    env.cpu.invalidate_cache_range(at, 2 * to.len() as u32);
    true
}

/// Called for every frame the game shows, before it is on screen.
pub fn update(env: &mut Environment) {
    endless::update(env);
    towers::update(env);
    damage::update(env);
}

/// Hands over everything to show for a view of this size, each with its top
/// left corner.
pub fn pictures(view: (f32, f32), mut draw: impl FnMut(&Picture, (f32, f32))) {
    damage::pictures(view, &mut draw);
    towers::pictures(view, &mut draw);
    endless::pictures(view, &mut draw);
}

/// The text size of the panels.
fn text_size(view: (f32, f32)) -> f32 {
    (view.1 * 0.021).round().max(11.0)
}

/// A panel with a title and rows of (name, value).
fn panel(px: f32, title: &str, rows: &[(String, String)]) -> Picture {
    use crate::lang::{game, tr};
    let title = &*tr(title);
    // Tower names are the game's own words.
    let shown = |s: &String| game(s).map_or_else(|| tr(s).into_owned(), |t| t.to_string());
    let rows: Vec<_> = rows.iter().map(|(a, b)| (shown(a), shown(b))).collect();
    let (row, pad, gap) = ((px * 1.45).round(), (px * 0.7).round(), px * 1.4);
    let widest = |f: fn(&(String, String)) -> &str| {
        rows.iter()
            .map(|r| text_width(f(r), px))
            .fold(0.0, f32::max)
    };
    let inner = (widest(|r| &r.0) + gap + widest(|r| &r.1)).max(text_width(title, px));
    let w = inner + pad * 2.0;
    let h = row * (rows.len() + 1) as f32 + pad;
    let mut c = Canvas::new(w.ceil() as u32, h.ceil() as u32);
    c.panel(0.72, (px * 0.5).min(10.0));
    let vm = font().v_metrics(rusttype::Scale::uniform(px));
    let line = |i: usize| pad / 2.0 + row * i as f32 + (row + vm.ascent + vm.descent) / 2.0;
    c.text(title, pad, line(0), px, [1.0; 3], 1.0);
    for (i, (name, value)) in rows.iter().enumerate() {
        c.text(name, pad, line(i + 1), px, [1.0; 3], 0.72);
        let x = w - pad - text_width(value, px);
        c.text(value, x, line(i + 1), px, [1.0; 3], 1.0);
    }
    c.into_picture()
}

/// 1234567 as "1,234,567".
fn thousands(n: f64) -> String {
    let digits = format!("{:.0}", n.max(0.0));
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(d);
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn thousands_are_grouped() {
        let f = super::thousands;
        assert_eq!(
            [f(0.0), f(999.4), f(1000.0), f(1234567.0)],
            ["0", "999", "1,000", "1,234,567"]
        );
    }
}
