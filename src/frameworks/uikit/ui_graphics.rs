/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `UIGraphics.h`

use crate::dyld::{export_c_func, FunctionExports};
use crate::frameworks::core_graphics::cg_context::{
    fill_rect_with_blend_mode, CGBlendMode, CGContextFillRect, CGContextRef, CGContextRelease, CGContextRetain,
};
use crate::frameworks::core_graphics::{CGRect
};
use crate::objc::nil;
use crate::Environment;

#[derive(Default)]
pub(super) struct State {
    pub(super) context_stack: Vec<CGContextRef>,
}

pub fn UIGraphicsPushContext(env: &mut Environment, context: CGContextRef) {
    CGContextRetain(env, context);
    env.framework_state
        .uikit
        .ui_graphics
        .context_stack
        .push(context);
}
pub fn UIGraphicsPopContext(env: &mut Environment) {
    let context = env.framework_state.uikit.ui_graphics.context_stack.pop();
    CGContextRelease(env, context.unwrap());
}
pub fn UIGraphicsGetCurrentContext(env: &mut Environment) -> CGContextRef {
    env.framework_state
        .uikit
        .ui_graphics
        .context_stack
        .last()
        .copied()
        .unwrap_or(nil)
}

pub fn UIRectFill(env: &mut Environment, rect: CGRect) {
    let context = UIGraphicsGetCurrentContext(env);
    if context != nil {
        CGContextFillRect(env, context, rect);
    }
}
pub fn UIRectFillUsingBlendMode(env: &mut Environment, rect: CGRect, blend_mode: CGBlendMode) {
    let context = UIGraphicsGetCurrentContext(env);
    if context != nil {
        fill_rect_with_blend_mode(env, context, rect, blend_mode);
    }
}

pub const FUNCTIONS: FunctionExports = &[
    export_c_func!(UIRectFill(_)),
    export_c_func!(UIRectFillUsingBlendMode(_, _)),
    export_c_func!(UIGraphicsPushContext(_)),
    export_c_func!(UIGraphicsPopContext()),
    export_c_func!(UIGraphicsGetCurrentContext()),
];
