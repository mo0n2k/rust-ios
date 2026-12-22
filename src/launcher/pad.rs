/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Using the launcher with a controller: the left stick or D-pad moves a
//! cursor, A clicks, B goes back and the right stick scrolls. It only stands
//! in for the mouse, so every page works without knowing about it.

use crate::ui::*;
use crate::{App, Tab};
use sdl2::controller::Button;
use sdl2::event::Event;
use sdl2::GameControllerSubsystem;
use std::time::{Duration, Instant};
use touchHLE::gamepad::{self, Cursor, Pads};

/// Wheel notches a second with the stick fully pushed.
const SCROLL: f32 = 14.0;
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

#[derive(Default)]
pub struct Pad {
    /// None while controllers are off or the game has them.
    sub: Option<GameControllerSubsystem>,
    pads: Pads,
    cursor: Cursor,
    speed: f32,
    /// D-pad: left, right, up, down.
    held: [bool; 4],
    a: bool,
    clicked: Option<Instant>,
    back: bool,
    wheel: f32,
    last: Option<Instant>,
    /// The mouse pointer is hidden while the cursor shows.
    pointer_hidden: bool,
    typing: bool,
}

impl Pad {
    /// Starts or stops listening to controllers.
    pub fn listen(&mut self, sdl: &sdl2::Sdl, on: bool, speed: u8, ui: &mut Ui) {
        self.speed = gamepad::speed_of(speed);
        if on == self.sub.is_some() {
            return;
        }
        self.pads.0.clear();
        self.release(ui);
        self.cursor.shown = false;
        self.sub = None;
        if on {
            gamepad::set_hints();
            self.sub = sdl.game_controller().ok();
        }
    }

    fn release(&mut self, ui: &mut Ui) {
        self.held = [false; 4];
        if std::mem::take(&mut self.a) {
            ui.mouse_down = false;
        }
    }

    pub fn event(&mut self, event: &Event, ui: &mut Ui) {
        match *event {
            Event::ControllerDeviceAdded { which, .. } => {
                if let Some(sub) = &self.sub {
                    self.pads.add(sub, which);
                }
            }
            Event::ControllerDeviceRemoved { which, .. } => {
                self.pads.remove(which);
                self.release(ui);
            }
            Event::ControllerButtonDown { button, .. } => match button {
                // First show where it would click.
                Button::A if !self.cursor.shown => self.cursor.shown = true,
                Button::A => {
                    self.a = true;
                    ui.mouse = self.point();
                    ui.click = Some(ui.mouse);
                    ui.mouse_down = true;
                    let now = Instant::now();
                    let before = self.clicked.replace(now);
                    ui.double = before.is_some_and(|t| now - t < DOUBLE_CLICK);
                }
                Button::B => self.back = true,
                _ => self.hold(button, true),
            },
            Event::ControllerButtonUp { button, .. } => match button {
                Button::A => {
                    if std::mem::take(&mut self.a) {
                        ui.mouse_down = false;
                    }
                }
                _ => self.hold(button, false),
            },
            // The mouse takes over, and the cursor starts where it was.
            Event::MouseMotion { xrel, yrel, .. } if (xrel, yrel) != (0, 0) => {
                self.cursor.shown = false;
            }
            Event::MouseButtonDown { .. } => self.cursor.shown = false,
            _ => (),
        }
    }

    fn hold(&mut self, button: Button, down: bool) {
        let i = match button {
            Button::DPadLeft => 0,
            Button::DPadRight => 1,
            Button::DPadUp => 2,
            Button::DPadDown => 3,
            _ => return,
        };
        self.held[i] = down;
    }

    fn point(&self) -> (i32, i32) {
        (
            (self.cursor.x * crate::W as f32) as i32,
            (self.cursor.y * crate::H as f32) as i32,
        )
    }

    /// Moves the cursor and scrolls. Call once a frame, after the events.
    pub fn tick(&mut self, sdl: &sdl2::Sdl, focused: bool, ui: &mut Ui) {
        let now = Instant::now();
        let dt = self
            .last
            .replace(now)
            .map_or(0.0, |t| (now - t).as_secs_f32().min(0.05));
        if !self.cursor.shown {
            let (x, y) = ui.mouse;
            if x >= 0 && y >= 0 {
                self.cursor
                    .put(x as f32 / crate::W as f32, y as f32 / crate::H as f32);
            }
        }
        if focused {
            let axes = self.pads.axes();
            let nudge = |a: bool, b: bool| (i8::from(b) - i8::from(a)) as f32 * 0.35;
            let push = (
                axes.left.0 + nudge(self.held[0], self.held[1]),
                axes.left.1 + nudge(self.held[2], self.held[3]),
            );
            let aspect = crate::W as f32 / crate::H as f32;
            self.cursor.step(push, dt, aspect, self.speed);
            if axes.right.1 == 0.0 {
                self.wheel = 0.0;
            } else {
                self.cursor.shown = true;
                self.wheel -= axes.right.1 * SCROLL * dt;
                ui.wheel += self.wheel.trunc() as i32;
                self.wheel = self.wheel.fract();
            }
        } else {
            self.release(ui);
        }
        if self.cursor.shown {
            ui.mouse = self.point();
        }
        if self.cursor.shown != self.pointer_hidden {
            self.pointer_hidden = self.cursor.shown;
            sdl.mouse().show_cursor(!self.cursor.shown);
        }
        // A text box was picked: a Steam Deck has no other keyboard.
        let typing = ui.typing();
        if typing && !self.typing && self.cursor.shown {
            gamepad::open_keyboard();
        }
        self.typing = typing;
    }

    /// Whether to draw the next frame soon instead of waiting for an event.
    pub fn moving(&self) -> bool {
        let axes = self.pads.axes();
        axes.left != (0.0, 0.0) || axes.right != (0.0, 0.0) || self.held.contains(&true)
    }

    pub fn draw(&self, ui: &mut Ui) {
        if !self.cursor.shown {
            return;
        }
        let (x, y) = self.point();
        let (x, y) = (x as f32, y as f32);
        let r = if self.a { 8.0 } else { 11.0 };
        let c = &mut ui.canvas;
        c.ring(x, y, r + 1.0, 4.5, window_col());
        c.ring(x, y, r, 2.5, accent());
        c.circle(x, y, 2.5, text_col());
    }

    /// B was pressed.
    pub fn take_back(&mut self) -> bool {
        std::mem::take(&mut self.back)
    }
}

impl App {
    /// B: closes what is open, or else goes back a page.
    pub(crate) fn go_back(&mut self, ui: &mut Ui) {
        ui.escape = true;
        let open = ui.typing()
            || ui.menu_open()
            || self.popup.is_some()
            || self.modification.is_some()
            || self.premade.is_some()
            || self.setup.is_some()
            || self.crash.open()
            || self.updater.open(false)
            || self.keybinds.listening();
        if std::mem::take(&mut self.prof_open) || open {
            return;
        }
        self.tab = match self.tab {
            Tab::Friends => Tab::Debug,
            t if crate::extras::PAGES.iter().any(|p| p.1 == t) => Tab::Extras,
            _ => Tab::Library,
        };
    }
}
