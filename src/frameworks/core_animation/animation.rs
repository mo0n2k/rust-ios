/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Functions, traits, and all kinds of things to assist with bridging the gap
//! between guest and host when it comes to animations in Core Animation.
//! Based in Apple's documented behavior for Core Animation, although not an
//! exact match.
//! References:
//! - Core Animation Programming Guide
//!   <https://developer.apple.com/library/archive/documentation/Cocoa/Conceptual/CoreAnimation_guide/Introduction/Introduction.html>
//! - List of Animatable properties
//!   <https://developer.apple.com/library/archive/documentation/Cocoa/Conceptual/CoreAnimation_guide/AnimatableProperties/AnimatableProperties.html#//apple_ref/doc/uid/TP40004514-CH11-SW2>
//! - Animation timing behavior, layers' local time, autoreverses, etc.
//!   <https://developer.apple.com/library/archive/documentation/Cocoa/Conceptual/CoreAnimation_guide/AdvancedAnimationTricks/AdvancedAnimationTricks.html>
//! - Algorithm for choosing interpolation values
//!   <https://developer.apple.com/documentation/quartzcore/cabasicanimation?language=objc>
use std::f32::consts::PI;
use std::ops::Sub;

use crate::frameworks::core_animation::ca_animation::{
    get_animation_start_time, kCAAnimationDiscrete, kCAFillModeBackwards, kCAFillModeBoth,
    kCAFillModeForwards, CAMediaTimingFillMode,
};
use crate::frameworks::core_animation::ca_layer::remove_anonymous_animation;
use crate::frameworks::core_animation::{ca_layer::CALayerHostObject, CACurrentMediaTime};
use crate::frameworks::core_foundation::time::CFTimeInterval;
use crate::frameworks::core_graphics::cg_affine_transform::CGAffineTransform;
use crate::frameworks::core_graphics::cg_color::CGColorHostObject;
use crate::frameworks::core_graphics::cg_path::Path;
use crate::frameworks::foundation::ns_string::{from_rust_string, to_rust_string};
use crate::objc::{id, msg, nil, release, retain};
use crate::Environment;

// Return the segment start and local progress. Missing key times are
// evenly spaced. Discrete animations hold each value for a full interval.
fn segment(count: u32, times: &[f32], discrete: bool, progress: f32) -> (u32, f32) {
    let p = progress.clamp(0.0, 1.0);
    if times.len() == count as usize && times.windows(2).all(|w| w[0] <= w[1]) {
        let i = times.partition_point(|&t| t <= p).saturating_sub(1);
        if discrete || i + 1 == times.len() || p <= times[i] {
            return (i as u32, 0.0);
        }
        return (i as u32, (p - times[i]) / (times[i + 1] - times[i]));
    }
    if discrete {
        return (((p * count as f32) as u32).min(count - 1), 0.0);
    }
    let index = p * (count - 1) as f32;
    (index as u32, index.fract())
}

fn keyframe_values(
    env: &mut Environment,
    animation: id,
    progress: f32,
    presentation: &mut CALayerHostObject,
) -> Option<(id, id, id, f32)> {
    let path: id = msg![env; animation path];
    let values: id = msg![env; animation values];
    let count: u32 = if path != nil {
        env.objc.borrow::<Path>(path).count()
    } else {
        msg![env; values count]
    };
    if count == 0 {
        return None;
    }
    let mode: id = msg![env; animation calculationMode];
    // Approximate paced and cubic modes with linear interpolation.
    let discrete = to_rust_string(env, mode) == kCAAnimationDiscrete;
    let times: id = msg![env; animation keyTimes];
    let n: u32 = msg![env; times count];
    let mut key_times = Vec::new();
    if n == count {
        for i in 0..n {
            let time: id = msg![env; times objectAtIndex:i];
            let t: f32 = msg![env; time floatValue];
            key_times.push(t);
        }
    }
    let (i, mut t) = segment(count, &key_times, discrete, progress);
    let functions: id = msg![env; animation timingFunctions];
    let n: u32 = msg![env; functions count];
    if i < n && t > 0.0 {
        let f: id = msg![env; functions objectAtIndex:i];
        t = msg![env; f _solveForInput:t];
    }
    if path != nil {
        let key: id = msg![env; animation keyPath];
        if key != nil && to_rust_string(env, key) == "position" {
            if let Some(point) = env.objc.borrow::<Path>(path).sample(i, t) {
                presentation.position = if msg![env; animation isAdditive] {
                    presentation.position + point
                } else {
                    point
                };
            }
        }
        return None;
    }
    let from: id = msg![env; values objectAtIndex:i];
    if discrete || i + 1 >= count {
        return Some((from, from, nil, 0.0));
    }
    let next = i + 1;
    let to: id = msg![env; values objectAtIndex:next];
    Some((from, to, nil, t))
}

#[derive(Default)]
pub struct State {
    started_animations: Vec<id>,
    finished_animations: Vec<(id, id, bool, bool, Option<String>)>,
}
impl State {
    pub fn create_presentation_layer(
        &mut self,
        env: &mut Environment,
        layer: id,
    ) -> CALayerHostObject {
        // Clone given layer
        let original = env.objc.borrow::<CALayerHostObject>(layer);
        let mut presentation = original.clone();

        // Loop over all animations and set the presentation layer's values
        let named_animations: Vec<(Option<String>, id)> = presentation
            .animations
            .iter()
            .map(|(key, anim)| (Some(key.clone()), *anim))
            .collect();
        let anonymous_animations: Vec<(Option<String>, id)> = presentation
            .anonymous_animations
            .iter()
            .map(|anim| (None, *anim))
            .collect();

        for (key, animation) in
            Iterator::chain(named_animations.iter(), anonymous_animations.iter())
        {
            let animation = *animation;

            let fill_mode: CAMediaTimingFillMode = msg![env; animation fillMode];
            let fill_mode = to_rust_string(env, fill_mode);

            // TODO: Convert to local time
            let current_time = CACurrentMediaTime(env);
            let begin_time: CFTimeInterval = msg![env; animation beginTime];
            let start_time = get_animation_start_time(env, animation);

            if current_time >= begin_time {
                if start_time.is_none() {
                    // Animation started but isn't marked as such
                    start_time.replace(current_time);
                    self.started_animations.push(animation);
                }
            } else if fill_mode != kCAFillModeBackwards && fill_mode != kCAFillModeBoth {
                continue;
            }

            let effective_begin_time = start_time.unwrap_or(begin_time);

            if let Some(key) = key {
                log_dbg!(
                    "Animate CALayer {:?} animation {} {:?}",
                    layer,
                    key,
                    animation
                );
            } else {
                log_dbg!("Animate CALayer {:?} animation {:?}", layer, animation);
            }

            let repeat_count: f32 = msg![env; animation repeatCount];
            assert!(repeat_count >= 0.0);
            // Setting [repeatCount] to greatestFiniteMagnitude will cause
            // the animation to repeat forever.
            let effective_repeat_count = if repeat_count == f32::MAX {
                f32::INFINITY
            } else if repeat_count == 0.0 {
                1.0
            } else {
                repeat_count
            };

            let duration: CFTimeInterval = msg![env; animation duration];
            let duration = if duration > 0.0 {
                duration
            } else {
                DEFAULT_DURATION
            };
            let current_repeat = (((current_time - effective_begin_time).max(0.0) / duration)
                as f32)
                .min(effective_repeat_count);

            let mut progress = current_repeat.fract();
            if current_repeat >= effective_repeat_count && progress == 0.0 {
                progress = 1.0;
            }

            let autoreverses: bool = msg![env; animation autoreverses];
            if autoreverses {
                // From the docs:
                // Setting the repeat count to a whole number (such as 1.0) for
                // an autoreversing animation causes the animation to stop on
                // its starting value.
                // Adding an extra half step (such as a repeat count of 1.5)
                // causes the animation to stop on its end value
                progress = ((progress * 2.0 - 1.0).abs() - 1.0).abs();
            }

            let timing_function: id = msg![env; animation timingFunction];
            let interpolation_amount: f32 =
                if timing_function == nil || progress == 0.0 || progress == 1.0 {
                    progress
                } else {
                    msg![env; timing_function _solveForInput: progress]
                };

            if current_repeat >= effective_repeat_count {
                let removed_on_completion: bool = msg![env; animation isRemovedOnCompletion];
                if super::ca_animation::mark_finished(env, animation) {
                    self.finished_animations.push((
                        layer,
                        animation,
                        true,
                        removed_on_completion,
                        key.to_owned(),
                    ));
                }
                if fill_mode != kCAFillModeForwards && fill_mode != kCAFillModeBoth {
                    continue;
                }
            }

            apply_animation(
                env,
                animation,
                interpolation_amount,
                duration,
                &mut presentation,
            );
        }

        presentation
    }

    pub fn update_started_and_finished_animations(self, env: &mut Environment) {
        // Delegate methods may remove or replace animations, including other
        // pending callbacks. Hold the participants until delivery is complete.
        for &(layer, animation, ..) in &self.finished_animations {
            retain(env, layer);
            retain(env, animation);
        }
        for &animation in &self.started_animations {
            retain(env, animation);
        }
        for animation in self.started_animations {
            let delegate = msg![env; animation delegate];
            let sel = env
                .objc
                .register_host_selector("animationDidStart:".into(), &mut env.mem);
            if delegate != nil && msg![env; delegate respondsToSelector:sel] {
                () = msg![env; delegate animationDidStart: animation];
            }
            release(env, animation);
        }

        for (layer, animation, finished, removed_on_completion, key) in self.finished_animations {
            let delegate = msg![env; animation delegate];
            let sel = env
                .objc
                .register_host_selector("animationDidStop:finished:".into(), &mut env.mem);
            if delegate != nil && msg![env; delegate respondsToSelector:sel] {
                () = msg![env; delegate animationDidStop: animation finished: finished];
            }

            if removed_on_completion {
                if let Some(key) = key {
                    if env
                        .objc
                        .borrow::<CALayerHostObject>(layer)
                        .animations
                        .get(&key)
                        == Some(&animation)
                    {
                        let key = from_rust_string(env, key);
                        () = msg![env; layer removeAnimationForKey: key];
                    }
                } else {
                    remove_anonymous_animation(env, layer, animation);
                }
            }

            release(env, animation);
            release(env, layer);
        }
    }
}

/// Default animation duration used by Core Animation when `duration` is 0.
const DEFAULT_DURATION: CFTimeInterval = 0.25;

/// Progress (before the timing function) of an animation `local_time` seconds
/// after its begin time, honouring `repeatCount`, `autoreverses` and fill
/// modes. Returns `None` if the animation has no effect at that time.
fn child_progress(
    local_time: CFTimeInterval,
    duration: CFTimeInterval,
    repeat_count: f32,
    autoreverses: bool,
    fill_mode: &str,
) -> Option<f32> {
    let fills_backwards = fill_mode == kCAFillModeBackwards || fill_mode == kCAFillModeBoth;
    let fills_forwards = fill_mode == kCAFillModeForwards || fill_mode == kCAFillModeBoth;
    if local_time < 0.0 && !fills_backwards {
        return None;
    }
    let repeat_count = if repeat_count == f32::MAX {
        f32::INFINITY
    } else if repeat_count <= 0.0 || repeat_count.is_nan() {
        1.0
    } else {
        repeat_count
    };
    let current_repeat = ((local_time.max(0.0) / duration) as f32).min(repeat_count);
    let finished = current_repeat >= repeat_count;
    if finished && !fills_forwards {
        return None;
    }
    let mut progress = current_repeat.fract();
    if finished && progress == 0.0 {
        progress = 1.0;
    }
    if autoreverses {
        progress = ((progress * 2.0 - 1.0).abs() - 1.0).abs();
    }
    Some(progress)
}

/// Apply the children of a `CAAnimationGroup`. `group_time` is the time in
/// seconds since the start of the group's current iteration. Children's
/// `beginTime` is relative to the group.
fn apply_group(
    env: &mut Environment,
    group: id,
    group_time: CFTimeInterval,
    presentation: &mut CALayerHostObject,
) {
    let animations: id = msg![env; group animations];
    if animations == nil {
        return;
    }
    let count: u32 = msg![env; animations count];
    for i in 0..count {
        let child: id = msg![env; animations objectAtIndex:i];
        let begin_time: CFTimeInterval = msg![env; child beginTime];
        let duration: CFTimeInterval = msg![env; child duration];
        let duration = if duration > 0.0 {
            duration
        } else {
            DEFAULT_DURATION
        };
        let repeat_count: f32 = msg![env; child repeatCount];
        let autoreverses: bool = msg![env; child autoreverses];
        let fill_mode: CAMediaTimingFillMode = msg![env; child fillMode];
        let fill_mode = to_rust_string(env, fill_mode);
        let Some(progress) = child_progress(
            group_time - begin_time,
            duration,
            repeat_count,
            autoreverses,
            &fill_mode,
        ) else {
            continue;
        };
        let timing_function: id = msg![env; child timingFunction];
        let amount = if timing_function == nil || progress == 0.0 || progress == 1.0 {
            progress
        } else {
            msg![env; timing_function _solveForInput: progress]
        };
        apply_animation(env, child, amount, duration, presentation);
    }
}

/// Apply one animation, at the given (timing-function-adjusted) progress, to
/// the presentation layer. `duration` is the effective duration and is only
/// used to map a group's progress onto its children's timelines.
fn apply_animation(
    env: &mut Environment,
    animation: id,
    interpolation_amount: f32,
    duration: CFTimeInterval,
    presentation: &mut CALayerHostObject,
) {
    let group = env.objc.get_known_class("CAAnimationGroup", &mut env.mem);
    if msg![env; animation isKindOfClass:group] {
        let group_time = interpolation_amount as CFTimeInterval * duration;
        apply_group(env, animation, group_time, presentation);
        return;
    }
    let keyframe = env
        .objc
        .get_known_class("CAKeyframeAnimation", &mut env.mem);
    let basic = env.objc.get_known_class("CABasicAnimation", &mut env.mem);
    let (from_value, to_value, by_value, interpolation_amount) = if msg![env; animation isKindOfClass:keyframe]
    {
        let Some(sample) = keyframe_values(env, animation, interpolation_amount, presentation)
        else {
            return;
        };
        sample
    } else if msg![env; animation isKindOfClass:basic] {
        (
            msg![env; animation fromValue],
            msg![env; animation toValue],
            msg![env; animation byValue],
            interpolation_amount,
        )
    } else {
        return;
    };
    if from_value == nil && to_value == nil && by_value == nil {
        return;
    }

    // Update values only in the presentation layer
    let key_path: id = msg![env; animation keyPath];
    if key_path == nil {
        return;
    }
    let key_path = to_rust_string(env, key_path);
    // Only these properties are animatable
    // TODO: Implement for all properties
    match &*key_path {
        // Not a real Core Animation key: only -[CALayer setAffineTransform:]
        // uses it, always with a from and a to value.
        "affineTransform" => {
            if from_value != nil && to_value != nil {
                let from = msg![env; from_value CGAffineTransformValue];
                let to = msg![env; to_value CGAffineTransformValue];
                presentation.affine_transform =
                    interpolate_transform(from, to, interpolation_amount);
            }
        }
        "anchorPoint" => {
            let from_value = id_as_option(from_value).map(|obj| msg![env; obj CGPointValue]);
            let to_value = id_as_option(to_value).map(|obj| msg![env; obj CGPointValue]);
            let by_value = id_as_option(by_value).map(|obj| msg![env; obj CGPointValue]);
            let (from_value, by_value) = get_from_and_by_values(
                Some(presentation.anchor_point),
                from_value,
                to_value,
                by_value,
            );
            presentation.anchor_point = from_value + by_value * interpolation_amount;
        }
        "backgroundColor" => {
            let from_value =
                id_as_option(from_value).map(|obj| *env.objc.borrow::<CGColorHostObject>(obj));
            let to_value =
                id_as_option(to_value).map(|obj| *env.objc.borrow::<CGColorHostObject>(obj));
            let by_value =
                id_as_option(by_value).map(|obj| *env.objc.borrow::<CGColorHostObject>(obj));
            let (from_value, by_value) = get_from_and_by_values(
                presentation.background_color,
                from_value,
                to_value,
                by_value,
            );
            presentation.background_color = Some(from_value + by_value * interpolation_amount)
        }
        "bounds" => {
            let from_value = id_as_option(from_value).map(|obj| msg![env; obj CGRectValue]);
            let to_value = id_as_option(to_value).map(|obj| msg![env; obj CGRectValue]);
            let by_value = id_as_option(by_value).map(|obj| msg![env; obj CGRectValue]);
            let (from_value, by_value) =
                get_from_and_by_values(Some(presentation.bounds), from_value, to_value, by_value);
            presentation.bounds = from_value + by_value * interpolation_amount;
        }
        "cornerRadius" => {
            let from_value = id_as_option(from_value).map(|obj| msg![env; obj floatValue]);
            let to_value = id_as_option(to_value).map(|obj| msg![env; obj floatValue]);
            let by_value = id_as_option(by_value).map(|obj| msg![env; obj floatValue]);
            let (from_value, by_value) = get_from_and_by_values(
                Some(presentation.corner_radius),
                from_value,
                to_value,
                by_value,
            );
            presentation.corner_radius = from_value + by_value * interpolation_amount;
        }
        "hidden" => {
            let from_value = id_as_option(from_value)
                .map(|obj| msg![env; obj boolValue])
                .map(|val: bool| val as i32 as f32);
            let to_value = id_as_option(to_value)
                .map(|obj| msg![env; obj boolValue])
                .map(|val: bool| val as i32 as f32);
            let by_value = id_as_option(by_value)
                .map(|obj| msg![env; obj boolValue])
                .map(|val: bool| val as i32 as f32);
            let (from_value, by_value) = get_from_and_by_values(
                Some(presentation.hidden as i32 as f32),
                from_value,
                to_value,
                by_value,
            );
            presentation.hidden = (from_value + by_value * interpolation_amount) > 0.5;
        }
        "opacity" => {
            let from_value = id_as_option(from_value).map(|obj| msg![env; obj floatValue]);
            let to_value = id_as_option(to_value).map(|obj| msg![env; obj floatValue]);
            let by_value = id_as_option(by_value).map(|obj| msg![env; obj floatValue]);
            let (from_value, by_value) =
                get_from_and_by_values(Some(presentation.opacity), from_value, to_value, by_value);
            presentation.opacity = from_value + by_value * interpolation_amount;
        }
        "position" => {
            let from_value = id_as_option(from_value).map(|obj| msg![env; obj CGPointValue]);
            let to_value = id_as_option(to_value).map(|obj| msg![env; obj CGPointValue]);
            let by_value = id_as_option(by_value).map(|obj| msg![env; obj CGPointValue]);
            let (from_value, by_value) =
                get_from_and_by_values(Some(presentation.position), from_value, to_value, by_value);
            presentation.position = from_value + by_value * interpolation_amount;
        }
        "position.x"
        | "position.y"
        | "transform.translation.y"
        | "transform.rotation.z"
        | "transform.scale.x"
        | "transform.scale.y" => {
            let transform = presentation.affine_transform;
            let current = match &*key_path {
                "position.x" => presentation.position.x,
                "position.y" => presentation.position.y,
                "transform.translation.y" => transform.ty,
                "transform.rotation.z" => transform.b.atan2(transform.a),
                "transform.scale.x" => transform.a.hypot(transform.b),
                _ => transform.c.hypot(transform.d),
            };
            let additive: bool = msg![env; animation isAdditive];
            let base = if additive { 0.0 } else { current };
            let from = id_as_option(from_value).map(|v| msg![env; v floatValue]);
            let to = id_as_option(to_value).map(|v| msg![env; v floatValue]);
            let by = id_as_option(by_value).map(|v| msg![env; v floatValue]);
            let (from, by) = get_from_and_by_values(Some(base), from, to, by);
            let value = from + by * interpolation_amount + if additive { current } else { 0.0 };
            match &*key_path {
                "position.x" => presentation.position.x = value,
                "position.y" => presentation.position.y = value,
                "transform.translation.y" => presentation.affine_transform.ty = value,
                "transform.rotation.z" => {
                    presentation.affine_transform = transform.rotate(value - current)
                }
                "transform.scale.x" if current != 0.0 => {
                    presentation.affine_transform = transform.scale(value / current, 1.0)
                }
                "transform.scale.y" if current != 0.0 => {
                    presentation.affine_transform = transform.scale(1.0, value / current)
                }
                _ => {}
            }
        }
        _ => log_dbg!("Unsupported animation key {}", key_path),
    }
}

/// Blend two transforms like Core Animation does: turn the short way round and
/// scale separately, so that a half turn doesn't shrink to nothing midway.
fn interpolate_transform(
    from: CGAffineTransform,
    to: CGAffineTransform,
    amount: f32,
) -> CGAffineTransform {
    // (angle, x scale, y scale, shear)
    fn split(t: CGAffineTransform) -> (f32, f32, f32, f32) {
        let (a, b, c, d) = (t.a, t.b, t.c, t.d);
        let sx = a.hypot(b);
        if sx == 0.0 {
            return (0.0, 0.0, c.hypot(d), 0.0);
        }
        let (cos, sin) = (a / sx, b / sx);
        (b.atan2(a), sx, d * cos - c * sin, c * cos + d * sin)
    }
    let mix = |a: f32, b: f32| a + (b - a) * amount;
    let (from_angle, from_sx, from_sy, from_shear) = split(from);
    let (to_angle, to_sx, to_sy, to_shear) = split(to);
    let turn = (to_angle - from_angle + PI).rem_euclid(2.0 * PI) - PI;
    let (sin, cos) = (from_angle + turn * amount).sin_cos();
    let (sx, sy) = (mix(from_sx, to_sx), mix(from_sy, to_sy));
    let shear = mix(from_shear, to_shear);
    CGAffineTransform {
        a: sx * cos,
        b: sx * sin,
        c: shear * cos - sy * sin,
        d: shear * sin + sy * cos,
        tx: mix(from.tx, to.tx),
        ty: mix(from.ty, to.ty),
    }
}

fn get_from_and_by_values<T>(
    current_value: Option<T>,
    from_value: Option<T>,
    to_value: Option<T>,
    by_value: Option<T>,
) -> (T, T)
where
    T: Copy + Sub<Output = T>,
{
    if from_value.is_some() && to_value.is_some() && by_value.is_some() {
        panic!("Cannot specify all three of fromValue, toValue, and byValue");
    } else if let (Some(from_value), Some(to_value)) = (from_value, to_value) {
        let by_value = to_value - from_value.to_owned();
        (from_value, by_value)
    } else if let (Some(from_value), Some(by_value)) = (from_value, by_value) {
        (from_value.to_owned(), by_value.to_owned())
    } else if let (Some(to_value), Some(by_value)) = (to_value, by_value) {
        let from_value = to_value - by_value;
        (from_value, by_value.to_owned())
    } else if let Some(from_value) = from_value {
        let by_value = current_value.unwrap() - from_value;
        (from_value.to_owned(), by_value)
    } else if let Some(to_value) = to_value {
        let from_value = current_value.unwrap();
        let by_value = to_value - from_value;
        (from_value.to_owned(), by_value)
    } else if let Some(by_value) = by_value {
        let from_value = current_value.unwrap();
        (from_value.to_owned(), by_value.to_owned())
    } else {
        // TODO: All properties are nil. Interpolates between the previous
        // value of keyPath in the target layer’s presentation layer and the
        // current value of keyPath in the target layer’s presentation layer.
        unimplemented!()
    }
}

fn id_as_option(value: id) -> Option<id> {
    if value == nil {
        None
    } else {
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::{child_progress, interpolate_transform, segment, CGAffineTransform};

    #[test]
    fn transform_blend() {
        let same = |t: CGAffineTransform, want: [f32; 6]| {
            let got = [t.a, t.b, t.c, t.d, t.tx, t.ty];
            let near = got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-4);
            assert!(near, "{got:?} != {want:?}");
        };
        let t = |[a, b, c, d, tx, ty]: [f32; 6]| CGAffineTransform { a, b, c, d, tx, ty };
        // The ends are exact, with rotation, shear and a mirrored axis.
        let from = [0.5, 1.0, -2.0, 0.25, 3.0, 4.0];
        let to = [1.0, 0.0, 0.3, -1.0, 0.0, 60.0];
        same(interpolate_transform(t(from), t(to), 0.0), from);
        same(interpolate_transform(t(from), t(to), 1.0), to);
        // A quarter turn (the popup on a landscape screen) stays one.
        let quarter = [0.0, -1.0, 1.0, 0.0, 0.0, 0.0];
        let moved = [0.0, -1.0, 1.0, 0.0, 60.0, 0.0];
        same(
            interpolate_transform(t(quarter), t(moved), 0.5),
            [0.0, -1.0, 1.0, 0.0, 30.0, 0.0],
        );
    }

    #[test]
    fn group_child_progress() {
        // Halfway through a 1s child.
        assert_eq!(child_progress(0.5, 1.0, 0.0, false, "removed"), Some(0.5));
        // At the very end the final value is only kept when filling forwards.
        assert_eq!(child_progress(1.0, 1.0, 0.0, false, "removed"), None);
        assert_eq!(child_progress(1.0, 1.0, 0.0, false, "forwards"), Some(1.0));
        // Not started yet: only visible when filling backwards.
        assert_eq!(child_progress(-0.1, 1.0, 0.0, false, "removed"), None);
        assert_eq!(
            child_progress(-0.1, 1.0, 0.0, false, "backwards"),
            Some(0.0)
        );
        // Finished: only visible when filling forwards.
        assert_eq!(child_progress(2.0, 1.0, 0.0, false, "removed"), None);
        assert_eq!(child_progress(2.0, 1.0, 0.0, false, "both"), Some(1.0));
        // Repeats and autoreverse.
        assert_eq!(child_progress(1.25, 1.0, 2.0, false, "removed"), Some(0.25));
        assert_eq!(child_progress(0.75, 1.0, 0.0, true, "removed"), Some(0.5));
    }

    #[test]
    fn linear_segments() {
        assert_eq!(segment(1, &[], false, 0.5), (0, 0.0));
        assert_eq!(segment(3, &[], false, 0.75), (1, 0.5));
        assert_eq!(segment(3, &[0.0, 0.25, 1.0], false, 0.625), (1, 0.5));
        assert_eq!(segment(3, &[0.0, 0.0, 1.0], false, 0.0), (1, 0.0));
        assert_eq!(segment(3, &[0.0, 0.5, 1.0], false, 1.0), (2, 0.0));
    }

    #[test]
    fn discrete_intervals() {
        assert_eq!(segment(4, &[], true, 0.25), (1, 0.0));
        assert_eq!(segment(4, &[], true, 1.0), (3, 0.0));
        assert_eq!(segment(3, &[0.0, 0.1, 0.9], true, 0.8), (1, 0.0));
    }
}
