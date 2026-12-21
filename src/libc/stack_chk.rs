/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Stack protector (`-fstack-protector`) support, used by iOS 4.3+ binaries.

use crate::dyld::{export_c_func, ConstantExports, FunctionExports, HostConstant};
use crate::Environment;

pub const CONSTANTS: ConstantExports = &[(
    "___stack_chk_guard",
    // Any fixed non-zero canary works: we only need it to stay constant.
    HostConstant::Custom(|env| {
        env.mem
            .alloc_and_write(0x7a3c9e51u32)
            .cast_void()
            .cast_const()
    }),
)];

fn __stack_chk_fail(_env: &mut Environment) {
    panic!("App detected stack corruption (__stack_chk_fail)");
}

pub const FUNCTIONS: FunctionExports = &[export_c_func!(__stack_chk_fail())];
