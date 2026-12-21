//! Things from `NSObjCRuntime.h`.

use super::ns_string;
use crate::dyld::{export_c_func, FunctionExports};
use crate::objc::{id, nil, Class, SEL};
use crate::Environment;

fn NSStringFromSelector(env: &mut Environment, selector: SEL) -> id {
    // TODO: caching?
    let string = selector.as_str(&env.mem).to_string();
    ns_string::from_rust_string(env, string)
}

fn NSSelectorFromString(env: &mut Environment, string: id) -> SEL {
    // TODO: avoid copy?
    let string = ns_string::to_rust_string(env, string);
    env.objc.register_host_selector(string.into(), &mut env.mem)
}

pub fn NSStringFromClass(env: &mut Environment, class: Class) -> id {
    if class.is_null() {
        return nil;
    }
    // TODO: caching?
    let string = env.objc.get_class_name(class).to_string();
    ns_string::from_rust_string(env, string)
}

fn NSClassFromString(env: &mut Environment, string: id) -> Class {
    if string == nil {
        return nil;
    }
    // TODO: avoid copy?
    let string = ns_string::to_rust_string(env, string);

    // While this method is supposed to return nil if the class is not found,
    // touchHLE is missing many classes that apps might expect to be present,
    // so this could be troublesome. So, let's use get_known_class, which panics
    // when it can't find the class. We could except certain classes or apps if
    // we need to.
    // Classes newer than iOS 4.3 (TWTweetComposeViewController,
    // SLComposeViewController...) don't exist there, and apps check for nil
    // before using them, so return nil for those instead of panicking.
    const NEWER_THAN_IOS4: &[&str] = &[
        "TWTweetComposeViewController",
        "TWRequest",
        "SLComposeViewController",
        "SLRequest",
        "ACAccountStore",
        "UIActivityViewController",
        "SKStoreProductViewController",
        "NSJSONSerialization",
        "UIRefreshControl",
        "UICollectionView",
        "PKPassLibrary",
    ];
    if NEWER_THAN_IOS4.contains(&&*string) || std::env::var_os("TOUCHHLE_STRICT").is_none() {
        let class = env.objc.try_get_class(&string, &mut env.mem);
        if class.is_none() {
            log!("NSClassFromString(\"{}\"): no such class, returning nil", string);
        }
        return class.unwrap_or(nil);
    }
    env.objc.get_known_class(&string, &mut env.mem)
}

pub const FUNCTIONS: FunctionExports = &[
    export_c_func!(NSStringFromSelector(_)),
    export_c_func!(NSSelectorFromString(_)),
    export_c_func!(NSClassFromString(_)),
    export_c_func!(NSStringFromClass(_)),
];
