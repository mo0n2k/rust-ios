/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Whether the game's progress is safely on disk, and the small "Saved" note
//! that says so on screen.
//!
//! `NSUserDefaults` reports each write of the save here, after it happened.
//! `TOUCHHLE_SAVE_NOTE=0` turns the "Saved" note off; a failed save always
//! shows, because the player needs to know.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long the note stays after the last save, the end of it fading out.
/// Saves in quick bursts keep one note up instead of making it flicker.
const SHOW: Duration = Duration::from_millis(1800);
const FADE: Duration = Duration::from_millis(400);

struct Status {
    /// When the last write finished.
    at: Option<Instant>,
    failed: bool,
}

static STATUS: Mutex<Status> = Mutex::new(Status {
    at: None,
    failed: false,
});

/// Keeps the file `TOUCHHLE_SAVE_LOCK` locked for as long as the game runs, so
/// the launcher's save sync never replaces a save that is in use.
pub fn hold_lock() {
    let Some(path) = std::env::var_os("TOUCHHLE_SAVE_LOCK") else {
        return;
    };
    match std::fs::File::create(&path).and_then(|f| Ok(f.try_lock().map(|()| f)?)) {
        // The system unlocks it when the process ends, however it ends.
        Ok(f) => std::mem::forget(f),
        Err(e) => {
            log!("Could not lock the save: {}", e);
        }
    }
}

/// The save was written, or could not be.
pub fn written(ok: bool) {
    let mut s = STATUS.lock().unwrap();
    if s.failed == ok {
        // It changed, or this is the first failure: worth a line in the log.
        if ok {
            echo!("Saving works again.");
        } else {
            echo!("Warning: the save could not be written.");
        }
    }
    s.failed = !ok;
    s.at = Some(Instant::now());
}

/// Whether the last write of the save failed.
pub fn failed() -> bool {
    STATUS.lock().unwrap().failed
}

/// What to show now: the text, whether it is a warning, and its opacity.
pub fn note() -> Option<(&'static str, bool, f32)> {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let s = STATUS.lock().unwrap();
    if s.failed {
        return Some(("Couldn't save", true, 1.0));
    }
    if !*ON.get_or_init(|| !std::env::var("TOUCHHLE_SAVE_NOTE").is_ok_and(|v| v == "0")) {
        return None;
    }
    opacity(s.at?.elapsed()).map(|a| ("Saved", false, a))
}

fn opacity(age: Duration) -> Option<f32> {
    let left = SHOW.checked_sub(age)?;
    Some((left.as_secs_f32() / FADE.as_secs_f32()).min(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_fades_and_goes() {
        assert_eq!(opacity(Duration::ZERO), Some(1.0));
        let late = opacity(SHOW - FADE / 2).unwrap();
        assert!((0.4..0.6).contains(&late));
        assert_eq!(opacity(SHOW + FADE), None);
    }
}
