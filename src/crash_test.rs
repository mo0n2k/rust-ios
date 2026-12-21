/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Test hook for the launcher's crash reporter. `TOUCHHLE_TEST_CRASH` set to
//! `panic`, `abort`, `segv` or `exit` ends the game that way a few seconds
//! after it starts. Nothing in the launcher sets it.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Called each run-loop turn, on the app's own thread.
pub fn tick() {
    static HOOK: OnceLock<Option<(String, Instant)>> = OnceLock::new();
    let hook = HOOK.get_or_init(|| {
        let mode = std::env::var("TOUCHHLE_TEST_CRASH").ok()?;
        Some((mode, Instant::now() + Duration::from_secs(5)))
    });
    let Some((mode, _)) = hook.as_ref().filter(|(_, at)| Instant::now() >= *at) else {
        return;
    };
    match mode.as_str() {
        "panic" => panic!("Test crash (TOUCHHLE_TEST_CRASH=panic)"),
        "abort" => std::process::abort(),
        // SAFETY: not safe, on purpose: a real memory access error.
        "segv" => unsafe { std::ptr::without_provenance_mut::<u8>(8).write_volatile(1) },
        "exit" => std::process::exit(7),
        _ => (),
    }
}
