/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `SKProduct`, `SKProductsRequest` and `SKProductsResponse`.
//!
//! The App Store these old games talk to is gone. Instead every product an
//! app asks about exists, for free, so its shop works offline.

use crate::frameworks::foundation::ns_string;
use crate::objc::{
    autorelease, id, msg, msg_class, nil, objc_classes, release, retain, ClassExports, HostObject,
    NSZonePtr,
};

#[derive(Default)]
pub(super) struct ProductHostObject {
    pub identifier: id,
}
impl HostObject for ProductHostObject {}

#[derive(Default)]
struct RequestHostObject {
    identifiers: id, // NSSet *
    delegate: id,    // weak
}
impl HostObject for RequestHostObject {}

#[derive(Default)]
struct ResponseHostObject {
    products: id,
    invalid: id,
}
impl HostObject for ResponseHostObject {}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation SKProduct: NSObject
+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::<ProductHostObject>::default();
    env.objc.alloc_object(this, host_object, &mut env.mem)
}
- (())dealloc {
    let id = env.objc.borrow::<ProductHostObject>(this).identifier;
    release(env, id);
    env.objc.dealloc_object(this, &mut env.mem)
}
- (id)productIdentifier {
    env.objc.borrow::<ProductHostObject>(this).identifier
}
- (id)price {
    // NSDecimalNumber in iOS; any NSNumber reads the same for most apps.
    msg_class![env; NSNumber numberWithDouble:0.0f64]
}
- (id)priceLocale {
    msg_class![env; NSLocale currentLocale]
}
- (id)localizedTitle {
    msg![env; this productIdentifier]
}
- (id)localizedDescription {
    ns_string::get_static_str(env, "Free (offline store)")
}
@end

@implementation SKProductsRequest: NSObject
+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::<RequestHostObject>::default();
    env.objc.alloc_object(this, host_object, &mut env.mem)
}
- (id)initWithProductIdentifiers:(id)ids { // NSSet *
    retain(env, ids);
    env.objc.borrow_mut::<RequestHostObject>(this).identifiers = ids;
    this
}
- (())dealloc {
    let ids = env.objc.borrow::<RequestHostObject>(this).identifiers;
    release(env, ids);
    env.objc.dealloc_object(this, &mut env.mem)
}
- (id)delegate {
    env.objc.borrow::<RequestHostObject>(this).delegate
}
- (())setDelegate:(id)delegate {
    env.objc.borrow_mut::<RequestHostObject>(this).delegate = delegate;
}
- (())start {
    // Answer asynchronously, like the real store.
    retain(env, this);
    let sel = env.objc.register_host_selector("_touchHLE_deliverProducts".into(), &mut env.mem);
    () = msg![env; this performSelector:sel withObject:nil afterDelay:0.1f64];
}
- (())cancel {
    env.objc.borrow_mut::<RequestHostObject>(this).delegate = nil;
}
- (())_touchHLE_deliverProducts {
    let ids = env.objc.borrow::<RequestHostObject>(this).identifiers;
    let delegate = env.objc.borrow::<RequestHostObject>(this).delegate;
    if delegate != nil {
        let ids: id = msg![env; ids allObjects];
        let count: crate::frameworks::foundation::NSUInteger = msg![env; ids count];
        let products: id = msg_class![env; NSMutableArray array];
        for i in 0..count {
            let ident: id = msg![env; ids objectAtIndex:i];
            let product: id = msg_class![env; SKProduct alloc];
            retain(env, ident);
            env.objc.borrow_mut::<ProductHostObject>(product).identifier = ident;
            () = msg![env; products addObject:product];
            release(env, product);
        }
        log!("StoreKit (offline): offering {} free product(s)", count);
        let response: id = msg_class![env; SKProductsResponse alloc];
        retain(env, products);
        let invalid: id = msg_class![env; NSArray new];
        env.objc.borrow_mut::<ResponseHostObject>(response).products = products;
        env.objc.borrow_mut::<ResponseHostObject>(response).invalid = invalid;
        () = msg![env; delegate productsRequest:this didReceiveResponse:response];
        release(env, response);
        let sel = env.objc.register_host_selector("requestDidFinish:".into(), &mut env.mem);
        let responds: bool = msg![env; delegate respondsToSelector:sel];
        if responds {
            () = msg![env; delegate requestDidFinish:this];
        }
    }
    release(env, this);
}
@end

@implementation SKProductsResponse: NSObject
+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::<ResponseHostObject>::default();
    env.objc.alloc_object(this, host_object, &mut env.mem)
}
- (())dealloc {
    let h = env.objc.borrow::<ResponseHostObject>(this);
    let (p, i) = (h.products, h.invalid);
    release(env, p);
    release(env, i);
    env.objc.dealloc_object(this, &mut env.mem)
}
- (id)products {
    env.objc.borrow::<ResponseHostObject>(this).products
}
- (id)invalidProductIdentifiers {
    env.objc.borrow::<ResponseHostObject>(this).invalid
}
@end

};

#[allow(dead_code)]
fn _unused(env: &mut crate::Environment, x: id) -> id {
    autorelease(env, x)
}
