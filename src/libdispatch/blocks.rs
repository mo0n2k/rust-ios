/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! 32-bit Apple Blocks ABI (https://clang.llvm.org/docs/Block-ABI-Apple.html).

use crate::abi::{CallFromHost, GuestFunction};
use crate::dyld::{export_c_func, ConstantExports, FunctionExports, HostConstant};
use crate::mem::{Mem, MutPtr, MutVoidPtr};
use crate::{objc, Environment};

// Word offsets in the guest literal: isa, flags, reserved, invoke, descriptor,
// then the captures. The descriptor starts with reserved, size, [copy, dispose].
pub(crate) type Block = MutPtr<u32>;
const FLAGS: u32 = 1;
const INVOKE: u32 = 3;
const DESCRIPTOR: u32 = 4;
const NEEDS_FREE: u32 = 1 << 24;
const HAS_HELPERS: u32 = 1 << 25;
const GLOBAL: u32 = 1 << 28;
const COUNT: u32 = 0xffff;

// Stable ABI identity tokens, not registered Objective-C objects.
fn class(env: &mut Environment, index: usize) -> MutVoidPtr {
    let slot = &mut env.libc_state.libdispatch.block_classes[index];
    if slot.is_null() {
        *slot = env.mem.alloc(32 * 4);
    }
    *slot
}

pub const CONSTANTS: ConstantExports = &[
    (
        "__NSConcreteStackBlock",
        HostConstant::Custom(|env| class(env, 0).cast_const()),
    ),
    (
        "__NSConcreteGlobalBlock",
        HostConstant::Custom(|env| class(env, 1).cast_const()),
    ),
    (
        "__NSConcreteMallocBlock",
        HostConstant::Custom(|env| class(env, 2).cast_const()),
    ),
];

fn descriptor(mem: &Mem, block: Block) -> Block {
    mem.read((block + DESCRIPTOR).cast())
}

pub(crate) fn invoke(mem: &Mem, block: Block) -> GuestFunction {
    mem.read((block + INVOKE).cast())
}

// The legacy runtime saturates at 0xffff. Shared by blocks and byref cells.
fn retain(mem: &mut Mem, field: MutPtr<u32>) {
    let flags = mem.read(field);
    if flags & COUNT != COUNT {
        mem.write(field, flags + 1);
    }
}

fn last_release(mem: &mut Mem, field: MutPtr<u32>) -> bool {
    let flags = mem.read(field);
    if flags & NEEDS_FREE == 0 || matches!(flags & COUNT, 0 | COUNT) {
        return false;
    }
    mem.write(field, flags - 1);
    flags & COUNT == 1
}

fn copy_literal(mem: &mut Mem, src: Block, isa: MutVoidPtr) -> Block {
    let size = mem.read(descriptor(mem, src) + 1);
    assert!(size >= 20);
    let dst = mem.alloc(size).cast::<u32>();
    mem.memmove(dst.cast_void(), src.cast_void().cast_const(), size);
    mem.write(dst, isa.to_bits());
    let flags = mem.read(src + FLAGS);
    mem.write(dst + FLAGS, (flags & !COUNT) | NEEDS_FREE | 1);
    dst
}

pub(crate) fn _Block_copy(env: &mut Environment, src: Block) -> Block {
    if src.is_null() {
        return src;
    }
    let flags = env.mem.read(src + FLAGS);
    if flags & GLOBAL != 0 {
        return src;
    }
    if flags & NEEDS_FREE != 0 {
        retain(&mut env.mem, src + FLAGS);
        return src;
    }
    let isa = class(env, 2);
    let dst = copy_literal(&mut env.mem, src, isa);
    if flags & HAS_HELPERS != 0 {
        let copy: GuestFunction = env.mem.read((descriptor(&env.mem, src) + 2).cast());
        () = copy.call_from_host(env, (dst, src));
    }
    dst
}

pub(crate) fn _Block_release(env: &mut Environment, block: Block) {
    if block.is_null() || !last_release(&mut env.mem, block + FLAGS) {
        return;
    }
    if env.mem.read(block + FLAGS) & HAS_HELPERS != 0 {
        let dispose: GuestFunction = env.mem.read((descriptor(&env.mem, block) + 3).cast());
        () = dispose.call_from_host(env, (block,));
    }
    env.mem.free(block.cast_void());
}

// __block cells: isa, forwarding, flags, size, [keep, destroy], payload.
fn copy_byref(env: &mut Environment, cell: Block) -> Block {
    let src: Block = env.mem.read((cell + 1).cast());
    let flags = env.mem.read(src + 2);
    if flags & NEEDS_FREE != 0 {
        retain(&mut env.mem, src + 2);
        return src;
    }
    let size = env.mem.read(src + 3);
    assert!(size >= 16);
    let dst = env.mem.alloc(size).cast::<u32>();
    env.mem
        .memmove(dst.cast_void(), src.cast_void().cast_const(), size);
    env.mem.write(src + 1, dst.to_bits());
    env.mem.write(dst + 1, dst.to_bits());
    // Stack scope and first copied block each own one reference.
    env.mem.write(dst + 2, (flags & !COUNT) | NEEDS_FREE | 2);
    if flags & HAS_HELPERS != 0 {
        let keep: GuestFunction = env.mem.read((src + 4).cast());
        () = keep.call_from_host(env, (dst, src));
    }
    dst
}

const OBJECT: u32 = 3;
const BLOCK: u32 = 7;
const BYREF: u32 = 8;
const BYREF_CALLER: u32 = 128;

fn _Block_object_assign(env: &mut Environment, dest: MutPtr<Block>, object: Block, flags: u32) {
    let value = if object.is_null() || flags & BYREF_CALLER != 0 {
        object
    } else if flags & BYREF != 0 {
        copy_byref(env, object)
    } else if flags & BLOCK == BLOCK {
        _Block_copy(env, object)
    } else {
        if flags & OBJECT == OBJECT {
            objc::retain(env, object.cast());
        }
        object
    };
    env.mem.write(dest, value);
}

fn _Block_object_dispose(env: &mut Environment, object: Block, flags: u32) {
    if object.is_null() || flags & BYREF_CALLER != 0 {
        return;
    }
    if flags & BYREF != 0 {
        let cell: Block = env.mem.read((object + 1).cast());
        if last_release(&mut env.mem, cell + 2) {
            if env.mem.read(cell + 2) & HAS_HELPERS != 0 {
                let destroy: GuestFunction = env.mem.read((cell + 5).cast());
                () = destroy.call_from_host(env, (cell,));
            }
            env.mem.free(cell.cast_void());
        }
    } else if flags & BLOCK == BLOCK {
        _Block_release(env, object);
    } else if flags & OBJECT == OBJECT {
        objc::release(env, object.cast());
    }
}

pub const FUNCTIONS: FunctionExports = &[
    export_c_func!(_Block_copy(_)),
    export_c_func!(_Block_release(_)),
    export_c_func!(_Block_object_assign(_, _, _)),
    export_c_func!(_Block_object_dispose(_, _)),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_preserves_thumb_invoke_and_captures() {
        let mut mem = Mem::new();
        mem.set_null_segment_size(4096);
        let descriptor = mem.alloc(8).cast::<u32>();
        mem.write(descriptor + 1, 24);
        let src = mem.alloc(24).cast::<u32>();
        mem.write(src + 1, HAS_HELPERS);
        mem.write(src + 3, 0x101);
        mem.write(src + 4, descriptor.to_bits());
        mem.write(src + 5, 42);
        let dst = copy_literal(&mut mem, src, MutVoidPtr::from_bits(123));
        assert_eq!(mem.read(dst), 123);
        assert_eq!(mem.read(dst + 1), HAS_HELPERS | NEEDS_FREE | 1);
        assert_eq!(invoke(&mem, dst).addr_with_thumb_bit(), 0x101);
        mem.write(src + 5, 0);
        assert_eq!(mem.read(dst + 5), 42);
        retain(&mut mem, dst + FLAGS);
        assert!(!last_release(&mut mem, dst + FLAGS));
        assert!(last_release(&mut mem, dst + FLAGS));
        assert!(!last_release(&mut mem, src + FLAGS));
    }
}
