/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `NSAssertionHandler`, used by the `NSAssert`/`NSCAssert` family of macros.
//!
//! Apple's handler logs the failure and raises an
//! `NSInternalInconsistencyException`. Raising Objective-C exceptions from
//! host code isn't supported yet, so we log the same message and then stop,
//! which is what happens on a real device when nothing catches the exception.

use super::ns_string::{to_rust_string, with_format};
use super::NSInteger;
use crate::objc::{autorelease, id, msg, nil, objc_classes, Class, ClassExports, SEL};
use crate::Environment;

fn string_or_null(env: &mut Environment, string: id) -> String {
    if string == nil {
        "(null)".to_string()
    } else {
        to_rust_string(env, string).to_string()
    }
}

fn assertion_failed(
    env: &mut Environment,
    location: String,
    file: id,
    line: NSInteger,
    message: String,
) -> ! {
    let file = string_or_null(env, file);
    log!("*** Assertion failure in {}, {}:{}", location, file, line);
    panic!(
        "Terminating app due to uncaught exception 'NSInternalInconsistencyException', reason: '{}'",
        message
    );
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation NSAssertionHandler: NSObject

+ (id)currentHandler {
    // The handler has no state, so a fresh object is as good as a per-thread
    // singleton.
    let new: id = msg![env; this new];
    autorelease(env, new)
}

- (())handleFailureInMethod:(SEL)selector
                     object:(id)object
                       file:(id)file_name // NSString*
                 lineNumber:(NSInteger)line
                description:(id)format, // NSString*
                            ...args {
    let message = if format == nil {
        "(null)".to_string()
    } else {
        with_format(env, format, args.start())
    };
    let location = if object == nil {
        format!("-[(nil) {}]", selector.as_str(&env.mem))
    } else {
        let class: Class = msg![env; object class];
        // Class methods are reported with "+", like Apple's handler.
        let is_class = object == class;
        let name = env.objc.get_class_name(class).to_string();
        format!("{}[{} {}]", if is_class { '+' } else { '-' }, name, selector.as_str(&env.mem))
    };
    assertion_failed(env, location, file_name, line, message)
}

- (())handleFailureInFunction:(id)function_name // NSString*
                         file:(id)file_name // NSString*
                   lineNumber:(NSInteger)line
                  description:(id)format, // NSString*
                              ...args {
    let message = if format == nil {
        "(null)".to_string()
    } else {
        with_format(env, format, args.start())
    };
    let location = string_or_null(env, function_name);
    assertion_failed(env, location, file_name, line, message)
}

@end

};
