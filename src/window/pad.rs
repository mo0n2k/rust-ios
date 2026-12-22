/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Feeds the controllers to [crate::gamepad] and queues what it asks for.

use super::{Event, FingerId, Window};
use crate::gamepad::{self, Control, Out, LINK};
use sdl2::controller::Button;
use sdl2::event::Event as Sdl;
use std::collections::HashMap;
use std::time::Instant;

#[derive(Default)]
pub struct State {
    control: Control,
    last: Option<Instant>,
    /// The controller used last: only that one vibrates.
    which: u32,
    pointer_hidden: bool,
}

impl State {
    /// Whether the player is using a controller right now.
    pub fn used(&self) -> bool {
        self.pointer_hidden
    }
}

impl Window {
    /// Looks at an event; true if it was for the controller only.
    pub(super) fn pad_event(&mut self, event: &Sdl) -> bool {
        let control = &mut self.pad.control;
        let out = match *event {
            Sdl::ControllerButtonDown { which, button, .. } => {
                self.pad.which = which;
                let mut link = LINK.lock().unwrap();
                link.used = true;
                let level = link.level;
                drop(link);
                if crate::quit_prompt::showing() {
                    self.pad_answer_quit(button);
                    return true;
                }
                control.down(which, button, level)
            }
            Sdl::ControllerButtonUp { which, button, .. } => control.up(which, button),
            Sdl::ControllerAxisMotion { which, value, .. } => {
                if value.unsigned_abs() > 8000 {
                    self.pad.which = which;
                    LINK.lock().unwrap().used = true;
                }
                return true;
            }
            Sdl::ControllerDeviceRemoved { which, .. } => {
                if let Some(out) = control.gone(Some(which)) {
                    self.pad_do(out);
                }
                return false;
            }
            // The mouse takes over from where it is, and the cursor from
            // where the mouse was.
            Sdl::MouseMotion {
                x, y, xrel, yrel, ..
            } if (xrel, yrel) != (0, 0) => {
                self.pad_hide(Some((x as f32, y as f32)));
                return false;
            }
            Sdl::MouseButtonDown { .. } | Sdl::FingerDown { .. } => {
                self.pad_hide(None);
                return false;
            }
            _ => return false,
        };
        if let Some(out) = out {
            self.pad_do(out);
        }
        true
    }

    fn pad_hide(&mut self, mouse: Option<(f32, f32)>) {
        if self.pad.control.pressed() {
            return;
        }
        let (vx, vy, vw, vh) = self.viewport();
        let cursor = &mut self.pad.control.cursor;
        cursor.shown = false;
        if let Some((x, y)) = mouse {
            cursor.put((x - vx as f32) / vw as f32, (y - vy as f32) / vh as f32);
        }
    }

    /// The question before quitting: A presses its buttons, B keeps playing.
    fn pad_answer_quit(&mut self, button: Button) {
        let (_, _, vw, vh) = self.viewport();
        let cursor = &mut self.pad.control.cursor;
        match button {
            Button::A if !cursor.shown => cursor.shown = true,
            Button::A => {
                match crate::quit_prompt::hit(cursor.x * vw as f32, cursor.y * vh as f32) {
                    Some(true) => self.event_queue.push_back(Event::Quit),
                    Some(false) => crate::quit_prompt::hide(),
                    None => (),
                }
            }
            Button::B => crate::quit_prompt::hide(),
            _ => (),
        }
    }

    /// Moves the cursor and the rest that goes on while a stick is pushed.
    /// Called each time events have been read.
    pub(super) fn pad_poll(&mut self) {
        let now = Instant::now();
        let dt = self
            .pad
            .last
            .replace(now)
            .map_or(0.0, |t| (now - t).as_secs_f32().min(0.1));
        let (_, _, vw, vh) = self.viewport();
        let (move_to, rumble) = {
            let mut link = LINK.lock().unwrap();
            (link.move_to.take(), std::mem::take(&mut link.rumble))
        };
        if let Some((x, y)) = move_to.filter(|_| !self.pad.control.pressed()) {
            self.pad.control.cursor.put(x, y);
            self.pad.control.cursor.shown = true;
        }
        // SDL keeps the last stick position when another window is in front.
        if self.window.has_input_focus() {
            let axes = gamepad::axes(&self.controllers);
            let aspect = vw as f32 / vh as f32;
            for out in self.pad.control.tick(axes, dt, aspect, gamepad::speed()) {
                self.pad_do(out);
            }
        } else {
            if let Some(out) = self.pad.control.gone(None) {
                self.pad_do(out);
            }
            for out in self
                .pad
                .control
                .tick(gamepad::Axes::default(), dt, 1.0, 1.0)
            {
                self.pad_do(out);
            }
        }
        if rumble && gamepad::rumble_on() {
            let which = self.pad.which;
            let pad = self.controllers.iter_mut();
            if let Some(pad) = pad.into_iter().find(|p| p.instance_id() == which) {
                // Not every controller can.
                let _ = pad.set_rumble(0x7000, 0x9000, 200);
            }
        }
        let cursor = self.pad.control.cursor;
        LINK.lock().unwrap().at = (cursor.x, cursor.y);
        *gamepad::SHOWN.lock().unwrap() =
            cursor
                .shown
                .then_some((cursor.x, cursor.y, self.pad.control.pressed()));
        if cursor.shown != self.pad.pointer_hidden {
            self.pad.pointer_hidden = cursor.shown;
            self._sdl_ctx.mouse().show_cursor(!cursor.shown);
        }
    }

    fn pad_do(&mut self, out: Out) {
        let finger =
            |w: &Window, x, y| HashMap::from([(FingerId::VirtualCursor, w.fraction_coords(x, y))]);
        let event = match out {
            Out::Down(x, y) => {
                // A new touch replaces what was still to be done.
                let mut link = LINK.lock().unwrap();
                (link.cycle, link.select) = (0, None);
                Event::TouchesDown(finger(self, x, y))
            }
            Out::Move(x, y) => Event::TouchesMove(finger(self, x, y)),
            Out::Up(x, y) => Event::TouchesUp(finger(self, x, y)),
            Out::Drop(x, y) => {
                LINK.lock().unwrap().drop = true;
                Event::TouchesUp(finger(self, x, y))
            }
            Out::Action(id) => match crate::hotkeys::action(id) {
                Some(action) => Event::Hotkey(action),
                None => return,
            },
            Out::Zoom(by) => {
                let cursor = self.pad.control.cursor;
                Event::Wheel(self.fraction_coords(cursor.x, cursor.y), 0.0, by)
            }
            Out::Cycle(by) => {
                let mut link = LINK.lock().unwrap();
                link.cycle += by;
                link.asked = Some(Instant::now());
                return;
            }
            Out::Select(dir) => {
                let mut link = LINK.lock().unwrap();
                link.select = Some(dir);
                link.asked = Some(Instant::now());
                return;
            }
            Out::Scroll(x, y) => {
                let mut link = LINK.lock().unwrap();
                link.scrolling = (x, y) != (0.0, 0.0);
                link.scroll.0 += x;
                link.scroll.1 += y;
                return;
            }
        };
        self.event_queue.push_back(event);
    }
}
