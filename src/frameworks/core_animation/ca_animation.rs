/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `CAAnimation` and its subclasses

use crate::dyld::{ConstantExports, HostConstant};
use crate::frameworks::core_animation::ca_media_timing_function::kCAMediaTimingFunctionDefault;
use crate::frameworks::core_foundation::time::CFTimeInterval;
use crate::frameworks::foundation::ns_string::{get_static_str, to_rust_string};
use crate::objc::{
    autorelease, id, msg, nil, objc_classes, release, retain, todo_objc_setter, ClassExports,
    HostObject, NSZonePtr,
};
use crate::Environment;
use crate::{impl_HostObject_with_superclass, msg_class, msg_super};

type CATransitionType = id; // NSString*
const kCATransitionFade: &str = "fade";
const kCATransitionMoveIn: &str = "moveIn";
const kCATransitionPush: &str = "push";
const kCATransitionReveal: &str = "reveal";

type CATransitionSubtype = id; // NSString*
const kCATransitionFromRight: &str = "fromRight";
const kCATransitionFromLeft: &str = "fromLeft";
const kCATransitionFromTop: &str = "fromTop";
const kCATransitionFromBottom: &str = "fromBottom";

pub type CAMediaTimingFillMode = id; // NSString*
pub const kCAFillModeBackwards: &str = "backwards";
pub const kCAFillModeBoth: &str = "both";
pub const kCAFillModeForwards: &str = "forwards";
pub const kCAFillModeRemoved: &str = "removed";

pub const CONSTANTS: ConstantExports = &[
    (
        "_kCAAnimationLinear",
        HostConstant::NSString(kCAAnimationLinear),
    ),
    (
        "_kCAAnimationDiscrete",
        HostConstant::NSString(kCAAnimationDiscrete),
    ),
    (
        "_kCAAnimationPaced",
        HostConstant::NSString(kCAAnimationPaced),
    ),
    (
        "_kCAAnimationCubic",
        HostConstant::NSString(kCAAnimationCubic),
    ),
    (
        "_kCAAnimationCubicPaced",
        HostConstant::NSString(kCAAnimationCubicPaced),
    ),
    // `CATransitionType` values.
    (
        "_kCATransitionFade",
        HostConstant::NSString(kCATransitionFade),
    ),
    (
        "_kCATransitionMoveIn",
        HostConstant::NSString(kCATransitionMoveIn),
    ),
    (
        "_kCATransitionPush",
        HostConstant::NSString(kCATransitionPush),
    ),
    (
        "_kCATransitionReveal",
        HostConstant::NSString(kCATransitionReveal),
    ),
    // `CATransitionSubtype` values.
    (
        "_kCATransitionFromRight",
        HostConstant::NSString(kCATransitionFromRight),
    ),
    (
        "_kCATransitionFromLeft",
        HostConstant::NSString(kCATransitionFromLeft),
    ),
    (
        "_kCATransitionFromTop",
        HostConstant::NSString(kCATransitionFromTop),
    ),
    (
        "_kCATransitionFromBottom",
        HostConstant::NSString(kCATransitionFromBottom),
    ),
    // `CAMediaTimingFillMode` values.
    (
        "_kCAFillModeBackwards",
        HostConstant::NSString(kCAFillModeBackwards),
    ),
    ("_kCAFillModeBoth", HostConstant::NSString(kCAFillModeBoth)),
    (
        "_kCAFillModeForwards",
        HostConstant::NSString(kCAFillModeForwards),
    ),
    (
        "_kCAFillModeRemoved",
        HostConstant::NSString(kCAFillModeRemoved),
    ),
];

struct CAAnimationHostObject {
    removed_on_completion: bool,
    timing_function: id, // CAMediaTimingFunction*
    delegate: id,        // CAAnimationDelegate*
    autoreverses: bool,
    repeat_count: f32,
    begin_time: CFTimeInterval,
    duration: CFTimeInterval,
    fill_mode: &'static str,
    started_at: Option<CFTimeInterval>,
    finished: bool,
}
impl HostObject for CAAnimationHostObject {}
impl Default for CAAnimationHostObject {
    fn default() -> Self {
        Self {
            removed_on_completion: true,
            timing_function: Default::default(),
            delegate: Default::default(),
            autoreverses: Default::default(),
            repeat_count: Default::default(),
            begin_time: Default::default(),
            duration: Default::default(),
            fill_mode: kCAFillModeRemoved,
            started_at: None,
            finished: false,
        }
    }
}

#[derive(Default)]
struct CAPropertyAnimationHostObject {
    superclass: CAAnimationHostObject,
    key_path: id, // NSString*
    additive: bool,
    cumulative: bool,
}
impl_HostObject_with_superclass!(CAPropertyAnimationHostObject);

pub const kCAAnimationLinear: &str = "linear";
pub const kCAAnimationDiscrete: &str = "discrete";
pub const kCAAnimationPaced: &str = "paced";
pub const kCAAnimationCubic: &str = "cubic";
pub const kCAAnimationCubicPaced: &str = "cubicPaced";

#[derive(Default)]
struct CAKeyframeAnimationHostObject {
    superclass: CAPropertyAnimationHostObject,
    values: id,           // NSArray*
    key_times: id,        // NSArray<NSNumber*>*
    timing_functions: id, // NSArray<CAMediaTimingFunction*>*
    path: id,             // CGPathRef
    calculation_mode: id, // NSString*
}
impl_HostObject_with_superclass!(CAKeyframeAnimationHostObject);

#[derive(Default)]
struct CABasicAnimationHostObject {
    superclass: CAPropertyAnimationHostObject,
    from_value: id,
    to_value: id,
    by_value: id,
}
impl_HostObject_with_superclass!(CABasicAnimationHostObject);

#[derive(Default)]
struct CAAnimationGroupHostObject {
    superclass: CAAnimationHostObject,
    animations: id, // NSArray<CAAnimation*>*
}
impl_HostObject_with_superclass!(CAAnimationGroupHostObject);

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

// CAAnimation is an abstract class.
@implementation CAAnimation: NSObject

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::<CAAnimationHostObject>::default();
    env.objc.alloc_object(this, host_object, &mut env.mem)
}

+ (id)animation {
    let object = msg![env; this new];
    autorelease(env, object)
}

- (id)init {
    let default_timing_function_name: id = get_static_str(env, kCAMediaTimingFunctionDefault);
    let default_timing_function: id = msg_class![env; CAMediaTimingFunction functionWithName: default_timing_function_name];
    () = msg![env; this setTimingFunction: default_timing_function];
    this
}

- (())setRemovedOnCompletion:(bool)removed_on_completion {
    log_dbg!("[(CAAnimation*){:?} setRemovedOnCompletion:{:?}]", this, removed_on_completion);
    env.objc.borrow_mut::<CAAnimationHostObject>(this).removed_on_completion = removed_on_completion;
}
- (bool)isRemovedOnCompletion {
    env.objc.borrow::<CAAnimationHostObject>(this).removed_on_completion
}

- (())setDelegate:(id)delegate { // CAAnimationDelegate*
    log_dbg!("[(CAAnimation*){:?} setDelegate:{:?}]", this, delegate);
    retain(env, delegate);
    let old = std::mem::replace(&mut env.objc.borrow_mut::<CAAnimationHostObject>(this).delegate, delegate);
    release(env, old);
}
- (id)delegate {
    env.objc.borrow::<CAAnimationHostObject>(this).delegate
}

- (())setTimingFunction:(id)timingFunction { // CAMediaTimingFunction*
    log_dbg!("[(CAAnimation*){:?} setTimingFunction:{:?}]", this, timingFunction);
    retain(env, timingFunction);
    let old = std::mem::replace(&mut env.objc.borrow_mut::<CAAnimationHostObject>(this).timing_function, timingFunction);
    release(env, old);
}
- (id)timingFunction {
    env.objc.borrow::<CAAnimationHostObject>(this).timing_function
}

// CAMediaTiming protocol implementation
- (())setAutoreverses:(bool)autoreverses {
    log_dbg!("[(CAAnimation*){:?} setAutoreverses:{:?}]", this, autoreverses);
    env.objc.borrow_mut::<CAAnimationHostObject>(this).autoreverses = autoreverses;
}
- (bool)autoreverses {
    env.objc.borrow::<CAAnimationHostObject>(this).autoreverses
}

- (())setRepeatCount:(f32)repeatCount {
    log_dbg!("[(CAAnimation*){:?} setRepeatCount:{:?}]", this, repeatCount);
    env.objc.borrow_mut::<CAAnimationHostObject>(this).repeat_count = repeatCount;
}
- (f32)repeatCount {
    env.objc.borrow::<CAAnimationHostObject>(this).repeat_count
}

- (())setBeginTime:(CFTimeInterval)beginTime {
    log_dbg!("[(CAAnimation*){:?} setBeginTime:{:?}]", this, beginTime);
    env.objc.borrow_mut::<CAAnimationHostObject>(this).begin_time = beginTime;
}
- (CFTimeInterval)beginTime {
    env.objc.borrow::<CAAnimationHostObject>(this).begin_time
}

- (())setDuration:(CFTimeInterval)duration {
    log_dbg!("[(CAAnimation*){:?} setDuration:{:?}]", this, duration);
    env.objc.borrow_mut::<CAAnimationHostObject>(this).duration = duration;
}
- (CFTimeInterval)duration {
    env.objc.borrow::<CAAnimationHostObject>(this).duration
}

- (())setFillMode:(CAMediaTimingFillMode)fill_mode {
    let fill_mode_str = to_rust_string(env, fill_mode);
    log_dbg!("[(CAAnimation*){:?} setFillMode:{:?} ({})]", this, fill_mode, fill_mode_str);
    let fill_mode_str = match &*fill_mode_str {
        kCAFillModeBackwards => kCAFillModeBackwards,
        kCAFillModeBoth => kCAFillModeBoth,
        kCAFillModeForwards => kCAFillModeForwards ,
        kCAFillModeRemoved => kCAFillModeRemoved ,
        _ => panic!("Unknown fill mode \"{}\"", fill_mode_str)
    };
    env.objc.borrow_mut::<CAAnimationHostObject>(this).fill_mode = fill_mode_str;
}
- (CAMediaTimingFillMode)fillMode {
    let fill_mode = env.objc.borrow::<CAAnimationHostObject>(this).fill_mode;
    get_static_str(env, fill_mode)
}

- (())dealloc {
    let &CAAnimationHostObject { delegate, timing_function, .. } = env.objc.borrow(this);
    if delegate != nil {
        release(env, delegate);
    }
    if timing_function != nil {
        release(env, timing_function);
    }

    env.objc.dealloc_object(this, &mut env.mem)
}

@end


@implementation CAPropertyAnimation: CAAnimation

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::<CAPropertyAnimationHostObject>::default();
    env.objc.alloc_object(this, host_object, &mut env.mem)
}

+ (id)animationWithKeyPath:(id)path { // NSString*
    let object = msg![env; this new];
    log_dbg!("[CAPropertyAnimation animationWithKeyPath:{:?} ({:?})] -> {:?}", path, to_rust_string(env, path), object);
    () = msg![env; object setKeyPath:path];
    autorelease(env, object)
}

- (())setKeyPath:(id)path { // NSString*
    log_dbg!("[(CAPropertyAnimation*){:?} setKeyPath:{:?} ({:?})]", this, path, to_rust_string(env, path));
    let path_copy: id = msg![env; path copy];
    let old = std::mem::replace(&mut env.objc.borrow_mut::<CAPropertyAnimationHostObject>(this).key_path, path_copy);
    release(env, old);
}
- (id)keyPath {
    env.objc.borrow::<CAPropertyAnimationHostObject>(this).key_path
}

- (())setAdditive:(bool)value {
    env.objc.borrow_mut::<CAPropertyAnimationHostObject>(this).additive = value;
}
- (bool)isAdditive {
    env.objc.borrow::<CAPropertyAnimationHostObject>(this).additive
}
- (())setCumulative:(bool)value {
    env.objc.borrow_mut::<CAPropertyAnimationHostObject>(this).cumulative = value;
}
- (bool)isCumulative {
    env.objc.borrow::<CAPropertyAnimationHostObject>(this).cumulative
}

- (())dealloc {
    let &CAPropertyAnimationHostObject { key_path, .. } = env.objc.borrow(this);
    if key_path != nil {
        release(env, key_path);
    }

    msg_super![env; this dealloc]
}

@end


@implementation CAKeyframeAnimation: CAPropertyAnimation

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::<CAKeyframeAnimationHostObject>::default();
    env.objc.alloc_object(this, host_object, &mut env.mem)
}

- (())setValues:(id)values {
    let copy = msg![env; values copy];
    let old = std::mem::replace(&mut env.objc.borrow_mut::<CAKeyframeAnimationHostObject>(this).values, copy);
    release(env, old);
}
- (id)values {
    env.objc.borrow::<CAKeyframeAnimationHostObject>(this).values
}

- (())setKeyTimes:(id)times {
    let copy = msg![env; times copy];
    let old = std::mem::replace(&mut env.objc.borrow_mut::<CAKeyframeAnimationHostObject>(this).key_times, copy);
    release(env, old);
}
- (id)keyTimes {
    env.objc.borrow::<CAKeyframeAnimationHostObject>(this).key_times
}

- (())setTimingFunctions:(id)functions {
    let copy = msg![env; functions copy];
    let old = std::mem::replace(&mut env.objc.borrow_mut::<CAKeyframeAnimationHostObject>(this).timing_functions, copy);
    release(env, old);
}
- (id)timingFunctions {
    env.objc.borrow::<CAKeyframeAnimationHostObject>(this).timing_functions
}

- (())setPath:(id)path {
    retain(env, path);
    let old = std::mem::replace(&mut env.objc.borrow_mut::<CAKeyframeAnimationHostObject>(this).path, path);
    release(env, old);
}
- (id)path {
    env.objc.borrow::<CAKeyframeAnimationHostObject>(this).path
}

- (())setCalculationMode:(id)mode {
    let copy = msg![env; mode copy];
    let old = std::mem::replace(&mut env.objc.borrow_mut::<CAKeyframeAnimationHostObject>(this).calculation_mode, copy);
    release(env, old);
}
- (id)calculationMode {
    let mode = env.objc.borrow::<CAKeyframeAnimationHostObject>(this).calculation_mode;
    if mode == nil { get_static_str(env, kCAAnimationLinear) } else { mode }
}

- (())dealloc {
    let &CAKeyframeAnimationHostObject { values, key_times, timing_functions, path, calculation_mode, .. } = env.objc.borrow(this);
    for value in [values, key_times, timing_functions, calculation_mode] {
        release(env, value);
    }
    release(env, path);
    msg_super![env; this dealloc]
}

@end

@implementation CABasicAnimation: CAPropertyAnimation

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::<CABasicAnimationHostObject>::default();
    env.objc.alloc_object(this, host_object, &mut env.mem)
}

- (())setFromValue:(id)value {
    log_dbg!("[(CABasicAnimation*){:?} setFromValue:{:?}]", this, value);
    env.objc.borrow_mut::<CABasicAnimationHostObject>(this).from_value = value;
    retain(env, value);
}
- (id)fromValue {
    env.objc.borrow::<CABasicAnimationHostObject>(this).from_value
}

- (())setToValue:(id)value {
    log_dbg!("[(CABasicAnimation*){:?} setToValue:{:?}]", this, value);
    env.objc.borrow_mut::<CABasicAnimationHostObject>(this).to_value = value;
    retain(env, value);
}
- (id)toValue {
    env.objc.borrow::<CABasicAnimationHostObject>(this).to_value
}

- (())setByValue:(id)value {
    log_dbg!("[(CABasicAnimation*){:?} setByValue:{:?}]", this, value);
    env.objc.borrow_mut::<CABasicAnimationHostObject>(this).by_value = value;
    retain(env, value);
}
- (id)byValue {
    env.objc.borrow::<CABasicAnimationHostObject>(this).by_value
}

- (())dealloc {
    let &CABasicAnimationHostObject { from_value, to_value, .. } = env.objc.borrow(this);
    if from_value != nil {
        release(env, from_value);
    }
    if to_value != nil {
        release(env, to_value);
    }

    msg_super![env; this dealloc]
}

@end


// Runs several animations on a shared timeline: the children's beginTime is
// relative to the group's, and the group's own timing (duration, repeat,
// timing function, fill mode) bounds them. See animation.rs.
@implementation CAAnimationGroup: CAAnimation

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::<CAAnimationGroupHostObject>::default();
    env.objc.alloc_object(this, host_object, &mut env.mem)
}

- (())setAnimations:(id)animations { // NSArray<CAAnimation*>*
    log_dbg!("[(CAAnimationGroup*){:?} setAnimations:{:?}]", this, animations);
    let copy: id = if animations == nil { nil } else { msg![env; animations copy] };
    let old = std::mem::replace(&mut env.objc.borrow_mut::<CAAnimationGroupHostObject>(this).animations, copy);
    release(env, old);
}
- (id)animations {
    env.objc.borrow::<CAAnimationGroupHostObject>(this).animations
}

- (())dealloc {
    let animations = env.objc.borrow::<CAAnimationGroupHostObject>(this).animations;
    release(env, animations);
    msg_super![env; this dealloc]
}

@end


@implementation CATransition : CAAnimation

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::<CABasicAnimationHostObject>::default();
    env.objc.alloc_object(this, host_object, &mut env.mem)
}

- (())setType:(CATransitionType)transitionType {
    todo_objc_setter!(this, to_rust_string(env, transitionType));
}

- (())setSubtype:(CATransitionSubtype)subtype {
    if subtype == nil {
        todo_objc_setter!(this, "nil");
    } else {
        todo_objc_setter!(this, to_rust_string(env, subtype));
    }
}

@end

};

pub(super) fn reset_animation(env: &mut Environment, animation: id) {
    let state = env.objc.borrow_mut::<CAAnimationHostObject>(animation);
    state.started_at = None;
    state.finished = false;
}

pub(super) fn mark_finished(env: &mut Environment, animation: id) -> bool {
    let state = env.objc.borrow_mut::<CAAnimationHostObject>(animation);
    !std::mem::replace(&mut state.finished, true)
}

pub fn get_animation_start_time(
    env: &mut Environment,
    animation: id,
) -> &mut Option<CFTimeInterval> {
    &mut env
        .objc
        .borrow_mut::<CAAnimationHostObject>(animation)
        .started_at
}
