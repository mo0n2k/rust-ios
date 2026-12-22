/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Test hook: the line `achievement:<id>,<text>` in the `TOUCHHLE_TAP_FILE`
//! posts an achievement through the same Crystal SDK method the game uses, so
//! its popup can be tested without earning one. Only the first post of an id
//! shows a popup; the game's own medals aren't touched.

use crate::frameworks::foundation::ns_string::from_rust_string;
use crate::objc::{autorelease, id, msg_class};
use crate::Environment;
use std::sync::Mutex;

static PENDING: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn queue(line: &str) {
    PENDING.lock().unwrap().push(line.to_string());
}

/// Called each run-loop turn, on the app's own thread.
pub fn tick(env: &mut Environment) {
    let lines = std::mem::take(&mut *PENDING.lock().unwrap());
    for line in lines {
        let (number, text) = line.split_once(',').unwrap_or((&line, "Test achievement"));
        let number: id = from_rust_string(env, number.trim().to_string());
        autorelease(env, number);
        let text: id = from_rust_string(env, text.trim().to_string());
        autorelease(env, text);
        () = msg_class![env; CrystalSession postAchievementAsync:number
                                                     wasObtained:true
                                                 withDescription:text
                                                     alwaysPopup:false];
    }
}
