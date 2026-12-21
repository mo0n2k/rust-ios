/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Mutable Core Graphics paths for keyframe animations.

use super::{cg_affine_transform::CGAffineTransform, CGPoint};
use crate::dyld::{export_c_func, FunctionExports};
use crate::frameworks::core_foundation::CFTypeRef;
use crate::mem::ConstPtr;
use crate::objc::{objc_classes, release, retain, ClassExports, HostObject};
use crate::Environment;

pub const CLASSES: ClassExports = objc_classes! {
    (env, this, _cmd);
    @implementation _touchHLE_CGPath: NSObject
    @end
};

pub type CGPathRef = CFTypeRef;
type Transform = ConstPtr<CGAffineTransform>;

#[derive(Default)]
pub(crate) struct Path {
    current: Option<CGPoint>,
    segments: Vec<(CGPoint, Option<[CGPoint; 2]>, CGPoint)>,
}
impl HostObject for Path {}

impl Path {
    fn add(&mut self, controls: Option<[CGPoint; 2]>, end: CGPoint) {
        if let Some(start) = self.current.replace(end) {
            self.segments.push((start, controls, end));
        }
    }

    pub(crate) fn count(&self) -> u32 {
        self.segments.len() as u32 + u32::from(self.current.is_some())
    }

    pub(crate) fn sample(&self, index: u32, t: f32) -> Option<CGPoint> {
        let Some(&(start, controls, end)) = self.segments.get(index as usize) else {
            return self.current;
        };
        let u = 1.0 - t;
        Some(if let Some([a, b]) = controls {
            start * (u * u * u) + a * (3.0 * u * u * t) + b * (3.0 * u * t * t) + end * (t * t * t)
        } else {
            start * u + end * t
        })
    }
}

fn point(env: &Environment, transform: Transform, x: f32, y: f32) -> CGPoint {
    let p = CGPoint { x, y };
    if transform.is_null() {
        p
    } else {
        env.mem.read(transform).apply_to_point(p)
    }
}

fn CGPathCreateMutable(env: &mut Environment) -> CGPathRef {
    let class = env.objc.get_known_class("_touchHLE_CGPath", &mut env.mem);
    env.objc
        .alloc_object(class, Box::<Path>::default(), &mut env.mem)
}

fn CGPathMoveToPoint(env: &mut Environment, path: CGPathRef, m: Transform, x: f32, y: f32) {
    let p = point(env, m, x, y);
    env.objc.borrow_mut::<Path>(path).current = Some(p);
}

fn CGPathAddLineToPoint(env: &mut Environment, path: CGPathRef, m: Transform, x: f32, y: f32) {
    let end = point(env, m, x, y);
    env.objc.borrow_mut::<Path>(path).add(None, end);
}

fn CGPathAddCurveToPoint(
    env: &mut Environment,
    path: CGPathRef,
    m: Transform,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    x: f32,
    y: f32,
) {
    let controls = [point(env, m, x1, y1), point(env, m, x2, y2)];
    let end = point(env, m, x, y);
    env.objc.borrow_mut::<Path>(path).add(Some(controls), end);
}

fn CGPathRetain(env: &mut Environment, path: CGPathRef) -> CGPathRef {
    retain(env, path)
}

fn CGPathRelease(env: &mut Environment, path: CGPathRef) {
    release(env, path);
}

pub const FUNCTIONS: FunctionExports = &[
    export_c_func!(CGPathCreateMutable()),
    export_c_func!(CGPathMoveToPoint(_, _, _, _)),
    export_c_func!(CGPathAddLineToPoint(_, _, _, _)),
    export_c_func!(CGPathAddCurveToPoint(_, _, _, _, _, _, _, _)),
    export_c_func!(CGPathRetain(_)),
    export_c_func!(CGPathRelease(_)),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_line_and_cubic() {
        let p = |x, y| CGPoint { x, y };
        let mut path = Path::default();
        path.current = Some(p(0.0, 0.0));
        path.add(None, p(2.0, 0.0));
        path.add(Some([p(2.0, 4.0), p(4.0, 4.0)]), p(4.0, 0.0));
        assert_eq!(path.count(), 3);
        assert_eq!(path.sample(0, 0.5), Some(p(1.0, 0.0)));
        assert_eq!(path.sample(1, 0.5), Some(p(3.0, 3.0)));
        assert_eq!(path.sample(2, 0.0), Some(p(4.0, 0.0)));
    }
}
