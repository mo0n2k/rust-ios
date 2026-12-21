/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Gregorian dates in GMT, matching touchHLE's default timezone.

use super::{ns_string, NSInteger, NSUInteger};
use crate::dyld::{ConstantExports, HostConstant};
use crate::objc::{
    autorelease, id, msg, msg_class, nil, objc_classes, release, ClassExports, HostObject,
    NSZonePtr,
};

const NSGregorianCalendar: &str = "gregorian";
pub const CONSTANTS: ConstantExports = &[(
    "_NSGregorianCalendar",
    HostConstant::NSString(NSGregorianCalendar),
)];

const UNDEFINED: NSInteger = NSInteger::MAX;
struct Components {
    year: NSInteger,
    month: NSInteger,
    day: NSInteger,
    hour: NSInteger,
    minute: NSInteger,
    second: NSInteger,
}
impl HostObject for Components {}

impl Components {
    fn unix_seconds(&self) -> Option<f64> {
        // NSDate covers more than the guest's signed 32-bit time_t range.
        let field = |n, default| if n == UNDEFINED { default } else { n };
        let year = field(self.year, 1);
        let month = field(self.month, 1);
        let day = field(self.day, 1);
        let hour = field(self.hour, 0);
        let minute = field(self.minute, 0);
        let second = field(self.second, 0);
        if !(1..=9999).contains(&year)
            || !(1..=12).contains(&month)
            || !(1..=31).contains(&day)
            || !(0..24).contains(&hour)
            || !(0..60).contains(&minute)
            || !(0..=60).contains(&second)
        {
            return None;
        }
        let before_year = |y: i32| {
            let n = y - 1;
            365 * n + n / 4 - n / 100 + n / 400
        };
        let month_start = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let days = before_year(year) - before_year(1970)
            + month_start[(month - 1) as usize]
            + i32::from(leap && month > 2)
            + day
            - 1;
        Some(f64::from(days) * 86400.0 + f64::from(hour * 3600 + minute * 60 + second))
    }
}

pub const CLASSES: ClassExports = objc_classes! {
    (env, this, _cmd);

    @implementation NSDateComponents: NSObject
    + (id)allocWithZone:(NSZonePtr)_zone {
        let parts = Components { year: UNDEFINED, month: UNDEFINED, day: UNDEFINED,
            hour: UNDEFINED, minute: UNDEFINED, second: UNDEFINED };
        env.objc.alloc_object(this, Box::new(parts), &mut env.mem)
    }
    - (NSInteger)year { env.objc.borrow::<Components>(this).year }
    - (())setYear:(NSInteger)value { env.objc.borrow_mut::<Components>(this).year = value; }
    - (NSInteger)month { env.objc.borrow::<Components>(this).month }
    - (())setMonth:(NSInteger)value { env.objc.borrow_mut::<Components>(this).month = value; }
    - (NSInteger)day { env.objc.borrow::<Components>(this).day }
    - (())setDay:(NSInteger)value { env.objc.borrow_mut::<Components>(this).day = value; }
    - (NSInteger)hour { env.objc.borrow::<Components>(this).hour }
    - (())setHour:(NSInteger)value { env.objc.borrow_mut::<Components>(this).hour = value; }
    - (NSInteger)minute { env.objc.borrow::<Components>(this).minute }
    - (())setMinute:(NSInteger)value { env.objc.borrow_mut::<Components>(this).minute = value; }
    - (NSInteger)second { env.objc.borrow::<Components>(this).second }
    - (())setSecond:(NSInteger)value { env.objc.borrow_mut::<Components>(this).second = value; }
    @end

    @implementation NSCalendar: NSObject
    + (id)currentCalendar {
        let calendar: id = msg![env; this new];
        autorelease(env, calendar)
    }
    - (id)initWithCalendarIdentifier:(id)identifier {
        if identifier == nil || ns_string::to_rust_string(env, identifier) != NSGregorianCalendar {
            release(env, this);
            return nil;
        }
        this
    }
    - (())setTimeZone:(id)_tz {
        // Dates are kept in GMT, touchHLE's only timezone.
    }
    - (id)timeZone {
        msg_class![env; NSTimeZone timeZoneWithName:(ns_string::get_static_str(env, "GMT"))]
    }
    - (id)components:(NSUInteger)_units fromDate:(id)date {
        let secs: f64 = msg![env; date timeIntervalSince1970];
        let secs = secs.floor() as i64;
        let days = secs.div_euclid(86400);
        let rem = secs.rem_euclid(86400);
        // Civil-from-days (Howard Hinnant).
        let z = days + 719468;
        let era = z.div_euclid(146097);
        let doe = z - era * 146097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
        let parts = Components {
            year: year as NSInteger,
            month: month as NSInteger,
            day: day as NSInteger,
            hour: (rem / 3600) as NSInteger,
            minute: (rem % 3600 / 60) as NSInteger,
            second: (rem % 60) as NSInteger,
        };
        let class = env.objc.get_known_class("NSDateComponents", &mut env.mem);
        let obj = env.objc.alloc_object(class, Box::new(parts), &mut env.mem);
        autorelease(env, obj)
    }
    - (id)calendarIdentifier { ns_string::get_static_str(env, NSGregorianCalendar) }
    - (id)dateFromComponents:(id)components {
        if components == nil { return nil; }
        let Some(seconds) = env.objc.borrow::<Components>(components).unix_seconds() else { return nil };
        msg_class![env; NSDate dateWithTimeIntervalSince1970:seconds]
    }
    @end
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gregorian_seconds() {
        let mut c = Components {
            year: 1970,
            month: 1,
            day: 1,
            hour: UNDEFINED,
            minute: UNDEFINED,
            second: UNDEFINED,
        };
        assert_eq!(c.unix_seconds(), Some(0.0));
        c.year = 2000;
        c.month = 2;
        c.day = 29;
        c.hour = 12;
        assert_eq!(c.unix_seconds(), Some(951825600.0));
        c.year = 2100;
        c.month = 3;
        c.day = 1;
        assert_eq!(c.unix_seconds(), Some(4107585600.0));
        c.month = 0;
        assert_eq!(c.unix_seconds(), None);
    }
}
