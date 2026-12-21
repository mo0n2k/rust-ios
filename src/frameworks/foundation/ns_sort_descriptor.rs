/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `NSSortDescriptor`, and sorting arrays with it.

use super::{NSComparisonResult, NSOrderedSame};
use crate::abi::CallFromHost;
use crate::libc::libdispatch::blocks::{_Block_copy, _Block_release, invoke, Block};
use crate::mem::MutPtr;
use crate::objc::{
    autorelease, id, msg, msg_send, nil, objc_classes, release, retain, ClassExports, HostObject,
    NSZonePtr, SEL,
};
use crate::Environment;

struct SortDescriptorHostObject {
    /// `NSString*` key path
    key: id,
    ascending: bool,
    /// Comparison selector, `compare:` by default.
    selector: Option<SEL>,
    /// Copied NSComparator block, used instead of the selector.
    comparator: Option<Block>,
}
impl HostObject for SortDescriptorHostObject {}

/// Compare two objects with one descriptor, as `-compareObject:toObject:`.
pub fn compare(env: &mut Environment, descriptor: id, a: id, b: id) -> NSComparisonResult {
    let host = env.objc.borrow::<SortDescriptorHostObject>(descriptor);
    let (key, ascending, selector, comparator) =
        (host.key, host.ascending, host.selector, host.comparator);
    let (a, b): (id, id) = if key == nil {
        (a, b)
    } else {
        (msg![env; a valueForKeyPath:key], msg![env; b valueForKeyPath:key])
    };
    let res: NSComparisonResult = if let Some(block) = comparator {
        let f = invoke(&env.mem, block);
        f.call_from_host(env, (block, a, b))
    } else if a == nil || b == nil {
        // nil sorts first.
        (b == nil) as NSComparisonResult - (a == nil) as NSComparisonResult
    } else {
        let selector = selector.unwrap_or_else(|| env.objc.register_host_selector("compare:".into(), &mut env.mem));
        msg_send(env, (a, selector, b))
    };
    if ascending {
        res
    } else {
        -res
    }
}

/// Compare with an `NSArray*` of descriptors, the first unequal one wins.
pub fn compare_with_descriptors(env: &mut Environment, descriptors: id, a: id, b: id) -> NSComparisonResult {
    let count: u32 = msg![env; descriptors count];
    for i in 0..count {
        let descriptor: id = msg![env; descriptors objectAtIndex:i];
        let res = compare(env, descriptor, a, b);
        if res != NSOrderedSame {
            return res;
        }
    }
    NSOrderedSame
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation NSSortDescriptor: NSObject

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::new(SortDescriptorHostObject {
        key: nil,
        ascending: true,
        selector: None,
        comparator: None,
    });
    env.objc.alloc_object(this, host_object, &mut env.mem)
}

+ (id)sortDescriptorWithKey:(id)key ascending:(bool)ascending {
    let new: id = msg![env; this alloc];
    let new: id = msg![env; new initWithKey:key ascending:ascending];
    autorelease(env, new)
}
+ (id)sortDescriptorWithKey:(id)key ascending:(bool)ascending selector:(SEL)selector {
    let new: id = msg![env; this alloc];
    let new: id = msg![env; new initWithKey:key ascending:ascending selector:selector];
    autorelease(env, new)
}
+ (id)sortDescriptorWithKey:(id)key ascending:(bool)ascending comparator:(MutPtr<u32>)comparator {
    let new: id = msg![env; this alloc];
    let new: id = msg![env; new initWithKey:key ascending:ascending comparator:comparator];
    autorelease(env, new)
}

- (id)initWithKey:(id)key ascending:(bool)ascending {
    let key: id = msg![env; key copy];
    let host = env.objc.borrow_mut::<SortDescriptorHostObject>(this);
    host.key = key;
    host.ascending = ascending;
    this
}
- (id)initWithKey:(id)key ascending:(bool)ascending selector:(SEL)selector {
    let this: id = msg![env; this initWithKey:key ascending:ascending];
    env.objc.borrow_mut::<SortDescriptorHostObject>(this).selector = Some(selector);
    this
}
- (id)initWithKey:(id)key ascending:(bool)ascending comparator:(MutPtr<u32>)comparator {
    let this: id = msg![env; this initWithKey:key ascending:ascending];
    let block = _Block_copy(env, comparator);
    env.objc.borrow_mut::<SortDescriptorHostObject>(this).comparator = Some(block);
    this
}

- (())dealloc {
    let host = env.objc.borrow::<SortDescriptorHostObject>(this);
    let (key, comparator) = (host.key, host.comparator);
    release(env, key);
    if let Some(block) = comparator {
        _Block_release(env, block);
    }
    env.objc.dealloc_object(this, &mut env.mem)
}

- (id)copyWithZone:(NSZonePtr)_zone {
    retain(env, this)
}

- (id)key {
    env.objc.borrow::<SortDescriptorHostObject>(this).key
}
- (bool)ascending {
    env.objc.borrow::<SortDescriptorHostObject>(this).ascending
}
- (SEL)selector {
    let selector = env.objc.borrow::<SortDescriptorHostObject>(this).selector;
    selector.unwrap_or_else(|| env.objc.register_host_selector("compare:".into(), &mut env.mem))
}

- (NSComparisonResult)compareObject:(id)a toObject:(id)b {
    compare(env, this, a, b)
}

- (id)reversedSortDescriptor {
    let host = env.objc.borrow::<SortDescriptorHostObject>(this);
    let (key, ascending, selector, comparator) =
        (host.key, host.ascending, host.selector, host.comparator);
    let class: crate::objc::Class = msg![env; this class];
    let new: id = msg![env; class alloc];
    let new: id = msg![env; new initWithKey:key ascending:(!ascending)];
    let comparator = comparator.map(|block| _Block_copy(env, block));
    let host = env.objc.borrow_mut::<SortDescriptorHostObject>(new);
    host.selector = selector;
    host.comparator = comparator;
    autorelease(env, new)
}

@end

};
