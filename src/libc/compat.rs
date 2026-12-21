/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Small libc, dyld and networking functions that apps import but rarely
//! depend on. Each one does the simplest correct thing, or fails the way the
//! real function fails when the feature is unavailable.

use crate::dyld::{export_c_func, ConstantExports, FunctionExports, HostConstant};
use crate::libc::errno::set_errno;
use crate::libc::time::{calendar_date_to_timestamp, time_t, tm};
use crate::mem::{ConstPtr, ConstVoidPtr, GuestUSize, MutPtr, MutVoidPtr};
use crate::Environment;
use std::time::Duration;

const ENOTCONN: i32 = 57;

fn abort(_env: &mut Environment) {
    panic!("App called abort()");
}

fn __assert_rtn(
    env: &mut Environment,
    func: ConstPtr<u8>,
    file: ConstPtr<u8>,
    line: i32,
    expr: ConstPtr<u8>,
) {
    let read = |p: ConstPtr<u8>| {
        if p.is_null() {
            String::from("?")
        } else {
            String::from_utf8_lossy(env.mem.cstr_at(p)).into_owned()
        }
    };
    panic!(
        "App assertion failed: ({}), function {}, file {}, line {}",
        read(expr),
        read(func),
        read(file),
        line
    );
}

fn strnstr(
    env: &mut Environment,
    big: ConstPtr<u8>,
    little: ConstPtr<u8>,
    len: GuestUSize,
) -> ConstPtr<u8> {
    let needle = env.mem.cstr_at(little).to_vec();
    if needle.is_empty() {
        return big;
    }
    let mut hay = Vec::new();
    for i in 0..len {
        let c = env.mem.read(big + i);
        if c == 0 {
            break;
        }
        hay.push(c);
    }
    match hay.windows(needle.len()).position(|w| w == needle) {
        Some(i) => big + i as GuestUSize,
        None => ConstPtr::null(),
    }
}

fn timegm(env: &mut Environment, tm: MutPtr<tm>) -> time_t {
    calendar_date_to_timestamp(env.mem.read(tm))
}

/// Parses dotted IPv4 text into `*addr` (network byte order). Returns 1 on
/// success and 0 if the text is not an address.
fn inet_aton(env: &mut Environment, cp: ConstPtr<u8>, addr: MutPtr<u32>) -> i32 {
    let Ok(text) = env.mem.cstr_at_utf8(cp) else {
        return 0;
    };
    match text.trim().parse::<std::net::Ipv4Addr>() {
        Ok(ip) => {
            if !addr.is_null() {
                env.mem.write(addr, u32::from_le_bytes(ip.octets()));
            }
            1
        }
        Err(_) => 0,
    }
}

fn gai_strerror(env: &mut Environment, code: i32) -> ConstPtr<u8> {
    let text = format!("getaddrinfo error {}", code);
    env.mem.alloc_and_write_cstr(text.as_bytes()).cast_const()
}

fn getpeername(env: &mut Environment, _socket: i32, _addr: MutVoidPtr, _len: MutPtr<u32>) -> i32 {
    set_errno(env, ENOTCONN);
    -1
}

fn if_nametoindex(_env: &mut Environment, _name: ConstPtr<u8>) -> u32 {
    0
}

fn if_indextoname(_env: &mut Environment, _index: u32, _name: MutPtr<u8>) -> MutPtr<u8> {
    MutPtr::null()
}

/// `deadline` is in [crate::libc::mach::time::mach_absolute_time] units, which
/// are nanoseconds here.
fn mach_wait_until(env: &mut Environment, deadline: u64) -> i32 {
    let now = crate::libc::mach::time::mach_absolute_time(env);
    if deadline > now {
        env.sleep(Duration::from_nanos(deadline - now));
    }
    0 // KERN_SUCCESS
}

/// No symbol information is available, so report failure.
fn dladdr(_env: &mut Environment, _addr: ConstVoidPtr, _info: MutVoidPtr) -> i32 {
    0
}

fn _dyld_image_count(_env: &mut Environment) -> u32 {
    1
}

fn _dyld_get_image_name(env: &mut Environment, index: u32) -> ConstPtr<u8> {
    if index != 0 {
        return ConstPtr::null();
    }
    let path = env.bundle.executable_path().as_str().to_string();
    env.mem.alloc_and_write_cstr(path.as_bytes()).cast_const()
}

fn _dyld_get_image_header(env: &mut Environment, index: u32) -> ConstVoidPtr {
    if index != 0 {
        return ConstPtr::null();
    }
    // The Mach-O header is at the start of the __TEXT segment.
    match env.bins[0]
        .sections
        .iter()
        .find(|s| s.name.to_uppercase() == "__TEXT")
    {
        Some(text) => ConstPtr::from_bits(text.addr),
        None => ConstPtr::null(),
    }
}

fn _dyld_register_func_for_add_image(_env: &mut Environment, _func: ConstVoidPtr) {
    log_dbg!("TODO: _dyld_register_func_for_add_image, callback not called");
}

pub const FUNCTIONS: FunctionExports = &[
    export_c_func!(abort()),
    export_c_func!(__assert_rtn(_, _, _, _)),
    export_c_func!(strnstr(_, _, _)),
    export_c_func!(timegm(_)),
    export_c_func!(inet_aton(_, _)),
    export_c_func!(gai_strerror(_)),
    export_c_func!(getpeername(_, _, _)),
    export_c_func!(if_nametoindex(_)),
    export_c_func!(if_indextoname(_, _)),
    export_c_func!(mach_wait_until(_)),
    export_c_func!(dladdr(_, _)),
    export_c_func!(_dyld_image_count()),
    export_c_func!(_dyld_get_image_name(_)),
    export_c_func!(_dyld_get_image_header(_)),
    export_c_func!(_dyld_register_func_for_add_image(_)),
];

fn in6addr(env: &mut Environment, bytes: [u8; 16]) -> ConstVoidPtr {
    let ptr: MutPtr<u8> = env.mem.alloc(16).cast();
    env.mem.bytes_at_mut(ptr, 16).copy_from_slice(&bytes);
    ptr.cast_void().cast_const()
}

pub const CONSTANTS: ConstantExports = &[
    ("_in6addr_any", HostConstant::Custom(|env| in6addr(env, [0; 16]))),
    (
        "_in6addr_loopback",
        HostConstant::Custom(|env| {
            let mut b = [0u8; 16];
            b[15] = 1;
            in6addr(env, b)
        }),
    ),
];
