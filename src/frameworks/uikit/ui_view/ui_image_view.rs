/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `UIImageView`.

use crate::frameworks::core_graphics::cg_image::CGImageRef;
use crate::frameworks::core_graphics::{CGPoint, CGRect, CGSize};
use crate::Environment;
use std::time::{Duration, Instant};
use crate::frameworks::foundation::ns_string::get_static_str;
use crate::frameworks::foundation::{NSInteger, NSTimeInterval, NSUInteger};
use crate::objc::{
    id, impl_HostObject_with_superclass, msg, msg_super, nil, objc_classes, release, retain,
    ClassExports, NSZonePtr,
};

#[derive(Default)]
struct UIImageViewHostObject {
    superclass: super::UIViewHostObject,
    /// `UIImage*`
    image: id,
    /// `NSArray<UIImage*>*`, retained.
    animation_images: id,
    animation_duration: NSTimeInterval,
    animation_repeat_count: NSInteger,
    /// When `startAnimating` was called, while animating.
    animation_started: Option<Instant>,
    /// Index of the frame currently shown, to avoid redundant updates.
    animation_frame: Option<usize>,
}
impl_HostObject_with_superclass!(UIImageViewHostObject);

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation UIImageView: UIView

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::<UIImageViewHostObject>::default();
    env.objc.alloc_object(this, host_object, &mut env.mem)
}

- (id)initWithFrame:(CGRect)frame {
    let this: id = msg_super![env; this initWithFrame:frame];
    // Not sure if UIImageView does this unconditionally, or only for images
    // with alpha channels.
    () = msg![env; this setOpaque:false];
    this
}

- (())dealloc {
    let &UIImageViewHostObject {
        image,
        animation_images,
        ..
    } = env.objc.borrow(this);
    release(env, image);
    release(env, animation_images);
    env.framework_state.uikit.ui_view.animating_image_views.retain(|&v| v != this);
    msg_super![env; this dealloc]
}

// NSCoding implementation
- (id)initWithCoder:(id)coder {
    let this: id = msg_super![env; this initWithCoder:coder];

    let key_ns_string = get_static_str(env, "UIImage");
    let image: id = msg![env; coder decodeObjectForKey:key_ns_string];

    () = msg![env; this setImage:image];

    this
}

- (id)initWithImage:(id)image { // UIImage*
    let size: CGSize = msg![env; image size];
    let frame = CGRect {
        origin: CGPoint { x: 0.0, y: 0.0 },
        size
    };
    let this = msg_super![env; this initWithFrame:frame];
    () = msg![env; this setImage:image];
    // Not sure if UIImageView does this unconditionally, or only for images
    // with alpha channels.
    () = msg![env; this setOpaque:false];
    this
}

- (CGSize)sizeThatFits:(CGSize)size {
    let image = env.objc.borrow::<UIImageViewHostObject>(this).image;
    if image == nil {
        return size;
    }
    msg![env; image size]
}

- (id)image {
    env.objc.borrow::<UIImageViewHostObject>(this).image
}

- (())setImage:(id)new_image { // UIImage*
    let host_obj = env.objc.borrow_mut::<UIImageViewHostObject>(this);
    let old_image = std::mem::replace(&mut host_obj.image, new_image);
    retain(env, new_image);
    release(env, old_image);

    let layer: id = msg![env; this layer];
    let cg_image: CGImageRef = msg![env; new_image CGImage];
    () = msg![env; layer setContents:cg_image];
}

- (id)animationImages {
    env.objc.borrow::<UIImageViewHostObject>(this).animation_images
}
- (())setAnimationImages:(id)images { // NSArray<UIImage *>*
    let images: id = msg![env; images copy];
    let old = std::mem::replace(&mut env.objc.borrow_mut::<UIImageViewHostObject>(this).animation_images, images);
    release(env, old);
    env.objc.borrow_mut::<UIImageViewHostObject>(this).animation_frame = None;
}

- (NSTimeInterval)animationDuration {
    env.objc.borrow::<UIImageViewHostObject>(this).animation_duration
}
- (())setAnimationDuration:(NSTimeInterval)duration {
    env.objc.borrow_mut::<UIImageViewHostObject>(this).animation_duration = duration;
}

- (NSInteger)animationRepeatCount {
    env.objc.borrow::<UIImageViewHostObject>(this).animation_repeat_count
}
- (())setAnimationRepeatCount:(NSInteger)count {
    env.objc.borrow_mut::<UIImageViewHostObject>(this).animation_repeat_count = count;
}

- (bool)isAnimating {
    env.objc.borrow::<UIImageViewHostObject>(this).animation_started.is_some()
}

- (())startAnimating {
    let host = env.objc.borrow_mut::<UIImageViewHostObject>(this);
    if host.animation_images == nil {
        return;
    }
    host.animation_started = Some(Instant::now());
    host.animation_frame = None;
    let list = &mut env.framework_state.uikit.ui_view.animating_image_views;
    if !list.contains(&this) {
        list.push(this);
    }
    animate_one(env, this, Instant::now());
}

- (())stopAnimating {
    stop_animating(env, this);
}

@end

};

fn stop_animating(env: &mut Environment, this: id) {
    let host = env.objc.borrow_mut::<UIImageViewHostObject>(this);
    if host.animation_started.take().is_none() {
        return;
    }
    host.animation_frame = None;
    let image = host.image;
    env.framework_state.uikit.ui_view.animating_image_views.retain(|&v| v != this);
    // When not animating, the view shows its `image`.
    let layer: id = msg![env; this layer];
    let cg_image: CGImageRef = if image == nil { nil } else { msg![env; image CGImage] };
    () = msg![env; layer setContents:cg_image];
}

/// Show the right animation frame for `this` at time `now`.
fn animate_one(env: &mut Environment, this: id, now: Instant) {
    let host = env.objc.borrow::<UIImageViewHostObject>(this);
    let (images, started, repeat, current) = (host.animation_images, host.animation_started, host.animation_repeat_count, host.animation_frame);
    let Some(started) = started else { return };
    let count: NSUInteger = msg![env; images count];
    if count == 0 {
        return;
    }
    let mut duration = env.objc.borrow::<UIImageViewHostObject>(this).animation_duration;
    if duration <= 0.0 {
        // UIKit's default is 30 frames per second.
        duration = count as f64 / 30.0;
    }
    let elapsed = now.duration_since(started).as_secs_f64();
    if repeat > 0 && elapsed >= duration * repeat as f64 {
        stop_animating(env, this);
        return;
    }
    let frame = ((elapsed % duration) / duration * count as f64) as usize % count as usize;
    if current == Some(frame) {
        return;
    }
    env.objc.borrow_mut::<UIImageViewHostObject>(this).animation_frame = Some(frame);
    let image: id = msg![env; images objectAtIndex:(frame as NSUInteger)];
    let cg_image: CGImageRef = msg![env; image CGImage];
    let layer: id = msg![env; this layer];
    () = msg![env; layer setContents:cg_image];
}

/// For use by `NSRunLoop`: advance every animating `UIImageView`. Returns when
/// this should next be called.
pub fn animate_image_views(env: &mut Environment) -> Option<Instant> {
    let views = env.framework_state.uikit.ui_view.animating_image_views.clone();
    if views.is_empty() {
        return None;
    }
    let now = Instant::now();
    for view in views {
        animate_one(env, view, now);
    }
    Some(now + Duration::from_millis(16))
}