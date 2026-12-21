/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Blocks and libdispatch exports provided by libSystem.

use crate::abi::{CallFromHost, GuestFunction};
use crate::dyld::{export_c_func, ConstantExports, FunctionExports, HostConstant};
use crate::mem::{Mem, MutPtr, MutVoidPtr};
use crate::objc::{id, msg, nil, objc_classes, release, ClassExports, HostObject};
use crate::Environment;
use blocks::{_Block_copy, _Block_release, invoke, Block};
use std::time::Duration;

pub mod blocks;

#[derive(Default)]
pub struct State {
    block_classes: [MutVoidPtr; 3],
    main_queue: MutVoidPtr,
}

fn dispatch_get_main_queue(env: &mut Environment) -> MutVoidPtr {
    let queue = &mut env.libc_state.libdispatch.main_queue;
    if queue.is_null() {
        *queue = env.mem.alloc(4);
    }
    *queue
}

/// Global queues run their work on the main thread, like the main queue.
/// Work still runs later and in order, which is all most apps rely on.
fn dispatch_get_global_queue(env: &mut Environment, _priority: i32, _flags: u32) -> MutVoidPtr {
    dispatch_get_main_queue(env)
}

pub const CONSTANTS: ConstantExports = &[(
    "__dispatch_main_q",
    HostConstant::Custom(|env| dispatch_get_main_queue(env).cast_const()),
)];

// The main queue is immortal. No dynamic queues or worker pool yet.
fn dispatch_retain(_env: &mut Environment, _object: MutVoidPtr) {}
fn dispatch_release(_env: &mut Environment, _object: MutVoidPtr) {}

#[derive(Clone, Copy)]
enum Work {
    Block(Block),
    Function(MutVoidPtr, GuestFunction),
}
impl HostObject for Work {}

impl Work {
    fn run(self, env: &mut Environment) {
        match self {
            Self::Block(block) => {
                () = invoke(&env.mem, block).call_from_host(env, (block,));
            }
            Self::Function(context, function) => {
                () = function.call_from_host(env, (context,));
            }
        }
    }
}

pub const CLASSES: ClassExports = objc_classes! {
    (env, this, _cmd);

    @implementation _touchHLE_DispatchWork: NSObject

    - (())runDispatchWork {
        let work = *env.objc.borrow::<Work>(this);
        work.run(env);
        if let Work::Block(block) = work {
            _Block_release(env, block);
        }
    }

    @end
};

fn enqueue(env: &mut Environment, queue: MutVoidPtr, work: Work) {
    assert_eq!(
        queue,
        dispatch_get_main_queue(env),
        "only the main dispatch queue is supported"
    );
    let class = env
        .objc
        .get_known_class("_touchHLE_DispatchWork", &mut env.mem);
    let target: id = env.objc.alloc_object(class, Box::new(work), &mut env.mem);
    let selector = env.objc.lookup_selector("runDispatchWork").unwrap();
    // NSRunLoop retains the target and runs it asynchronously, even if the
    // caller is already on the main thread.
    () = msg![env; target performSelectorOnMainThread:selector withObject:nil waitUntilDone:false];
    release(env, target);
}

fn dispatch_async(env: &mut Environment, queue: MutVoidPtr, block: Block) {
    let copy = _Block_copy(env, block);
    enqueue(env, queue, Work::Block(copy));
}

fn dispatch_async_f(
    env: &mut Environment,
    queue: MutVoidPtr,
    context: MutVoidPtr,
    f: GuestFunction,
) {
    enqueue(env, queue, Work::Function(context, f));
}

#[derive(Debug, PartialEq)]
enum Once {
    Run,
    Wait,
    Done,
}

// Guest threads are cooperatively scheduled. No yield between read and write.
// The inline fast path in guest code checks for ~0L, so publish it only after
// the callback returns. Recursive use of the same predicate would deadlock.
fn claim(mem: &mut Mem, predicate: MutPtr<u32>) -> Once {
    match mem.read(predicate) {
        0 => {
            mem.write(predicate, 1);
            Once::Run
        }
        u32::MAX => Once::Done,
        _ => Once::Wait,
    }
}

fn once(env: &mut Environment, predicate: MutPtr<u32>, work: Work) {
    loop {
        match claim(&mut env.mem, predicate) {
            Once::Done => return,
            Once::Wait => env.sleep(Duration::from_millis(1)),
            Once::Run => {
                work.run(env);
                env.mem.write(predicate, u32::MAX);
                return;
            }
        }
    }
}

fn dispatch_once(env: &mut Environment, predicate: MutPtr<u32>, block: Block) {
    once(env, predicate, Work::Block(block));
}

fn dispatch_once_f(
    env: &mut Environment,
    predicate: MutPtr<u32>,
    context: MutVoidPtr,
    f: GuestFunction,
) {
    once(env, predicate, Work::Function(context, f));
}

pub const FUNCTIONS: FunctionExports = &[
    export_c_func!(dispatch_get_main_queue()),
    export_c_func!(dispatch_get_global_queue(_, _)),
    export_c_func!(dispatch_retain(_)),
    export_c_func!(dispatch_release(_)),
    export_c_func!(dispatch_async(_, _)),
    export_c_func!(dispatch_async_f(_, _, _)),
    export_c_func!(dispatch_once(_, _)),
    export_c_func!(dispatch_once_f(_, _, _)),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn once_waits_for_publication() {
        let mut mem = Mem::new();
        mem.set_null_segment_size(4096);
        let predicate = mem.alloc_and_write(0u32);
        assert_eq!(claim(&mut mem, predicate), Once::Run);
        assert_eq!(claim(&mut mem, predicate), Once::Wait);
        mem.write(predicate, u32::MAX);
        assert_eq!(claim(&mut mem, predicate), Once::Done);
        assert_eq!(mem.read(predicate), u32::MAX);
    }
}
