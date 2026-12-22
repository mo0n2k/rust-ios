/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Playing Spice Bandits with a controller: an on-screen cursor, and buttons
//! for the keyboard shortcuts.
//!
//! This file turns sticks and buttons into [Out]s and knows nothing of the
//! game or the window. `window/pad.rs` feeds it and turns the [Out]s into
//! touches and shortcuts; `hotkeys/pad.rs` does what needs the game's memory.
//! The launcher uses [Cursor], [Pads] and the helpers at the end too.
//!
//! - `TOUCHHLE_CONTROLLER=0` turns it off. Then, in every other app, and when
//!   a `--button-to-touch=` style option is used, touchHLE's own controller
//!   support works as before (see [active]).
//! - `TOUCHHLE_CONTROLLER_SPEED=0..3`: slow, normal, fast, very fast.
//! - `TOUCHHLE_CONTROLLER_RUMBLE=0`: no vibration when the base is hit.

use crate::options::Options;
use sdl2::controller::{Axis, Button, GameController};
use sdl2::GameControllerSubsystem;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// Stick travel that counts as centred. Worn sticks rest this far out.
const DEADZONE: f32 = 0.16;
const TRIGGER_DEADZONE: f32 = 0.12;
/// Heights of the picture the cursor crosses in a second, at normal speed.
const SPEED: f32 = 0.75;
/// How long Back is held for the next wave, in seconds.
const HOLD: f32 = 0.5;
/// Mouse wheel notches a second for a fully pulled trigger.
const ZOOM: f32 = 6.0;
/// Points a second (the game's screen is 1024 wide) for the right stick.
const SCROLL: f32 = 800.0;

fn setting(name: &str, default: u8) -> u8 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(default)
}

/// Whether controllers work the way described above, rather than in
/// touchHLE's general way. Only ever one of the two.
pub(crate) fn active(options: &Options) -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    crate::hotkeys::enabled()
        && *ON.get_or_init(|| setting("TOUCHHLE_CONTROLLER", 1) != 0)
        && options.button_to_touch.is_empty()
        && options.dpad_to_touch.is_none()
        && options.stick_to_touch.is_none()
}

/// The cursor speed for the game.
pub fn speed() -> f32 {
    static S: OnceLock<f32> = OnceLock::new();
    *S.get_or_init(|| speed_of(setting("TOUCHHLE_CONTROLLER_SPEED", 1)))
}

/// The speed for a choice in the launcher.
pub fn speed_of(choice: u8) -> f32 {
    [0.6, 1.0, 1.5, 2.2][choice.min(3) as usize]
}

pub fn rumble_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| setting("TOUCHHLE_CONTROLLER_RUMBLE", 1) != 0)
}

/// A stick's push, -1 to 1 each way: nothing near the middle, then gently
/// rising, so small moves are precise. The middle is round, not a cross.
pub fn stick(x: i16, y: i16) -> (f32, f32) {
    let (x, y) = (f32::from(x) / 32767.0, f32::from(y) / 32767.0);
    let far = x.hypot(y);
    if far <= DEADZONE {
        return (0.0, 0.0);
    }
    let push = ((far.min(1.0) - DEADZONE) / (1.0 - DEADZONE)).powf(1.8);
    (x / far * push, y / far * push)
}

fn trigger(v: i16) -> f32 {
    let v = f32::from(v) / 32767.0;
    ((v - TRIGGER_DEADZONE) / (1.0 - TRIGGER_DEADZONE)).clamp(0.0, 1.0)
}

/// Where the sticks and triggers are.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Axes {
    pub left: (f32, f32),
    pub right: (f32, f32),
    /// Right trigger minus left trigger.
    pub zoom: f32,
}

/// The connected controllers. They all control the same player.
#[derive(Default)]
pub struct Pads(pub Vec<GameController>);

impl Pads {
    pub fn add(&mut self, sub: &GameControllerSubsystem, index: u32) {
        if let Ok(pad) = sub.open(index) {
            if !self.0.iter().any(|p| p.instance_id() == pad.instance_id()) {
                self.0.push(pad);
            }
        }
    }

    pub fn remove(&mut self, id: u32) {
        self.0.retain(|p| p.instance_id() != id);
    }

    pub fn axes(&self) -> Axes {
        axes(&self.0)
    }
}

/// The sticks of all controllers as one: the furthest push wins.
pub fn axes(pads: &[GameController]) -> Axes {
    let furthest = |x: Axis, y: Axis| {
        pads.iter()
            .map(|p| stick(p.axis(x), p.axis(y)))
            .max_by(|a, b| a.0.hypot(a.1).total_cmp(&b.0.hypot(b.1)))
            .unwrap_or_default()
    };
    let pull = |t: Axis| pads.iter().map(|p| trigger(p.axis(t))).fold(0.0, f32::max);
    Axes {
        left: furthest(Axis::LeftX, Axis::LeftY),
        right: furthest(Axis::RightX, Axis::RightY),
        zoom: pull(Axis::TriggerRight) - pull(Axis::TriggerLeft),
    }
}

/// The on-screen cursor, in fractions of the picture.
#[derive(Clone, Copy, Debug)]
pub struct Cursor {
    pub x: f32,
    pub y: f32,
    pub shown: bool,
    /// Seconds the stick has been fully pushed.
    full: f32,
}

impl Default for Cursor {
    fn default() -> Self {
        Cursor {
            x: 0.5,
            y: 0.5,
            shown: false,
            full: 0.0,
        }
    }
}

impl Cursor {
    pub fn put(&mut self, x: f32, y: f32) {
        // The very edge is already outside the game's views.
        self.x = x.clamp(0.002, 0.998);
        self.y = y.clamp(0.002, 0.998);
    }

    /// Moves by the stick for `dt` seconds. A full push speeds up after a
    /// moment, to cross the screen. `aspect` is the picture's width / height.
    /// Returns whether it moved.
    pub fn step(&mut self, (sx, sy): (f32, f32), dt: f32, aspect: f32, speed: f32) -> bool {
        if sx == 0.0 && sy == 0.0 {
            self.full = 0.0;
            return false;
        }
        self.full = if sx.hypot(sy) > 0.9 {
            self.full + dt
        } else {
            0.0
        };
        let boost = 1.0 + 0.8 * ((self.full - 0.15) / 0.5).clamp(0.0, 1.0);
        let d = SPEED * speed * boost * dt;
        self.shown = true;
        self.put(self.x + sx * d / aspect, self.y + sy * d);
        true
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

impl Dir {
    pub fn vector(self) -> (f32, f32) {
        match self {
            Dir::Left => (-1.0, 0.0),
            Dir::Right => (1.0, 0.0),
            Dir::Up => (0.0, -1.0),
            Dir::Down => (0.0, 1.0),
        }
    }

    fn of(button: Button) -> Option<Dir> {
        match button {
            Button::DPadLeft => Some(Dir::Left),
            Button::DPadRight => Some(Dir::Right),
            Button::DPadUp => Some(Dir::Up),
            Button::DPadDown => Some(Dir::Down),
            _ => None,
        }
    }
}

/// What the controller asks for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Out {
    /// A finger at the cursor.
    Down(f32, f32),
    Move(f32, f32),
    Up(f32, f32),
    /// The finger lifts, and what it was dragging is put back.
    Drop(f32, f32),
    /// A shortcut (its id in `hotkey_actions.rs`).
    Action(&'static str),
    /// Pick a tower to build this many places further along the bar.
    Cycle(i32),
    /// Select the next built tower that way.
    Select(Dir),
    /// Mouse wheel notches at the cursor.
    Zoom(f32),
    /// Move the map or list by this many points; (0, 0) when the stick is let
    /// go.
    Scroll(f32, f32),
}

/// The controller's state in the game.
#[derive(Default)]
pub struct Control {
    pub cursor: Cursor,
    /// The controller holding the finger down.
    finger: Option<u32>,
    /// D-pad directions held outside a level.
    nudge: Vec<(u32, Dir)>,
    /// The controller holding Back, and for how long. None once it has done
    /// what it does.
    back: Option<(u32, f32)>,
    zoom: f32,
    zoom_wait: f32,
    scrolling: bool,
}

impl Control {
    pub fn pressed(&self) -> bool {
        self.finger.is_some()
    }

    /// A button went down on controller `pad`. `level`: a level is being
    /// played and not paused.
    pub fn down(&mut self, pad: u32, button: Button, level: bool) -> Option<Out> {
        let (x, y) = (self.cursor.x, self.cursor.y);
        Some(match button {
            Button::A if !self.cursor.shown => {
                // Show where it would tap first.
                self.cursor.shown = true;
                return None;
            }
            Button::A if self.finger.is_none() => {
                self.finger = Some(pad);
                Out::Down(x, y)
            }
            Button::A => return None,
            Button::B if self.finger.take().is_some() => Out::Drop(x, y),
            Button::B => Out::Action("cancel"),
            // The rest would fight with the finger.
            _ if self.finger.is_some() => return None,
            Button::X => Out::Action("upgrade"),
            Button::Y => Out::Action("sell"),
            Button::LeftStick => Out::Action("upgrade_2"),
            Button::RightStick => Out::Action("target"),
            Button::Start => Out::Action("pause"),
            Button::LeftShoulder => Out::Cycle(-1),
            Button::RightShoulder => Out::Cycle(1),
            Button::Back => {
                self.back = Some((pad, 0.0));
                return None;
            }
            _ => {
                let dir = Dir::of(button)?;
                if !level {
                    self.nudge.push((pad, dir));
                    return None;
                }
                Out::Select(dir)
            }
        })
    }

    pub fn up(&mut self, pad: u32, button: Button) -> Option<Out> {
        match button {
            Button::A if self.finger == Some(pad) => {
                self.finger = None;
                Some(Out::Up(self.cursor.x, self.cursor.y))
            }
            // Let go before it counted as held.
            Button::Back if self.back.is_some_and(|b| b.0 == pad) => {
                self.back = None;
                Some(Out::Action("speed"))
            }
            _ => {
                let dir = Dir::of(button);
                self.nudge.retain(|&(p, d)| p != pad || Some(d) != dir);
                None
            }
        }
    }

    /// A controller was unplugged, or all of them (None) stopped counting
    /// because the window lost the focus.
    pub fn gone(&mut self, pad: Option<u32>) -> Option<Out> {
        let mine = |p: u32| pad.is_none_or(|pad| pad == p);
        self.nudge.retain(|n| !mine(n.0));
        self.back = self.back.filter(|b| !mine(b.0));
        self.finger.filter(|&f| mine(f)).map(|_| {
            self.finger = None;
            Out::Drop(self.cursor.x, self.cursor.y)
        })
    }

    /// `dt` seconds went by with the sticks at `axes`.
    pub fn tick(&mut self, axes: Axes, dt: f32, aspect: f32, speed: f32) -> Vec<Out> {
        let mut out = Vec::new();
        let mut push = axes.left;
        for (_, dir) in &self.nudge {
            let (x, y) = dir.vector();
            push = (push.0 + x * 0.35, push.1 + y * 0.35);
        }
        if self.cursor.step(push, dt, aspect, speed) && self.finger.is_some() {
            out.push(Out::Move(self.cursor.x, self.cursor.y));
        }
        if let Some((_, held)) = &mut self.back {
            *held += dt;
            if *held >= HOLD {
                self.back = None;
                out.push(Out::Action("next_wave"));
            }
        }
        let free = self.finger.is_none();
        // About 30 steps a second are smooth enough for a pinch.
        self.zoom_wait += dt;
        if axes.zoom == 0.0 || !free {
            self.zoom = 0.0;
        } else {
            self.zoom += axes.zoom * ZOOM * dt;
            if self.zoom_wait > 0.03 {
                self.zoom_wait = 0.0;
                out.push(Out::Zoom(std::mem::take(&mut self.zoom)));
            }
        }
        if free && axes.right != (0.0, 0.0) {
            // Pushing right looks right: what is on screen moves left.
            let d = -SCROLL * dt;
            out.push(Out::Scroll(axes.right.0 * d, axes.right.1 * d));
            self.scrolling = true;
        } else if std::mem::take(&mut self.scrolling) {
            out.push(Out::Scroll(0.0, 0.0));
        }
        out
    }
}

/// What passes between the window, which reads the controllers, and the
/// game's side in `hotkeys/pad.rs`.
#[derive(Default)]
pub struct Link {
    /// A controller has been used, so the game's side has work to do.
    pub used: bool,
    // To the game.
    pub cycle: i32,
    pub select: Option<Dir>,
    /// When the last of the two above was asked for.
    pub asked: Option<Instant>,
    pub scroll: (f32, f32),
    pub scrolling: bool,
    /// Put back what is being dragged before the finger lifts.
    pub drop: bool,
    /// Where the cursor is.
    pub at: (f32, f32),
    // From the game.
    pub level: bool,
    pub move_to: Option<(f32, f32)>,
    pub rumble: bool,
}

pub static LINK: Mutex<Link> = Mutex::new(Link {
    used: false,
    cycle: 0,
    select: None,
    asked: None,
    scroll: (0.0, 0.0),
    scrolling: false,
    drop: false,
    at: (0.5, 0.5),
    level: false,
    move_to: None,
    rumble: false,
});

/// The cursor to draw over the game: where, and whether it is pressed.
pub static SHOWN: Mutex<Option<(f32, f32, bool)>> = Mutex::new(None);

/// Hands over the cursor's picture for a view of this size, if it shows, with
/// its top left corner.
pub(crate) fn picture(
    view: (f32, f32),
    draw: impl FnOnce(&crate::perf_overlay::Picture, (f32, f32)),
) {
    static MADE: Mutex<Option<(u32, bool, crate::perf_overlay::Picture)>> = Mutex::new(None);
    let Some((x, y, pressed)) = *SHOWN.lock().unwrap() else {
        return;
    };
    let size = ((view.1 * 0.046) as u32).clamp(24, 160);
    let mut made = MADE.lock().unwrap();
    if made.as_ref().is_none_or(|m| (m.0, m.1) != (size, pressed)) {
        let rgba = art(size, pressed, crate::quit_prompt::accent());
        let pic = crate::perf_overlay::Picture {
            w: size,
            h: size,
            rgba,
        };
        *made = Some((size, pressed, pic));
    }
    let half = size as f32 / 2.0;
    draw(
        &made.as_ref().unwrap().2,
        ((x * view.0 - half).round(), (y * view.1 - half).round()),
    );
}

/// The cursor: a ring with a dot at the exact spot, which tightens while
/// pressed. Premultiplied RGBA, `size` pixels square.
fn art(size: u32, pressed: bool, accent: [f32; 3]) -> Vec<u8> {
    let half = size as f32 / 2.0;
    let ring = half * if pressed { 0.52 } else { 0.72 };
    let thick = half * 0.13;
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for i in 0..size * size {
        let (x, y) = (
            (i % size) as f32 + 0.5 - half,
            (i / size) as f32 + 0.5 - half,
        );
        let far = x.hypot(y);
        let band = |r: f32, t: f32| (t - (far - r).abs() + 0.5).clamp(0.0, 1.0);
        let disc = |r: f32| (r - far + 0.5).clamp(0.0, 1.0);
        let mut px = [0.0f32; 4];
        let mut over = |c: [f32; 3], a: f32| {
            for k in 0..3 {
                px[k] = c[k] * a + px[k] * (1.0 - a);
            }
            px[3] = a + px[3] * (1.0 - a);
        };
        // A dark edge, so it shows on any map.
        over([0.0; 3], band(ring, thick * 2.0) * 0.45);
        over([0.0; 3], disc(half * 0.2) * 0.45);
        if pressed {
            over(accent, disc(ring) * 0.35);
        }
        over(accent, band(ring, thick));
        over([1.0; 3], disc(half * 0.12));
        rgba.extend(px.map(|c| (c * 255.0).round() as u8));
    }
    rgba
}

/// Lets SDL talk to PlayStation and Switch controllers itself, which some
/// need to work at all by cable. Not on a Mac, where SDL then lists each of
/// them twice. Call before controllers are started.
pub fn set_hints() {
    if !cfg!(any(target_os = "macos", target_os = "android")) {
        for name in ["PS4", "PS5", "SWITCH"] {
            sdl2::hint::set(&format!("SDL_JOYSTICK_HIDAPI_{name}"), "1");
        }
    }
}

/// Whether this is a Steam Deck. Steam says so to what it starts.
pub fn steam_deck() -> bool {
    cfg!(target_os = "linux") && std::env::var("SteamDeck").is_ok_and(|v| v == "1")
}

/// Opens Steam's on-screen keyboard on a Steam Deck.
pub fn open_keyboard() {
    if steam_deck() {
        // SAFETY: a plain call with a C string.
        unsafe { sdl2::sys::SDL_OpenURL(c"steam://open/keyboard".as_ptr()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 0.01;

    #[test]
    fn stick_rests_and_reaches_full() {
        assert_eq!(stick(4000, -3000), (0.0, 0.0));
        let (x, y) = stick(32767, 0);
        assert!((x - 1.0).abs() < 1e-3 && y == 0.0);
        // Corners of a square stick are no faster than the sides.
        let (x, y) = stick(-32768, -32768);
        assert!((x.hypot(y) - 1.0).abs() < 1e-3 && x < 0.0 && y < 0.0);
        // Half a push is well under half the speed.
        assert!(stick(16384, 0).0 < 0.35);
    }

    #[test]
    fn cursor_stays_inside_and_speeds_up() {
        let mut c = Cursor::default();
        assert!(!c.step((0.0, 0.0), DT, 1.333, 1.0) && !c.shown);
        let mut last = c.x;
        c.step((1.0, 0.0), DT, 1.333, 1.0);
        let first = c.x - last;
        for _ in 0..40 {
            last = c.x;
            c.step((1.0, 0.0), DT, 1.333, 1.0);
        }
        assert!(c.shown && c.x - last > first * 1.3);
        for _ in 0..1000 {
            c.step((1.0, -1.0), DT, 1.333, 2.2);
        }
        assert!(c.x < 1.0 && c.y > 0.0);
    }

    #[test]
    fn a_drags_and_b_puts_back() {
        let mut c = Control::default();
        // The first press only shows the cursor.
        assert_eq!(c.down(1, Button::A, true), None);
        assert_eq!(c.up(1, Button::A), None);
        assert!(matches!(c.down(1, Button::A, true), Some(Out::Down(..))));
        // Nothing else acts meanwhile, on any controller.
        assert_eq!(c.down(2, Button::A, true), None);
        assert_eq!(c.down(2, Button::Y, true), None);
        assert_eq!(c.up(2, Button::A), None);
        let push = Axes {
            left: (0.5, 0.0),
            right: (1.0, 0.0),
            zoom: 1.0,
        };
        let out = c.tick(push, DT, 1.333, 1.0);
        assert!(matches!(out[..], [Out::Move(..)]));
        assert!(matches!(c.down(1, Button::B, true), Some(Out::Drop(..))));
        assert_eq!(c.up(1, Button::A), None);
        assert_eq!(c.down(1, Button::B, true), Some(Out::Action("cancel")));
    }

    #[test]
    fn unplugging_lets_go() {
        let mut c = Control::default();
        c.cursor.shown = true;
        c.down(1, Button::A, true);
        assert_eq!(c.gone(Some(2)), None);
        assert!(matches!(c.gone(Some(1)), Some(Out::Drop(..))));
        assert_eq!(c.gone(None), None);
        c.down(1, Button::DPadLeft, false);
        c.down(1, Button::Back, false);
        c.gone(None);
        assert!(c.tick(Axes::default(), 1.0, 1.333, 1.0).is_empty());
        assert_eq!(c.cursor.x, 0.5);
    }

    #[test]
    fn back_is_speed_or_next_wave_never_both() {
        let mut c = Control::default();
        c.down(1, Button::Back, true);
        assert!(c.tick(Axes::default(), 0.2, 1.333, 1.0).is_empty());
        assert_eq!(c.up(1, Button::Back), Some(Out::Action("speed")));
        c.down(1, Button::Back, true);
        let out = c.tick(Axes::default(), 0.6, 1.333, 1.0);
        assert_eq!(out, [Out::Action("next_wave")]);
        assert_eq!(c.up(1, Button::Back), None);
    }

    #[test]
    fn scrolling_ends_once() {
        let mut c = Control::default();
        let push = Axes {
            right: (0.0, 1.0),
            ..Axes::default()
        };
        assert!(matches!(c.tick(push, DT, 1.3, 1.0)[..], [Out::Scroll(_, y)] if y < 0.0));
        assert_eq!(
            c.tick(Axes::default(), DT, 1.3, 1.0),
            [Out::Scroll(0.0, 0.0)]
        );
        assert!(c.tick(Axes::default(), DT, 1.3, 1.0).is_empty());
    }

    #[test]
    fn every_action_exists() {
        for id in [
            "cancel",
            "upgrade",
            "upgrade_2",
            "sell",
            "target",
            "pause",
            "speed",
            "next_wave",
        ] {
            assert!(crate::hotkeys::action(id).is_some(), "{id}");
        }
    }
}
