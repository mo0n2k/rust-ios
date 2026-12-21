/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `NSNumberFormatter`, minimal: decimal and currency styles.

use super::{ns_string, NSUInteger};
use crate::objc::{autorelease, id, msg, nil, objc_classes, ClassExports, HostObject, NSZonePtr};

const NSNumberFormatterCurrencyStyle: NSUInteger = 2;
const NSNumberFormatterPercentStyle: NSUInteger = 3;

#[derive(Default)]
struct FormatterHostObject {
    style: NSUInteger,
}
impl HostObject for FormatterHostObject {}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation NSNumberFormatter: NSObject
+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::<FormatterHostObject>::default();
    env.objc.alloc_object(this, host_object, &mut env.mem)
}
- (NSUInteger)numberStyle {
    env.objc.borrow::<FormatterHostObject>(this).style
}
- (())setNumberStyle:(NSUInteger)style {
    env.objc.borrow_mut::<FormatterHostObject>(this).style = style;
}
- (())setFormatterBehavior:(NSUInteger)_b {}
- (())setLocale:(id)_locale {}
- (())setMaximumFractionDigits:(NSUInteger)_n {}
- (())setMinimumFractionDigits:(NSUInteger)_n {}
- (id)stringFromNumber:(id)number {
    if number == nil {
        return nil;
    }
    let v: f64 = msg![env; number doubleValue];
    let s = match env.objc.borrow::<FormatterHostObject>(this).style {
        NSNumberFormatterCurrencyStyle if v == 0.0 => "Free".to_string(),
        NSNumberFormatterCurrencyStyle => format!("${v:.2}"),
        NSNumberFormatterPercentStyle => format!("{}%", (v * 100.0).round()),
        0 => format!("{}", v.round() as i64),
        _ => {
            let s = format!("{v:.3}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        }
    };
    let s = ns_string::from_rust_string(env, s);
    autorelease(env, s)
}
@end

};
