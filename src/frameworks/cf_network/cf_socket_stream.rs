/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `CFSocketStream.h`: creating CFStream pairs for sockets.
//!
//! touchHLE has no network access for apps, so stream creation fails: the
//! out-parameters are set to `NULL`, which is how Apple's implementation
//! reports failure. Socket libraries (e.g. AsyncSocket) treat this as a
//! connection error, which is what we want for online-only features.

use crate::dyld::{export_c_func, FunctionExports};
use crate::frameworks::core_foundation::cf_allocator::CFAllocatorRef;
use crate::frameworks::core_foundation::cf_string::CFStringRef;
use crate::frameworks::core_foundation::CFTypeRef;
use crate::frameworks::foundation::ns_string;
use crate::mem::{MutPtr, Ptr};
use crate::objc::nil;
use crate::Environment;

type CFReadStreamRef = CFTypeRef;
type CFWriteStreamRef = CFTypeRef;
type CFSocketNativeHandle = i32;

fn write_null_streams(
    env: &mut Environment,
    read_stream: MutPtr<CFReadStreamRef>,
    write_stream: MutPtr<CFWriteStreamRef>,
) {
    if !read_stream.is_null() {
        env.mem.write(read_stream, Ptr::null());
    }
    if !write_stream.is_null() {
        env.mem.write(write_stream, Ptr::null());
    }
}

fn CFStreamCreatePairWithSocketToHost(
    env: &mut Environment,
    _allocator: CFAllocatorRef,
    host: CFStringRef,
    port: u32,
    read_stream: MutPtr<CFReadStreamRef>,
    write_stream: MutPtr<CFWriteStreamRef>,
) {
    let host = if host == nil {
        "(null)".to_string()
    } else {
        ns_string::to_rust_string(env, host).to_string()
    };
    log!(
        "CFStreamCreatePairWithSocketToHost({}:{}): no network access, returning NULL streams",
        host,
        port
    );
    write_null_streams(env, read_stream, write_stream);
}

fn CFStreamCreatePairWithSocket(
    env: &mut Environment,
    _allocator: CFAllocatorRef,
    socket: CFSocketNativeHandle,
    read_stream: MutPtr<CFReadStreamRef>,
    write_stream: MutPtr<CFWriteStreamRef>,
) {
    log!(
        "CFStreamCreatePairWithSocket({}): no network access, returning NULL streams",
        socket
    );
    write_null_streams(env, read_stream, write_stream);
}

pub const FUNCTIONS: FunctionExports = &[
    export_c_func!(CFStreamCreatePairWithSocketToHost(_, _, _, _, _)),
    export_c_func!(CFStreamCreatePairWithSocket(_, _, _, _)),
];
