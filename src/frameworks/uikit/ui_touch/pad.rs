/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The controller's right stick in the menus: scrolls the list under the
//! cursor, or drags the world map, which the game draws itself.

use super::{send_event, view_at};
use crate::frameworks::core_graphics::{CGRect, CGSize};
use crate::frameworks::uikit::ui_view::ui_scroll_view;
use crate::objc::{id, msg, nil};
use crate::window::{Event, FingerId};
use crate::Environment;
use std::collections::HashMap;
use std::sync::Mutex;

/// Where the dragging finger is, as fractions of the screen.
static DRAG: Mutex<Option<(f32, f32)>> = Mutex::new(None);

/// `at` is the cursor in fractions of the screen, `by` how far the content
/// moves in points. With `on` false a drag ends.
pub fn scroll(env: &mut Environment, at: (f32, f32), by: (f32, f32), on: bool) {
    let mut drag = *DRAG.lock().unwrap();
    if !on {
        end(env);
        return;
    }
    if by == (0.0, 0.0) {
        return;
    }
    if drag.is_none() {
        // Not while another finger is down.
        if !env
            .framework_state
            .uikit
            .ui_touch
            .current_touches
            .is_empty()
        {
            return;
        }
        let point = env.window().fraction_coords(at.0, at.1);
        let view = view_at(env, point);
        if view == nil {
            return;
        }
        if let Some(sv) = ui_scroll_view::scrolling_ancestor(env, view) {
            scroll_view(env, sv, by);
            return;
        }
        let class = crate::objc::ObjC::read_isa(view, &env.mem);
        if env.objc.try_get_class_name(class) != Some("EAGLView") {
            return;
        }
        send_event(env, Event::TouchesDown(finger(env, at)));
        // At once further than a tap may move, so letting go picks nothing.
        let far = by.0.hypot(by.1);
        drag = Some((at.0 + by.0 / far * 0.03, at.1 + by.1 / far * 0.04));
    }
    let (x, y) = drag.unwrap();
    let to = (x + by.0 / 1024.0, y + by.1 / 768.0);
    *DRAG.lock().unwrap() = Some(to);
    send_event(env, Event::TouchesMove(finger(env, to)));
    if !(0.02..=0.98).contains(&to.0) || !(0.02..=0.98).contains(&to.1) {
        // At the edge: lift, and take hold at the cursor again next time.
        end(env);
    }
}

fn end(env: &mut Environment) {
    let drag = DRAG.lock().unwrap().take();
    if let Some(at) = drag {
        send_event(env, Event::TouchesUp(finger(env, at)));
    }
}

fn finger(env: &Environment, (x, y): (f32, f32)) -> HashMap<FingerId, (f32, f32)> {
    let at = env.window().fraction_coords(x, y);
    HashMap::from([(FingerId::PadDrag, at)])
}

fn scroll_view(env: &mut Environment, view: id, (mut x, mut y): (f32, f32)) {
    let bounds: CGRect = msg![env; view bounds];
    let size: CGSize = msg![env; view contentSize];
    if size.height <= bounds.size.height + 1.0 {
        // A sideways list: up and down work too.
        if y.abs() > x.abs() {
            x = y;
        }
        y = 0.0;
    }
    ui_scroll_view::scroll_by(env, view, x, y);
}
