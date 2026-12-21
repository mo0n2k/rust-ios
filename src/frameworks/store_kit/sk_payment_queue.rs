/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `SKPaymentQueue`, `SKPayment` and `SKPaymentTransaction`.
//!
//! An offline stand-in for the long-gone App Store: every purchase succeeds
//! at once and costs nothing, so the app grants what was bought.

use crate::frameworks::foundation::{ns_string, NSInteger, NSUInteger};
use crate::objc::{
    autorelease, id, msg, msg_class, nil, objc_classes, release, retain, ClassExports, HostObject,
    NSZonePtr,
};

const SKPaymentTransactionStatePurchased: NSInteger = 1;

#[derive(Default)]
pub struct State {
    queue: Option<id>,
    next_transaction: u32,
}

#[derive(Default)]
struct QueueHostObject {
    observers: Vec<id>, // weak, as in iOS
    transactions: Vec<id>,
    pending: Vec<id>,
}
impl HostObject for QueueHostObject {}

#[derive(Default)]
struct PaymentHostObject {
    product_identifier: id,
    quantity: NSInteger,
}
impl HostObject for PaymentHostObject {}

#[derive(Default)]
struct TransactionHostObject {
    payment: id,
    identifier: id,
    receipt: id,
    date: id,
}
impl HostObject for TransactionHostObject {}

fn new_payment(env: &mut crate::Environment, ident: id) -> id {
    let class = env.objc.get_known_class("SKPayment", &mut env.mem);
    retain(env, ident);
    let host = Box::new(PaymentHostObject {
        product_identifier: ident,
        quantity: 1,
    });
    let p = env.objc.alloc_object(class, host, &mut env.mem);
    autorelease(env, p)
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation SKPaymentQueue: NSObject
+ (id)defaultQueue {
    if let Some(q) = env.framework_state.store_kit.sk_payment_queue.queue {
        return q;
    }
    let host_object = Box::<QueueHostObject>::default();
    let q = env.objc.alloc_object(this, host_object, &mut env.mem);
    env.framework_state.store_kit.sk_payment_queue.queue = Some(q);
    q
}
+ (bool)canMakePayments {
    true
}
- (())addTransactionObserver:(id)observer {
    env.objc.borrow_mut::<QueueHostObject>(this).observers.push(observer);
}
- (())removeTransactionObserver:(id)observer {
    env.objc.borrow_mut::<QueueHostObject>(this).observers.retain(|&o| o != observer);
}
- (id)transactions {
    let list = env.objc.borrow::<QueueHostObject>(this).transactions.clone();
    for &t in &list {
        retain(env, t);
    }
    let arr = crate::frameworks::foundation::ns_array::from_vec(env, list);
    autorelease(env, arr)
}
- (())addPayment:(id)payment {
    let ident: id = msg![env; payment productIdentifier];
    let n = {
        let s = &mut env.framework_state.store_kit.sk_payment_queue;
        s.next_transaction += 1;
        s.next_transaction
    };
    log!(
        "StoreKit (offline): free purchase of {:?}, transaction {}",
        ns_string::to_rust_string(env, ident),
        n
    );
    let class = env.objc.get_known_class("SKPaymentTransaction", &mut env.mem);
    retain(env, payment);
    // Unique across launches: games remember the transaction ids they have
    // already credited (Spice Bandits keeps them in pendingTransactions), so
    // a counter that restarts at 1 would make later purchases give nothing.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let identifier = ns_string::from_rust_string(env, format!("touchHLE-offline-{stamp}-{n}"));
    let receipt_text = ns_string::from_rust_string(env, format!("touchHLE offline receipt {n}"));
    let receipt: id = msg![env; receipt_text dataUsingEncoding:4u32]; // UTF-8
    retain(env, receipt);
    release(env, receipt_text);
    let date: id = msg_class![env; NSDate date];
    retain(env, date);
    let host = Box::new(TransactionHostObject { payment, identifier, receipt, date });
    let t = env.objc.alloc_object(class, host, &mut env.mem);
    env.objc.borrow_mut::<QueueHostObject>(this).transactions.push(t);
    env.objc.borrow_mut::<QueueHostObject>(this).pending.push(t);
    let sel = env.objc.register_host_selector("_touchHLE_completePayments".into(), &mut env.mem);
    () = msg![env; this performSelector:sel withObject:nil afterDelay:0.1f64];
}
- (())_touchHLE_completePayments {
    let pending = std::mem::take(&mut env.objc.borrow_mut::<QueueHostObject>(this).pending);
    if pending.is_empty() {
        return;
    }
    for &t in &pending {
        retain(env, t);
    }
    let arr = crate::frameworks::foundation::ns_array::from_vec(env, pending);
    let observers = env.objc.borrow::<QueueHostObject>(this).observers.clone();
    for observer in observers {
        () = msg![env; observer paymentQueue:this updatedTransactions:arr];
    }
    release(env, arr);
}
- (())finishTransaction:(id)transaction {
    let list = &mut env.objc.borrow_mut::<QueueHostObject>(this).transactions;
    let before = list.len();
    list.retain(|&t| t != transaction);
    if list.len() != before {
        release(env, transaction);
    }
}
- (())restoreCompletedTransactions {
    let observers = env.objc.borrow::<QueueHostObject>(this).observers.clone();
    let sel = env.objc.lookup_selector("paymentQueueRestoreCompletedTransactionsFinished:");
    for observer in observers {
        if let Some(sel) = sel {
            let r: bool = msg![env; observer respondsToSelector:sel];
            if r {
                () = msg![env; observer paymentQueueRestoreCompletedTransactionsFinished:this];
            }
        }
    }
}
@end

@implementation SKPayment: NSObject
+ (id)paymentWithProductIdentifier:(id)ident {
    new_payment(env, ident)
}
+ (id)paymentWithProduct:(id)product {
    let ident: id = msg![env; product productIdentifier];
    new_payment(env, ident)
}
- (())dealloc {
    let i = env.objc.borrow::<PaymentHostObject>(this).product_identifier;
    release(env, i);
    env.objc.dealloc_object(this, &mut env.mem)
}
- (id)productIdentifier {
    env.objc.borrow::<PaymentHostObject>(this).product_identifier
}
- (NSInteger)quantity {
    env.objc.borrow::<PaymentHostObject>(this).quantity
}
- (id)copyWithZone:(NSZonePtr)_zone {
    retain(env, this)
}
- (id)mutableCopyWithZone:(NSZonePtr)_zone {
    retain(env, this)
}
@end

@implementation SKPaymentTransaction: NSObject
- (())dealloc {
    let h = env.objc.borrow::<TransactionHostObject>(this);
    let (a, b, c, d) = (h.payment, h.identifier, h.receipt, h.date);
    for o in [a, b, c, d] {
        release(env, o);
    }
    env.objc.dealloc_object(this, &mut env.mem)
}
- (id)payment {
    env.objc.borrow::<TransactionHostObject>(this).payment
}
- (NSInteger)transactionState {
    SKPaymentTransactionStatePurchased
}
- (id)transactionIdentifier {
    env.objc.borrow::<TransactionHostObject>(this).identifier
}
- (id)transactionReceipt {
    env.objc.borrow::<TransactionHostObject>(this).receipt
}
- (id)transactionDate {
    env.objc.borrow::<TransactionHostObject>(this).date
}
- (id)error {
    nil
}
- (id)originalTransaction {
    nil
}
@end

};

#[allow(dead_code)]
fn _unused(_: NSUInteger) {}
