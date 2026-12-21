/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Automatic Reference Counting (ARC) runtime entry points, and the
//! `@autoreleasepool` push/pop functions.
//!
//! Code compiled with ARC (iOS 4.3+ via the "ARCLite" shim, iOS 5+ natively)
//! calls these C functions instead of sending `retain`/`release`/`autorelease`
//! messages directly. Since our runtime has no tagged pointers or side-table
//! refcounts, each function is simply the equivalent message send.
//!
//! The "return value" optimizations (`objc_autoreleaseReturnValue` paired with
//! `objc_retainAutoreleasedReturnValue`) are not done: the object really is
//! autoreleased and then retained, which is semantically identical, just a
//! little slower.
//!
//! Resources:
//! - [Clang's ARC documentation, "Runtime support"](https://clang.llvm.org/docs/AutomaticReferenceCounting.html#runtime-support)

use super::{autorelease, id, msg, msg_class, nil, release, retain};
use crate::dyld::{export_c_func, FunctionExports};
use crate::mem::{MutPtr, MutVoidPtr};
use crate::Environment;

fn objc_retain(env: &mut Environment, value: id) -> id {
    retain(env, value)
}

fn objc_release(env: &mut Environment, value: id) {
    release(env, value)
}

fn objc_autorelease(env: &mut Environment, value: id) -> id {
    autorelease(env, value)
}

fn objc_autoreleaseReturnValue(env: &mut Environment, value: id) -> id {
    autorelease(env, value)
}

fn objc_retainAutoreleasedReturnValue(env: &mut Environment, value: id) -> id {
    retain(env, value)
}

fn objc_retainAutorelease(env: &mut Environment, value: id) -> id {
    let value = retain(env, value);
    autorelease(env, value)
}

fn objc_retainAutoreleaseReturnValue(env: &mut Environment, value: id) -> id {
    objc_retainAutorelease(env, value)
}

/// `void objc_storeStrong(id *object, id value)`
fn objc_storeStrong(env: &mut Environment, location: MutPtr<id>, value: id) {
    let old = env.mem.read(location);
    if old == value {
        return;
    }
    let value = retain(env, value);
    env.mem.write(location, value);
    release(env, old);
}

/// `id objc_retainBlock(id block)`: ARC's way of copying a block to the heap.
/// It has exactly the same ABI as `_Block_copy` (from the Blocks runtime in
/// `libdispatch`), so the arguments are left in place and that
/// implementation is invoked directly.
fn objc_retainBlock(env: &mut Environment) {
    let &(_, block_copy) =
        crate::dyld::search_host_dylibs(|dylib| dylib.function_exports, "__Block_copy")
            .expect("objc_retainBlock needs _Block_copy");
    block_copy.call_from_guest(env);
}

/// `void *objc_autoreleasePoolPush(void)`: used by `@autoreleasepool {}`.
/// We hand out a real `NSAutoreleasePool` object as the opaque token.
fn objc_autoreleasePoolPush(env: &mut Environment) -> MutVoidPtr {
    let pool: id = msg_class![env; NSAutoreleasePool new];
    pool.cast()
}

/// `void objc_autoreleasePoolPop(void *pool)`
fn objc_autoreleasePoolPop(env: &mut Environment, pool: MutVoidPtr) {
    let pool: id = pool.cast();
    if pool == nil {
        return;
    }
    () = msg![env; pool drain];
}

pub const FUNCTIONS: FunctionExports = &[
    export_c_func!(objc_retain(_)),
    export_c_func!(objc_release(_)),
    export_c_func!(objc_autorelease(_)),
    export_c_func!(objc_autoreleaseReturnValue(_)),
    export_c_func!(objc_retainAutoreleasedReturnValue(_)),
    export_c_func!(objc_retainAutorelease(_)),
    export_c_func!(objc_retainAutoreleaseReturnValue(_)),
    export_c_func!(objc_storeStrong(_, _)),
    export_c_func!(objc_retainBlock()),
    export_c_func!(objc_autoreleasePoolPush()),
    export_c_func!(objc_autoreleasePoolPop(_)),
];
