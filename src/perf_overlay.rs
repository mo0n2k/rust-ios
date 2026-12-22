/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Real-time performance overlay: frame rate, frame times, where the time
//! goes (emulation, presenting, idle), host CPU and memory.
//!
//! It has detail levels ([Detail]); [cycle] (F1 by default) steps through
//! them during play. `--show-fps` sets its look. The launcher passes:
//! - `TOUCHHLE_PERF_LEVEL=0..4`: the level at start (without it, `--show-fps`
//!   alone starts at [Detail::Simple], the classic counter). 4 is
//!   [Detail::Watermark].
//! - `TOUCHHLE_PLAYER_NAME`: the name the watermark shows (else the game's
//!   saved screen name, else "Player").
//! - `TOUCHHLE_ACCENT=RRGGBB`: the launcher theme's accent colour.
//!
//! The picture is drawn on the CPU with the embedded Inter font and handed to
//! [crate::gles::present], which puts it on screen.

pub mod combat;
mod watermark;
pub mod waves;

// The ping and address sources are set by multiplayer once it is merged.
#[allow(unused_imports)]
pub use watermark::{set_address_source, set_ping_source};
pub use watermark::set_player_name;

/// Mouse button down/move/up at (x, y) in viewport pixels, for dragging the
/// watermark. Each returns true when the event belongs to the watermark, and
/// then the game must not get it as a touch.
pub fn watermark_press(x: f32, y: f32) -> bool {
    watermark::press(x, y)
}
pub fn watermark_drag(x: f32, y: f32) -> bool {
    watermark::drag(x, y)
}
pub fn watermark_release(x: f32, y: f32) -> bool {
    watermark::release(x, y)
}

use crate::gles::present::FpsOverlay;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How much an overlay shows. Shared with the connection stats panel.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Detail {
    Off = 0,
    /// The headline number only (FPS).
    Simple = 1,
    /// The main numbers (frame times, CPU, memory).
    Detailed = 2,
    /// Everything, with graphs.
    Full = 3,
    /// A slim one-line bar (badge, name, FPS, ping or "offline", clock) that
    /// can be dragged anywhere. Numbered 4 so saved levels keep their meaning;
    /// it sits between Simple and Detailed in [Detail::next].
    Watermark = 4,
}

impl Detail {
    pub fn from_u8(v: u8) -> Detail {
        match v {
            1 => Detail::Simple,
            2 => Detail::Detailed,
            3 => Detail::Full,
            4 => Detail::Watermark,
            _ => Detail::Off,
        }
    }

    /// The next level: Off, Simple, Watermark, Detailed, Full, then Off.
    pub fn next(self) -> Detail {
        match self {
            Detail::Off => Detail::Simple,
            Detail::Simple => Detail::Watermark,
            Detail::Watermark => Detail::Detailed,
            Detail::Detailed => Detail::Full,
            Detail::Full => Detail::Off,
        }
    }

    pub fn name(self) -> &'static str {
        ["off", "simple", "detailed", "full", "watermark"][self as usize]
    }
}

/// The current [Detail] as u8, or [UNSET] before the start level is read.
static LEVEL: AtomicU8 = AtomicU8::new(UNSET);
const UNSET: u8 = 255;
/// Time the emulator thread slept with nothing to run, and time spent
/// presenting frames (copy to the window, overlay, swap), in nanoseconds.
static IDLE_NS: AtomicU64 = AtomicU64::new(0);
static PRESENT_NS: AtomicU64 = AtomicU64::new(0);
/// Bytes the app has allocated on its heap (malloc and friends).
pub static GUEST_HEAP: AtomicU64 = AtomicU64::new(0);
/// Render scale and frame rate cap (0 = none), for the info row.
static RENDER_SCALE: AtomicU32 = AtomicU32::new(1);
static FPS_CAP: AtomicU32 = AtomicU32::new(60);

/// The current level as a [Detail] number (0 off to 3 full).
pub fn level() -> u8 {
    match LEVEL.load(Ordering::Relaxed) {
        UNSET => {
            let start = match std::env::var("TOUCHHLE_PERF_LEVEL") {
                Ok(v) => Detail::from_u8(v.trim().parse().unwrap_or(0)),
                // --show-fps on its own: the classic counter.
                Err(_) if crate::gles::present::FPS_OVERLAY.lock().unwrap().is_some() => {
                    Detail::Simple
                }
                Err(_) => Detail::Off,
            };
            LEVEL.store(start as u8, Ordering::Relaxed);
            start as u8
        }
        v => v,
    }
}

/// Step to the next level: Off, Simple, Watermark, Detailed, Full, then Off.
pub fn cycle() {
    let next = Detail::from_u8(level()).next();
    LEVEL.store(next as u8, Ordering::Relaxed);
    echo!("Performance overlay: {}.", next.name());
}

/// Alias of [cycle], for callers that think of it as show/hide.
pub fn toggle() {
    cycle();
}

/// Whether the overlay is on screen.
pub fn visible() -> bool {
    level() != Detail::Off as u8
}

/// Render scale and frame rate cap, shown on the info row.
pub fn set_info(render_scale: u32, fps_cap: Option<f64>) {
    RENDER_SCALE.store(render_scale, Ordering::Relaxed);
    FPS_CAP.store(fps_cap.map_or(0, |f| f.round() as u32), Ordering::Relaxed);
}

pub fn add_idle(d: Duration) {
    IDLE_NS.fetch_add(d.as_nanos() as u64, Ordering::Relaxed);
}

pub fn add_present(d: Duration) {
    PRESENT_NS.fetch_add(d.as_nanos() as u64, Ordering::Relaxed);
}

/// Numbers for the last half second.
#[derive(Default, Clone)]
struct Snapshot {
    fps: f32,
    avg_ms: f32,
    worst_ms: f32,
    emu: f32,
    present: f32,
    idle: f32,
    /// Host CPU use of the whole process, in percent of one core.
    cpu: Option<f32>,
    /// Working set, bytes.
    memory: Option<u64>,
    guest_heap: u64,
}

struct State {
    last_frame: Option<Instant>,
    /// Recent frame times, newest last, for the graph and the worst time.
    frames: VecDeque<(Instant, f32)>,
    window_start: Instant,
    window_frames: u32,
    idle0: u64,
    present0: u64,
    cpu0: Option<Duration>,
    snap: Snapshot,
    picture: Option<(Instant, Detail, Picture)>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

const GRAPH_FRAMES: usize = 90;

/// A premultiplied RGBA picture.
pub struct Picture {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

/// Count a presented frame and return the overlay picture, or [None] when
/// hidden. The callback gets the picture while it is locked, and its top-left
/// corner in viewport pixels when it has a place of its own (the watermark);
/// otherwise it goes in the [FpsOverlay] corner. `view` is the viewport size.
pub fn frame<R>(
    o: &FpsOverlay,
    view: (f32, f32),
    draw: impl FnOnce(&Picture, Option<(f32, f32)>) -> R,
) -> Option<R> {
    let shown = visible();
    let now = Instant::now();
    let mut guard = STATE.lock().unwrap();
    let st = guard.get_or_insert_with(|| State {
        last_frame: None,
        frames: VecDeque::new(),
        window_start: now,
        window_frames: 0,
        idle0: IDLE_NS.load(Ordering::Relaxed),
        present0: PRESENT_NS.load(Ordering::Relaxed),
        cpu0: process_cpu_time(),
        snap: Snapshot::default(),
        picture: None,
    });
    if let Some(last) = st.last_frame {
        st.frames
            .push_back((now, (now - last).as_secs_f32() * 1000.0));
        while st.frames.len() > GRAPH_FRAMES {
            st.frames.pop_front();
        }
    }
    st.last_frame = Some(now);
    st.window_frames += 1;
    let el = now - st.window_start;
    let mut fresh = false;
    if el >= Duration::from_millis(500) {
        let secs = el.as_secs_f32();
        let idle = IDLE_NS.load(Ordering::Relaxed);
        let present = PRESENT_NS.load(Ordering::Relaxed);
        let share = |a: u64, b: u64| ((a - b) as f32 / 1e9 / secs * 100.0).clamp(0.0, 100.0);
        let idle_pc = share(idle, st.idle0);
        let present_pc = share(present, st.present0);
        let cpu = process_cpu_time();
        let second_ago = now - Duration::from_secs(1);
        let recent: Vec<f32> = st
            .frames
            .iter()
            .filter(|f| f.0 >= second_ago)
            .map(|f| f.1)
            .collect();
        st.snap = Snapshot {
            fps: st.window_frames as f32 / secs,
            avg_ms: if recent.is_empty() {
                0.0
            } else {
                recent.iter().sum::<f32>() / recent.len() as f32
            },
            worst_ms: recent.iter().copied().fold(0.0, f32::max),
            emu: (100.0 - idle_pc - present_pc).max(0.0),
            present: present_pc,
            idle: idle_pc,
            cpu: match (cpu, st.cpu0) {
                (Some(c), Some(c0)) => Some((c - c0).as_secs_f32() / secs * 100.0),
                _ => None,
            },
            memory: process_memory(),
            guest_heap: GUEST_HEAP.load(Ordering::Relaxed),
        };
        st.window_start = now;
        st.window_frames = 0;
        st.idle0 = idle;
        st.present0 = present;
        st.cpu0 = cpu;
        fresh = true;
    }
    let detail = Detail::from_u8(level());
    if detail != Detail::Watermark {
        watermark::hide();
    }
    if !shown {
        return None;
    }
    // The graph moves every frame; redraw it ten times a second. The
    // watermark's clock ticks, so it is redrawn four times a second, and at
    // once when the view (which sets its size) is resized.
    let stale = st.picture.as_ref().is_none_or(|(t, d, _)| {
        fresh
            || *d != detail
            || (detail == Detail::Full && now - *t >= Duration::from_millis(100))
            || (detail == Detail::Watermark
                && (now - *t >= Duration::from_millis(250) || watermark::resized(view)))
    });
    if stale {
        let pic = match detail {
            Detail::Full => render_detail(o, &st.snap, &st.frames, true),
            Detail::Detailed => render_detail(o, &st.snap, &st.frames, false),
            Detail::Watermark => watermark::render(&st.snap, view),
            _ => render_compact(o, &st.snap),
        };
        st.picture = Some((now, detail, pic));
    }
    let pic = &st.picture.as_ref().unwrap().2;
    let at = (detail == Detail::Watermark).then(|| watermark::place(view, (pic.w, pic.h)));
    Some(draw(pic, at))
}

// ---- host measurements ----

#[cfg(windows)]
fn process_cpu_time() -> Option<Duration> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let z = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut a, mut b, mut k, mut u) = (z, z, z, z);
    // SAFETY: plain out-parameters.
    let ok = unsafe { GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u) };
    if ok == 0 {
        return None;
    }
    let t = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
    Some(Duration::from_nanos((t(k) + t(u)) * 100))
}

#[cfg(unix)]
fn process_cpu_time() -> Option<Duration> {
    // SAFETY: plain out-parameter.
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) } != 0 {
        return None;
    }
    let tv = |t: libc::timeval| Duration::new(t.tv_sec as u64, t.tv_usec as u32 * 1000);
    Some(tv(ru.ru_utime) + tv(ru.ru_stime))
}

#[cfg(not(any(windows, unix)))]
fn process_cpu_time() -> Option<Duration> {
    None
}

#[cfg(windows)]
fn process_memory() -> Option<u64> {
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c = PROCESS_MEMORY_COUNTERS {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    // SAFETY: plain out-parameter of the given size.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    (ok != 0).then_some(c.WorkingSetSize as u64)
}

#[cfg(target_os = "linux")]
fn process_memory() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = s.split_whitespace().nth(1)?.parse().ok()?;
    Some(pages * 4096)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn process_memory() -> Option<u64> {
    None
}

// ---- drawing ----

fn font() -> &'static rusttype::Font<'static> {
    static FONT: std::sync::OnceLock<rusttype::Font<'static>> = std::sync::OnceLock::new();
    FONT.get_or_init(|| {
        rusttype::Font::try_from_bytes(include_bytes!("../touchHLE_fonts/Inter.ttf")).unwrap()
    })
}

fn accent() -> [f32; 3] {
    static ACCENT: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    rgb(*ACCENT.get_or_init(|| {
        std::env::var("TOUCHHLE_ACCENT")
            .ok()
            .and_then(|v| u32::from_str_radix(v.trim().trim_start_matches('#'), 16).ok())
            .unwrap_or(0x4f7dff)
    }))
}

fn rgb(c: u32) -> [f32; 3] {
    [
        ((c >> 16) & 255) as f32 / 255.0,
        ((c >> 8) & 255) as f32 / 255.0,
        (c & 255) as f32 / 255.0,
    ]
}

const WARN: [f32; 3] = [1.0, 0.71, 0.28];

/// A premultiplied float canvas.
struct Canvas {
    w: u32,
    h: u32,
    px: Vec<[f32; 4]>,
}

impl Canvas {
    fn new(w: u32, h: u32) -> Self {
        Canvas {
            w,
            h,
            px: vec![[0.0; 4]; (w * h) as usize],
        }
    }

    /// Blend `c` at coverage `a` over pixel (x, y).
    fn blend(&mut self, x: i32, y: i32, c: [f32; 3], a: f32) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 || a <= 0.0 {
            return;
        }
        let p = &mut self.px[(y as u32 * self.w + x as u32) as usize];
        let a = a.min(1.0);
        *p = [
            c[0] * a + p[0] * (1.0 - a),
            c[1] * a + p[1] * (1.0 - a),
            c[2] * a + p[2] * (1.0 - a),
            a + p[3] * (1.0 - a),
        ];
    }

    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: [f32; 3], a: f32) {
        for py in y.floor() as i32..(y + h).ceil() as i32 {
            let cy = ((py as f32 + 1.0).min(y + h) - (py as f32).max(y)).clamp(0.0, 1.0);
            for px in x.floor() as i32..(x + w).ceil() as i32 {
                let cx = ((px as f32 + 1.0).min(x + w) - (px as f32).max(x)).clamp(0.0, 1.0);
                self.blend(px, py, c, a * cx * cy);
            }
        }
    }

    /// The panel: dark, translucent, rounded, with a faint light edge.
    fn panel(&mut self, alpha: f32, r: f32) {
        let (fw, fh) = (self.w as f32, self.h as f32);
        for y in 0..self.h {
            for x in 0..self.w {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let cx = px.clamp(r, fw - r);
                let cy = py.clamp(r, fh - r);
                let d = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
                // Distance inside the rounded edge.
                let inside = (r - d).min(if d == 0.0 {
                    px.min(py).min(fw - px).min(fh - py)
                } else {
                    f32::MAX
                });
                let cover = (inside + 0.5).clamp(0.0, 1.0);
                if cover <= 0.0 {
                    continue;
                }
                let edge = (1.5 - inside).clamp(0.0, 1.0);
                let base = [
                    0.047 + 0.19 * edge,
                    0.055 + 0.19 * edge,
                    0.078 + 0.19 * edge,
                ];
                let a = alpha * cover;
                self.px[(y * self.w + x) as usize] = [base[0] * a, base[1] * a, base[2] * a, a];
            }
        }
    }

    fn text(&mut self, text: &str, x: f32, baseline: f32, px: f32, c: [f32; 3], a: f32) {
        let scale = rusttype::Scale::uniform(px);
        for g in font().layout(text, scale, rusttype::point(x, baseline)) {
            let Some(bb) = g.pixel_bounding_box() else {
                continue;
            };
            let mut hits = Vec::new();
            g.draw(|gx, gy, v| hits.push((bb.min.x + gx as i32, bb.min.y + gy as i32, v)));
            for (hx, hy, v) in hits {
                self.blend(hx, hy, c, v * a);
            }
        }
    }

    fn into_picture(self) -> Picture {
        Picture {
            w: self.w,
            h: self.h,
            rgba: self
                .px
                .iter()
                .flat_map(|p| p.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8))
                .collect(),
        }
    }
}

fn text_width(text: &str, px: f32) -> f32 {
    let scale = rusttype::Scale::uniform(px);
    font()
        .layout(text, scale, rusttype::point(0.0, 0.0))
        .last()
        .map(|g| g.position().x + g.unpositioned().h_metrics().advance_width)
        .unwrap_or(0.0)
}

/// The rate alone, in a small rounded box (the classic counter).
fn render_compact(o: &FpsOverlay, s: &Snapshot) -> Picture {
    let px = (o.scale.max(1.0) * 6.0).round();
    let text = format!("{} FPS", s.fps.round() as u32);
    let vm = font().v_metrics(rusttype::Scale::uniform(px));
    let (pad_x, pad_y) = ((px * 0.6).round(), (px * 0.3).round());
    let w = (text_width(&text, px) + pad_x * 2.0).ceil() as u32;
    let h = (vm.ascent - vm.descent + pad_y * 2.0).ceil() as u32;
    let mut c = Canvas::new(w, h);
    if o.background > 0.0 {
        c.panel(o.background.min(1.0), (h as f32 * 0.32).min(10.0));
    }
    c.text(&text, pad_x, pad_y + vm.ascent, px, rgb(o.color), 1.0);
    c.into_picture()
}

/// The "Saved" note (see [crate::save_status]), or [None] when there is
/// nothing to say.
pub fn save_note(o: &FpsOverlay) -> Option<Picture> {
    let (text, warning, opacity) = crate::save_status::note()?;
    let px = (o.scale.max(1.0) * 5.0).round();
    let vm = font().v_metrics(rusttype::Scale::uniform(px));
    let (pad_x, pad_y, dot) = ((px * 0.7).round(), (px * 0.4).round(), px * 0.42);
    let text_x = pad_x + dot + px * 0.45;
    let w = (text_x + text_width(text, px) + pad_x).ceil() as u32;
    let h = (vm.ascent - vm.descent + pad_y * 2.0).ceil() as u32;
    let mut c = Canvas::new(w, h);
    c.panel(0.8, (h as f32 * 0.32).min(10.0));
    let mark = if warning { WARN } else { accent() };
    c.rect(pad_x, (h as f32 - dot) / 2.0, dot, dot, mark, 1.0);
    let ink = if warning { WARN } else { [1.0; 3] };
    c.text(text, text_x, pad_y + vm.ascent, px, ink, 1.0);
    // Premultiplied, so fading scales all four channels.
    c.px.iter_mut().flatten().for_each(|v| *v *= opacity);
    Some(c.into_picture())
}

fn mb(bytes: u64) -> String {
    let m = bytes as f64 / (1024.0 * 1024.0);
    if m >= 1024.0 {
        format!("{:.2} GB", m / 1024.0)
    } else {
        format!("{:.0} MB", m)
    }
}

/// The panel. Detailed: rate, frame times, CPU and memory. Full adds the
/// frame-time graph, where the time goes, and the render settings.
fn render_detail(
    o: &FpsOverlay,
    s: &Snapshot,
    frames: &VecDeque<(Instant, f32)>,
    full: bool,
) -> Picture {
    let big = (o.scale.max(1.0) * 7.0).round();
    let small = (o.scale.max(1.0) * 4.2).round().max(12.0);
    let fg = rgb(o.color);
    let acc = accent();
    let pad = (small * 1.1).round();
    let w = (small * 19.0).round().max(big * 6.0);
    let row = (small * 1.55).round();
    let graph_h = (small * 3.0).round();

    let mut rows: Vec<(&str, String, Option<[f32; 3]>)> = vec![(
        "Frame time",
        format!("{:.1} avg · {:.1} worst ms", s.avg_ms, s.worst_ms),
        None,
    )];
    if full {
        rows.push(("Emulation", format!("{:.0}%", s.emu), Some(acc)));
        rows.push(("Present + vsync", format!("{:.0}%", s.present), Some(fg)));
        rows.push(("Idle", format!("{:.0}%", s.idle), Some([0.45, 0.48, 0.55])));
    }
    if let Some(cpu) = s.cpu {
        rows.push(("Host CPU", format!("{:.0}% of a core", cpu), None));
    }
    if let Some(m) = s.memory {
        rows.push(("Memory", mb(m), None));
    }
    rows.push(("Game heap", mb(s.guest_heap), None));
    let cap = FPS_CAP.load(Ordering::Relaxed);
    if full {
        rows.push((
            "Render",
            format!(
                "{}x · {}",
                RENDER_SCALE.load(Ordering::Relaxed),
                if cap == 0 {
                    "no fps cap".to_string()
                } else {
                    format!("{cap} fps cap")
                }
            ),
            None,
        ));
    }

    let bvm = font().v_metrics(rusttype::Scale::uniform(big));
    let svm = font().v_metrics(rusttype::Scale::uniform(small));
    let header_h = (bvm.ascent - bvm.descent).ceil();
    let split_h = (small * 0.4).round().max(4.0);
    let charts = if full {
        graph_h + pad * 0.7 + split_h + pad * 0.4
    } else {
        0.0
    };
    let h = pad + header_h + pad * 0.6 + charts + rows.len() as f32 * row + pad * 0.6;
    let mut c = Canvas::new(w as u32, h.ceil() as u32);
    c.panel(o.background.max(0.6).min(0.92), (small * 0.9).min(14.0));

    // Header: the rate, big, then the frame time on the right.
    let mut y = pad;
    let fps_text = format!("{}", s.fps.round() as u32);
    c.text(&fps_text, pad, y + bvm.ascent, big, fg, 1.0);
    let fw = text_width(&fps_text, big);
    c.text(
        "FPS",
        pad + fw + small * 0.4,
        y + bvm.ascent,
        small,
        fg,
        0.6,
    );
    let ms = format!("{:.1} ms", s.avg_ms);
    let mw = text_width(&ms, small);
    c.text(&ms, w - pad - mw, y + bvm.ascent, small, fg, 0.6);
    // A dot in the accent colour marks it live.
    let dot = small * 0.45;
    c.rect(
        w - pad - mw - dot - small * 0.5,
        y + bvm.ascent - small * 0.55,
        dot,
        dot,
        acc,
        0.9,
    );
    y += header_h + pad * 0.6;
    let gw = w - pad * 2.0;
    if full {
        // Frame-time graph: one bar per frame, newest on the right. The faint line
        // is the frame budget; slow frames turn amber.
        c.rect(pad, y, gw, graph_h, [1.0, 1.0, 1.0], 0.05);
        let budget = if cap == 0 {
            1000.0 / 60.0
        } else {
            1000.0 / cap as f32
        };
        let top = frames
            .iter()
            .map(|f| f.1)
            .fold(budget * 2.0, f32::max)
            .min(budget * 6.0);
        let bw = gw / GRAPH_FRAMES as f32;
        let start = GRAPH_FRAMES - frames.len().min(GRAPH_FRAMES);
        for (i, &(_, ms)) in frames.iter().enumerate() {
            let bh = (ms / top).min(1.0) * graph_h;
            let x = pad + (start + i) as f32 * bw;
            let col = if ms > budget * 1.5 { WARN } else { acc };
            c.rect(x, y + graph_h - bh, (bw - 0.6).max(0.6), bh, col, 0.85);
        }
        let by = y + graph_h - budget / top * graph_h;
        c.rect(pad, by, gw, 1.0, [1.0, 1.0, 1.0], 0.28);
        y += graph_h + pad * 0.7;

        // Where the time goes, as one split bar.
        let mut x = pad;
        for (share, col, a) in [
            (s.emu, acc, 0.95),
            (s.present, fg, 0.7),
            (s.idle, [0.45, 0.48, 0.55], 0.5),
        ] {
            let sw = gw * share / 100.0;
            c.rect(x, y, sw, split_h, col, a);
            x += sw;
        }
        y += split_h + pad * 0.4;
    }

    for (label, value, swatch) in &rows {
        let base = y + (row + svm.ascent + svm.descent) / 2.0;
        let mut lx = pad;
        if let Some(col) = swatch {
            let d = small * 0.5;
            c.rect(lx, base - svm.ascent * 0.5 - d / 2.0 + 1.0, d, d, *col, 0.9);
            lx += d + small * 0.5;
        }
        c.text(label, lx, base, small, fg, 0.62);
        let vw = text_width(value, small);
        c.text(value, w - pad - vw, base, small, fg, 1.0);
        y += row;
    }
    c.into_picture()
}
