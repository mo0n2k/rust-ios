/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! NSDecimalNumber. Keep JSON numbers in base ten, including integers that
//! would lose precision in a double. This is host storage, not the NSDecimal ABI.

use super::ns_string::to_rust_string;
use super::ns_value::NSNumberHostObject;
use crate::objc::{autorelease, id, msg, nil, objc_classes, ClassExports};
use crate::Environment;
use std::cmp::Ordering;
use std::fmt;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) enum Decimal {
    NaN,
    Finite(i128, i32),
}

impl Decimal {
    const ZERO: Self = Self::Finite(0, 0);
    const LIMIT: i128 = 10i128.pow(38);

    fn new(mut n: i128, mut exp: i32) -> Self {
        if n == 0 {
            return Self::ZERO;
        }
        while n % 10 == 0 && exp < 127 {
            n /= 10;
            exp += 1;
        }
        while exp > 127 && n.unsigned_abs() < (Self::LIMIT / 10) as u128 {
            n *= 10;
            exp -= 1;
        }
        if !(-128..=127).contains(&exp) || n.unsigned_abs() >= Self::LIMIT as u128 {
            return Self::NaN;
        }
        Self::Finite(n, exp)
    }

    pub(super) fn parse(text: &str) -> Self {
        let text = text.trim();
        let negative = text.starts_with('-');
        let text = text.strip_prefix(['+', '-']).unwrap_or(text);
        let (digits, mut exp) = match text.split_once(['e', 'E']) {
            Some((digits, e)) => match e.parse::<i32>() {
                Ok(exp) => (digits, exp),
                Err(_) => return Self::NaN,
            },
            None => (text, 0),
        };
        let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
        if whole.is_empty() && fraction.is_empty() {
            return Self::NaN;
        }
        let mut n = 0i128;
        let mut trailing = 0i32;
        for byte in whole.bytes().chain(fraction.bytes()) {
            if !byte.is_ascii_digit() {
                return Self::NaN;
            }
            if n >= Self::LIMIT / 10 {
                if byte != b'0' {
                    return Self::NaN;
                }
                trailing = trailing.saturating_add(1);
            } else {
                n = n * 10 + i128::from(byte - b'0');
            }
        }
        exp = exp
            .saturating_sub(i32::try_from(fraction.len()).unwrap_or(i32::MAX))
            .saturating_add(trailing);
        Self::new(if negative { -n } else { n }, exp)
    }

    pub(super) fn integer(self) -> i128 {
        match self {
            Self::NaN => 0,
            Self::Finite(n, e) if e >= 0 => n.wrapping_mul(10i128.wrapping_pow(e as u32)),
            Self::Finite(n, e) => 10i128.checked_pow((-e) as u32).map_or(0, |scale| n / scale),
        }
    }

    pub(super) fn double(self) -> f64 {
        self.to_string().parse().unwrap_or(f64::NAN)
    }

    pub(super) fn compare(self, other: Self) -> Ordering {
        let (Self::Finite(a, e), Self::Finite(b, f)) = (self, other) else {
            // Like NSNumber, order NaN between negative and nonnegative values.
            return match (self, other) {
                (Self::Finite(n, _), _) => n.cmp(&0).then(Ordering::Greater),
                (_, Self::Finite(n, _)) => 0.cmp(&n).then(Ordering::Less),
                _ => Ordering::Equal,
            };
        };
        if a.signum() != b.signum() || a == 0 {
            return a.cmp(&b);
        }
        let magnitude = |n: i128, exp| {
            let n = n.unsigned_abs();
            let digits = n.ilog10() as i32 + 1;
            (digits + exp, n * 10u128.pow((38 - digits) as u32))
        };
        let order = magnitude(a, e).cmp(&magnitude(b, f));
        if a < 0 {
            order.reverse()
        } else {
            order
        }
    }
}

impl fmt::Display for Decimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self::Finite(n, exp) = *self else {
            return f.write_str("NaN");
        };
        if n < 0 {
            f.write_str("-")?;
        }
        let digits = n.unsigned_abs().to_string();
        let point = digits.len() as i32 + exp;
        if exp >= 0 {
            write!(f, "{digits}{}", "0".repeat(exp as usize))
        } else if point <= 0 {
            write!(f, "0.{}{digits}", "0".repeat((-point) as usize))
        } else {
            let (whole, fraction) = digits.split_at(point as usize);
            write!(f, "{whole}.{fraction}")
        }
    }
}

fn number(env: &mut Environment, class: id, decimal: Decimal) -> id {
    let obj = env.objc.alloc_object(
        class,
        Box::new(NSNumberHostObject::Decimal(decimal)),
        &mut env.mem,
    );
    autorelease(env, obj)
}

pub const CLASSES: ClassExports = objc_classes! {
    (env, this, _cmd);

    @implementation NSDecimalNumber: NSNumber

    + (id)decimalNumberWithString:(id)string {
        let obj: id = msg![env; this alloc];
        let obj: id = msg![env; obj initWithString:string];
        autorelease(env, obj)
    }
    + (id)decimalNumberWithMantissa:(u64)mantissa exponent:(i16)exponent isNegative:(bool)negative {
        let n = i128::from(mantissa);
        number(env, this, Decimal::new(if negative { -n } else { n }, exponent.into()))
    }
    + (id)zero { number(env, this, Decimal::ZERO) }
    + (id)one { number(env, this, Decimal::Finite(1, 0)) }
    + (id)notANumber { number(env, this, Decimal::NaN) }

    - (id)initWithString:(id)string {
        let value = if string == nil { Decimal::NaN } else { Decimal::parse(&to_rust_string(env, string)) };
        *env.objc.borrow_mut(this) = NSNumberHostObject::Decimal(value);
        this
    }
    @end
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_strings() {
        for (s, expected) in [
            ("-0.000", "0"),
            (" +00012.300 ", "12.3"),
            ("-.25e+2", "-25"),
            ("1.25E-3", "0.00125"),
            ("18446744073709551615", "18446744073709551615"),
            (
                "12345678901234567890123456789012345678",
                "12345678901234567890123456789012345678",
            ),
        ] {
            assert_eq!(Decimal::parse(s).to_string(), expected);
        }
        assert_eq!(
            Decimal::parse("18446744073709551615").integer(),
            i128::from(u64::MAX)
        );
        assert_eq!(Decimal::parse("-12.9").integer(), -12);
    }

    #[test]
    fn invalid_numbers() {
        for text in [
            "",
            ".",
            "+",
            "1.2.3",
            "NaN",
            "1e",
            "1e-129",
            "1e2147483647",
            "1e-2147483648",
            "1e+9foo",
            "１２",
        ] {
            assert_eq!(Decimal::parse(text), Decimal::NaN);
        }
    }

    #[test]
    fn decimal_order() {
        let ordered = [
            "-1e127",
            "-1.1",
            "-1",
            "NaN",
            "0",
            "1e-128",
            "9007199254740992",
            "9007199254740993",
        ];
        for pair in ordered.windows(2) {
            let (a, b) = (Decimal::parse(pair[0]), Decimal::parse(pair[1]));
            assert_eq!(a.compare(b), Ordering::Less);
            assert_eq!(b.compare(a), Ordering::Greater);
        }
    }
}
