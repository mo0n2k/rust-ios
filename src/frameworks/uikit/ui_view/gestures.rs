/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Single-finger taps. UIKit's touch dispatcher does not yet support
//! cancellation, simultaneous recognition rules or multiple-tap sequences.

use super::UIViewHostObject;
use crate::frameworks::core_graphics::CGPoint;
use crate::frameworks::foundation::{NSInteger, NSUInteger};
use crate::objc::{
    id, msg, msg_send, nil, objc_classes, release, retain, ClassExports, HostObject, NSZonePtr, SEL,
};
use crate::Environment;

pub(super) struct Recognizer {
    pub(super) view: id,     // weak
    delegate: id,            // weak
    targets: Vec<(id, SEL)>, // weak
    enabled: bool,
    cancels: bool,
    taps: NSUInteger,
    touches: NSUInteger,
    active_touch: id, // valid during the action
}
impl HostObject for Recognizer {}

pub const CLASSES: ClassExports = objc_classes! {
    (env, this, _cmd);

    @implementation UIGestureRecognizer: NSObject

    + (id)allocWithZone:(NSZonePtr)_zone {
        let gesture = Recognizer {
            view: nil, delegate: nil, targets: Vec::new(),
            enabled: true, cancels: true, taps: 1, touches: 1, active_touch: nil,
        };
        env.objc.alloc_object(this, Box::new(gesture), &mut env.mem)
    }

    - (id)initWithTarget:(id)target action:(SEL)action {
        if target != nil {
            () = msg![env; this addTarget:target action:action];
        }
        this
    }
    - (())addTarget:(id)target action:(SEL)action {
        let targets = &mut env.objc.borrow_mut::<Recognizer>(this).targets;
        if !targets.contains(&(target, action)) {
            targets.push((target, action));
        }
    }
    - (id)view { env.objc.borrow::<Recognizer>(this).view }
    - (id)delegate { env.objc.borrow::<Recognizer>(this).delegate }
    - (())setDelegate:(id)value { env.objc.borrow_mut::<Recognizer>(this).delegate = value; }
    - (bool)isEnabled { env.objc.borrow::<Recognizer>(this).enabled }
    - (())setEnabled:(bool)value { env.objc.borrow_mut::<Recognizer>(this).enabled = value; }
    - (bool)cancelsTouchesInView { env.objc.borrow::<Recognizer>(this).cancels }
    - (())setCancelsTouchesInView:(bool)value { env.objc.borrow_mut::<Recognizer>(this).cancels = value; }
    - (NSInteger)state {
        if env.objc.borrow::<Recognizer>(this).active_touch == nil { 0 } else { 3 }
    }
    - (CGPoint)locationInView:(id)view {
        let touch = env.objc.borrow::<Recognizer>(this).active_touch;
        if touch == nil { CGPoint { x: 0.0, y: 0.0 } } else { msg![env; touch locationInView:view] }
    }
    @end

    @implementation UITapGestureRecognizer: UIGestureRecognizer
    - (NSUInteger)numberOfTapsRequired { env.objc.borrow::<Recognizer>(this).taps }
    - (())setNumberOfTapsRequired:(NSUInteger)value { env.objc.borrow_mut::<Recognizer>(this).taps = value; }
    - (NSUInteger)numberOfTouchesRequired { env.objc.borrow::<Recognizer>(this).touches }
    - (())setNumberOfTouchesRequired:(NSUInteger)value { env.objc.borrow_mut::<Recognizer>(this).touches = value; }
    @end
};

pub(in crate::frameworks::uikit) fn tap(env: &mut Environment, mut view: id, touch: id) {
    // Snapshot before callbacks: an action may remove a view or recognizer.
    let mut pending = Vec::new();
    while view != nil {
        let obj = env.objc.borrow::<UIViewHostObject>(view);
        pending.extend_from_slice(&obj.gestures);
        view = obj.superview;
    }
    if pending.is_empty() {
        return;
    }
    for &gesture in &pending {
        retain(env, gesture);
    }
    let class = env
        .objc
        .get_known_class("UITapGestureRecognizer", &mut env.mem);
    for gesture in pending {
        let is_tap: bool = msg![env; gesture isKindOfClass:class];
        let g = env.objc.borrow_mut::<Recognizer>(gesture);
        if is_tap && g.view != nil && g.enabled && g.taps == 1 && g.touches == 1 {
            g.active_touch = touch;
            for (target, action) in g.targets.clone() {
                if env.objc.get_host_object(target).is_none() {
                    continue;
                }
                if action.as_str(&env.mem).ends_with(':') {
                    () = msg_send(env, (target, action, gesture));
                } else {
                    () = msg_send(env, (target, action));
                }
            }
            env.objc.borrow_mut::<Recognizer>(gesture).active_touch = nil;
        }
        release(env, gesture);
    }
}
