/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `NSRegularExpression`, backed by the `regex-lite` crate.
//!
//! ICU and regex-lite agree on the common syntax apps use (character classes,
//! `\d`, anchors, quantifiers). Ranges are UTF-16 offsets as in Foundation.

use super::ns_string::to_rust_string;
use super::{NSRange, NSUInteger};
use crate::mem::MutPtr;
use crate::objc::{autorelease, id, msg, nil, objc_classes, ClassExports, HostObject, NSZonePtr};

const NS_REGULAR_EXPRESSION_CASE_INSENSITIVE: NSUInteger = 1 << 0;
const NS_REGULAR_EXPRESSION_ALLOW_COMMENTS: NSUInteger = 1 << 1;
const NS_REGULAR_EXPRESSION_DOT_MATCHES_LINE_SEPARATORS: NSUInteger = 1 << 3;
const NS_REGULAR_EXPRESSION_ANCHORS_MATCH_LINES: NSUInteger = 1 << 4;

struct RegularExpressionHostObject {
    regex: Option<regex_lite::Regex>,
}
impl HostObject for RegularExpressionHostObject {}

fn build(pattern: &str, options: NSUInteger) -> Option<regex_lite::Regex> {
    let mut builder = regex_lite::RegexBuilder::new(pattern);
    builder
        .case_insensitive(options & NS_REGULAR_EXPRESSION_CASE_INSENSITIVE != 0)
        .ignore_whitespace(options & NS_REGULAR_EXPRESSION_ALLOW_COMMENTS != 0)
        .dot_matches_new_line(options & NS_REGULAR_EXPRESSION_DOT_MATCHES_LINE_SEPARATORS != 0)
        .multi_line(options & NS_REGULAR_EXPRESSION_ANCHORS_MATCH_LINES != 0);
    match builder.build() {
        Ok(regex) => Some(regex),
        Err(err) => {
            log!("NSRegularExpression: can't compile {:?}: {}", pattern, err);
            None
        }
    }
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation NSRegularExpression: NSObject

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::new(RegularExpressionHostObject { regex: None });
    env.objc.alloc_object(this, host_object, &mut env.mem)
}

+ (id)regularExpressionWithPattern:(id)pattern // NSString*
                           options:(NSUInteger)options
                             error:(MutPtr<id>)error { // NSError**
    let new: id = msg![env; this alloc];
    let new: id = msg![env; new initWithPattern:pattern options:options error:error];
    autorelease(env, new)
}

- (id)initWithPattern:(id)pattern // NSString*
              options:(NSUInteger)options
                error:(MutPtr<id>)error { // NSError**
    let pattern = to_rust_string(env, pattern);
    let regex = build(&pattern, options);
    if !error.is_null() {
        env.mem.write(error, nil);
    }
    if regex.is_none() {
        // TODO: return an NSError
        () = msg![env; this release];
        return nil;
    }
    env.objc.borrow_mut::<RegularExpressionHostObject>(this).regex = regex;
    this
}

- (NSUInteger)numberOfMatchesInString:(id)string // NSString*
                              options:(NSUInteger)_options
                                range:(NSRange)range {
    let sub: id = msg![env; string substringWithRange:range];
    let text = to_rust_string(env, sub);
    let host = env.objc.borrow::<RegularExpressionHostObject>(this);
    host.regex.as_ref().map_or(0, |regex| regex.find_iter(&text).count() as NSUInteger)
}

@end

};