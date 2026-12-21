/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `NSIndexSet` and `NSMutableIndexSet`.
//!
//! Unlike Apple's, there's no class cluster: both are backed by a sorted set.

use super::{NSNotFound, NSRange, NSUInteger};
use crate::objc::{id, msg, msg_class, objc_classes, ClassExports, HostObject, NSZonePtr};
use crate::Environment;
use std::collections::BTreeSet;

#[derive(Default, Clone)]
struct IndexSetHostObject {
    indexes: BTreeSet<NSUInteger>,
}
impl HostObject for IndexSetHostObject {}

/// The indexes of an `NSIndexSet`, in ascending order, for host code.
pub fn indexes(env: &mut Environment, set: id) -> Vec<NSUInteger> {
    env.objc
        .borrow::<IndexSetHostObject>(set)
        .indexes
        .iter()
        .copied()
        .collect()
}

fn range_indexes(range: NSRange) -> impl Iterator<Item = NSUInteger> {
    range.location..range.location.saturating_add(range.length)
}

fn not_found() -> NSUInteger {
    NSNotFound as NSUInteger
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation NSIndexSet: NSObject

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::<IndexSetHostObject>::default();
    env.objc.alloc_object(this, host_object, &mut env.mem)
}

+ (id)indexSet {
    let new: id = msg![env; this alloc];
    let new: id = msg![env; new init];
    crate::objc::autorelease(env, new)
}
+ (id)indexSetWithIndex:(NSUInteger)index {
    let new: id = msg![env; this alloc];
    let new: id = msg![env; new initWithIndex:index];
    crate::objc::autorelease(env, new)
}
+ (id)indexSetWithIndexesInRange:(NSRange)range {
    let new: id = msg![env; this alloc];
    let new: id = msg![env; new initWithIndexesInRange:range];
    crate::objc::autorelease(env, new)
}

- (id)initWithIndex:(NSUInteger)index {
    env.objc.borrow_mut::<IndexSetHostObject>(this).indexes.insert(index);
    this
}
- (id)initWithIndexesInRange:(NSRange)range {
    env.objc.borrow_mut::<IndexSetHostObject>(this).indexes.extend(range_indexes(range));
    this
}
- (id)initWithIndexSet:(id)other { // NSIndexSet*
    let other = indexes(env, other);
    env.objc.borrow_mut::<IndexSetHostObject>(this).indexes.extend(other);
    this
}

- (id)copyWithZone:(NSZonePtr)_zone {
    let new: id = msg_class![env; NSIndexSet alloc];
    msg![env; new initWithIndexSet:this]
}
- (id)mutableCopyWithZone:(NSZonePtr)_zone {
    let new: id = msg_class![env; NSMutableIndexSet alloc];
    msg![env; new initWithIndexSet:this]
}

- (NSUInteger)count {
    env.objc.borrow::<IndexSetHostObject>(this).indexes.len() as NSUInteger
}
- (bool)containsIndex:(NSUInteger)index {
    env.objc.borrow::<IndexSetHostObject>(this).indexes.contains(&index)
}
- (bool)containsIndexesInRange:(NSRange)range {
    let set = &env.objc.borrow::<IndexSetHostObject>(this).indexes;
    range_indexes(range).all(|i| set.contains(&i))
}
- (NSUInteger)firstIndex {
    env.objc.borrow::<IndexSetHostObject>(this).indexes.first().copied().unwrap_or_else(not_found)
}
- (NSUInteger)lastIndex {
    env.objc.borrow::<IndexSetHostObject>(this).indexes.last().copied().unwrap_or_else(not_found)
}
- (NSUInteger)indexGreaterThanIndex:(NSUInteger)index {
    let set = &env.objc.borrow::<IndexSetHostObject>(this).indexes;
    set.range(index.saturating_add(1)..).next().copied().filter(|&i| i > index).unwrap_or_else(not_found)
}
- (NSUInteger)indexLessThanIndex:(NSUInteger)index {
    let set = &env.objc.borrow::<IndexSetHostObject>(this).indexes;
    set.range(..index).next_back().copied().unwrap_or_else(not_found)
}
- (bool)isEqualToIndexSet:(id)other {
    if other == crate::objc::nil {
        return false;
    }
    let other = indexes(env, other);
    env.objc.borrow::<IndexSetHostObject>(this).indexes.iter().copied().eq(other)
}

@end

@implementation NSMutableIndexSet: NSIndexSet

- (())addIndex:(NSUInteger)index {
    env.objc.borrow_mut::<IndexSetHostObject>(this).indexes.insert(index);
}
- (())addIndexesInRange:(NSRange)range {
    env.objc.borrow_mut::<IndexSetHostObject>(this).indexes.extend(range_indexes(range));
}
- (())addIndexes:(id)other { // NSIndexSet*
    let other = indexes(env, other);
    env.objc.borrow_mut::<IndexSetHostObject>(this).indexes.extend(other);
}
- (())removeIndex:(NSUInteger)index {
    env.objc.borrow_mut::<IndexSetHostObject>(this).indexes.remove(&index);
}
- (())removeIndexesInRange:(NSRange)range {
    let set = &mut env.objc.borrow_mut::<IndexSetHostObject>(this).indexes;
    for i in range_indexes(range) {
        set.remove(&i);
    }
}
- (())removeAllIndexes {
    env.objc.borrow_mut::<IndexSetHostObject>(this).indexes.clear();
}

@end

};
