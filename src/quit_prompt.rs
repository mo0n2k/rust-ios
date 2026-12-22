/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The question asked before the game closes. Closing the window, Alt+F4,
//! Ctrl+Q (Cmd+Q on a Mac) all arrive as one Quit event. Outside a level the
//! game saves and closes at once. In the middle of a level, or after a save
//! failed, a small panel asks first. A second close while it shows quits, so
//! nobody is trapped. It is drawn over the game at present time, like the
//! connection panel, and `window.rs` gives it the mouse, Enter and Esc.

use crate::environment::Environment;
use crate::gles::gles11_raw as gles11;
use crate::gles::GLES;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// In the middle of a level.
    Level,
    /// The last save failed.
    SaveFailed,
}

impl Kind {
    fn text(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Kind::Level => ("Quit now?", "Progress in this level will be lost.", "Quit"),
            Kind::SaveFailed => (
                "Quit now?",
                "The last save failed, so recent progress may be lost.",
                "Quit anyway",
            ),
        }
    }
}

/// The open level is won and saved, so leaving it loses nothing.
static WON: AtomicBool = AtomicBool::new(false);

/// The game reported the open level as won.
pub fn level_won() {
    WON.store(true, Ordering::Relaxed);
}

/// Every frame: forget the win once the level is closed.
pub fn tick(env: &Environment) {
    if WON.load(Ordering::Relaxed) && crate::hotkeys::waves(env).is_none() {
        WON.store(false, Ordering::Relaxed);
    }
}

static SHOWING: AtomicBool = AtomicBool::new(false);
static KIND: Mutex<Kind> = Mutex::new(Kind::Level);
/// Where the buttons were last drawn, in viewport pixels: (x, y, w, h) of
/// Keep playing, then Quit.
static BUTTONS: Mutex<[(f32, f32, f32, f32); 2]> = Mutex::new([(0.0, 0.0, 0.0, 0.0); 2]);

/// Whether the question is on screen.
pub fn showing() -> bool {
    SHOWING.load(Ordering::Relaxed)
}

/// Keep playing.
pub fn hide() {
    if SHOWING.swap(false, Ordering::Relaxed) {
        log!("Quit: keep playing.");
    }
}

/// A click at (x, y) in viewport pixels: Some(true) on Quit, Some(false) on
/// Keep playing, None elsewhere.
pub fn hit(x: f32, y: f32) -> Option<bool> {
    let b = BUTTONS.lock().unwrap();
    let inside =
        |(bx, by, bw, bh): (f32, f32, f32, f32)| x >= bx && y >= by && x < bx + bw && y < by + bh;
    if inside(b[1]) {
        Some(true)
    } else if inside(b[0]) {
        Some(false)
    } else {
        None
    }
}

/// Whether the last save failed.
fn save_failed() -> bool {
    crate::save_status::failed()
}

/// Called for every Quit event. Returns true to ask first, false to quit now
/// (which saves). A Quit while the question shows always quits.
pub fn should_ask(env: &Environment) -> bool {
    if SHOWING.swap(false, Ordering::Relaxed) {
        log!("Quit: confirmed.");
        return false;
    }
    let won = WON.load(Ordering::Relaxed);
    let kind = if crate::p2p::watch::watching() {
        return false;
    } else if !won && (crate::hotkeys::waves(env).is_some() || crate::p2p::game::in_game()) {
        Kind::Level
    } else if save_failed() {
        Kind::SaveFailed
    } else {
        return false;
    };
    log!("Quit: asking first ({:?}).", kind);
    *KIND.lock().unwrap() = kind;
    SHOWING.store(true, Ordering::Relaxed);
    true
}

fn font() -> &'static rusttype::Font<'static> {
    static FONT: std::sync::OnceLock<rusttype::Font<'static>> = std::sync::OnceLock::new();
    FONT.get_or_init(|| {
        rusttype::Font::try_from_bytes(include_bytes!("../touchHLE_fonts/Inter.ttf")).unwrap()
    })
}

/// The launcher's accent colour (TOUCHHLE_ACCENT), for the Quit button.
pub fn accent() -> [f32; 3] {
    let c = std::env::var("TOUCHHLE_ACCENT")
        .ok()
        .and_then(|v| u32::from_str_radix(v.trim(), 16).ok())
        .unwrap_or(0x179dff);
    [
        (c >> 16 & 0xff) as f32 / 255.0,
        (c >> 8 & 0xff) as f32 / 255.0,
        (c & 0xff) as f32 / 255.0,
    ]
}

struct Picture {
    key: String,
    w: u32,
    h: u32,
    rgba: Vec<u8>,
    /// Button boxes relative to the panel's top-left.
    buttons: [(f32, f32, f32, f32); 2],
}
static PICTURE: Mutex<Option<Picture>> = Mutex::new(None);

fn text_w(t: &str, px: f32) -> f32 {
    use rusttype::{point, Scale};
    font()
        .layout(t, Scale::uniform(px), point(0.0, 0.0))
        .last()
        .map(|g| g.position().x + g.unpositioned().h_metrics().advance_width)
        .unwrap_or(0.0)
}

/// The panel as premultiplied RGBA, with its button boxes.
fn render(kind: Kind, px: f32) -> Picture {
    use rusttype::{point, Scale};
    let (title, body, quit) = kind.text();
    let hint = "Enter quits \u{00b7} Esc keeps playing";
    let pad = (px * 1.4).round();
    let (title_px, hint_px) = (px * 1.25, px * 0.8);
    let bh = (px * 2.2).round();
    let bpad = (px * 1.2).round();
    let keep_w = (text_w("Keep playing", px) + bpad * 2.0).round();
    let quit_w = (text_w(quit, px) + bpad * 2.0).round();
    let gap = (px * 0.6).round();
    let inner = text_w(title, title_px)
        .max(text_w(body, px))
        .max(keep_w + gap + quit_w)
        .max(text_w(hint, hint_px));
    let w = (inner + pad * 2.0).ceil();
    let title_y = pad;
    let body_y = title_y + title_px * 1.5;
    let buttons_y = (body_y + px * 2.2).round();
    let hint_y = buttons_y + bh + px * 0.9;
    let h = (hint_y + hint_px * 1.3 + pad * 0.7).ceil();
    let quit_box = (w - pad - quit_w, buttons_y, quit_w, bh);
    let keep_box = (quit_box.0 - gap - keep_w, buttons_y, keep_w, bh);

    let (wi, hi) = (w as u32, h as u32);
    let mut buf = vec![[0f32; 4]; (wi * hi) as usize];
    let mut blend = |x: i32, y: i32, c: [f32; 3], a: f32| {
        if x < 0 || y < 0 || x >= wi as i32 || y >= hi as i32 {
            return;
        }
        let p = &mut buf[(y as u32 * wi + x as u32) as usize];
        let a = a.clamp(0.0, 1.0);
        *p = [
            c[0] * a + p[0] * (1.0 - a),
            c[1] * a + p[1] * (1.0 - a),
            c[2] * a + p[2] * (1.0 - a),
            a + p[3] * (1.0 - a),
        ];
    };
    let mut rect = |(bx, by, bw, bh): (f32, f32, f32, f32), r: f32, c: [f32; 3], alpha: f32| {
        for y in by as i32..(by + bh).ceil() as i32 {
            for x in bx as i32..(bx + bw).ceil() as i32 {
                let (px_, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let cx = px_.clamp(bx + r, bx + bw - r);
                let cy = py.clamp(by + r, by + bh - r);
                let d = ((px_ - cx).powi(2) + (py - cy).powi(2)).sqrt();
                blend(x, y, c, alpha * (r - d + 0.5).clamp(0.0, 1.0));
            }
        }
    };
    let dark = [12.0 / 255.0, 12.0 / 255.0, 15.0 / 255.0];
    rect((0.0, 0.0, w, h), px * 0.8, dark, 0.94);
    rect(keep_box, px * 0.5, [1.0, 1.0, 1.0], 0.12);
    rect(quit_box, px * 0.5, accent(), 1.0);
    drop(rect);
    let font = font();
    let mut text = |t: &str, x: f32, top: f32, size: f32, c: [f32; 3], a: f32| {
        let scale = Scale::uniform(size);
        let base = top + font.v_metrics(scale).ascent;
        for g in font.layout(t, scale, point(x, base)) {
            let Some(bb) = g.pixel_bounding_box() else {
                continue;
            };
            g.draw(|gx, gy, v| blend(bb.min.x + gx as i32, bb.min.y + gy as i32, c, v * a));
        }
    };
    let white = [1.0, 1.0, 1.0];
    text(title, pad, title_y, title_px, white, 1.0);
    text(body, pad, body_y, px, white, 0.8);
    let label_top = |b: (f32, f32, f32, f32)| b.1 + (b.3 - px * 1.2) / 2.0;
    text(
        "Keep playing",
        keep_box.0 + bpad,
        label_top(keep_box),
        px,
        white,
        1.0,
    );
    text(quit, quit_box.0 + bpad, label_top(quit_box), px, white, 1.0);
    text(hint, pad, hint_y, hint_px, white, 0.5);
    let rgba = buf
        .iter()
        .flat_map(|p| p.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8))
        .collect();
    Picture {
        key: format!("{kind:?}{px}"),
        w: wi,
        h: hi,
        rgba,
        buttons: [keep_box, quit_box],
    }
}

/// Draws the question in the middle of the view, if it shows. Called at the
/// end of presenting a frame, with the frame's viewport set.
///
/// # Safety
/// The GLES context must be current.
pub unsafe fn draw(gles: &mut dyn GLES, viewport: (u32, u32, u32, u32)) {
    use gles11::types::*;
    if !showing() {
        return;
    }
    let (vw, vh) = (viewport.2 as f32, viewport.3 as f32);
    let kind = *KIND.lock().unwrap();
    let px = ((vh * 0.028).clamp(11.0, 36.0) * crate::access::text_scale()).round();
    let mut pic = PICTURE.lock().unwrap();
    if pic
        .as_ref()
        .is_none_or(|p| p.key != format!("{kind:?}{px}"))
    {
        *pic = Some(render(kind, px));
    }
    let Some(pic) = pic.as_ref() else { return };
    let (bw, bh) = (pic.w as f32, pic.h as f32);
    let (bx, by) = (((vw - bw) / 2.0).round(), ((vh - bh) / 2.0).round());
    *BUTTONS.lock().unwrap() = pic.buttons.map(|(x, y, w, h)| (bx + x, by + y, w, h));
    let (x0, x1) = (bx / (vw / 2.0) - 1.0, (bx + bw) / (vw / 2.0) - 1.0);
    let (y0, y1) = (1.0 - by / (vh / 2.0), 1.0 - (by + bh) / (vh / 2.0));
    let verts: [f32; 12] = [x0, y0, x1, y0, x0, y1, x1, y0, x1, y1, x0, y1];
    let tex: [f32; 12] = [0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0];
    let mut old_tex: GLint = 0;
    gles.GetIntegerv(gles11::TEXTURE_BINDING_2D, &mut old_tex);
    let mut t: GLuint = 0;
    gles.GenTextures(1, &mut t);
    gles.BindTexture(gles11::TEXTURE_2D, t);
    gles.TexParameteri(
        gles11::TEXTURE_2D,
        gles11::TEXTURE_MIN_FILTER,
        gles11::LINEAR as _,
    );
    gles.TexParameteri(
        gles11::TEXTURE_2D,
        gles11::TEXTURE_MAG_FILTER,
        gles11::LINEAR as _,
    );
    gles.TexParameteri(
        gles11::TEXTURE_2D,
        gles11::TEXTURE_WRAP_S,
        gles11::CLAMP_TO_EDGE as _,
    );
    gles.TexParameteri(
        gles11::TEXTURE_2D,
        gles11::TEXTURE_WRAP_T,
        gles11::CLAMP_TO_EDGE as _,
    );
    gles.TexImage2D(
        gles11::TEXTURE_2D,
        0,
        gles11::RGBA as _,
        pic.w as _,
        pic.h as _,
        0,
        gles11::RGBA,
        gles11::UNSIGNED_BYTE,
        pic.rgba.as_ptr() as *const GLvoid,
    );
    gles.MatrixMode(gles11::TEXTURE);
    gles.LoadIdentity();
    gles.Enable(gles11::TEXTURE_2D);
    gles.Enable(gles11::BLEND);
    gles.BlendFunc(gles11::ONE, gles11::ONE_MINUS_SRC_ALPHA);
    gles.Color4f(1.0, 1.0, 1.0, 1.0);
    gles.EnableClientState(gles11::VERTEX_ARRAY);
    gles.EnableClientState(gles11::TEXTURE_COORD_ARRAY);
    gles.VertexPointer(2, gles11::FLOAT, 0, verts.as_ptr() as *const GLvoid);
    gles.TexCoordPointer(2, gles11::FLOAT, 0, tex.as_ptr() as *const GLvoid);
    gles.DrawArrays(gles11::TRIANGLES, 0, 6);
    gles.DeleteTextures(1, &t);
    gles.BindTexture(gles11::TEXTURE_2D, old_tex as GLuint);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_fit_the_panel() {
        for kind in [Kind::Level, Kind::SaveFailed] {
            let p = render(kind, 16.0);
            let [keep, quit] = p.buttons;
            assert!(keep.0 > 0.0 && keep.0 + keep.2 < quit.0);
            assert!(quit.0 + quit.2 < p.w as f32 && quit.1 + quit.3 < p.h as f32);
            assert_eq!(p.rgba.len(), (p.w * p.h * 4) as usize);
        }
    }
}
