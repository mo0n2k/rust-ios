/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `UITouch`.

pub mod pad;

use super::ui_event;
use crate::frameworks::core_graphics::{CGPoint, CGRect};
use crate::frameworks::foundation::{NSInteger, NSTimeInterval, NSUInteger};
use crate::mem::MutVoidPtr;
use crate::objc::{
    autorelease, id, msg, msg_class, nil, objc_classes, release, retain, ClassExports, HostObject,
    NSZonePtr,
};
use crate::window::{Coords, Event, FingerId};
use crate::Environment;
use std::collections::hash_map::{Entry, HashMap};
use std::collections::HashSet;

pub type UITouchPhase = NSInteger;
pub const UITouchPhaseBegan: UITouchPhase = 0;
pub const UITouchPhaseMoved: UITouchPhase = 1;
pub const UITouchPhaseStationary: UITouchPhase = 2;
pub const UITouchPhaseEnded: UITouchPhase = 3;

#[derive(Default)]
pub struct State {
    current_touches: HashMap<FingerId, id>,
}

pub(super) struct UITouchHostObject {
    /// Strong reference to the `UIView`
    pub(super) view: id,
    /// Strong reference to the `UIWindow`, used as a reference for co-ordinate
    /// space conversion
    pub(super) window: id,
    /// Relative to the screen
    location: CGPoint,
    /// Relative to the screen
    previous_location: CGPoint,
    tap_start: Option<(CGPoint, NSTimeInterval)>,
    timestamp: NSTimeInterval,
    phase: UITouchPhase,
}
impl HostObject for UITouchHostObject {}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation UITouch: NSObject

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::new(UITouchHostObject {
        view: nil,
        window: nil,
        location: CGPoint { x: 0.0, y: 0.0 },
        previous_location: CGPoint { x: 0.0, y: 0.0 },
        tap_start: None,
        timestamp: 0.0,
        phase: UITouchPhaseBegan,
    });
    env.objc.alloc_object(this, host_object, &mut env.mem)
}

- (())dealloc {
    let &mut UITouchHostObject { view, window, .. } = env.objc.borrow_mut(this);
    release(env, view);
    release(env, window);
    env.objc.dealloc_object(this, &mut env.mem)
}

- (CGPoint)locationInView:(id)that_view { // UIView*
    let &UITouchHostObject { location, window, .. } = env.objc.borrow(this);
    let location_in_window: CGPoint = msg![env; window convertPoint:location fromWindow:nil];
    let res = if that_view == nil {
        location_in_window
    } else {
        msg![env; that_view convertPoint:location_in_window fromView:window]
    };
    if std::env::var_os("TOUCHHLE_TRACE_TOUCH").is_some() {
        eprintln!("[trace] locationInView {:?}: screen {:?} window {:?} ({:?}) -> {:?}", that_view, location, location_in_window, window, res);
    }
    res
}
- (CGPoint)previousLocationInView:(id)that_view { // UIView*
    let &UITouchHostObject { previous_location, window, .. } = env.objc.borrow(this);
    let location_in_window: CGPoint = msg![env; window convertPoint:previous_location fromWindow:nil];
    if that_view == nil {
        location_in_window
    } else {
        msg![env; that_view convertPoint:location_in_window fromView:window]
    }
}

- (id)view {
    env.objc.borrow::<UITouchHostObject>(this).view
}

- (NSTimeInterval)timestamp {
    env.objc.borrow::<UITouchHostObject>(this).timestamp
}

- (NSUInteger)tapCount {
    1 // TODO: support double-taps etc
}

- (UITouchPhase)phase {
    env.objc.borrow::<UITouchHostObject>(this).phase
}

@end

};

/// [super::handle_events] will forward touch events to this function.
pub fn handle_event(env: &mut Environment, event: Event) {
    if matches!(event, Event::TouchesDown(..)) {
        end_wheel_pinch(env);
    }
    send_event(env, event);
}

fn send_event(env: &mut Environment, event: Event) {
    // before processing anything, we mark all current touches as stationary
    let current_touches = &env.framework_state.uikit.ui_touch.current_touches;
    for &touch in (*current_touches).values() {
        env.objc.borrow_mut::<UITouchHostObject>(touch).phase = UITouchPhaseStationary;
    }
    match event {
        Event::TouchesDown(map) => handle_touches_down(env, map),
        Event::TouchesMove(map) => handle_touches_move(env, map),
        Event::TouchesUp(map) => handle_touches_up(env, map),
        _ => unreachable!(),
    }
}

fn handle_touches_down(env: &mut Environment, map: HashMap<FingerId, Coords>) {
    // UIKit creates and drains autorelease pools when handling events.
    let pool: id = msg_class![env; NSAutoreleasePool new];

    // Note: if the emulator is heavily lagging, this timestamp is going
    // to be far off from the truth, since it should represent the
    // time when the event actually happened, not the time when the
    // event was dispatched. Maybe we'll need to fix this eventually.
    let timestamp: NSTimeInterval = {
        let process_info = msg_class![env; NSProcessInfo processInfo];
        msg![env; process_info systemUptime]
    };

    let touches: id = msg_class![env; NSMutableSet allocWithZone:(MutVoidPtr::null())];

    for (finger_id, coords) in map {
        let current_touches = &mut env.framework_state.uikit.ui_touch.current_touches;

        if current_touches.contains_key(&finger_id) {
            // this seems to happen only on the desktop with a single touch
            assert_eq!(current_touches.len(), 1);
            log!(
                "Warning: New touch {:?} initiated but current touch did not end yet, treating as movement.",
                finger_id
            );
            return handle_touches_move(env, HashMap::from([(finger_id, coords)]));
        }

        log_dbg!("Finger {:?} touch down: {:?}", finger_id, coords);

        let location = CGPoint {
            x: coords.0,
            y: coords.1,
        };

        // TODO: is this the correct state of the UITouch and UIEvent during
        //       hit testing?

        let new_touch: id = msg_class![env; UITouch alloc];
        *env.objc.borrow_mut(new_touch) = UITouchHostObject {
            view: nil,
            window: nil,
            location,
            previous_location: location,
            tap_start: Some((location, timestamp)),
            timestamp,
            phase: UITouchPhaseBegan,
        };
        autorelease(env, new_touch);

        let _: () = msg![env; touches addObject:new_touch];

        let _ = &env
            .framework_state
            .uikit
            .ui_touch
            .current_touches
            .insert(finger_id, new_touch);
        retain(env, new_touch);
    }

    let all_touches: id = msg_class![env; NSMutableSet allocWithZone:(MutVoidPtr::null())];
    for &touch in env
        .framework_state
        .uikit
        .ui_touch
        .current_touches
        .clone()
        .values()
    {
        let _: () = msg![env; all_touches addObject:touch];
    }

    let event = ui_event::new_event(env, all_touches);
    autorelease(env, event);

    // views with existing touches (see isMultipleTouchEnabled check below)
    let views_with_existing_touches: HashSet<id> = env
        .framework_state
        .uikit
        .ui_touch
        .current_touches
        .values()
        .map(|&touch| env.objc.borrow::<UITouchHostObject>(touch).view)
        .collect();

    // view to set of touches for this view
    let mut view_touches: HashMap<id, id> = HashMap::new();

    let touches_arr: id = msg![env; touches allObjects];
    let touches_count: NSUInteger = msg![env; touches_arr count];
    for i in 0..touches_count {
        let touch: id = msg![env; touches_arr objectAtIndex:i];
        let &UITouchHostObject { location, .. } = env.objc.borrow(touch);

        // Assumes the windows in the list are ordered back-to-front.
        // TODO: this may not be correct once we support windowLevel.
        let windows = env.framework_state.uikit.ui_view.ui_window.windows.clone();
        let Some((window, location_in_window)) = windows.into_iter().rev().find_map(|window| {
            let location_in_window: CGPoint =
                msg![env; window convertPoint:location fromWindow:nil];
            if msg![env; window pointInside:location_in_window withEvent:event] {
                Some((window, location_in_window))
            } else {
                None
            }
        }) else {
            log!(
                "Couldn't find a window for touch at {:?}, discarding",
                location,
            );
            continue;
        };

        let view: id = msg![env; window hitTest:location_in_window withEvent:event];
        if view == nil {
            log!(
                "Couldn't find a view for touch at {:?} in window {:?}, discarding",
                location_in_window,
                window,
            );
            continue;
        } else {
            if std::env::var_os("TOUCHHLE_TRACE_TOUCH").is_some() {
                let mut v = view;
                while v != nil {
                    let c = crate::objc::ObjC::read_isa(v, &env.mem);
                    let f: CGRect = msg![env; v frame];
                    let subs: id = msg![env; v subviews];
                    let n: NSUInteger = msg![env; subs count];
                    let mut names = Vec::new();
                    for i in 0..n {
                        let s: id = msg![env; subs objectAtIndex:i];
                        let sc = crate::objc::ObjC::read_isa(s, &env.mem);
                        let sf: CGRect = msg![env; s frame];
                        names.push(format!(
                            "{}@{:?}",
                            env.objc.get_class_name(sc),
                            (sf.origin.x, sf.origin.y, sf.size.width, sf.size.height)
                        ));
                    }
                    let vc: id = msg![env; v nextResponder];
                    let vcc = if vc == nil {
                        "nil".to_string()
                    } else {
                        let k = crate::objc::ObjC::read_isa(vc, &env.mem);
                        env.objc.get_class_name(k).to_string()
                    };
                    let mask: NSUInteger = msg![env; v autoresizingMask];
                    eprintln!(
                        "[trace] hit {} {:?} frame {:?} mask {} next {} subviews {:?}",
                        env.objc.get_class_name(c),
                        v,
                        f,
                        mask,
                        vcc,
                        names
                    );
                    v = msg![env; v superview];
                }
            }
            log_dbg!(
                "Found view {:?} with frame {:?} for touch at {:?} in window {:?}",
                view,
                {
                    let f: CGRect = msg![env; view frame];
                    f
                },
                location_in_window,
                window,
            );
        }

        let is_multi_touch_enabled: bool = msg![env; view isMultipleTouchEnabled];
        if !is_multi_touch_enabled {
            // When a view has multi-touch disabled, it can only have one active
            // touch at once. So, we can only report a new touch to the view if
            // there are no other touches currently associated with it, and if
            // there are multiple new touches for this view, we can only report
            // one of them.
            let view_has_other_new_touches = view_touches.contains_key(&view);
            let view_has_existing_touches = views_with_existing_touches.contains(&view);
            if view_has_other_new_touches || view_has_existing_touches {
                log!(
                    "Ignoring new touch {:?} for view {:?}, !isMultipleTouchEnabled",
                    touch,
                    view
                );
                // The touch will continue to be tracked until it ends, but the
                // view will be nil, so messages sent to it will be ignored.
                // TODO: Figure out if/how these should be delivered elsewhere
                //       in the responder chain.
                // FIXME: The fact the view is nil might be observed via
                //        touchesForView:nil or allTouches on UIEvent.
                //        This might cause problems. What does the real OS do?
                //        Does this need to be prevented?
                continue;
            }
        }

        // Only create the set after the isMultipleTouchEnabled checks so we
        // won't end up with an empty set.
        if let Entry::Vacant(e) = view_touches.entry(view) {
            let touches: id = msg_class![env; NSMutableSet allocWithZone:(MutVoidPtr::null())];
            e.insert(touches);
        }
        let touches: id = *view_touches.get(&view).unwrap();
        let _: () = msg![env; touches addObject:touch];

        retain(env, view);
        retain(env, window);
        {
            let new_touch = env.objc.borrow_mut::<UITouchHostObject>(touch);
            new_touch.view = view;
            new_touch.window = window;
        }
    }

    for (view, touches) in view_touches {
        log_dbg!(
            "Sending [{:?} touchesBegan:{:?} withEvent:{:?}]",
            view,
            touches,
            event
        );
        let _: () = msg![env; view touchesBegan:touches withEvent:event];
    }

    release(env, pool);
}

fn handle_touches_move(env: &mut Environment, map: HashMap<FingerId, Coords>) {
    let pool: id = msg_class![env; NSAutoreleasePool new];

    let timestamp: NSTimeInterval = {
        let process_info = msg_class![env; NSProcessInfo processInfo];
        msg![env; process_info systemUptime]
    };

    let touches: id = msg_class![env; NSMutableSet allocWithZone:(MutVoidPtr::null())];

    // view to set of touches for this view
    let mut view_touches: HashMap<id, id> = HashMap::new();

    for (finger_id, coords) in map {
        let Some(&touch) = env
            .framework_state
            .uikit
            .ui_touch
            .current_touches
            .get(&finger_id)
        else {
            log!(
                "Warning: Finger {:?} touch move event received but no current touch, ignoring.",
                finger_id
            );
            continue;
        };

        let location = CGPoint {
            x: coords.0,
            y: coords.1,
        };

        let view = env.objc.borrow::<UITouchHostObject>(touch).view;
        let host_object = env.objc.borrow_mut::<UITouchHostObject>(touch);

        if host_object.location == location {
            continue;
        }

        log_dbg!("Finger {:?} touch move: {:?}", finger_id, coords);

        if let Some((start, _)) = host_object.tap_start {
            if (start.x - location.x).hypot(start.y - location.y) > 10.0 {
                host_object.tap_start = None;
            }
        }
        host_object.previous_location = host_object.location;
        host_object.location = location;
        host_object.timestamp = timestamp;
        assert_eq!(host_object.phase, UITouchPhaseStationary);
        host_object.phase = UITouchPhaseMoved;

        let _: () = msg![env; touches addObject:touch];

        if let Entry::Vacant(e) = view_touches.entry(view) {
            let touches: id = msg_class![env; NSMutableSet allocWithZone:(MutVoidPtr::null())];
            e.insert(touches);
        }
        let touches: id = *view_touches.get(&view).unwrap();
        let _: () = msg![env; touches addObject:touch];
    }

    let all_touches: id = msg_class![env; NSMutableSet allocWithZone:(MutVoidPtr::null())];
    for &touch in env
        .framework_state
        .uikit
        .ui_touch
        .current_touches
        .clone()
        .values()
    {
        let _: () = msg![env; all_touches addObject:touch];
    }

    let event = ui_event::new_event(env, all_touches);
    autorelease(env, event);

    for (view, touches) in view_touches {
        log_dbg!(
            "Sending [{:?} touchesMoved:{:?} withEvent:{:?}]",
            view,
            touches,
            event
        );
        let _: () = msg![env; view touchesMoved:touches withEvent:event];
    }

    release(env, pool);
}

fn handle_touches_up(env: &mut Environment, map: HashMap<FingerId, Coords>) {
    let pool: id = msg_class![env; NSAutoreleasePool new];

    let timestamp: NSTimeInterval = {
        let process_info = msg_class![env; NSProcessInfo processInfo];
        msg![env; process_info systemUptime]
    };

    let touches: id = msg_class![env; NSMutableSet allocWithZone:(MutVoidPtr::null())];

    // We need to construct all touches set _BEFORE_ removing touches!
    // (as removed one are reported as the part of the event)
    let all_touches: id = msg_class![env; NSMutableSet allocWithZone:(MutVoidPtr::null())];
    for &touch in env
        .framework_state
        .uikit
        .ui_touch
        .current_touches
        .clone()
        .values()
    {
        let _: () = msg![env; all_touches addObject:touch];
    }

    // view to set of touches for this view
    let mut view_touches: HashMap<id, id> = HashMap::new();
    let mut dragged: HashSet<id> = HashSet::new();

    for (finger_id, coords) in map {
        let Some(&touch) = env
            .framework_state
            .uikit
            .ui_touch
            .current_touches
            .get(&finger_id)
        else {
            log!(
                "Warning: Finger {:?} touch up event received but no current touch, ignoring.",
                finger_id
            );
            continue;
        };

        log_dbg!("Finger {:?} touch up: {:?}", finger_id, coords);

        let location = CGPoint {
            x: coords.0,
            y: coords.1,
        };

        let view = env.objc.borrow::<UITouchHostObject>(touch).view;
        let host_object = env.objc.borrow_mut::<UITouchHostObject>(touch);
        host_object.previous_location = host_object.location;
        host_object.location = location;
        host_object.timestamp = timestamp;
        assert_eq!(host_object.phase, UITouchPhaseStationary);
        host_object.phase = UITouchPhaseEnded;
        let tap_start = host_object.tap_start;
        if let Some((start, down)) = tap_start {
            if timestamp - down <= 0.5 && (start.x - location.x).hypot(start.y - location.y) <= 10.0
            {
                super::ui_view::gestures::tap(env, view, touch);
            }
        } else if super::ui_view::ui_scroll_view::scrolling_ancestor(env, view).is_some() {
            // The finger dragged a scroll view: like UIKit, the view under
            // it gets touchesCancelled, so nothing is picked or pressed.
            dragged.insert(view);
        }

        let _: () = msg![env; touches addObject:touch];

        if let Entry::Vacant(e) = view_touches.entry(view) {
            let touches: id = msg_class![env; NSMutableSet allocWithZone:(MutVoidPtr::null())];
            e.insert(touches);
        }
        let touches: id = *view_touches.get(&view).unwrap();
        let _: () = msg![env; touches addObject:touch];

        let _ = &env
            .framework_state
            .uikit
            .ui_touch
            .current_touches
            .remove(&finger_id);
        release(env, touch); // only owner now should be the NSSet
    }

    let event = ui_event::new_event(env, all_touches);
    autorelease(env, event);

    for (view, touches) in view_touches {
        log_dbg!(
            "Sending [{:?} touchesEnded:{:?} withEvent:{:?}]",
            view,
            touches,
            event
        );
        if dragged.contains(&view) {
            let _: () = msg![env; view touchesCancelled:touches withEvent:event];
        } else {
            let _: () = msg![env; view touchesEnded:touches withEvent:event];
        }
    }

    release(env, pool);
}

/// The pinch the mouse wheel is doing: middle, half the distance between the
/// fingers, and when the wheel last turned.
static WHEEL_PINCH: std::sync::Mutex<Option<(Coords, f32, std::time::Instant)>> =
    std::sync::Mutex::new(None);
const PINCH_START: f32 = 110.0;

/// Half the finger distance after the wheel turns by `dy` notches (up is
/// positive and zooms in), or None when the fingers must be put down anew.
fn pinch_half(half: f32, dy: f32) -> Option<f32> {
    let next = half * 1.12f32.powf(dy.clamp(-4.0, 4.0));
    (40.0..=330.0).contains(&next).then_some(next)
}

fn pinch_fingers((x, y): Coords, half: f32) -> HashMap<FingerId, Coords> {
    // Side by side on the screen's long axis, which is y in the game's
    // portrait coordinates.
    HashMap::from([
        (FingerId::WheelPinch(false), (x, y - half)),
        (FingerId::WheelPinch(true), (x, y + half)),
    ])
}

/// The view a touch at this screen point would go to.
fn view_at(env: &mut Environment, (x, y): Coords) -> id {
    let location = CGPoint { x, y };
    let windows = env.framework_state.uikit.ui_view.ui_window.windows.clone();
    for window in windows.into_iter().rev() {
        let p: CGPoint = msg![env; window convertPoint:location fromWindow:nil];
        if msg![env; window pointInside:p withEvent:nil] {
            return msg![env; window hitTest:p withEvent:nil];
        }
    }
    nil
}

/// The wheel over the game's own drawing (a level or the world map): zooms as
/// a two-finger pinch at the pointer would.
fn wheel_pinch(env: &mut Environment, at: Coords, dy: f32) {
    if dy == 0.0 {
        return;
    }
    let now = std::time::Instant::now();
    let active = *WHEEL_PINCH.lock().unwrap();
    if let Some((mid, half, _)) = active {
        if let Some(half) = pinch_half(half, dy) {
            *WHEEL_PINCH.lock().unwrap() = Some((mid, half, now));
            send_event(env, Event::TouchesMove(pinch_fingers(mid, half)));
            return;
        }
        end_wheel_pinch(env);
    }
    // Not while a finger or the mouse button is down.
    if !env.framework_state.uikit.ui_touch.current_touches.is_empty() {
        return;
    }
    let screen: id = msg_class![env; UIScreen mainScreen];
    let bounds: CGRect = msg![env; screen bounds];
    let edge = PINCH_START + 1.0;
    let mid = (at.0, at.1.clamp(edge, (bounds.size.height - edge).max(edge)));
    let fingers = pinch_fingers(mid, PINCH_START);
    for &finger in fingers.values() {
        let view = view_at(env, finger);
        if view == nil {
            return;
        }
        let class = crate::objc::ObjC::read_isa(view, &env.mem);
        if env.objc.try_get_class_name(class) != Some("EAGLView") {
            return;
        }
    }
    send_event(env, Event::TouchesDown(fingers));
    let half = pinch_half(PINCH_START, dy).unwrap_or(PINCH_START);
    *WHEEL_PINCH.lock().unwrap() = Some((mid, half, now));
    send_event(env, Event::TouchesMove(pinch_fingers(mid, half)));
}

fn end_wheel_pinch(env: &mut Environment) {
    let Some((mid, half, _)) = WHEEL_PINCH.lock().unwrap().take() else {
        return;
    };
    send_event(env, Event::TouchesUp(pinch_fingers(mid, half)));
    crate::hotkeys::keep_level_zoom(env);
}

/// Lifts the wheel's fingers once it has stopped turning.
pub fn wheel_pinch_tick(env: &mut Environment) {
    let done = WHEEL_PINCH
        .lock()
        .unwrap()
        .is_some_and(|(_, _, last)| last.elapsed().as_millis() > 250);
    if done {
        end_wheel_pinch(env);
    }
}

#[cfg(test)]
mod wheel_tests {
    use super::{pinch_half, PINCH_START};

    #[test]
    fn wheel_up_spreads_the_fingers_and_down_closes_them() {
        assert!(pinch_half(PINCH_START, 1.0).unwrap() > PINCH_START);
        assert!(pinch_half(PINCH_START, -1.0).unwrap() < PINCH_START);
        // Any single turn, however fast, works from the starting distance.
        for dy in [-100.0, -4.0, 4.0, 100.0] {
            assert!(pinch_half(PINCH_START, dy).is_some());
        }
        // Turning on ends by putting the fingers down anew.
        assert_eq!(pinch_half(45.0, -4.0), None);
        assert_eq!(pinch_half(320.0, 4.0), None);
    }
}

/// Mouse wheel: scrolls the scroll view under the pointer. A notch moves about
/// a third of a screen row of items. Lists that only scroll sideways take the
/// vertical wheel as sideways.
pub fn handle_wheel(env: &mut Environment, coords: Coords, dx: f32, dy: f32) {
    let pool: id = msg_class![env; NSAutoreleasePool new];
    let location = CGPoint {
        x: coords.0,
        y: coords.1,
    };
    let windows = env.framework_state.uikit.ui_view.ui_window.windows.clone();
    let hit = windows.into_iter().rev().find_map(|window| {
        let p: CGPoint = msg![env; window convertPoint:location fromWindow:nil];
        if msg![env; window pointInside:p withEvent:nil] {
            let v: id = msg![env; window hitTest:p withEvent:nil];
            (v != nil).then_some(v)
        } else {
            None
        }
    });
    if let Some(view) = hit {
        if let Some(sv) = super::ui_view::ui_scroll_view::scrolling_ancestor(env, view) {
            let bounds: CGRect = msg![env; sv bounds];
            let size: crate::frameworks::core_graphics::CGSize = msg![env; sv contentSize];
            let step = 60.0;
            let (mut mx, mut my) = (dx * step, dy * step);
            let tall = size.height > bounds.size.height + 1.0;
            if !tall && mx == 0.0 {
                // Sideways list: wheel down moves to the next items.
                mx = my;
                my = 0.0;
            }
            // Wheel up (positive) shows earlier content, like a finger moving down.
            super::ui_view::ui_scroll_view::scroll_by(env, sv, mx, my);
        } else {
            wheel_pinch(env, coords, dy);
        }
    }
    release(env, pool);
}
