/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! A tiny software-drawn immediate-mode UI for the launcher: a dark navy
//! rounded glass panel with a sidebar, cards of rows, pill toggles, sliders,
//! drop-downs and number fields, floating over a blurred backdrop.
//!
//! How to use it from main.rs:
//!
//! - Once at start (or whenever the picture changes):
//!   `ui.set_backdrop(Some(&img))`. The image is scaled to cover the
//!   canvas, blurred and darkened ONCE and cached. `None` removes it.
//! - At the start of each frame, instead of `c.clear(window_col())`:
//!   `ui.canvas.draw_backdrop()` (falls back to `clear(window_col())`).
//! - The window: `ui.canvas.glass_window(x, y, w, h, r, side)` draws the
//!   soft shadow, the translucent sidebar (left `side` px) and panel, the
//!   divider and the border with its lighter top edge, in one call.
//! - Cards drawn by hand: `ui.canvas.glass_card(x, y, w, h, r)`.
//! - Highlights for nav items and list rows: `ui.highlight(x, y, w, h, r,
//!   selected)` fades hover/selection in and out and returns whether hovered.
//! - Text is translated where it is drawn (see src/lang.rs): pass English.
//!   For names, file names and anything a player typed use `text_raw`, or
//!   `lang::raw(&name)` where a widget takes the text.
//! - Smooth animation: values ease with frame time. While
//!   `ui.animating()` is true, redraw every ~16 ms instead of waiting 250 ms
//!   for the next event.

use crate::picker::{self, Picked, Picker};
use crate::textedit::{self, Caret, EditEv, Rules};
use rusttype::{point, Font, Scale};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use touchHLE::lang;

/// The colours the Customise tab can change: accent, content panel,
/// sidebar (window glass) and cards. Read them with the functions below.
static THEME: [std::sync::atomic::AtomicU32; 4] = [
    std::sync::atomic::AtomicU32::new(DEFAULT_THEME[0]),
    std::sync::atomic::AtomicU32::new(DEFAULT_THEME[1]),
    std::sync::atomic::AtomicU32::new(DEFAULT_THEME[2]),
    std::sync::atomic::AtomicU32::new(DEFAULT_THEME[3]),
];
pub const DEFAULT_THEME: [u32; 4] = [0x179dff, 0x090b11, 0x0e1520, 0x07101b];
fn theme(i: usize) -> u32 {
    THEME[i].load(std::sync::atomic::Ordering::Relaxed)
}
pub fn accent() -> u32 {
    theme(0)
}
pub fn panel() -> u32 {
    theme(1)
}
pub fn sidebar() -> u32 {
    theme(2)
}
pub fn card() -> u32 {
    theme(3)
}
pub fn set_theme_color(i: usize, c: u32) {
    THEME[i].store(c & 0xffffff, std::sync::atomic::Ordering::Relaxed);
}
pub fn theme_color(i: usize) -> u32 {
    theme(i)
}

/// Extras > Accessibility.
static HIGH_CONTRAST: AtomicBool = AtomicBool::new(false);
static LESS_MOTION: AtomicBool = AtomicBool::new(false);
pub fn set_high_contrast(on: bool) {
    HIGH_CONTRAST.store(on, Ordering::Relaxed);
}
pub fn set_less_motion(on: bool) {
    LESS_MOTION.store(on, Ordering::Relaxed);
}
fn less_motion() -> bool {
    LESS_MOTION.load(Ordering::Relaxed)
}

/// HSV (all 0..1) to 0xRRGGBB.
pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> u32 {
    let h = (h.rem_euclid(1.0)) * 6.0;
    let i = h.floor();
    let f = h - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    let (r, g, b) = match i as i32 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    let c = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u32;
    (c(r) << 16) | (c(g) << 8) | c(b)
}

/// 0xRRGGBB to HSV (all 0..1).
pub fn rgb_to_hsv(c: u32) -> (f32, f32, f32) {
    let r = ((c >> 16) & 255) as f32 / 255.0;
    let g = ((c >> 8) & 255) as f32 / 255.0;
    let b = (c & 255) as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0) / 6.0
    } else if max == g {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    let s = if max == 0.0 { 0.0 } else { d / max };
    (h, s, max)
}

/// Thin edges around the window, the content panel and cards.
pub const EDGE_ALPHA: f32 = 0.32;

/// True when the sidebar colour is light: the light theme. Text, lines and
/// controls switch to their light-theme colours.
pub fn is_light() -> bool {
    let c = sidebar();
    let l = 0.299 * ((c >> 16) & 255) as f32 + 0.587 * ((c >> 8) & 255) as f32 + 0.114 * (c & 255) as f32;
    l > 140.0
}
/// Text colour that reads well on a fill of colour `c`.
pub fn on_color(c: u32) -> u32 {
    let l = 0.299 * ((c >> 16) & 255) as f32 + 0.587 * ((c >> 8) & 255) as f32 + 0.114 * (c & 255) as f32;
    if l > 170.0 {
        0x14161b
    } else {
        0xffffff
    }
}
fn pick(dark: u32, light: u32) -> u32 {
    if is_light() {
        light
    } else {
        dark
    }
}
/// Like [pick], with its own colours for high contrast.
fn pick_contrast(dark: u32, light: u32, high_dark: u32, high_light: u32) -> u32 {
    if HIGH_CONTRAST.load(Ordering::Relaxed) {
        pick(high_dark, high_light)
    } else {
        pick(dark, light)
    }
}
pub fn window_col() -> u32 {
    pick(0x05080f, 0xe8eaee)
}
/// Dark-theme greys take the card colour's hue, so each preset's lines,
/// fields and controls match it (deep navy for the default theme).
fn tinted(grey: u32, lift: f32) -> u32 {
    mix(mix(grey, card(), 0.55), 0xffffff, lift)
}
pub fn card_hover() -> u32 {
    pick(tinted(0x16161d, 0.04), 0xeceef2)
}
/// Selected nav item: a dark wash of the accent.
pub fn nav_sel() -> u32 {
    pick(mix(sidebar(), accent(), 0.22), 0xd6d9df)
}
pub fn edge() -> u32 {
    pick_contrast(tinted(0x2c2c30, 0.08), 0x9aa0aa, 0x9aa6b5, 0x3f454e)
}
pub fn field() -> u32 {
    pick(tinted(0x06080c, 0.0), 0xf1f2f5)
}
pub fn line_col() -> u32 {
    pick_contrast(tinted(0x1a1d24, 0.04), 0xd8dbe1, 0x56616f, 0x7c838e)
}
pub fn text_col() -> u32 {
    pick_contrast(0xe2e6ec, 0x1c1f25, 0xffffff, 0x000000)
}
pub fn muted() -> u32 {
    pick_contrast(0x8a93a1, 0x5d636e, 0xdde3ea, 0x23272e)
}
pub fn section_col() -> u32 {
    pick_contrast(0x4e5866, 0x8a909b, 0xc3ccd8, 0x30353d)
}
pub fn dim() -> u32 {
    pick_contrast(0x3a424e, 0xb3b8c0, 0x9aa5b4, 0x565d68)
}
/// Off toggles, slider tracks and control outlines.
pub fn toggle_off() -> u32 {
    pick(tinted(0x030409, 0.0), 0xe2e4e9)
}
pub fn control() -> u32 {
    pick(tinted(0x1e222b, 0.06), 0xd9dce2)
}
pub fn control_hi() -> u32 {
    pick(tinted(0x2e3440, 0.08), 0xc4c8cf)
}
/// Floating panels and dropdown lists.
pub fn popup_bg() -> u32 {
    pick(tinted(0x0e0f14, 0.02), 0xf8f9fb)
}
/// Corner radius of cards.
pub const CARD_R: i32 = 8;
pub const GOOD: u32 = 0x5fcf8a;
pub const BAD: u32 = 0xec6a63;

/// Opacity of the main panel, the sidebar and cards over the backdrop.
pub const PANEL_ALPHA: f32 = 0.63;
pub const SIDEBAR_ALPHA: f32 = 0.90;
pub const CARD_ALPHA: f32 = 0.71;
/// The same over the blurred desktop (see-through window).
pub const SEE_PANEL_ALPHA: f32 = 0.55;
pub const SEE_SIDEBAR_ALPHA: f32 = 0.80;
pub const SEE_CARD_ALPHA: f32 = 0.66;

pub const FONT: f32 = 15.0;
pub const ROW: i32 = 46;

/// Straight (non-premultiplied) RGBA image.
pub struct Img {
    w: u32,
    h: u32,
    px: Vec<[u8; 4]>,
}

impl Img {
    /// From straight-alpha pixels.
    pub fn from_rgba(w: u32, h: u32, px: Vec<[u8; 4]>) -> Img {
        Img { w, h, px }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.w, self.h)
    }

    pub fn from_premultiplied((w, h): (u32, u32), bytes: &[u8]) -> Img {
        let px = bytes
            .chunks_exact(4)
            .map(|p| {
                let a = p[3];
                if a == 0 {
                    [0, 0, 0, 0]
                } else {
                    let un = |c: u8| ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8;
                    [un(p[0]), un(p[1]), un(p[2]), a]
                }
            })
            .collect();
        Img { w, h, px }
    }
}

pub struct Canvas {
    w: i32,
    h: i32,
    buf: Vec<u32>,
    backdrop: Option<Vec<u32>>,
    regular: Font<'static>,
    bold: Font<'static>,
    /// Current clip as (x0, y0, x1, y1), x1/y1 exclusive. Every primitive
    /// draws only inside it. Defaults to the whole canvas.
    clip: (i32, i32, i32, i32),
    /// Saved outer clips (see `push_clip`).
    clips: Vec<(i32, i32, i32, i32)>,
    /// Draw nothing behind the panels, for a window that blurs the desktop.
    pub see_through: bool,
    /// The cards drawn this frame: a translation has to fit in its card.
    cards: Vec<(i32, i32, i32, i32)>,
}

fn blend(dst: u32, src: u32, a: f32) -> u32 {
    if a >= 1.0 {
        return src;
    }
    if a <= 0.0 {
        return dst;
    }
    let ch = |s: u32| {
        let d = (dst >> s) & 0xff;
        let c = (src >> s) & 0xff;
        ((d as f32 + (c as f32 - d as f32) * a) as u32) << s
    };
    ch(16) | ch(8) | ch(0)
}

/// Fast integer blend, `a` in 0..=256.
#[inline]
fn blend_i(dst: u32, src: u32, a: u32) -> u32 {
    // The canvas holds premultiplied ARGB, so this is "source over": the
    // alpha byte grows too (it stays 255 over an opaque background, and lets
    // the desktop show through the see-through window).
    let na = 256 - a;
    let rb = (((src & 0xff00ff) * a + (dst & 0xff00ff) * na) >> 8) & 0xff00ff;
    let g = (((src & 0x00ff00) * a + (dst & 0x00ff00) * na) >> 8) & 0x00ff00;
    let al = ((0xff * a + (dst >> 24) * na) >> 8).min(0xff) << 24;
    rb | g | al
}

/// Mixes two colours, t = 0..1.
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    blend(a, b, t.clamp(0.0, 1.0))
}

/// Top of an open combo's list: below the row, or above it when the list
/// would run off the bottom of the window.
fn combo_list_y(c: &OpenCombo, canvas_h: i32) -> i32 {
    let h = c.options.len() as i32 * 28 + 8;
    let below = c.y + ROW - 6;
    if below + h > canvas_h - 8 {
        (c.y + 6 - h).max(8)
    } else {
        below
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Three-pass box blur of one line (approximates a gaussian), in place.
/// One box blur pass over `n` pixels starting at `start`, `stride` apart.
fn box_blur4(px: &mut [[f32; 4]], start: usize, stride: usize, n: usize, r: usize, tmp: &mut [[f32; 4]]) {
    if n == 0 {
        return;
    }
    let at = |px: &[[f32; 4]], i: isize| px[start + (i.clamp(0, n as isize - 1) as usize) * stride];
    let mut acc = [0f32; 4];
    for i in -(r as isize)..=(r as isize) {
        let p = at(px, i);
        for k in 0..4 {
            acc[k] += p[k];
        }
    }
    let norm = 1.0 / (2 * r + 1) as f32;
    for i in 0..n {
        tmp[i] = [acc[0] * norm, acc[1] * norm, acc[2] * norm, acc[3] * norm];
        let add = at(px, i as isize + r as isize + 1);
        let sub = at(px, i as isize - r as isize);
        for k in 0..4 {
            acc[k] += add[k] - sub[k];
        }
    }
    for i in 0..n {
        px[start + i * stride] = tmp[i];
    }
}

fn blur_line(line: &mut [[f32; 3]], tmp: &mut Vec<[f32; 3]>, r: usize) {
    let n = line.len();
    if n == 0 || r == 0 {
        return;
    }
    let norm = 1.0 / (2 * r + 1) as f32;
    for _ in 0..3 {
        tmp.clear();
        tmp.extend_from_slice(line);
        let at = |i: isize| tmp[i.clamp(0, n as isize - 1) as usize];
        let mut acc = [0f32; 3];
        for i in -(r as isize)..=(r as isize) {
            let p = at(i);
            acc[0] += p[0];
            acc[1] += p[1];
            acc[2] += p[2];
        }
        for (i, out) in line.iter_mut().enumerate() {
            *out = [acc[0] * norm, acc[1] * norm, acc[2] * norm];
            let add = at(i as isize + r as isize + 1);
            let sub = at(i as isize - r as isize);
            for k in 0..3 {
                acc[k] += add[k] - sub[k];
            }
        }
    }
}

impl Canvas {
    pub fn new(w: u32, h: u32) -> Canvas {
        Canvas {
            w: w as i32,
            h: h as i32,
            buf: vec![0; (w * h) as usize],
            backdrop: None,
            regular: Font::try_from_bytes(include_bytes!(
                "../../touchHLE_fonts/LiberationSans-Regular.ttf"
            ))
            .unwrap(),
            bold: Font::try_from_bytes(include_bytes!(
                "../../touchHLE_fonts/LiberationSans-Bold.ttf"
            ))
            .unwrap(),
            clip: (0, 0, w as i32, h as i32),
            clips: Vec::new(),
            see_through: false,
            cards: Vec::new(),
        }
    }

    /// Restricts all drawing to the box, intersected with the current clip.
    /// Pair every call with `pop_clip`.
    pub fn push_clip(&mut self, x: i32, y: i32, w: i32, h: i32) {
        let (x0, y0, x1, y1) = self.clip;
        self.clips.push(self.clip);
        let nx0 = x.max(x0);
        let ny0 = y.max(y0);
        let nx1 = (x + w).min(x1).max(nx0);
        let ny1 = (y + h).min(y1).max(ny0);
        self.clip = (nx0, ny0, nx1, ny1);
    }

    /// Restores the clip that was active before the last `push_clip`.
    pub fn pop_clip(&mut self) {
        self.clip = self.clips.pop().unwrap_or((0, 0, self.w, self.h));
    }

    /// The innermost pushed clip as (x, y, w, h), or None when no clip is
    /// pushed (the whole canvas is drawable).
    pub fn clip_rect(&self) -> Option<(i32, i32, i32, i32)> {
        if self.clips.is_empty() {
            return None;
        }
        let (x0, y0, x1, y1) = self.clip;
        Some((x0, y0, x1 - x0, y1 - y0))
    }

    /// True if the point is inside the current clip.
    pub fn in_clip(&self, x: i32, y: i32) -> bool {
        let (x0, y0, x1, y1) = self.clip;
        x >= x0 && y >= y0 && x < x1 && y < y1
    }

    /// True if any part of the box is inside the current clip.
    #[inline]
    fn visible(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
        let (x0, y0, x1, y1) = self.clip;
        w > 0 && h > 0 && x < x1 && y < y1 && x + w > x0 && y + h > y0
    }

    pub fn bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.buf.as_ptr() as *const u8, self.buf.len() * 4) }
    }

    /// Saves the canvas as a 32-bit BMP (used by the test hook).
    pub fn save_bmp(&self, path: &std::path::Path) {
        let (w, h) = (self.w as u32, self.h as u32);
        let mut out = Vec::with_capacity(54 + self.buf.len() * 4);
        out.extend_from_slice(b"BM");
        for v in [54 + w * h * 4, 0, 54, 40] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&(w as i32).to_le_bytes());
        out.extend_from_slice(&(-(h as i32)).to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        for v in [0u32, w * h * 4, 2835, 2835, 0, 0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for p in &self.buf {
            out.extend_from_slice(&p.to_le_bytes());
        }
        let _ = std::fs::write(path, out);
    }

    pub fn clear(&mut self, c: u32) {
        self.buf.fill(c | 0xff00_0000);
    }

    /// Scales `img` to cover the canvas, blurs it strongly, darkens it toward
    /// window_col() and caches the result. Done once; `None` removes the backdrop.
    pub fn set_backdrop(&mut self, img: Option<&Img>) {
        let Some(img) = img.filter(|i| i.w > 0 && i.h > 0) else {
            self.backdrop = None;
            return;
        };
        let (w, h) = (self.w as usize, self.h as usize);
        let scale = (w as f32 / img.w as f32).max(h as f32 / img.h as f32);
        let (ox, oy) = (
            (img.w as f32 * scale - w as f32) / 2.0,
            (img.h as f32 * scale - h as f32) / 2.0,
        );
        let bg = [
            ((window_col() >> 16) & 0xff) as f32,
            ((window_col() >> 8) & 0xff) as f32,
            (window_col() & 0xff) as f32,
        ];
        // Cover-scale with a small box filter so downscaled photos don't alias
        // (the blur hides the rest).
        let step = (1.0 / scale).max(1.0);
        let mut px = vec![[0f32; 3]; w * h];
        for y in 0..h {
            for x in 0..w {
                let sx = (x as f32 + 0.5 + ox) / scale;
                let sy = (y as f32 + 0.5 + oy) / scale;
                let mut acc = [0f32; 3];
                let mut n = 0.0;
                for (dx, dy) in [(-0.25, -0.25), (0.25, -0.25), (-0.25, 0.25), (0.25, 0.25)] {
                    let ix = ((sx + dx * step) as i64).clamp(0, img.w as i64 - 1) as u32;
                    let iy = ((sy + dy * step) as i64).clamp(0, img.h as i64 - 1) as u32;
                    let p = img.px[(iy * img.w + ix) as usize];
                    let a = p[3] as f32 / 255.0;
                    for k in 0..3 {
                        acc[k] += bg[k] + (p[k] as f32 - bg[k]) * a;
                    }
                    n += 1.0;
                }
                px[y * w + x] = [acc[0] / n, acc[1] / n, acc[2] / n];
            }
        }
        // Separable blur: rows, then columns.
        let r = 24;
        let mut tmp = Vec::with_capacity(w.max(h));
        for row in px.chunks_exact_mut(w) {
            blur_line(row, &mut tmp, r);
        }
        let mut col = vec![[0f32; 3]; h];
        for x in 0..w {
            for y in 0..h {
                col[y] = px[y * w + x];
            }
            blur_line(&mut col, &mut tmp, r);
            for y in 0..h {
                px[y * w + x] = col[y];
            }
        }
        // Darken toward window_col(), a little more at the edges (soft vignette).
        let mut out = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let nx = x as f32 / w as f32 * 2.0 - 1.0;
                let ny = y as f32 / h as f32 * 2.0 - 1.0;
                let vig = ((nx * nx + ny * ny) * 0.5).min(1.0);
                let dark = 0.58 + 0.2 * vig;
                let p = px[y * w + x];
                let c = |k: usize| (p[k] + (bg[k] - p[k]) * dark).clamp(0.0, 255.0) as u32;
                out.push(c(0) << 16 | c(1) << 8 | c(2) | 0xff00_0000);
            }
        }
        self.backdrop = Some(out);
    }

    /// Copies the cached blurred backdrop to the canvas, or clears to window_col().
    pub fn draw_backdrop(&mut self) {
        self.cards.clear();
        if self.see_through {
            // Fully transparent: the window's blur shows the desktop here.
            self.buf.fill(0);
            return;
        }
        match &self.backdrop {
            Some(b) => self.buf.copy_from_slice(b),
            None => self.clear(window_col()),
        }
    }

    /// Frosted glass panel: blurs what is already drawn under the rounded
    /// box, then lays a translucent tint, a soft shadow and a thin edge.
    pub fn frost(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32) {
        self.shadow(x, y, w, h, r, 18);
        let (x0, y0) = (x.max(0), y.max(0));
        let (x1, y1) = ((x + w).min(self.w), (y + h).min(self.h));
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let (bw, bh) = ((x1 - x0) as usize, (y1 - y0) as usize);
        let mut px: Vec<[f32; 4]> = Vec::with_capacity(bw * bh);
        for yy in y0..y1 {
            for xx in x0..x1 {
                let p = self.buf[(yy * self.w + xx) as usize];
                px.push([
                    ((p >> 16) & 255) as f32,
                    ((p >> 8) & 255) as f32,
                    (p & 255) as f32,
                    (p >> 24) as f32,
                ]);
            }
        }
        // Three box blurs (close to a gaussian), rows then columns.
        let rad = 9usize;
        let mut tmp = vec![[0f32; 4]; bw.max(bh)];
        for _ in 0..3 {
            for row in 0..bh {
                box_blur4(&mut px, row * bw, 1, bw, rad, &mut tmp);
            }
            for col in 0..bw {
                box_blur4(&mut px, col, bw, bh, rad, &mut tmp);
            }
        }
        let (fx, fy, fw, fh, fr) = (x as f32, y as f32, w as f32, h as f32, r as f32);
        for yy in y0..y1 {
            for xx in x0..x1 {
                let cover = Self::rr_cover(xx as f32 + 0.5, yy as f32 + 0.5, fx, fy, fw, fh, fr);
                if cover <= 0.0 {
                    continue;
                }
                let b = px[((yy - y0) as usize) * bw + (xx - x0) as usize];
                let i = (yy * self.w + xx) as usize;
                let p = self.buf[i];
                let old = [
                    ((p >> 16) & 255) as f32,
                    ((p >> 8) & 255) as f32,
                    (p & 255) as f32,
                    (p >> 24) as f32,
                ];
                let ch = |k: usize| (old[k] + (b[k] - old[k]) * cover).round().clamp(0.0, 255.0) as u32;
                self.buf[i] = (ch(3) << 24) | (ch(0) << 16) | (ch(1) << 8) | ch(2);
            }
        }
        self.round_rect_a(x, y, w, h, r, popup_bg(), if is_light() { 0.72 } else { 0.62 });
        self.border_impl(x, y, w, h, r, EDGE_ALPHA + 0.1, |_| edge());
    }

    pub fn put(&mut self, x: i32, y: i32, c: u32, a: f32) {
        let (x0, y0, x1, y1) = self.clip;
        if x < x0 || y < y0 || x >= x1 || y >= y1 || a <= 0.0 {
            return;
        }
        let i = (y * self.w + x) as usize;
        let a = (a.min(1.0) * 256.0) as u32;
        self.buf[i] = blend_i(self.buf[i], c, a);
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        let (x0, y0, x1, y1) = self.clip;
        let (a, b) = (x.max(x0), (x + w).min(x1));
        if a >= b {
            return;
        }
        for yy in y.max(y0)..(y + h).min(y1) {
            let row = (yy * self.w) as usize;
            self.buf[row + a as usize..row + b as usize].fill(c | 0xff00_0000);
        }
    }

    /// A translucent rectangle.
    pub fn fill_rect_a(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32, alpha: f32) {
        if alpha >= 1.0 {
            return self.fill_rect(x, y, w, h, c);
        }
        let a = (alpha.max(0.0) * 256.0) as u32;
        if a == 0 {
            return;
        }
        let (x0, y0, x1, y1) = self.clip;
        for yy in y.max(y0)..(y + h).min(y1) {
            let row = (yy * self.w) as usize;
            for xx in x.max(x0)..(x + w).min(x1) {
                let p = &mut self.buf[row + xx as usize];
                *p = blend_i(*p, c, a);
            }
        }
    }

    fn rr_cover(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
        let cx = px.clamp(x + r, x + w - r);
        let cy = py.clamp(y + r, y + h - r);
        let d = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
        (r - d + 0.5).clamp(0.0, 1.0)
            * (px - x + 0.5).clamp(0.0, 1.0)
            * (x + w - px + 0.5).clamp(0.0, 1.0)
            * (py - y + 0.5).clamp(0.0, 1.0)
            * (y + h - py + 0.5).clamp(0.0, 1.0)
    }

    /// Anti-aliased rounded rectangle.
    pub fn round_rect(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, c: u32) {
        self.round_rect_a(x, y, w, h, r, c, 1.0);
    }

    /// Anti-aliased translucent rounded rectangle (`alpha` 0..1).
    pub fn round_rect_a(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, c: u32, alpha: f32) {
        if alpha <= 0.0 || !self.visible(x, y, w, h) {
            return;
        }
        let r = r.clamp(0, w.min(h) / 2);
        let (fx, fy, fw, fh, fr) = (x as f32, y as f32, w as f32, h as f32, r as f32);
        let (cx0, cy0, cx1, cy1) = self.clip;
        for yy in y.max(cy0)..(y + h).min(cy1) {
            let edge_y = yy < y + r || yy >= y + h - r;
            if !edge_y {
                // Middle band: only the left/right corner columns need AA.
                self.fill_rect_a(x + r, yy, w - 2 * r, 1, c, alpha);
                for xx in (x..x + r).chain(x + w - r..x + w) {
                    let a = Self::rr_cover(xx as f32 + 0.5, yy as f32 + 0.5, fx, fy, fw, fh, fr);
                    self.put(xx, yy, c, a * alpha);
                }
                continue;
            }
            for xx in x.max(cx0)..(x + w).min(cx1) {
                let a = Self::rr_cover(xx as f32 + 0.5, yy as f32 + 0.5, fx, fy, fw, fh, fr);
                self.put(xx, yy, c, a * alpha);
            }
        }
    }

    /// A 1px rounded border.
    pub fn round_border(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, c: u32) {
        self.round_border_a(x, y, w, h, r, c, 1.0);
    }

    /// A translucent 1px rounded border.
    pub fn round_border_a(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, c: u32, alpha: f32) {
        self.border_impl(x, y, w, h, r, alpha, |_| c);
    }

    /// A 1px border whose colour depends on the row (for lit top edges).
    pub fn border_impl(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        r: i32,
        alpha: f32,
        col: impl Fn(i32) -> u32,
    ) {
        if alpha <= 0.0 || !self.visible(x, y, w, h) {
            return;
        }
        let (fx, fy, fw, fh, fr) = (x as f32, y as f32, w as f32, h as f32, r as f32);
        let (cx0, cy0, cx1, cy1) = self.clip;
        for yy in y.max(cy0)..(y + h).min(cy1) {
            let c = col(yy - y);
            let edge_y = yy < y + r + 1 || yy >= y + h - r - 1;
            let px = |s: &mut Self, xx: i32| {
                let (px, py) = (xx as f32 + 0.5, yy as f32 + 0.5);
                let outer = Self::rr_cover(px, py, fx, fy, fw, fh, fr);
                let inner = Self::rr_cover(
                    px,
                    py,
                    fx + 1.0,
                    fy + 1.0,
                    fw - 2.0,
                    fh - 2.0,
                    (fr - 1.0).max(0.0),
                );
                s.put(xx, yy, c, (outer - inner) * alpha);
            };
            if edge_y {
                for xx in x.max(cx0)..(x + w).min(cx1) {
                    px(self, xx);
                }
            } else {
                for xx in (x..x + r + 1).chain(x + w - r - 1..x + w) {
                    px(self, xx);
                }
            }
        }
    }

    /// A soft drop shadow around a rounded box, `spread` px wide, offset
    /// slightly downwards. Draw it before the box. Pixels under the box are
    /// left alone, so it also works under translucent glass.
    pub fn shadow(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, spread: i32) {
        let spread = spread.max(1);
        let oy = spread / 3;
        if !self.visible(x - spread, y + oy - spread, w + 2 * spread, h + 2 * spread) {
            return;
        }
        let (fx, fy, fw, fh, fr) = (x as f32, (y + oy) as f32, w as f32, h as f32, r as f32);
        let (bx, by) = (x as f32, y as f32);
        let s = spread as f32;
        let (cx0, cy0, cx1, cy1) = self.clip;
        for yy in (y + oy - spread).max(cy0)..(y + oy + h + spread).min(cy1) {
            let inner_y = yy >= y + oy + r && yy < y + oy + h - r;
            for xx in (x - spread).max(cx0)..(x + w + spread).min(cx1) {
                if inner_y && xx >= x + r && xx < x + w - r {
                    continue;
                }
                let (px, py) = (xx as f32 + 0.5, yy as f32 + 0.5);
                // Leave the box itself alone.
                if Self::rr_cover(px, py, bx, by, fw, fh, fr) >= 1.0 {
                    continue;
                }
                let cx = px.clamp(fx + fr, fx + fw - fr);
                let cy = py.clamp(fy + fr, fy + fh - fr);
                let d = (((px - cx).powi(2) + (py - cy).powi(2)).sqrt() - fr).max(0.0);
                if d >= s {
                    continue;
                }
                let t = 1.0 - d / s;
                let a = 0.5 * t * t * (1.0 - Self::rr_cover(px, py, bx, by, fw, fh, fr));
                self.put(xx, yy, 0x000000, a);
            }
        }
    }

    /// The main window: the window glass everywhere, the content panel as a
    /// second rounded layer to the right of the sidebar (`side` px), and thin
    /// faint edges around both. `side` = 0 draws only the window glass.
    pub fn glass_window(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, side: i32) {
        let (wa, pa) = if self.see_through {
            (SEE_SIDEBAR_ALPHA, SEE_PANEL_ALPHA)
        } else {
            (SIDEBAR_ALPHA, PANEL_ALPHA)
        };
        self.round_rect_a(x, y, w, h, r, sidebar(), wa);
        if side > 0 {
            let px = x + side;
            self.round_rect_a(px, y, w - side, h, r, panel(), pa);
            self.border_impl(px, y, w - side, h, r, EDGE_ALPHA, |_| edge());
        }
        self.glass_border(x, y, w, h, r);
    }

    /// The glass edge: one thin, faint line.
    pub fn glass_border(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32) {
        self.border_impl(x, y, w, h, r, EDGE_ALPHA, |_| edge());
    }

    /// A translucent card with a faint lit edge.
    pub fn glass_card(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32) {
        if lang::active() {
            self.cards.push((x, y, x + w, y + h));
        }
        let a = if self.see_through { SEE_CARD_ALPHA } else { CARD_ALPHA };
        self.round_rect_a(x, y, w, h, r, card(), a);
        self.border_impl(x, y, w, h, r, EDGE_ALPHA, |_| edge());
    }

    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, c: u32) {
        self.circle_a(cx, cy, r, c, 1.0);
    }

    /// A translucent anti-aliased disc.
    pub fn circle_a(&mut self, cx: f32, cy: f32, r: f32, c: u32, alpha: f32) {
        let (x0, y0) = ((cx - r - 1.0) as i32, (cy - r - 1.0) as i32);
        let d = (2.0 * r + 4.0) as i32;
        if alpha <= 0.0 || !self.visible(x0, y0, d, d) {
            return;
        }
        for yy in y0..(cy + r + 2.0) as i32 {
            for xx in x0..(cx + r + 2.0) as i32 {
                let d = ((xx as f32 + 0.5 - cx).powi(2) + (yy as f32 + 0.5 - cy).powi(2)).sqrt();
                self.put(xx, yy, c, (r - d + 0.5).clamp(0.0, 1.0) * alpha);
            }
        }
    }

    pub fn ring(&mut self, cx: f32, cy: f32, r: f32, thick: f32, c: u32) {
        let (x0, y0) = ((cx - r - 1.0) as i32, (cy - r - 1.0) as i32);
        let d = (2.0 * r + 4.0) as i32;
        if !self.visible(x0, y0, d, d) {
            return;
        }
        for yy in y0..(cy + r + 2.0) as i32 {
            for xx in x0..(cx + r + 2.0) as i32 {
                let d = ((xx as f32 + 0.5 - cx).powi(2) + (yy as f32 + 0.5 - cy).powi(2)).sqrt();
                let a = (r - d + 0.5).clamp(0.0, 1.0) - (r - thick - d + 0.5).clamp(0.0, 1.0);
                self.put(xx, yy, c, a);
            }
        }
    }

    /// Anti-aliased thick line with round caps.
    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, thick: f32, c: u32) {
        self.line_a(x0, y0, x1, y1, thick, c, 1.0);
    }

    fn line_a(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, thick: f32, c: u32, alpha: f32) {
        let (minx, maxx) = (x0.min(x1) - thick, x0.max(x1) + thick);
        let (miny, maxy) = (y0.min(y1) - thick, y0.max(y1) + thick);
        if alpha <= 0.0
            || !self.visible(
                minx as i32,
                miny as i32,
                (maxx - minx) as i32 + 2,
                (maxy - miny) as i32 + 2,
            )
        {
            return;
        }
        let (dx, dy) = (x1 - x0, y1 - y0);
        let len2 = (dx * dx + dy * dy).max(0.0001);
        for yy in miny as i32..=maxy as i32 {
            for xx in minx as i32..=maxx as i32 {
                let (px, py) = (xx as f32 + 0.5, yy as f32 + 0.5);
                let t = (((px - x0) * dx + (py - y0) * dy) / len2).clamp(0.0, 1.0);
                let d = ((px - x0 - t * dx).powi(2) + (py - y0 - t * dy).powi(2)).sqrt();
                self.put(xx, yy, c, (thick / 2.0 - d + 0.5).clamp(0.0, 1.0) * alpha);
            }
        }
    }

    /// A small ">" or "v" chevron centred at (cx, cy).
    pub fn chevron(&mut self, cx: f32, cy: f32, down: bool, c: u32) {
        if down {
            self.line(cx - 4.0, cy - 2.0, cx, cy + 2.0, 1.7, c);
            self.line(cx, cy + 2.0, cx + 4.0, cy - 2.0, 1.7, c);
        } else {
            self.line(cx - 2.0, cy - 4.0, cx + 2.0, cy, 1.7, c);
            self.line(cx + 2.0, cy, cx - 2.0, cy + 4.0, 1.7, c);
        }
    }

    /// Draws `img` scaled into the box, with alpha: bilinear, or an area
    /// average when shrinking a lot (so a big icon doesn't alias).
    pub fn blit(&mut self, img: &Img, x: i32, y: i32, w: i32, h: i32) {
        if img.w == 0 || img.h == 0 || w <= 0 || h <= 0 || !self.visible(x, y, w, h) {
            return;
        }
        let (cx0, cy0, cx1, cy1) = self.clip;
        let (rx, ry) = (img.w as f32 / w as f32, img.h as f32 / h as f32);
        if rx > 1.5 || ry > 1.5 {
            for yy in (cy0 - y).max(0)..(cy1 - y).min(h) {
                let sy0 = (yy as f32 * ry) as u32;
                let sy1 = (((yy + 1) as f32 * ry) as u32).clamp(sy0 + 1, img.h);
                for xx in (cx0 - x).max(0)..(cx1 - x).min(w) {
                    let sx0 = (xx as f32 * rx) as u32;
                    let sx1 = (((xx + 1) as f32 * rx) as u32).clamp(sx0 + 1, img.w);
                    let mut acc = [0f32; 4];
                    for sy in sy0..sy1 {
                        for sx in sx0..sx1 {
                            let q = img.px[(sy * img.w + sx) as usize];
                            let a = q[3] as f32;
                            acc[0] += q[0] as f32 * a;
                            acc[1] += q[1] as f32 * a;
                            acc[2] += q[2] as f32 * a;
                            acc[3] += a;
                        }
                    }
                    if acc[3] <= 0.001 {
                        continue;
                    }
                    let n = ((sx1 - sx0) * (sy1 - sy0)) as f32 * 255.0;
                    let c = ((acc[0] / acc[3]) as u32) << 16
                        | ((acc[1] / acc[3]) as u32) << 8
                        | (acc[2] / acc[3]) as u32;
                    self.put(x + xx, y + yy, c, acc[3] / n);
                }
            }
            return;
        }
        for yy in (cy0 - y).max(0)..(cy1 - y).min(h) {
            for xx in (cx0 - x).max(0)..(cx1 - x).min(w) {
                let sx = ((xx as f32 + 0.5) * img.w as f32 / w as f32 - 0.5).max(0.0);
                let sy = ((yy as f32 + 0.5) * img.h as f32 / h as f32 - 0.5).max(0.0);
                let (x0, y0) = (sx as u32, sy as u32);
                let (x1, y1) = ((x0 + 1).min(img.w - 1), (y0 + 1).min(img.h - 1));
                let (fx, fy) = (sx - x0 as f32, sy - y0 as f32);
                let p = |x: u32, y: u32| img.px[(y * img.w + x) as usize];
                let mut acc = [0f32; 4];
                for (q, wt) in [
                    (p(x0, y0), (1.0 - fx) * (1.0 - fy)),
                    (p(x1, y0), fx * (1.0 - fy)),
                    (p(x0, y1), (1.0 - fx) * fy),
                    (p(x1, y1), fx * fy),
                ] {
                    let a = q[3] as f32 / 255.0 * wt;
                    acc[0] += q[0] as f32 * a;
                    acc[1] += q[1] as f32 * a;
                    acc[2] += q[2] as f32 * a;
                    acc[3] += a;
                }
                if acc[3] <= 0.001 {
                    continue;
                }
                let c = ((acc[0] / acc[3]) as u32) << 16
                    | ((acc[1] / acc[3]) as u32) << 8
                    | (acc[2] / acc[3]) as u32;
                self.put(x + xx, y + yy, c, acc[3]);
            }
        }
    }

    /// Whether the font can draw this character.
    pub fn has_glyph(&self, ch: char) -> bool {
        self.regular.glyph(ch).id().0 != 0
    }

    pub fn text_width(&self, size: f32, s: &str, bold: bool) -> i32 {
        self.raw_width(size, &lang::tr(s), bold)
    }

    /// The width of text that is not translated.
    pub fn raw_width(&self, size: f32, s: &str, bold: bool) -> i32 {
        let font = if bold { &self.bold } else { &self.regular };
        lang::width(font, s, Scale::uniform(size)).ceil() as i32
    }

    /// `s` translated, in a size and length that fit in `max` pixels. English
    /// stays as it is. Draw the result with `text_raw`.
    fn fit<'a>(&self, size: f32, s: &'a str, bold: bool, max: i32) -> (Cow<'a, str>, f32) {
        let t = lang::tr(s);
        if matches!(t, Cow::Borrowed(_)) {
            return (t, size);
        }
        let w = self.raw_width(size, &t, bold);
        if w <= max || max <= 0 {
            return (t, size);
        }
        // Up to a sixth smaller, then cut off.
        let size = (size * max as f32 / w as f32).max(size * 0.84);
        let mut t = t.into_owned();
        if self.raw_width(size, &t, bold) > max {
            while t.pop().is_some() {
                let cut = format!("{}\u{2026}", t.trim_end());
                if self.raw_width(size, &cut, bold) <= max {
                    t = cut;
                    break;
                }
            }
        }
        (Cow::Owned(t), size)
    }

    /// How much room a translation has at (x, y): to the edge of its card, or
    /// of what can be drawn on.
    fn room(&self, x: i32, y: i32) -> i32 {
        let card = self
            .cards
            .iter()
            .filter(|c| x >= c.0 && x < c.2 && y >= c.1 && y < c.3)
            .map(|c| c.2)
            .min();
        card.unwrap_or(i32::MAX).min(self.clip.2) - 8 - x
    }

    /// Splits `s` into lines no wider than `w` (breaking at spaces, or
    /// between the letters of a script that has none).
    pub fn wrap_lines(&self, size: f32, s: &str, w: i32) -> Vec<String> {
        let s = lang::tr(s);
        let mut lines: Vec<String> = Vec::new();
        let mut cur = String::new();
        for word in s.split(' ') {
            for (i, part) in wrap_parts(word).into_iter().enumerate() {
                let space = if i == 0 && !cur.is_empty() { " " } else { "" };
                let next = format!("{cur}{space}{part}");
                if !cur.is_empty() && self.raw_width(size, &next, false) > w {
                    lines.push(std::mem::replace(&mut cur, part.to_string()));
                } else {
                    cur = next;
                }
            }
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
        lines
    }

    /// Draws `s` wrapped to `w`, `line_h` apart. Returns the height used.
    #[allow(clippy::too_many_arguments)]
    pub fn text_wrapped(&mut self, x: i32, y: i32, w: i32, size: f32, c: u32, s: &str, line_h: i32) -> i32 {
        let lines = self.wrap_lines(size, s, w);
        for (i, l) in lines.iter().enumerate() {
            self.text_raw(x, y + i as i32 * line_h, size, c, l, false);
        }
        lines.len() as i32 * line_h
    }

    /// The x of every caret position in `s` (one per char, then the end),
    /// for placing the caret and the selection in a text box.
    pub fn caret_stops(&self, size: f32, s: &str) -> Vec<i32> {
        let mut stops: Vec<i32> =
            lang::layout(&self.regular, s, Scale::uniform(size), point(0.0, 0.0))
                .iter()
                .map(|g| g.position().x.round() as i32)
                .collect();
        if stops.len() != s.chars().count() {
            // One glyph per char is expected; measure the slow way if not.
            stops = s
                .char_indices()
                .map(|(b, _)| self.raw_width(size, &s[..b], false))
                .collect();
        }
        stops.push(self.raw_width(size, s, false));
        stops
    }

    /// Draws text with its top at y. Returns the width.
    pub fn text(&mut self, x: i32, y: i32, size: f32, c: u32, s: &str, bold: bool) -> i32 {
        self.text_a(x, y, size, c, s, bold, 1.0)
    }

    /// Text that is never translated: names, file names, logs, typed text.
    pub fn text_raw(&mut self, x: i32, y: i32, size: f32, c: u32, s: &str, bold: bool) -> i32 {
        self.raw_text_a(x, y, size, c, s, bold, 1.0)
    }

    /// Text in at most `max` pixels, if it is a translation.
    #[allow(clippy::too_many_arguments)]
    fn text_fit(&mut self, x: i32, y: i32, max: i32, size: f32, c: u32, s: &str, bold: bool) -> i32 {
        let (t, small) = self.fit(size, s, bold, max);
        self.text_raw(x, y + ((size - small) / 2.0) as i32, small, c, &t, bold)
    }

    /// Text with an overall opacity.
    #[allow(clippy::too_many_arguments)]
    pub fn text_a(
        &mut self,
        x: i32,
        y: i32,
        size: f32,
        c: u32,
        s: &str,
        bold: bool,
        alpha: f32,
    ) -> i32 {
        if !lang::active() {
            return self.raw_text_a(x, y, size, c, s, bold, alpha);
        }
        let (t, size) = self.fit(size, s, bold, self.room(x, y));
        self.raw_text_a(x, y, size, c, &t, bold, alpha)
    }

    /// The drawing of all text. Coverage gets a light gamma lift so
    /// light text on dark glass looks smooth rather than thin.
    #[allow(clippy::too_many_arguments)]
    fn raw_text_a(
        &mut self,
        x: i32,
        y: i32,
        size: f32,
        c: u32,
        s: &str,
        bold: bool,
        alpha: f32,
    ) -> i32 {
        let (_, cy0, cx1, cy1) = self.clip;
        let on_screen = x < cx1 && y < cy1 && (y as f32 + size * 1.4) as i32 > cy0;
        if alpha > 0.0 && on_screen && !s.is_empty() {
            let font = if bold {
                self.bold.clone()
            } else {
                self.regular.clone()
            };
            let scale = Scale::uniform(size);
            let ascent = font.v_metrics(scale).ascent.round();
            // Sub-pixel x start keeps kerning; y snapped to the pixel grid
            // keeps baselines crisp.
            for g in lang::layout(&font, s, scale, point(x as f32, y as f32 + ascent)) {
                if let Some(bb) = g.pixel_bounding_box() {
                    g.draw(|gx, gy, v| {
                        if v > 0.0 {
                            let a = v.powf(0.8) * alpha;
                            self.put(bb.min.x + gx as i32, bb.min.y + gy as i32, c, a);
                        }
                    });
                }
            }
        }
        self.raw_width(size, s, bold)
    }

    /// Text vertically centred in a row starting at y.
    pub fn row_text(&mut self, x: i32, y: i32, h: i32, c: u32, s: &str, bold: bool) -> i32 {
        self.text(x, y + (h - FONT as i32) / 2, FONT, c, s, bold)
    }

    pub fn text_centered(&mut self, cx: i32, y: i32, size: f32, c: u32, s: &str, bold: bool) {
        let w = self.text_width(size, s, bold);
        self.text(cx - w / 2, y, size, c, s, bold);
    }
}

/// Splits a word where a line may break inside it: after each letter of a
/// script without spaces, but not before a closing mark.
fn wrap_parts(word: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut from = 0;
    let mut wide = false;
    for (i, c) in word.char_indices() {
        let closing = "\u{3001}\u{3002}\u{ff0c}\u{ff0e}\u{ff01}\u{ff1f}\u{ff09}\u{ff1a}\u{300d}\u{30fc}".contains(c);
        if i > from && (wide || lang::is_wide(c)) && !closing && !is_hangul(c) {
            parts.push(&word[from..i]);
            from = i;
        }
        wide = lang::is_wide(c) && !is_hangul(c);
    }
    parts.push(&word[from..]);
    parts
}

/// Korean has spaces between its words.
fn is_hangul(c: char) -> bool {
    ('\u{ac00}'..='\u{d7a3}').contains(&c)
}

/// A drop-down that is open; its list is drawn on top at the end of a frame.
struct OpenCombo {
    id: u32,
    x: i32,
    y: i32,
    w: i32,
    options: Vec<String>,
    current: usize,
}

/// Per-id state of a scroll area.
#[derive(Clone, Copy)]
struct Scroll {
    /// Shown offset (eases toward `target`).
    pos: f32,
    target: f32,
    /// Seconds since the last wheel or drag (keeps the bar visible a bit).
    idle: f32,
}

/// A scroll area between `scroll_area` and `end_scroll_area`.
struct ScrollFrame {
    id: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    max: f32,
    pos: f32,
    thumb_h: i32,
}

/// Medal tier colours for `small_tag` and friends.
pub const BRONZE: u32 = 0xcd7f32;
pub const SILVER: u32 = 0xc0c6cf;
pub const GOLD: u32 = 0xe7b93c;

/// Height of `segmented` and `search_field`.
pub const SEG_H: i32 = 26;
pub const SEARCH_H: i32 = 28;

/// Pixels scrolled per wheel notch.
const WHEEL_STEP: f32 = 60.0;

/// Animation key from a kind tag and a position or id.
fn key(kind: u8, a: i32, b: i32) -> u64 {
    ((kind as u64) << 56) ^ ((a as u32 as u64) << 28) ^ (b as u32 as u64)
}

pub struct Ui {
    pub canvas: Canvas,
    pub mouse: (i32, i32),
    pub click: Option<(i32, i32)>,
    /// A right click this frame.
    pub rclick: Option<(i32, i32)>,
    pub mouse_down: bool,
    pub double: bool,
    /// Text typed this frame, and editing keys.
    pub typed: String,
    pub backspace: bool,
    pub enter: bool,
    pub escape: bool,
    /// SDL name of a key pressed this frame (the Hotkeys page rebinds with it).
    pub key: Option<String>,
    /// Text to put on the clipboard after this frame.
    pub copy: Option<String>,
    /// Editing keys and text for the focused box, in order (see textedit.rs).
    pub edits: Vec<EditEv>,
    /// A message for the status line (e.g. no file window on this system).
    pub notice: Option<String>,
    /// A file dropped on the window this frame (a page may take it).
    pub dropped: Option<String>,
    /// Caret and selection in the focused box, its horizontal scroll, and
    /// the box a mouse drag is selecting in.
    caret: Caret,
    edit_off: i32,
    text_drag: Option<u32>,
    /// The Browse buttons' file window.
    picker: Picker,
    focus: Option<u32>,
    buffer: String,
    combo: Option<OpenCombo>,
    combo_pick: Option<(u32, usize)>,
    drag: Option<u32>,
    /// Mouse wheel lines this frame (positive = up, as SDL reports y).
    /// Set by main.rs from MouseWheel events; reset in `begin_frame`.
    pub wheel: i32,
    /// Eased values and the frame they were last used (stale ones are
    /// pruned so scrolling lists don't grow the map forever).
    anims: HashMap<u64, (f32, u32)>,
    /// Where the control in a row starts, and the frame it was drawn in, so
    /// that a translated label stops before it.
    row_ends: HashMap<u64, (i32, u32)>,
    frame: u32,
    scrolls: HashMap<u32, Scroll>,
    scroll_stack: Vec<ScrollFrame>,
    /// Scrollbar being dragged: (area id, grab offset inside the thumb).
    scroll_drag: Option<(u32, i32)>,
    /// Text of each search box, kept across frames.
    searches: HashMap<u32, String>,
    last: Instant,
    dt: f32,
    moving: bool,
    was_moving: bool,
}

impl Ui {
    pub fn new(w: u32, h: u32) -> Ui {
        Ui {
            canvas: Canvas::new(w, h),
            mouse: (-1, -1),
            click: None,
            rclick: None,
            mouse_down: false,
            double: false,
            typed: String::new(),
            backspace: false,
            enter: false,
            escape: false,
            key: None,
            copy: None,
            edits: Vec::new(),
            notice: None,
            dropped: None,
            caret: Caret::default(),
            edit_off: 0,
            text_drag: None,
            picker: Picker::default(),
            focus: None,
            buffer: String::new(),
            combo: None,
            combo_pick: None,
            drag: None,
            wheel: 0,
            anims: HashMap::new(),
            row_ends: HashMap::new(),
            frame: 0,
            scrolls: HashMap::new(),
            scroll_stack: Vec::new(),
            scroll_drag: None,
            searches: HashMap::new(),
            last: Instant::now(),
            dt: 0.0,
            moving: false,
            was_moving: false,
        }
    }

    pub fn begin_frame(&mut self) {
        self.click = None;
        self.rclick = None;
        self.double = false;
        self.typed.clear();
        self.backspace = false;
        self.enter = false;
        self.escape = false;
        self.key = None;
        self.edits.clear();
        self.wheel = 0;
        self.frame = self.frame.wrapping_add(1);
        let now = Instant::now();
        // Clamp so the first frame after an idle wait still animates.
        self.dt = (now - self.last).as_secs_f32().min(1.0 / 30.0);
        self.last = now;
        self.moving = false;
    }

    /// True while something is still easing. Redraw every ~16 ms while this
    /// holds, instead of waiting up to 250 ms for the next event.
    pub fn animating(&self) -> bool {
        self.was_moving || self.moving
    }

    /// Sets the blurred background picture (see the module docs).
    pub fn set_backdrop(&mut self, img: Option<&Img>) {
        self.canvas.set_backdrop(img);
    }

    /// Copies the blurred backdrop to the canvas (or clears to window_col()).
    pub fn draw_backdrop(&mut self) {
        self.canvas.draw_backdrop();
    }

    /// Eases the value stored under `k` toward `target` (exponential, `speed`
    /// per second) and returns it. A new key starts at `start`.
    fn anim_from(&mut self, k: u64, start: f32, target: f32, speed: f32) -> f32 {
        let (dt, frame) = (self.dt, self.frame);
        let e = self.anims.entry(k).or_insert((start, frame));
        e.1 = frame;
        let v = &mut e.0;
        let diff = target - *v;
        if diff.abs() < 0.002 || less_motion() {
            *v = target;
        } else {
            *v += diff * (1.0 - (-speed * dt).exp());
            self.moving = true;
        }
        *v
    }

    fn anim(&mut self, k: u64, target: f32, speed: f32) -> f32 {
        self.anim_from(k, target, target, speed)
    }

    /// Animated hover amount (0..1) for a box.
    pub fn hover_t(&mut self, x: i32, y: i32, w: i32, h: i32) -> f32 {
        let hov = self.hover(x, y, w, h);
        smooth(self.anim(self.pos_key(1, x, y), hov as u8 as f32, 18.0))
    }

    /// Animation key for something drawn at (x, y). Inside a scroll area the
    /// key uses the position in the content, not on screen: otherwise a
    /// scrolled row took over the animation state another row left at that
    /// spot, and switches flickered between on and off while scrolling.
    fn pos_key(&self, kind: u8, x: i32, y: i32) -> u64 {
        match self.scroll_stack.last() {
            Some(f) => {
                key(kind, x, y + f.pos.round() as i32)
                    ^ (f.id as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15)
            }
            None => key(kind, x, y),
        }
    }

    /// Call after input is collected and before drawing: an open drop-down
    /// takes the click first.
    pub fn route_input(&mut self) {
        self.combo_pick = None;
        if !self.mouse_down {
            self.drag = None;
            self.scroll_drag = None;
            self.text_drag = None;
        }
        let canvas_h = self.canvas.h;
        if let (Some(c), Some((mx, my))) = (&self.combo, self.click) {
            let list_y = combo_list_y(c, canvas_h);
            let inside = mx >= c.x
                && mx < c.x + c.w
                && my >= list_y + 4
                && my < list_y + 4 + c.options.len() as i32 * 28;
            if inside {
                self.combo_pick = Some((c.id, ((my - list_y - 4) / 28) as usize));
            }
            self.combo = None;
            self.click = None;
        }
        if self.escape {
            self.combo = None;
            self.focus = None;
        }
    }

    /// True if the mouse is over the box. Inside a clip (a scroll area)
    /// the mouse must also be inside the clip. Off while a scrollbar drags.
    pub fn hover(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
        let (mx, my) = self.mouse;
        self.combo.is_none()
            && self.scroll_drag.is_none()
            && mx >= x
            && my >= y
            && mx < x + w
            && my < y + h
            && self.canvas.in_clip(mx, my)
    }

    /// True if this frame's click landed in the box (and inside the
    /// current clip, if one is pushed).
    pub fn clicked(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
        self.click.is_some_and(|(mx, my)| {
            mx >= x && my >= y && mx < x + w && my < y + h && self.canvas.in_clip(mx, my)
        })
    }

    /// Small grey uppercase heading above a card.
    pub fn section(&mut self, x: i32, y: i32, title: &str) {
        let title = lang::raw(&lang::upper(&lang::tr(title)));
        self.canvas
            .text(x + 2, y, 11.0, section_col(), &title, true);
    }

    /// A card holding `rows` rows. Returns the y of the first row.
    pub fn card(&mut self, x: i32, y: i32, w: i32, rows: i32) -> i32 {
        self.canvas.glass_card(x, y, w, rows * ROW + 4, CARD_R);
        // Hairlines between rows.
        for i in 1..rows {
            self.canvas
                .fill_rect_a(x + 14, y + 2 + i * ROW, w - 28, 1, line_col(), 0.7);
        }
        y + 2
    }

    /// An animated highlight for a nav item or list row: fades in on hover
    /// and when `selected`. Draw it before the row's contents. Returns true
    /// while hovered.
    pub fn highlight(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, selected: bool) -> bool {
        let hov = self.hover(x, y, w, h);
        let ht = smooth(self.anim(self.pos_key(2, x, y), hov as u8 as f32, 18.0));
        let st = smooth(self.anim(self.pos_key(3, x, y), selected as u8 as f32, 14.0));
        let a = (0.55 * ht).max(0.9 * st);
        if a > 0.0 {
            let c = mix(card_hover(), nav_sel(), st);
            self.canvas.round_rect_a(x, y, w, h, r, c, a);
            if st > 0.0 {
                // Faint accent edge on the selected item.
                self.canvas
                    .border_impl(x, y, w, h, r, 0.12 * st, |_| accent());
            }
        }
        hov
    }

    /// A sidebar nav item: animated highlight, label and click. The caller
    /// draws any icon. Returns true when clicked.
    pub fn nav_item(&mut self, x: i32, y: i32, w: i32, h: i32, label: &str, active: bool) -> bool {
        let hov = self.highlight(x, y, w, h, 6, active);
        let st = self.anims.get(&self.pos_key(3, x, y)).map(|e| e.0).unwrap_or(0.0);
        let idle = mix(muted(), text_col(), 0.4);
        let col = mix(if hov { text_col() } else { idle }, text_col(), st);
        let ty = y + (h - FONT as i32) / 2;
        self.canvas
            .text_fit(x + 40, ty, w - 46, FONT, col, label, active);
        self.clicked(x, y, w, h)
    }

    /// A row label; returns true if the whole row was clicked.
    pub fn row(&mut self, x: i32, y: i32, w: i32, label: &str, enabled: bool) -> bool {
        // The control comes after the label: use where it was last frame.
        let end = match self.row_ends.get(&self.pos_key(40, x, y)) {
            Some(e) if self.frame.wrapping_sub(e.1) < 2 => e.0 - 8,
            _ => x + w - 14,
        };
        self.canvas.text_fit(
            x + 18,
            y + (ROW - FONT as i32) / 2,
            end - x - 18,
            FONT,
            if enabled { text_col() } else { dim() },
            label,
            false,
        );
        enabled && self.clicked(x, y, w, ROW)
    }

    /// Notes that the control in the row at (x, y) starts at `start`.
    fn row_end(&mut self, x: i32, y: i32, start: i32) {
        if lang::active() {
            let k = self.pos_key(40, x, y);
            self.row_ends.insert(k, (start, self.frame));
        }
    }

    /// A clickable row with a ">" on the right (an action).
    pub fn action_row(&mut self, x: i32, y: i32, w: i32, label: &str, enabled: bool) -> bool {
        let t = if enabled {
            self.hover_t(x + 4, y, w - 8, ROW)
        } else {
            0.0
        };
        if t > 0.0 {
            self.canvas
                .round_rect_a(x + 4, y + 1, w - 8, ROW - 2, 7, card_hover(), 0.85 * t);
        }
        self.canvas.text_fit(
            x + 18,
            y + (ROW - FONT as i32) / 2,
            w - 18 - 32,
            FONT,
            if !enabled { dim() } else { text_col() },
            label,
            false,
        );
        let off = 2.0 * t;
        self.canvas.chevron(
            (x + w - 18) as f32 + off,
            y as f32 + ROW as f32 / 2.0,
            false,
            if enabled { mix(muted(), text_col(), t) } else { dim() },
        );
        enabled && self.clicked(x, y, w, ROW)
    }

    /// A blue pill toggle at the right end of a row. Returns true when
    /// clicked. The knob slides and the colour fades.
    pub fn toggle(&mut self, x: i32, y: i32, w: i32, on: bool) -> bool {
        // Compact switch: a dark track; on, the track takes a dark wash of
        // the accent and the knob turns accent.
        let (tw, th) = (34, 18);
        let tx = x + w - tw - 18;
        let ty = y + (ROW - th) / 2;
        self.row_end(x, y, tx);
        let t = smooth(self.anim(self.pos_key(4, tx, ty), on as u8 as f32, 16.0));
        let hov = self.hover_t(x, y, w, ROW);
        let c = &mut self.canvas;
        let off = mix(toggle_off(), mix(toggle_off(), text_col(), 0.06), hov);
        let on_track = mix(toggle_off(), accent(), if is_light() { 0.35 } else { 0.28 });
        c.round_rect(tx, ty, tw, th, th / 2, mix(off, on_track, t));
        c.border_impl(tx, ty, tw, th, th / 2, 0.9, |_| {
            mix(control(), mix(control(), accent(), 0.35), t)
        });
        let r = th as f32 / 2.0;
        let k0 = tx as f32 + r;
        let k1 = (tx + tw) as f32 - r;
        let kx = k0 + (k1 - k0) * t;
        let cy = ty as f32 + r;
        // Soft accent glow under the knob when on.
        c.circle_a(kx, cy, 10.0, accent(), 0.18 * t);
        let knob_off = if is_light() { 0xffffff } else { 0x7a8390 };
        c.circle(kx, cy, 6.5, mix(mix(knob_off, text_col(), 0.25 * hov), accent(), t));
        self.clicked(x, y, w, ROW)
    }

    /// A slider over `steps` values at the right of a row, with a value box.
    /// Returns the new index while dragging. The knob eases to its place.
    pub fn slider(
        &mut self,
        id: u32,
        x: i32,
        y: i32,
        w: i32,
        steps: usize,
        current: usize,
        value: &str,
    ) -> Option<usize> {
        let (sw, bw) = (120, 52);
        let sx = x + w - 18 - bw - 12 - sw;
        self.row_end(x, y, sx);
        let cy = y + ROW / 2;
        let (mx, _) = self.mouse;
        if self.clicked(sx - 8, y, sw + 16, ROW) {
            self.drag = Some(id);
        }
        let mut cur = current;
        let mut changed = None;
        let dragging = self.drag == Some(id);
        if dragging {
            let t = ((mx - sx) as f32 / sw as f32).clamp(0.0, 1.0);
            let i = (t * (steps.max(1) - 1) as f32).round() as usize;
            if i != current {
                changed = Some(i);
                cur = i;
            }
        }
        let target = cur as f32 / (steps.max(1) - 1).max(1) as f32;
        let t = self.anim(
            key(5, id as i32, 0),
            target,
            if dragging { 30.0 } else { 16.0 },
        );
        let hov = self
            .hover_t(sx - 8, y, sw + 16, ROW)
            .max(dragging as u8 as f32);
        let fill = sw as f32 * t;
        let c = &mut self.canvas;
        // Thin track; the fill deepens toward its start and ends in a small
        // accent knob.
        c.round_rect(sx, cy - 1, sw, 3, 1, control());
        let fw = (fill as i32).max(3);
        let deep = mix(accent(), toggle_off(), 0.45);
        for i in 0..fw {
            let col = mix(deep, accent(), i as f32 / sw as f32);
            c.fill_rect(sx + i, cy - 1, 1, 3, col);
        }
        let kx = sx as f32 + fill;
        c.circle_a(kx, cy as f32, 10.0, accent(), 0.16 + 0.14 * hov);
        c.circle(kx, cy as f32, 6.0, accent());
        let bx = x + w - 18 - bw;
        c.round_rect_a(bx, cy - 10, bw, 20, 4, field(), 0.9);
        c.round_border_a(bx, cy - 10, bw, 20, 4, line_col(), 0.9);
        let vw = c.text_width(12.0, value, true);
        c.text(bx + (bw - vw) / 2, cy - 7, 12.0, muted(), value, true);
        changed
    }

    /// A drop-down at the right of a row. Returns the picked index.
    pub fn combo(
        &mut self,
        id: u32,
        x: i32,
        y: i32,
        w: i32,
        options: &[String],
        current: usize,
    ) -> Option<usize> {
        let picked = match self.combo_pick {
            Some((pid, i)) if pid == id && i != current => Some(i),
            _ => None,
        };
        let cw = 180;
        let cx = x + w - 18 - cw;
        self.row_end(x, y, cx);
        let open = self.combo.as_ref().is_some_and(|c| c.id == id);
        let ht = self.hover_t(cx, y + 4, cw, ROW - 8);
        let t = if open { 1.0 } else { ht };
        let c = &mut self.canvas;
        // A dark field, always shown; hover and open lift it and tint the edge.
        let (fy, fh) = (y + 9, ROW - 18);
        c.round_rect_a(cx, fy, cw, fh, 5, mix(field(), card_hover(), t), 0.9);
        c.border_impl(cx, fy, cw, fh, 5, 0.9, |_| {
            mix(line_col(), mix(control(), accent(), 0.4), t)
        });
        let shown = options
            .get(picked.unwrap_or(current))
            .map(|s| s.as_str())
            .unwrap_or("");
        c.text_fit(cx + 11, y + (ROW - FONT as i32) / 2, cw - 34, FONT, text_col(), shown, false);
        c.chevron(
            (cx + cw - 14) as f32,
            y as f32 + ROW as f32 / 2.0,
            true,
            mix(muted(), text_col(), t),
        );
        if self.clicked(cx, y, cw, ROW) && !open {
            self.combo = Some(OpenCombo {
                id,
                x: cx,
                y,
                w: cw,
                options: options.to_vec(),
                current,
            });
            // Restart the list's open animation.
            self.anims.insert(key(6, 0, 0), (0.0, self.frame));
        }
        picked
    }

    /// A number box at the right of a row. Click, type, press Enter (or the
    /// Set pill) to submit. Returns the typed text.
    pub fn number_field(
        &mut self,
        id: u32,
        x: i32,
        y: i32,
        w: i32,
        value: &str,
        enabled: bool,
    ) -> Option<String> {
        self.value_field(id, x, y, w, value, enabled, true)
    }

    /// A hex colour at the right of a row, drawn as plain text: a swatch, a
    /// dim "#" and the code. Click the code to type a new one (Enter sets it).
    pub fn hex_inline(&mut self, id: u32, x: i32, y: i32, w: i32, color: u32) -> Option<u32> {
        let code = format!("{color:06X}");
        let focused = self.focus == Some(id);
        let shown = if focused { self.buffer.clone() } else { code };
        let tw = self.canvas.text_width(FONT, "FFFFFF", false);
        let tx = x + w - 18 - tw;
        let hx = tx - 4 - self.canvas.text_width(FONT, "#", false);
        let sx = hx - 10 - 16;
        let hit = (sx, y + 6, x + w - 12 - sx, ROW - 12);
        let mut just = false;
        if self.clicked(hit.0, hit.1, hit.2, hit.3) {
            if !focused {
                // The code starts selected, so typing replaces it.
                self.focus_on(id, shown.clone(), true);
                just = true;
            }
        } else if focused && self.click.is_some() {
            self.focus = None;
        }
        let focused = self.focus == Some(id);
        let mut out = None;
        if focused {
            let (origin, stops) = self.edit_layout(tx, tw + 4, FONT, false);
            self.edit_mouse(id, hit, origin, &stops, just);
            self.edit_keys(6, &|c| c.is_ascii_hexdigit(), |c| c.to_ascii_uppercase());
            if self.escape {
                self.focus = None;
            }
            if self.enter && self.buffer.len() == 6 {
                out = u32::from_str_radix(&self.buffer, 16).ok();
                self.focus = None;
            }
        }
        let t = self.hover_t(hit.0, hit.1, hit.2, hit.3).max(focused as u8 as f32);
        let c = &mut self.canvas;
        c.round_rect(sx, y + (ROW - 16) / 2, 16, 16, 4, color);
        c.border_impl(sx, y + (ROW - 16) / 2, 16, 16, 4, 0.4, |_| edge());
        c.row_text(hx, y, ROW, section_col(), "#", false);
        let col = mix(muted(), text_col(), t);
        if focused {
            // The code with its caret, and a thin accent line under it.
            c.fill_rect_a(tx, y + ROW - 11, tw, 1, accent(), 0.8);
            self.draw_edit(tx, tw + 4, y + (ROW - FONT as i32) / 2, y + 6, ROW - 12, FONT, false);
        } else {
            c.row_text(tx, y, ROW, col, &shown, false);
        }
        out
    }

    /// A hex colour box (RRGGBB) at the right of a row.
    pub fn hex_field(&mut self, id: u32, x: i32, y: i32, w: i32, value: &str) -> Option<u32> {
        self.value_field(id, x, y, w, value, true, false)
            .and_then(|v| u32::from_str_radix(v.trim().trim_start_matches('#'), 16).ok())
            .filter(|v| *v <= 0xffffff)
    }

    /// Like [Self::number_field] but takes any text (e.g. a name).
    pub fn name_field(
        &mut self,
        id: u32,
        x: i32,
        y: i32,
        w: i32,
        value: &str,
        enabled: bool,
    ) -> Option<String> {
        self.value_field(id, x, y, w, value, enabled, false)
    }

    #[allow(clippy::too_many_arguments)]
    fn value_field(
        &mut self,
        id: u32,
        x: i32,
        y: i32,
        w: i32,
        value: &str,
        enabled: bool,
        digits: bool,
    ) -> Option<String> {
        let fw = if digits { 120 } else { 160 };
        let fx = x + w - 18 - fw;
        let fh = 30;
        let fy = y + (ROW - fh) / 2;
        let set_x = fx - 50;
        self.row_end(x, y, fx);
        let focused = self.focus == Some(id) && enabled;
        let max = if digits { 9 } else { 24 };
        let allow = move |c: char| if digits { c.is_ascii_digit() } else { !c.is_control() };
        // The current value, as the box would hold it.
        let start: String = value.chars().filter(|c| allow(*c)).take(max).collect();
        let mut just = false;
        if enabled && self.clicked(fx, fy, fw, fh) {
            if !focused {
                // The value starts selected, so typing replaces it.
                self.focus_on(id, start.clone(), true);
                just = true;
            }
        } else if focused && self.click.is_some() && !self.clicked(set_x, fy, 42, fh) {
            self.focus = None;
        }
        let focused = self.focus == Some(id) && enabled;
        let (left, avail) = (fx + 12, fw - 24);
        let mut submit = None;
        if focused {
            let (origin, stops) = self.edit_layout(left, avail, FONT, true);
            self.edit_mouse(id, (fx, fy, fw, fh), origin, &stops, just);
            self.edit_keys(max, &allow, same);
            if self.enter && !self.buffer.is_empty() {
                submit = Some(self.buffer.clone());
            }
            if !self.buffer.is_empty() && self.clicked(set_x, fy, 42, fh) {
                submit = Some(self.buffer.clone());
            }
        }
        let ht = if enabled {
            self.hover_t(fx, fy, fw, fh)
        } else {
            0.0
        };
        let ft = self.anim(key(7, id as i32, 0), focused as u8 as f32, 18.0);
        let set_t = self.anim(
            key(8, id as i32, 0),
            (focused && !self.buffer.is_empty() && self.buffer != start) as u8 as f32,
            18.0,
        );
        let set_hov = self.hover(set_x, fy, 42, fh);
        let c = &mut self.canvas;
        c.round_rect_a(fx, fy, fw, fh, 6, mix(field(), card_hover(), ht.max(ft)), 0.9);
        c.round_border_a(fx, fy, fw, fh, 6, line_col(), 0.8 * (1.0 - ft));
        if ft > 0.0 {
            c.round_border_a(fx, fy, fw, fh, 6, accent(), ft);
        }
        let ty = fy + (fh - FONT as i32) / 2 - 1;
        if focused {
            self.draw_edit(left, avail, ty, fy, fh, FONT, true);
        } else {
            let vw = c.raw_width(FONT, value, false);
            c.text_raw(
                fx + fw - 12 - vw,
                ty,
                FONT,
                if enabled { text_col() } else { dim() },
                value,
                false,
            );
        }
        let c = &mut self.canvas;
        if set_t > 0.0 {
            let col = if set_hov {
                mix(accent(), 0xffffff, 0.12)
            } else {
                accent()
            };
            c.round_rect_a(set_x, fy, 42, fh, fh / 2, col, set_t);
            let (set, size) = c.fit(12.0, "Set", true, 38);
            let sw = c.raw_width(size, &set, true);
            c.raw_text_a(
                set_x + (42 - sw) / 2,
                fy + (fh - 12) / 2 - 1,
                size,
                on_color(accent()),
                &set,
                true,
                set_t,
            );
        }
        if submit.is_some() {
            self.focus = None;
        }
        submit
    }

    /// Focuses a text field and fills it with `text` (e.g. for renaming).
    /// The text starts selected, so typing replaces it.
    pub fn focus_text(&mut self, id: u32, text: &str) {
        self.focus_on(id, text.to_string(), true);
    }

    /// Gives box `id` the keyboard holding `text`, with the caret at the end
    /// or the whole text selected.
    fn focus_on(&mut self, id: u32, text: String, select_all: bool) {
        let n = text.chars().count();
        self.focus = Some(id);
        self.buffer = text;
        self.caret = Caret {
            pos: n,
            anchor: if select_all { 0 } else { n },
        };
        self.edit_off = 0;
        self.text_drag = None;
    }

    /// Lays out the focused box's text in an area `avail` wide from `left`,
    /// scrolled so the caret stays in view (short text sits at the right if
    /// `right`). Returns where the text starts and its caret stops.
    fn edit_layout(&mut self, left: i32, avail: i32, size: f32, right: bool) -> (i32, Vec<i32>) {
        let stops = self.canvas.caret_stops(size, &self.buffer);
        let tw = *stops.last().unwrap_or(&0);
        self.edit_off = textedit::scroll_for(&stops, self.caret.pos, self.edit_off, avail);
        let origin = if right && tw <= avail - 3 {
            left + avail - 1 - tw
        } else {
            left - self.edit_off
        };
        (origin, stops)
    }

    /// The mouse in the focused box `bx`: a click places the caret, a
    /// double click selects a word, and a drag selects. `just_focused` keeps
    /// the selection made by the click that focused the box.
    fn edit_mouse(
        &mut self,
        id: u32,
        bx: (i32, i32, i32, i32),
        origin: i32,
        stops: &[i32],
        just_focused: bool,
    ) {
        if self.focus != Some(id) {
            return;
        }
        let at = |mx: i32| textedit::index_at(stops, mx - origin);
        if self.clicked(bx.0, bx.1, bx.2, bx.3) {
            if just_focused {
                return;
            }
            let i = at(self.mouse.0);
            if self.double {
                let (a, b) = textedit::word_at(&self.buffer, i);
                self.caret = Caret { pos: b, anchor: a };
            } else {
                self.caret = Caret::at(i);
                self.text_drag = Some(id);
            }
        } else if self.text_drag == Some(id) && self.mouse_down {
            self.caret.pos = at(self.mouse.0);
            self.moving = true;
        }
    }

    /// Applies this frame's typing and editing keys to the focused box.
    fn edit_keys(&mut self, max: usize, allow: &dyn Fn(char) -> bool, map: fn(char) -> char) {
        let rules = Rules { max, allow, map };
        let copied = textedit::apply(
            &mut self.buffer,
            &mut self.caret,
            &self.edits,
            &self.typed,
            self.backspace,
            &rules,
        );
        if copied.is_some() {
            self.copy = copied;
        }
    }

    /// Draws the focused box's text with its selection and caret, clipped
    /// to the text area. `ty` is the text's top; `top` and `h` the box's.
    #[allow(clippy::too_many_arguments)]
    fn draw_edit(&mut self, left: i32, avail: i32, ty: i32, top: i32, h: i32, size: f32, right: bool) {
        let (origin, stops) = self.edit_layout(left, avail, size, right);
        let last = stops.len() - 1;
        let (a, b) = self.caret.range();
        let (a, b, pos) = (a.min(last), b.min(last), self.caret.pos.min(last));
        let c = &mut self.canvas;
        c.push_clip(left - 1, top, avail + 3, h);
        if a != b {
            let (sa, sb) = (origin + stops[a], origin + stops[b]);
            c.fill_rect_a(sa, top + 6, sb - sa, h - 12, accent(), 0.4);
        }
        c.text_raw(origin, ty, size, text_col(), &self.buffer, false);
        c.fill_rect(origin + stops[pos], top + 7, 1, h - 14, text_col());
        c.pop_clip();
    }

    /// A free text box (names). Click to type; Enter submits and returns
    /// the text. Escape cancels.
    pub fn text_field(
        &mut self,
        id: u32,
        x: i32,
        y: i32,
        w: i32,
        placeholder: &str,
    ) -> Option<String> {
        let h = 30;
        let focused = self.focus == Some(id);
        if self.clicked(x, y, w, h) && !focused {
            self.focus_on(id, String::new(), false);
        }
        let focused = self.focus == Some(id);
        let (left, avail) = (x + 10, w - 20);
        let mut submit = None;
        if focused {
            let (origin, stops) = self.edit_layout(left, avail, 13.0, false);
            self.edit_mouse(id, (x, y, w, h), origin, &stops, false);
            self.edit_keys(24, &|_| true, same);
            if self.enter && !self.buffer.trim().is_empty() {
                submit = Some(self.buffer.trim().to_string());
                self.focus = None;
            }
        }
        let ft = self.anim(key(9, id as i32, 0), focused as u8 as f32, 18.0);
        let c = &mut self.canvas;
        c.round_rect_a(x, y, w, h, 7, field(), 0.95);
        c.round_border_a(x, y, w, h, 7, line_col(), 0.8 * (1.0 - ft));
        if ft > 0.0 {
            c.round_border_a(x, y, w, h, 7, accent(), ft);
        }
        if focused {
            self.draw_edit(left, avail, y + 8, y, h, 13.0, false);
        } else {
            c.text_fit(x + 10, y + 8, avail, 13.0, dim(), placeholder, false);
        }
        submit
    }

    /// True while a drop-down list is open.
    pub fn menu_open(&self) -> bool {
        self.combo.is_some()
    }

    /// True while a text box has the keyboard.
    pub fn typing(&self) -> bool {
        self.focus.is_some()
    }

    /// The text typed so far in the focused box.
    pub fn typed_text(&self) -> &str {
        &self.buffer
    }

    /// A blue pill button. Returns true when clicked.
    pub fn pill(&mut self, x: i32, y: i32, w: i32, h: i32, label: &str, color: u32) -> bool {
        let t = self.hover_t(x, y, w, h);
        let pressed = self.mouse_down && self.hover(x, y, w, h);
        let c = &mut self.canvas;
        let r = (h / 2).min(7);
        c.shadow(x, y, w, h, r, 6);
        let fill = mix(color, 0xffffff, 0.12 * t - if pressed { 0.06 } else { 0.0 });
        let fill = if pressed {
            mix(fill, 0x000000, 0.1)
        } else {
            fill
        };
        c.round_rect(x, y, w, h, r, fill);
        // Lit top edge.
        c.border_impl(x, y, w, h, r, 0.35, |dy| {
            mix(mix(color, 0xffffff, 0.45), color, dy as f32 / 8.0)
        });
        let (label, size) = c.fit(FONT, label, true, w - 12);
        let tw = c.raw_width(size, &label, true);
        c.text_raw(
            x + (w - tw) / 2,
            y + (h - size as i32) / 2,
            size,
            on_color(color),
            &label,
            true,
        );
        self.clicked(x, y, w, h)
    }

    /// Starts a scrollable region and returns its scroll offset in pixels
    /// (eased, clamped to 0..=content_h - h). Call order each frame:
    ///
    /// ```ignore
    /// let off = ui.scroll_area(ID, x, y, w, h, content_h);
    /// // draw rows at y + row_y - off; skip rows outside y..y+h for speed
    /// ui.end_scroll_area();
    /// ```
    ///
    /// The wheel over the area scrolls `WHEEL_STEP` px per notch (and is
    /// consumed). Until `end_scroll_area`, drawing is clipped to the area and
    /// `hover`/`clicked` ignore the mouse outside it. Clicks on the 12 px strip
    /// at the right edge grab the scrollbar instead of reaching the content.
    pub fn scroll_area(&mut self, id: u32, x: i32, y: i32, w: i32, h: i32, content_h: i32) -> i32 {
        let max = (content_h - h).max(0) as f32;
        let (mx, my) = self.mouse;
        let over = self.combo.is_none()
            && mx >= x
            && my >= y
            && mx < x + w
            && my < y + h
            && self.canvas.in_clip(mx, my);
        let pad = 4;
        let track = (h - 2 * pad).max(1);
        let thumb_h = if max > 0.0 {
            ((h as f32 * h as f32 / content_h.max(1) as f32) as i32).clamp(track.min(28), track)
        } else {
            track
        };
        let travel = (track - thumb_h).max(1) as f32;
        let mut s = self.scrolls.get(&id).copied().unwrap_or(Scroll {
            pos: 0.0,
            target: 0.0,
            idle: 9.0,
        });
        s.idle += self.dt;
        if over && self.wheel != 0 && max > 0.0 {
            s.target -= self.wheel as f32 * WHEEL_STEP;
            s.idle = 0.0;
            self.wheel = 0;
        }
        if max > 0.0 && self.combo.is_none() {
            if let Some((cx, cy)) = self.click {
                if cx >= x + w - 12
                    && cx < x + w
                    && cy >= y
                    && cy < y + h
                    && self.canvas.in_clip(cx, cy)
                {
                    let ty = y + pad + (travel * s.pos / max) as i32;
                    let grab = if cy >= ty && cy < ty + thumb_h {
                        cy - ty
                    } else {
                        thumb_h / 2
                    };
                    self.scroll_drag = Some((id, grab));
                    self.click = None;
                }
            }
        }
        if let Some((d, grab)) = self.scroll_drag {
            if d == id && self.mouse_down {
                s.target = ((my - grab - y - pad) as f32 / travel * max).clamp(0.0, max);
                s.pos = s.target;
                s.idle = 0.0;
            }
        }
        s.target = s.target.clamp(0.0, max);
        s.pos = s.pos.clamp(0.0, max);
        let diff = s.target - s.pos;
        if diff.abs() < 0.5 || less_motion() {
            s.pos = s.target;
        } else {
            s.pos += diff * (1.0 - (-16.0 * self.dt).exp());
            self.moving = true;
        }
        if s.idle < 1.0 && max > 0.0 {
            // Keep redrawing so the scrollbar can fade out on time.
            self.moving = true;
        }
        self.scrolls.insert(id, s);
        self.canvas.push_clip(x, y, w, h);
        self.scroll_stack.push(ScrollFrame {
            id,
            x,
            y,
            w,
            h,
            max,
            pos: s.pos,
            thumb_h,
        });
        s.pos.round() as i32
    }

    /// Ends the innermost `scroll_area`: pops its clip and draws the thin
    /// scrollbar thumb (fades in on hover/scroll, widens on hover/drag).
    pub fn end_scroll_area(&mut self) {
        let Some(f) = self.scroll_stack.pop() else {
            return;
        };
        self.canvas.pop_clip();
        if f.max <= 0.0 {
            return;
        }
        let (mx, my) = self.mouse;
        let idle = self.scrolls.get(&f.id).map_or(9.0, |s| s.idle);
        let dragging = self.scroll_drag.is_some_and(|(d, _)| d == f.id);
        let in_area = self.combo.is_none()
            && mx >= f.x
            && my >= f.y
            && mx < f.x + f.w
            && my < f.y + f.h
            && self.canvas.in_clip(mx, my);
        let on_bar = in_area && mx >= f.x + f.w - 12;
        let show = in_area || dragging || idle < 0.8;
        let vis = smooth(self.anim(key(20, f.id as i32, 0), show as u8 as f32, 10.0));
        let wide = smooth(self.anim(
            key(21, f.id as i32, 0),
            (on_bar || dragging) as u8 as f32,
            16.0,
        ));
        if vis <= 0.0 {
            return;
        }
        let pad = 4;
        let track = (f.h - 2 * pad).max(1);
        let travel = (track - f.thumb_h).max(0) as f32;
        let tw = 4 + (3.0 * wide).round() as i32;
        let tx = f.x + f.w - 4 - tw;
        let ty = f.y + pad + (travel * f.pos / f.max) as i32;
        let c = &mut self.canvas;
        if wide > 0.0 {
            c.round_rect_a(
                tx,
                f.y + pad,
                tw,
                track,
                tw / 2,
                0xffffff,
                0.05 * wide * vis,
            );
        }
        c.round_rect_a(
            tx,
            ty,
            tw,
            f.thumb_h,
            tw / 2,
            mix(muted(), text_col(), wide),
            (0.45 + 0.4 * wide) * vis,
        );
    }

    /// A rounded search box (height `SEARCH_H`) with a magnifier icon and a
    /// clear (x) button. Its text is kept per `id` across frames and
    /// returned every frame, so callers can filter live while typing.
    /// Click to focus; Escape, Enter or a click elsewhere drops focus (the
    /// text stays). Returns an owned String so `self` stays usable.
    pub fn search_field(&mut self, id: u32, x: i32, y: i32, w: i32, placeholder: &str) -> String {
        let h = SEARCH_H;
        let focused = self.focus == Some(id);
        let has_text = self.searches.get(&id).is_some_and(|s| !s.is_empty());
        let clear_x = x + w - 26;
        if has_text && self.clicked(clear_x, y, 26, h) {
            self.set_search_text(id, "");
        } else if self.clicked(x, y, w, h) {
            if !focused {
                let t = self.searches.get(&id).cloned().unwrap_or_default();
                self.focus_on(id, t, false);
            }
        } else if focused && self.click.is_some() {
            self.focus = None;
        }
        let focused = self.focus == Some(id);
        // Text area: clipped to the box and scrolled so the caret stays visible.
        let (tx, avail) = (x + 28, w - 28 - 28);
        let ty = y + (h - 13) / 2 - 1;
        if focused {
            let (origin, stops) = self.edit_layout(tx, avail, 13.0, false);
            if !self.clicked(clear_x, y, 26, h) {
                self.edit_mouse(id, (x, y, clear_x - x, h), origin, &stops, false);
            }
            self.edit_keys(48, &|_| true, same);
            if self.enter {
                self.focus = None;
            }
            self.searches.insert(id, self.buffer.clone());
        }
        let text = self.searches.get(&id).cloned().unwrap_or_default();
        let ft = self.anim(key(22, id as i32, 0), focused as u8 as f32, 18.0);
        let ht = self.hover_t(x, y, w, h);
        let clear_hov = !text.is_empty() && self.hover(clear_x, y, 26, h);
        let c = &mut self.canvas;
        c.round_rect_a(x, y, w, h, h / 2, mix(field(), card_hover(), ht.max(ft)), 0.95);
        c.round_border_a(x, y, w, h, h / 2, line_col(), 0.8 * (1.0 - ft));
        if ft > 0.0 {
            c.round_border_a(x, y, w, h, h / 2, accent(), ft);
        }
        // Magnifier: a ring and a handle.
        let icon = mix(muted(), text_col(), ft);
        let (ix, iy) = (x as f32 + 15.0, y as f32 + h as f32 / 2.0 - 1.0);
        c.ring(ix, iy, 5.5, 1.6, icon);
        c.line(ix + 4.0, iy + 4.0, ix + 7.5, iy + 7.5, 1.8, icon);
        if focused {
            self.draw_edit(tx, avail, ty, y, h, 13.0, false);
        } else {
            c.push_clip(tx - 1, y, avail + 2, h);
            if text.is_empty() {
                c.text_fit(tx, ty, avail, 13.0, dim(), placeholder, false);
            } else {
                c.text_raw(tx, ty, 13.0, text_col(), &text, false);
            }
            c.pop_clip();
        }
        let c = &mut self.canvas;
        if !text.is_empty() {
            let (cx, cy) = ((x + w - 18) as f32, y as f32 + h as f32 / 2.0);
            c.circle_a(
                cx,
                cy,
                7.0,
                if clear_hov { control_hi() } else { control() },
                0.95,
            );
            let col = if clear_hov { text_col() } else { muted() };
            c.line(cx - 2.5, cy - 2.5, cx + 2.5, cy + 2.5, 1.4, col);
            c.line(cx - 2.5, cy + 2.5, cx + 2.5, cy - 2.5, 1.4, col);
        }
        text
    }

    /// The current text of search box `id` (empty if never used).
    pub fn search_text(&self, id: u32) -> String {
        self.searches.get(&id).cloned().unwrap_or_default()
    }

    /// Replaces the text of search box `id` (e.g. to reset a filter).
    pub fn set_search_text(&mut self, id: u32, text: &str) {
        if self.focus == Some(id) {
            self.buffer = text.to_string();
            self.caret = Caret::at(text.chars().count());
        }
        self.searches.insert(id, text.to_string());
    }

    /// A text box for long values such as paths and web addresses (height
    /// 30). Its text is kept per `id` like a search box (`set_search_text`
    /// changes it). Returns the text and whether Enter was pressed in it.
    pub fn path_field(
        &mut self,
        id: u32,
        x: i32,
        y: i32,
        w: i32,
        placeholder: &str,
    ) -> (String, bool) {
        let h = 30;
        let focused = self.focus == Some(id);
        if self.clicked(x, y, w, h) {
            if !focused {
                let t = self.searches.get(&id).cloned().unwrap_or_default();
                self.focus_on(id, t, false);
            }
        } else if focused && self.click.is_some() {
            self.focus = None;
        }
        let focused = self.focus == Some(id);
        let (tx, avail) = (x + 10, w - 20);
        let mut entered = false;
        if focused {
            let (origin, stops) = self.edit_layout(tx, avail, 13.0, false);
            self.edit_mouse(id, (x, y, w, h), origin, &stops, false);
            self.edit_keys(400, &|_| true, same);
            if self.enter {
                self.focus = None;
                entered = true;
            }
            self.searches.insert(id, self.buffer.clone());
        }
        let text = self.searches.get(&id).cloned().unwrap_or_default();
        let ft = self.anim(key(9, id as i32, 1), focused as u8 as f32, 18.0);
        let c = &mut self.canvas;
        c.round_rect_a(x, y, w, h, 7, field(), 0.95);
        c.round_border_a(x, y, w, h, 7, line_col(), 0.8 * (1.0 - ft));
        if ft > 0.0 {
            c.round_border_a(x, y, w, h, 7, accent(), ft);
        }
        if focused {
            self.draw_edit(tx, avail, y + 8, y, h, 13.0, false);
        } else {
            c.push_clip(tx - 1, y, avail + 2, h);
            if text.is_empty() {
                c.text_fit(tx, y + 8, avail, 13.0, dim(), placeholder, false);
            } else {
                c.text_raw(tx, y + 8, 13.0, text_col(), &text, false);
            }
            c.pop_clip();
        }
        (text, entered)
    }

    /// A Browse button for path box `id`: opens the system's file window,
    /// filtered to `kind`, and puts the chosen path in the box. Returns the
    /// path on the frame it arrives. A cancelled window changes nothing.
    #[allow(clippy::too_many_arguments)]
    pub fn browse(
        &mut self,
        id: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        label: &str,
        kind: picker::Kind,
    ) -> Option<String> {
        if self.pill(x, y, w, h, label, control()) {
            self.picker.open(id, kind);
        }
        let p = self.picked(id)?;
        self.set_search_text(id, &p);
        Some(p)
    }

    /// Opens the file window for `id` without a button of its own (a row
    /// can do it); [Self::picked] gives the result. Ignored while one is open.
    pub fn open_picker(&mut self, id: u32, kind: picker::Kind) {
        self.picker.open(id, kind);
    }

    /// The path picked for `id`, on the frame it arrives.
    pub fn picked(&mut self, id: u32) -> Option<String> {
        match self.picker.poll(id)? {
            Picked::Path(p) => Some(p),
            Picked::Unavailable(m) => {
                self.notice = Some(m);
                None
            }
            Picked::Cancelled => None,
        }
    }

    /// Total width a `segmented` control with these options will take.
    pub fn segmented_width(&self, options: &[&str]) -> i32 {
        options
            .iter()
            .map(|o| self.canvas.text_width(12.0, o, true) + 22)
            .sum::<i32>()
            + 4
    }

    /// A compact pill segmented control (height `SEG_H`), e.g.
    /// None | Bronze | Silver | Gold, with an accent() highlight that slides
    /// to the current option. `current` out of range = nothing selected.
    /// Returns the clicked option if it differs from `current`. Use
    /// `segmented_width` to right-align it.
    pub fn segmented(
        &mut self,
        id: u32,
        x: i32,
        y: i32,
        options: &[&str],
        current: usize,
    ) -> Option<usize> {
        let h = SEG_H;
        let widths: Vec<i32> = options
            .iter()
            .map(|o| self.canvas.text_width(12.0, o, true) + 22)
            .collect();
        let total = widths.iter().sum::<i32>() + 4;
        let mut picked = None;
        let (mut ox, mut sel) = (2, None);
        for (i, &ow) in widths.iter().enumerate() {
            if i == current {
                sel = Some((ox, ow));
            }
            if i != current && self.clicked(x + ox, y, ow, h) {
                picked = Some(i);
            }
            ox += ow;
        }
        // Slide toward the clicked option right away.
        if let Some(p) = picked {
            let px = 2 + widths[..p].iter().sum::<i32>();
            sel = Some((px, widths[p]));
        }
        // Nothing selected: shrink in place.
        let (sx, sw) = sel.unwrap_or_else(|| {
            let at = self.anims.get(&key(23, id as i32, 0)).map_or(2.0, |e| e.0);
            (at as i32, 0)
        });
        // Stored relative to x so it follows a scrolling list.
        let hx = self.anim(key(23, id as i32, 0), sx as f32, 22.0);
        let hw = self.anim(key(24, id as i32, 0), sw as f32, 22.0);
        let mut hovs = Vec::with_capacity(widths.len());
        let mut ox = 2;
        for &ow in &widths {
            hovs.push(self.hover_t(x + ox, y, ow, h));
            ox += ow;
        }
        let c = &mut self.canvas;
        c.round_rect_a(x, y, total, h, 6, field(), 0.9);
        c.round_border_a(x, y, total, h, 6, line_col(), 0.8);
        if hw >= 1.0 {
            c.round_rect(
                x + hx.round() as i32,
                y + 2,
                hw.round() as i32,
                h - 4,
                4,
                accent(),
            );
        }
        let mut ox = 2;
        for (i, (&ow, o)) in widths.iter().zip(options).enumerate() {
            // How much of this option the highlight covers (0..1).
            let a = (ox as f32).max(hx);
            let b = ((ox + ow) as f32).min(hx + hw);
            let cov = ((b - a) / ow as f32).clamp(0.0, 1.0);
            let base = mix(muted(), text_col(), hovs[i]);
            let col = mix(base, on_color(accent()), cov);
            let tw = c.text_width(12.0, o, true);
            c.text(
                x + ox + (ow - tw) / 2,
                y + (h - 12) / 2 - 1,
                12.0,
                col,
                o,
                true,
            );
            ox += ow;
        }
        picked
    }

    /// A tiny rounded label chip (height 18), tinted with `color` (e.g.
    /// BRONZE, SILVER, GOLD). Returns its width.
    /// True if the row was right-clicked this frame.
    pub fn right_clicked(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
        self.rclick.is_some_and(|(mx, my)| {
            mx >= x && my >= y && mx < x + w && my < y + h && self.canvas.in_clip(mx, my)
        })
    }

    /// A small "..." button (more options) whose right edge is at `right`,
    /// centred on the row at `y`. Returns true when clicked.
    pub fn dots_button(&mut self, right: i32, y: i32, open: bool) -> bool {
        let (bw, bh) = (30, 26);
        let bx = right - bw;
        let by = y + (ROW - bh) / 2;
        let t = self.hover_t(bx, by, bw, bh).max(open as u8 as f32);
        let c = &mut self.canvas;
        if t > 0.0 {
            c.round_rect_a(bx, by, bw, bh, 7, control(), t);
        }
        if open {
            c.border_impl(bx, by, bw, bh, 7, 1.0, |_| accent());
        }
        let col = mix(muted(), text_col(), t);
        for i in -1..=1 {
            c.circle((bx + bw / 2 + i * 5) as f32, (by + bh / 2) as f32, 1.7, col);
        }
        self.clicked(bx, by, bw, bh)
    }

    /// A colour swatch: a small rounded square with a faint edge.
    pub fn swatch(&mut self, x: i32, y: i32, size: i32, color: u32, selected: bool) -> bool {
        let c = &mut self.canvas;
        c.round_rect(x, y, size, size, 5, color);
        c.border_impl(x, y, size, size, 5, if selected { 1.0 } else { 0.35 }, |_| {
            if selected {
                0xffffff
            } else {
                edge()
            }
        });
        self.clicked(x, y, size, size)
    }

    /// A colour picker: a saturation/brightness square `w` x `h` and a hue
    /// bar under it (14 px lower, 10 px tall). Edits `hsv` while dragging and
    /// returns true when it changed. Total height: h + 24.
    pub fn color_picker(&mut self, id: u32, x: i32, y: i32, w: i32, h: i32, hsv: &mut (f32, f32, f32)) -> bool {
        let (sq, hue) = (id | 0x4000_0000, id | 0x2000_0000);
        let hy = y + h + 14;
        if self.clicked(x, y, w, h) {
            self.drag = Some(sq);
        } else if self.clicked(x - 6, hy - 6, w + 12, 22) {
            self.drag = Some(hue);
        }
        let (mx, my) = self.mouse;
        let mut changed = false;
        if self.drag == Some(sq) {
            let s = ((mx - x) as f32 / (w - 1) as f32).clamp(0.0, 1.0);
            let v = 1.0 - ((my - y) as f32 / (h - 1) as f32).clamp(0.0, 1.0);
            if (s, v) != (hsv.1, hsv.2) {
                hsv.1 = s;
                hsv.2 = v;
                changed = true;
            }
        } else if self.drag == Some(hue) {
            let hh = ((mx - x) as f32 / (w - 1) as f32).clamp(0.0, 0.999);
            if hh != hsv.0 {
                hsv.0 = hh;
                changed = true;
            }
        }
        let c = &mut self.canvas;
        let (fx, fy, fw, fh) = (x as f32, y as f32, w as f32, h as f32);
        for yy in y..y + h {
            let v = 1.0 - (yy - y) as f32 / (h - 1) as f32;
            for xx in x..x + w {
                let s = (xx - x) as f32 / (w - 1) as f32;
                let cover = Canvas::rr_cover(xx as f32 + 0.5, yy as f32 + 0.5, fx, fy, fw, fh, 10.0);
                if cover > 0.0 {
                    c.put(xx, yy, hsv_to_rgb(hsv.0, s, v), cover);
                }
            }
        }
        let (hx, hw) = (x as f32, w as f32);
        for xx in x..x + w {
            let col = hsv_to_rgb((xx - x) as f32 / (w - 1) as f32, 1.0, 1.0);
            for yy in hy..hy + 10 {
                let cover = Canvas::rr_cover(xx as f32 + 0.5, yy as f32 + 0.5, hx, hy as f32, hw, 10.0, 5.0);
                if cover > 0.0 {
                    c.put(xx, yy, col, cover);
                }
            }
        }
        // Knobs.
        let kx = x as f32 + hsv.1 * (w - 1) as f32;
        let ky = y as f32 + (1.0 - hsv.2) * (h - 1) as f32;
        c.circle_a(kx, ky + 1.0, 9.0, 0x000000, 0.3);
        c.circle(kx, ky, 8.0, 0xffffff);
        c.circle(kx, ky, 6.0, hsv_to_rgb(hsv.0, hsv.1, hsv.2));
        let hk = x as f32 + hsv.0 * (w - 1) as f32;
        c.round_rect(hk as i32 - 5, hy - 4, 10, 18, 4, 0xffffff);
        c.round_rect(hk as i32 - 3, hy - 2, 6, 14, 3, hsv_to_rgb(hsv.0, 1.0, 1.0));
        changed
    }

    pub fn small_tag(&mut self, x: i32, y: i32, text: &str, color: u32) -> i32 {
        let c = &mut self.canvas;
        let tw = c.text_width(11.0, text, true);
        let (w, h) = (tw + 14, 18);
        c.round_rect_a(x, y, w, h, h / 2, color, 0.18);
        c.round_border_a(x, y, w, h, h / 2, color, 0.55);
        c.text(x + 7, y + 3, 11.0, mix(color, 0xffffff, 0.25), text, true);
        w
    }

    /// Draws the open drop-down list over everything else (it fades and
    /// slides in), and closes the frame's animation bookkeeping.
    pub fn end_frame(&mut self) {
        let open_t = if self.combo.is_some() {
            self.anim_from(key(6, 0, 0), 0.0, 1.0, 16.0)
        } else {
            0.0
        };
        self.was_moving = self.moving;
        // Unbalanced scroll areas: drop their clips so the next frame is sane.
        while self.scroll_stack.pop().is_some() {
            self.canvas.pop_clip();
        }
        if self.frame % 120 == 0 && self.row_ends.len() > 512 {
            self.row_ends.clear();
        }
        if self.frame % 120 == 0 && self.anims.len() > 512 {
            let f = self.frame;
            self.anims.retain(|_, e| f.wrapping_sub(e.1) < 60);
        }
        let Some(cb) = &self.combo else { return };
        let t = smooth(open_t);
        let (x, w) = (cb.x, cb.w);
        let y = combo_list_y(cb, self.canvas.h) - ((1.0 - t) * 8.0) as i32;
        let h = cb.options.len() as i32 * 28 + 8;
        let (mx, my) = self.mouse;
        let c = &mut self.canvas;
        if t > 0.6 {
            c.shadow(x, y, w, h, 10, 16);
        }
        c.round_rect_a(x, y, w, h, 10, popup_bg(), 0.97 * t);
        c.border_impl(x, y, w, h, 10, t, |dy| {
            mix(control_hi(), control(), dy as f32 / 14.0)
        });
        for (i, o) in cb.options.iter().enumerate() {
            let oy = y + 4 + i as i32 * 28;
            let hov = mx >= x && mx < x + w && my >= oy && my < oy + 28;
            if hov {
                c.round_rect_a(x + 4, oy, w - 8, 28, 6, control(), t);
            }
            let selected = i == cb.current;
            if selected {
                c.circle_a((x + w - 16) as f32, oy as f32 + 14.0, 3.0, accent(), t);
            }
            let (o, size) = c.fit(13.0, o, selected, w - 38);
            c.raw_text_a(
                x + 14,
                oy + 7,
                size,
                if selected { accent() } else { text_col() },
                &o,
                selected,
                t,
            );
        }
    }
}

/// Keeps a typed character as it is.
fn same(c: char) -> char {
    c
}

/// A keyboard shortcut as this system writes it: "Ctrl+V", or "Command+V"
/// on a Mac (where Command does the same job).
pub fn shortcut(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("Command+{key}")
    } else {
        format!("Ctrl+{key}")
    }
}
