/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The watermark: one slim, dark, rounded bar with a badge, the player's
//! name, the frame rate, the ping (or "offline"), and the local time.
//!
//! It starts at the top right, just under the game's money counter, and can
//! be dragged anywhere with the mouse; it always stays fully on screen. Its
//! place is kept in [FILE] (next to the game), as fractions of the free space
//! around it, so it stays put when the window is resized.
//!
//! Multiplayer plugs in with [set_ping_source] and [set_address_source].

use super::{accent, text_width, Canvas, Picture, Snapshot};
use std::sync::Mutex;

/// Where the watermark's place is saved, in the working directory.
pub const FILE: &str = "touchHLE_overlay.txt";

/// Where it starts: its top edge as a fraction of the view's height (just
/// under the game's money counter at the top right) and the gap to the right
/// edge, in text pixels.
const DEFAULT_TOP: f32 = 0.047;
const DEFAULT_RIGHT: f32 = 0.7;

static PING: Mutex<Option<fn() -> Option<u32>>> = Mutex::new(None);
static ADDRESS: Mutex<Option<fn() -> Option<String>>> = Mutex::new(None);
static NAME: Mutex<Option<String>> = Mutex::new(None);

/// Give the watermark a ping to show, in milliseconds. While the function
/// returns [None] (not in a multiplayer game) it shows "offline".
#[allow(dead_code)]
pub fn set_ping_source(f: fn() -> Option<u32>) {
    *PING.lock().unwrap() = Some(f);
}

/// Give the watermark the multiplayer host's address (e.g. "192.168.1.5:8518"),
/// shown in place of "offline" while the function returns [Some].
#[allow(dead_code)]
pub fn set_address_source(f: fn() -> Option<String>) {
    *ADDRESS.lock().unwrap() = Some(f);
}

/// The player's name changed (in game).
pub fn set_player_name(name: &str) {
    *NAME.lock().unwrap() = Some(name.to_string());
}

/// The name to show: set in game, else `TOUCHHLE_PLAYER_NAME`, else the saved
/// screen name, else "Player". Looked up once.
fn player_name() -> String {
    let mut n = NAME.lock().unwrap();
    n.get_or_insert_with(|| {
        std::env::var("TOUCHHLE_PLAYER_NAME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(saved_name)
            .unwrap_or_else(|| "Player".into())
    })
    .chars()
    .take(20)
    .collect()
}

/// The screen name in an app's saved defaults in the sandbox.
fn saved_name() -> Option<String> {
    let sandbox = crate::paths::user_data_base_path().join(crate::paths::SANDBOX_DIR);
    for e in std::fs::read_dir(sandbox).ok()?.flatten() {
        let id = e.file_name().to_string_lossy().into_owned();
        let p = e
            .path()
            .join("Library")
            .join("Preferences")
            .join(format!("{id}.plist"));
        let Ok(v) = plist::Value::from_file(p) else {
            continue;
        };
        let name = v
            .as_dictionary()
            .and_then(|d| d.get("AnonymousUserData"))
            .and_then(|u| u.as_dictionary())
            .and_then(|u| u.get("screenname"))
            .and_then(|s| s.as_string())
            .map(|s| s.trim().to_string());
        if let Some(name) = name.filter(|s| !s.is_empty()) {
            return Some(name);
        }
    }
    None
}

// ---- size and drawing ----

/// Text size for a view this high: about 13 px in a 950 px high window.
pub fn text_px(view_h: f32) -> f32 {
    ((view_h * 0.0137).clamp(9.0, 40.0) * crate::access::text_scale()).round()
}

pub fn bar_h(px: f32) -> u32 {
    (px * 1.85).round() as u32
}

/// Signed distance to a rounded rectangle's edge (negative inside).
fn round_dist(px: f32, py: f32, (x, y, w, h): (f32, f32, f32, f32), r: f32) -> f32 {
    let cx = px.clamp(x + r, x + w - r);
    let cy = py.clamp(y + r, y + h - r);
    let (dx, dy) = (px - cx, py - cy);
    if dx == 0.0 && dy == 0.0 {
        // In the straight part: distance to the nearest side.
        -(px - x).min(py - y).min(x + w - px).min(y + h - py)
    } else {
        (dx * dx + dy * dy).sqrt() - r
    }
}

impl Canvas {
    /// A filled rounded rectangle blended over what is there.
    fn round_rect(&mut self, rect: (f32, f32, f32, f32), r: f32, c: [f32; 3], a: f32) {
        let (x, y, w, h) = rect;
        for py in y.floor() as i32..(y + h).ceil() as i32 {
            for px in x.floor() as i32..(x + w).ceil() as i32 {
                let d = round_dist(px as f32 + 0.5, py as f32 + 0.5, rect, r);
                self.blend(px, py, c, a * (0.5 - d).clamp(0.0, 1.0));
            }
        }
    }

    /// Text drawn twice, a fraction of a pixel apart, for a heavier weight.
    fn text_weight(&mut self, t: &str, x: f32, base: f32, px: f32, c: [f32; 3], a: f32, w: f32) {
        self.text(t, x, base, px, c, a);
        self.text(t, x + w, base, px, c, a * 0.85);
    }
}

/// The avatar picked in the launcher (`TOUCHHLE_AVATAR`, a square picture),
/// premultiplied RGBA, loaded once.
fn avatar() -> Option<&'static (u32, u32, Vec<u8>)> {
    static AVATAR: std::sync::OnceLock<Option<(u32, u32, Vec<u8>)>> = std::sync::OnceLock::new();
    AVATAR
        .get_or_init(|| {
            let path = std::env::var_os("TOUCHHLE_AVATAR")?;
            let bytes = std::fs::read(path).ok()?;
            let img = crate::image::Image::from_bytes(&bytes).ok()?;
            let (w, h) = img.dimensions();
            (w > 0 && h > 0).then(|| (w, h, img.pixels().to_vec()))
        })
        .as_ref()
}

/// Widest digit, so numbers can be drawn with every digit in a cell of the
/// same width and never move what comes after them.
fn digit_w(px: f32) -> f32 {
    ('0'..='9')
        .map(|d| text_width(&d.to_string(), px))
        .fold(0.0, f32::max)
}

/// Width of text drawn by [Canvas::tabular].
fn tabular_w(t: &str, px: f32) -> f32 {
    let dw = digit_w(px);
    t.chars()
        .map(|ch| {
            if ch.is_ascii_digit() {
                dw
            } else {
                text_width(&ch.to_string(), px)
            }
        })
        .sum()
}

/// `name` cut with "…" to fit `max` pixels.
fn fit(name: &str, px: f32, max: f32) -> String {
    if text_width(name, px) <= max {
        return name.to_string();
    }
    let mut s: String = name.to_string();
    while !s.is_empty() && text_width(&format!("{s}…"), px) > max {
        s.pop();
    }
    format!("{}…", s.trim_end())
}

impl Canvas {
    /// Text with each digit centred in a cell of the widest digit's width.
    fn tabular(&mut self, t: &str, mut x: f32, base: f32, px: f32, c: [f32; 3], a: f32) {
        let dw = digit_w(px);
        for ch in t.chars() {
            let s = ch.to_string();
            let tw = text_width(&s, px);
            if ch.is_ascii_digit() {
                self.text_weight(&s, x + ((dw - tw) / 2.0).round(), base, px, c, a, 0.3);
                x += dw;
            } else {
                self.text_weight(&s, x, base, px, c, a, 0.3);
                x += tw;
            }
        }
    }

    /// A square picture scaled into `rect` (box filter), with round corners.
    fn picture(&mut self, (w, h, rgba): &(u32, u32, Vec<u8>), rect: (f32, f32, f32, f32), r: f32) {
        let (x0, y0, size, _) = rect;
        let n = size.round() as i32;
        let (sw, sh) = (*w as f32 / size, *h as f32 / size);
        for py in 0..n {
            for px in 0..n {
                // Average the source pixels this one covers.
                let (sx0, sy0) = ((px as f32 * sw) as u32, (py as f32 * sh) as u32);
                let sx1 = (((px + 1) as f32 * sw).ceil() as u32).clamp(sx0 + 1, *w);
                let sy1 = (((py + 1) as f32 * sh).ceil() as u32).clamp(sy0 + 1, *h);
                let mut sum = [0.0f32; 4];
                for sy in sy0..sy1 {
                    for sx in sx0..sx1 {
                        let i = ((sy * w + sx) * 4) as usize;
                        for k in 0..4 {
                            sum[k] += rgba[i + k] as f32;
                        }
                    }
                }
                let cnt = ((sx1 - sx0) * (sy1 - sy0)) as f32 * 255.0;
                let a = sum[3] / cnt;
                if a <= 0.0 {
                    continue;
                }
                let col = [sum[0] / cnt / a, sum[1] / cnt / a, sum[2] / cnt / a];
                let (cx, cy) = (x0 + px as f32, y0 + py as f32);
                let d = round_dist(cx + 0.5, cy + 0.5, (x0, y0, size, size), r);
                let cover = (0.5 - d).clamp(0.0, 1.0);
                self.blend(cx as i32, cy as i32, col.map(|v| v.min(1.0)), a * cover);
            }
        }
    }
}

/// What one slot of the bar shows.
enum Slot {
    /// Plain text, as wide as it is.
    Text(String, f32),
    /// A number with a muted unit, right-aligned in a slot as wide as
    /// `widest` (so the bar never changes size as it changes).
    Number(String, &'static str, &'static str),
    /// Text in a slot as wide as `widest`, digits at fixed width.
    Fixed(String, &'static str),
}

fn slot_w(s: &Slot, px: f32) -> f32 {
    match s {
        Slot::Text(t, _) => text_width(t, px),
        Slot::Number(_, unit, widest) => tabular_w(widest, px) + text_width(unit, px),
        Slot::Fixed(_, widest) => tabular_w(widest, px),
    }
}

/// The view's height and width the last picture was made for.
static MADE_FOR: Mutex<(f32, f32)> = Mutex::new((0.0, 0.0));

/// Whether the picture must be remade for this view size.
pub fn resized(view: (f32, f32)) -> bool {
    *MADE_FOR.lock().unwrap() != view
}

/// The bar for a view of this size. Its size depends only on the view, the
/// name and whether there is a multiplayer game, never on the numbers.
pub fn render(s: &Snapshot, view: (f32, f32)) -> Picture {
    *MADE_FOR.lock().unwrap() = view;
    let ping = PING.lock().unwrap().and_then(|f| f());
    let address = ADDRESS.lock().unwrap().and_then(|f| f());
    let name = player_name();
    let slots = |px: f32| {
        let mut v = vec![
            Slot::Text(fit(&name, px, px * 9.0), 1.0),
            Slot::Number(
                format!("{}", (s.fps.round() as u32).min(999)),
                " fps",
                "999",
            ),
        ];
        if let Some(ms) = ping {
            v.push(Slot::Number(format!("{}", ms.min(9999)), " ms", "9999"));
        }
        v.push(match (&address, ping) {
            (Some(a), _) => Slot::Fixed(a.clone(), "255.255.255.255:65535"),
            (None, Some(_)) => Slot::Text("online".into(), 1.0),
            (None, None) => Slot::Text("offline".into(), 0.55),
        });
        v.push(Slot::Fixed(local_hms(), "88:88:88"));
        v
    };
    // Same size relative to the game at any window size, but never wider
    // than 45% of the view.
    let mut px = text_px(view.1);
    let w = layout_w(&slots(px), px);
    if w > view.0 * 0.45 {
        px = (px * view.0 * 0.45 / w).floor().max(6.0);
    }
    draw(&slots(px), px)
}

struct Metrics {
    k: f32,
    h: f32,
    inset: f32,
    badge: f32,
    gap: f32,
    pad_r: f32,
}

fn metrics(px: f32) -> Metrics {
    let k = px / 13.0;
    let h = bar_h(px) as f32;
    let inset = (3.0 * k).round().max(2.0);
    Metrics {
        k,
        h,
        inset,
        badge: h - inset * 2.0,
        gap: (px * 0.75).round(),
        pad_r: (px * 0.85).round(),
    }
}

fn layout_w(slots: &[Slot], px: f32) -> f32 {
    let m = metrics(px);
    (m.inset
        + m.badge
        + m.gap
        + slots.iter().map(|s| slot_w(s, px)).sum::<f32>()
        + (slots.len() - 1) as f32 * (m.gap * 2.0 + 1.0)
        + m.pad_r)
        .ceil()
}

fn draw(slots: &[Slot], px: f32) -> Picture {
    let Metrics {
        k,
        h,
        inset,
        badge,
        gap,
        ..
    } = metrics(px);
    let acc = accent();
    let white = [1.0, 1.0, 1.0];
    let w = layout_w(slots, px);
    let mut c = Canvas::new(w as u32, h as u32);

    // The bar: near black, a little see-through, with a faint 1 px edge.
    let r = (6.0 * k).round();
    let rect = (0.0, 0.0, w, h);
    for y in 0..c.h {
        for x in 0..c.w {
            let d = round_dist(x as f32 + 0.5, y as f32 + 0.5, rect, r);
            let cover = (0.5 - d).clamp(0.0, 1.0);
            if cover <= 0.0 {
                continue;
            }
            let edge = (d + 1.5).clamp(0.0, 1.0);
            let fill = [0.040, 0.043, 0.058];
            let col = fill.map(|f| f + (0.30 - f) * edge * 0.55);
            let a = (0.86 + 0.1 * edge) * cover;
            c.px[(y * c.w + x) as usize] = [col[0] * a, col[1] * a, col[2] * a, a];
        }
    }

    // The badge: the player's picture, or "RI" in the accent colour on a
    // small tinted square with a thin accent edge.
    let b = (inset, inset, badge, badge);
    let br = (4.0 * k).round();
    if let Some(pic) = avatar() {
        c.picture(pic, b, br);
    } else {
        c.round_rect(b, br, acc, 0.42);
        let inner = (inset + 1.0, inset + 1.0, badge - 2.0, badge - 2.0);
        c.round_rect(inner, br - 1.0, [0.040, 0.043, 0.058], 0.92);
        c.round_rect(inner, br - 1.0, acc, 0.16);
        let badge_px = (badge * 0.62).round();
        let bt = "RI";
        let bw = text_width(bt, badge_px) + 0.6;
        let bx = inset + (badge - bw) / 2.0;
        let bbase = (inset + badge / 2.0 + badge_px * 0.727 / 2.0).round();
        // A soft glow, then the letters in bold.
        for (dx, dy) in [
            (-1.2, 0.0),
            (1.2, 0.0),
            (0.0, -1.2),
            (0.0, 1.2),
            (-0.9, -0.9),
            (0.9, -0.9),
            (-0.9, 0.9),
            (0.9, 0.9),
        ] {
            c.text(bt, bx + dx * k, bbase + dy * k, badge_px, acc, 0.2);
        }
        c.text_weight(bt, bx, bbase, badge_px, acc, 1.0, 0.6);
    }

    // The slots, with thin muted lines between them.
    let base = (h / 2.0 + px * 0.727 / 2.0).round();
    let mut x = inset + badge + gap;
    for (i, s) in slots.iter().enumerate() {
        if i > 0 {
            x += gap;
            let lh = (h * 0.46).round();
            c.rect(x, ((h - lh) / 2.0).round(), 1.0, lh, white, 0.16);
            x += 1.0 + gap;
        }
        let sw = slot_w(s, px);
        match s {
            Slot::Text(t, a) => c.text_weight(t, x, base, px, white, *a, 0.3),
            Slot::Number(n, unit, _) => {
                let uw = text_width(unit, px);
                let nx = x + sw - uw - tabular_w(n, px);
                c.tabular(n, nx, base, px, white, 1.0);
                c.text_weight(unit, x + sw - uw, base, px, white, 0.55, 0.3);
            }
            Slot::Fixed(t, _) => c.tabular(t, x, base, px, white, 1.0),
        }
        x += sw;
    }
    c.into_picture()
}

/// The local time as HH:MM:SS.
#[cfg(windows)]
fn local_hms() -> String {
    // The same declaration as the save backups' time stamp.
    #[repr(C)]
    #[derive(Default)]
    struct Tm {
        sec: i32,
        min: i32,
        hour: i32,
        mday: i32,
        mon: i32,
        year: i32,
        wday: i32,
        yday: i32,
        isdst: i32,
    }
    extern "C" {
        #[link_name = "_localtime64_s"]
        fn localtime_s(tm: *mut Tm, t: *const i64) -> i32;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let mut tm = Tm::default();
    // SAFETY: plain out-parameter.
    unsafe { localtime_s(&mut tm, &now) };
    format!("{:02}:{:02}:{:02}", tm.hour, tm.min, tm.sec)
}

/// The local time as HH:MM:SS.
#[cfg(unix)]
fn local_hms() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as libc::time_t)
        .unwrap_or(0);
    // SAFETY: plain out-parameter.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&now, &mut tm) };
    format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec)
}

#[cfg(not(any(windows, unix)))]
fn local_hms() -> String {
    String::new()
}

// ---- place and dragging ----

struct Place {
    loaded: bool,
    /// Top-left corner as fractions of the free space (0 = left/top edge,
    /// 1 = right/bottom edge); [None] = the default place.
    pos: Option<(f32, f32)>,
    /// Where it was last drawn, in viewport pixels, while shown.
    rect: Option<(f32, f32, f32, f32)>,
    view: (f32, f32),
    /// Where in the bar the mouse holds it, during a drag.
    grab: Option<(f32, f32)>,
}

static PLACE: Mutex<Place> = Mutex::new(Place {
    loaded: false,
    pos: None,
    rect: None,
    view: (0.0, 0.0),
    grab: None,
});

fn path() -> std::path::PathBuf {
    crate::paths::user_data_base_path().join(FILE)
}

fn load(p: &mut Place) {
    if p.loaded {
        return;
    }
    p.loaded = true;
    let text = std::fs::read_to_string(path()).unwrap_or_default();
    for line in text.lines() {
        if let Some(v) = line.trim().strip_prefix("watermark=") {
            let mut it = v.split(',').map(|s| s.trim().parse::<f32>());
            if let (Some(Ok(x)), Some(Ok(y))) = (it.next(), it.next()) {
                if x.is_finite() && y.is_finite() {
                    p.pos = Some((x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)));
                }
            }
        }
    }
}

fn save(p: &Place) {
    if let Some((x, y)) = p.pos {
        let _ = std::fs::write(path(), format!("watermark={x:.4},{y:.4}\n"));
    }
}

/// Where to draw a bar of this size (top-left, viewport pixels), kept fully
/// inside the view.
pub fn place(view: (f32, f32), (w, h): (u32, u32)) -> (f32, f32) {
    let mut p = PLACE.lock().unwrap();
    load(&mut p);
    let (w, h) = (w as f32, h as f32);
    let free = ((view.0 - w).max(0.0), (view.1 - h).max(0.0));
    let (x, y) = match p.pos {
        Some((fx, fy)) => (fx * free.0, fy * free.1),
        None => {
            let px = text_px(view.1);
            (
                view.0 - w - (px * DEFAULT_RIGHT).round(),
                (view.1 * DEFAULT_TOP).round(),
            )
        }
    };
    let (x, y) = (x.clamp(0.0, free.0).round(), y.clamp(0.0, free.1).round());
    p.rect = Some((x, y, w, h));
    p.view = view;
    (x, y)
}

/// The watermark is not shown.
pub fn hide() {
    PLACE.lock().unwrap().rect = None;
}

/// The left mouse button went down at (x, y), viewport pixels. Returns true
/// when it landed on the watermark: a drag starts and the game must not get
/// the touch.
pub fn press(x: f32, y: f32) -> bool {
    if super::level() != super::Detail::Watermark as u8 {
        return false;
    }
    let mut p = PLACE.lock().unwrap();
    let Some((rx, ry, rw, rh)) = p.rect else {
        return false;
    };
    if x < rx || y < ry || x >= rx + rw || y >= ry + rh {
        return false;
    }
    p.grab = Some((x - rx, y - ry));
    true
}

/// The mouse moved with the button held. Returns true during a drag.
pub fn drag(x: f32, y: f32) -> bool {
    let mut p = PLACE.lock().unwrap();
    let Some((gx, gy)) = p.grab else {
        return false;
    };
    let Some((_, _, w, h)) = p.rect else {
        return true;
    };
    let free = ((p.view.0 - w).max(0.0), (p.view.1 - h).max(0.0));
    let nx = (x - gx).clamp(0.0, free.0);
    let ny = (y - gy).clamp(0.0, free.1);
    let f = |v: f32, room: f32| if room > 0.0 { v / room } else { 0.0 };
    p.pos = Some((f(nx, free.0), f(ny, free.1)));
    p.rect = Some((nx, ny, w, h));
    true
}

/// The button came up. Returns true when it ends a drag (the place is saved).
pub fn release(x: f32, y: f32) -> bool {
    if !drag(x, y) {
        return false;
    }
    let mut p = PLACE.lock().unwrap();
    p.grab = None;
    save(&p);
    true
}
