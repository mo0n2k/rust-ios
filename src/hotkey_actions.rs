/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The keyboard shortcuts for gameplay: their names, default keys and what
//! they do. Shared by the game (`hotkeys.rs`) and the launcher's Keybinds
//! page. Keys are SDL key names ("A", "1", ",", "Space", "Escape", ...).
//!
//! The launcher passes the player's choices to the game as
//! `TOUCHHLE_KEYBINDS="action=Key;action2=Key2"`; actions left out keep their
//! default, and an empty key turns an action off.

/// (id, default key, label, one-line explanation)
pub const ACTIONS: &[(&str, &str, &str, &str)] = &[
    (
        "tower_1",
        "1",
        "Tower 1",
        "Pick the 1st tower in the build bar",
    ),
    (
        "tower_2",
        "2",
        "Tower 2",
        "Pick the 2nd tower in the build bar",
    ),
    (
        "tower_3",
        "3",
        "Tower 3",
        "Pick the 3rd tower in the build bar",
    ),
    (
        "tower_4",
        "4",
        "Tower 4",
        "Pick the 4th tower in the build bar",
    ),
    (
        "tower_5",
        "5",
        "Tower 5",
        "Pick the 5th tower in the build bar",
    ),
    (
        "tower_6",
        "6",
        "Tower 6",
        "Pick the 6th tower in the build bar",
    ),
    (
        "tower_7",
        "7",
        "Tower 7",
        "Pick the 7th tower in the build bar",
    ),
    (
        "tower_8",
        "8",
        "Tower 8",
        "Pick the 8th tower in the build bar",
    ),
    (
        "tower_9",
        "9",
        "Tower 9",
        "Pick the 9th tower in the build bar",
    ),
    (
        "keep_placing",
        "Shift",
        "Keep placing",
        "Hold it while placing a tower to keep the same tower picked",
    ),
    (
        "prev_tower",
        ",",
        "Previous tower",
        "Select the previous tower you built",
    ),
    (
        "next_tower",
        ".",
        "Next tower",
        "Select the next tower you built",
    ),
    ("upgrade", "U", "Upgrade (first path)", "Upgrade the selected tower; with two choices, the first one"),
    ("upgrade_2", "I", "Upgrade (second path)", "Upgrade the selected tower; with two choices, the second one"),
    ("sell", "Delete", "Sell", "Sell the selected tower"),
    (
        "target",
        "T",
        "Targeting",
        "Switch the selected tower's target (weakest, strongest, fastest)",
    ),
    (
        "speed",
        "Space",
        "Game speed",
        "Switch the game speed (1x, 2x, 4x)",
    ),
    ("next_wave", "N", "Next wave", "Call the next wave early"),
    (
        "magic",
        "M",
        "Magic menu",
        "Open or close the full magic menu (all five items)",
    ),
    (
        "spell_1",
        "Q",
        "Magic 1",
        "Use the 1st item in the magic bar (buys a pack if you have none)",
    ),
    (
        "spell_2",
        "W",
        "Magic 2",
        "Use the 2nd item in the magic bar (buys a pack if you have none)",
    ),
    (
        "spell_3",
        "E",
        "Magic 3",
        "Use the 3rd item in the magic bar (buys a pack if you have none)",
    ),
    (
        "spell_4",
        "R",
        "Magic 4",
        "Use the 4th item in the magic bar (buys a pack if you have none)",
    ),
    ("pause", "P", "Pause menu", "Open or close the pause menu"),
    (
        "cancel",
        "Escape",
        "Cancel / back",
        "Drop the tower being placed, close the tower panel, or pause",
    ),
    (
        "perf_overlay",
        "F1",
        "Performance overlay",
        "Cycle the performance overlay: off, simple, detailed, full",
    ),
    (
        "net_stats",
        "F2",
        "Connection stats",
        "Cycle the multiplayer connection stats: off, simple, detailed, full",
    ),
];

/// Extra keys offered when rebinding, besides letters, digits and F1-F12.
pub const EXTRA_KEYS: &[&str] = &[
    ",",
    ".",
    "/",
    ";",
    "'",
    "[",
    "]",
    "-",
    "=",
    "`",
    "\\",
    "Space",
    "Tab",
    "Return",
    "Backspace",
    "Delete",
    "Insert",
    "Home",
    "End",
    "PageUp",
    "PageDown",
    "Up",
    "Down",
    "Left",
    "Right",
    "Escape",
    "Shift",
    "Ctrl",
    "Alt",
];

/// The name used here for an SDL key: the left and right Shift, Ctrl and Alt
/// count as one key.
pub fn key_name(sdl_name: &str) -> &str {
    match sdl_name {
        "Left Shift" | "Right Shift" => "Shift",
        "Left Ctrl" | "Right Ctrl" => "Ctrl",
        "Left Alt" | "Right Alt" => "Alt",
        other => other,
    }
}

/// The default key of an action.
pub fn default_key(id: &str) -> &'static str {
    ACTIONS.iter().find(|a| a.0 == id).map_or("", |a| a.1)
}

/// Parse `action=Key;action2=Key2` (as in TOUCHHLE_KEYBINDS). A ";" key is
/// written `action=;` followed by the separator, so "a=;;b=X" binds ";".
pub fn parse(spec: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = spec;
    while !rest.is_empty() {
        let Some(eq) = rest.find('=') else { break };
        let id = rest[..eq].trim().to_string();
        let after = &rest[eq + 1..];
        let (key, next) = if let Some(stripped) = after.strip_prefix(";;") {
            (";", stripped)
        } else if after == ";" {
            (";", "")
        } else {
            match after.find(';') {
                Some(i) => (&after[..i], &after[i + 1..]),
                None => (after, ""),
            }
        };
        out.push((id, key.trim().to_string()));
        rest = next.trim_start_matches(';');
    }
    out
}

/// Write bindings in the form [parse] reads.
pub fn format(binds: &[(String, String)]) -> String {
    let mut s = String::new();
    for (id, key) in binds {
        if !s.is_empty() {
            s.push(';');
        }
        s.push_str(id);
        s.push('=');
        s.push_str(key);
        if key == ";" {
            s.push(';');
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let b = vec![
            ("a".to_string(), ";".to_string()),
            ("b".to_string(), ",".to_string()),
            ("c".to_string(), "".to_string()),
            ("d".to_string(), "Space".to_string()),
        ];
        assert_eq!(parse(&format(&b)), b);
        let last = vec![("a".to_string(), ";".to_string())];
        assert_eq!(parse(&format(&last)), last);
    }
}
