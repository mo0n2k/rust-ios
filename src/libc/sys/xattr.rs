/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `sys/xattr.h`
//!
//! Apps mostly use this to set `com.apple.MobileBackup` ("do not back up"),
//! which has no meaning here, so attributes are accepted but not stored.

use crate::dyld::{export_c_func, FunctionExports};
use crate::fs::GuestPath;
use crate::libc::errno::{set_errno, EINVAL, ENOENT};
use crate::mem::{ConstPtr, ConstVoidPtr, GuestUSize};
use crate::Environment;

fn setxattr(
    env: &mut Environment,
    path: ConstPtr<u8>,
    name: ConstPtr<u8>,
    _value: ConstVoidPtr,
    size: GuestUSize,
    position: u32,
    options: i32,
) -> i32 {
    if path.is_null() || name.is_null() {
        set_errno(env, EINVAL);
        return -1;
    }
    let path_str = env.mem.cstr_at_utf8(path).unwrap().to_string();
    let name_str = env.mem.cstr_at_utf8(name).unwrap().to_string();
    let (exists, ..) = env.fs.access(GuestPath::new(&path_str));
    log_dbg!(
        "setxattr({:?}, {:?}, {} bytes, position {}, options {:#x}) (not stored)",
        path_str,
        name_str,
        size,
        position,
        options
    );
    if !exists {
        set_errno(env, ENOENT);
        return -1;
    }
    0
}

pub const FUNCTIONS: FunctionExports = &[export_c_func!(setxattr(_, _, _, _, _, _))];
