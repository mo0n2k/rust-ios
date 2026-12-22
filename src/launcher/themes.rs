/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Launcher themes: the `.spicetheme` file, our built-in ones and the
//! player's own collection (`workshop/themes`).
//!
//! ```json
//! { "format": "spicetheme", "version": 1, "name": "Harbour", "author": "",
//!   "accent": "#3fa7d6", "panel": "#0b131a", "sidebar": "#060c12", "cards": "#121e28" }
//! ```

use crate::news::clean;
use crate::ui::mix;
use serde_json::{json, Value};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

pub const EXT: &str = "spicetheme";
pub const MAX_BYTES: u64 = 4096;
const VERSION: u64 = 1;
pub const MAX_NAME: usize = 32;
/// Themes read from the collection folder at most.
const MAX_THEMES: usize = 200;
/// The colours in the file, in the launcher's order.
const PARTS: [&str; 4] = ["accent", "panel", "sidebar", "cards"];

/// Name, then accent, panel, sidebar, cards.
pub const BUILT_IN: &[(&str, [u32; 4])] = &[
    ("Harbour", [0x3fa7d6, 0x0b131a, 0x060c12, 0x121e28]),
    ("Lagoon", [0x2ec4a6, 0x0a1515, 0x050d0d, 0x102020]),
    ("Midnight", [0x6c7bff, 0x0a0b16, 0x05060e, 0x121426]),
    ("Slate", [0x8fa3bf, 0x12161c, 0x0b0e13, 0x1b212a]),
    ("Copper", [0xd98a52, 0x15100c, 0x0c0806, 0x201812]),
    ("Moss", [0x9bbf4a, 0x10140b, 0x090c06, 0x191f11]),
    ("Plum", [0xc074d8, 0x140c17, 0x0b060d, 0x1f1324]),
    ("Cherry", [0xe24a57, 0x150b0d, 0x0c0507, 0x201114]),
    ("Mint", [0x7fe0b0, 0x0c1412, 0x060b0a, 0x13201c]),
    ("Dusk", [0xf08a7a, 0x12101c, 0x0a0912, 0x1c192b]),
    ("Sandstone", [0xb8692e, 0xf6f1e8, 0xe9e0d1, 0xfffcf6]),
    ("Arctic", [0x1f8ac0, 0xf0f5f9, 0xdde7ee, 0xffffff]),
    ("Paper", [0x4a4f57, 0xf6f6f4, 0xe6e6e2, 0xffffff]),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub name: String,
    pub author: String,
    pub colors: [u32; 4],
}

fn hex(s: &str) -> Option<u32> {
    let h = s.strip_prefix('#')?;
    (h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(h, 16).ok())?
}

impl Theme {
    pub fn parse(bytes: &[u8]) -> Result<Theme, String> {
        let bad = || "This is not a launcher theme file.".to_string();
        if bytes.len() as u64 > MAX_BYTES {
            return Err("This file is too big for a theme.".into());
        }
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        let v: Value = serde_json::from_slice(bytes).map_err(|_| bad())?;
        let text = |k: &str| v.get(k).and_then(Value::as_str);
        if text("format") != Some(EXT) {
            return Err(bad());
        }
        match v.get("version").and_then(Value::as_u64) {
            Some(VERSION) => (),
            Some(n) if n > VERSION => {
                return Err("This theme needs a newer launcher. Update first.".into())
            }
            _ => return Err(bad()),
        }
        let name = clean(text("name").unwrap_or(""), MAX_NAME, false);
        if name.is_empty() {
            return Err("This theme has no name.".into());
        }
        let mut colors = [0; 4];
        for (c, k) in colors.iter_mut().zip(PARTS) {
            *c = text(k)
                .and_then(hex)
                .ok_or(format!("The \"{k}\" colour in this theme is wrong."))?;
        }
        Ok(Theme {
            name,
            author: clean(text("author").unwrap_or(""), MAX_NAME, false),
            colors,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = json!({ "format": EXT, "version": VERSION,
            "name": self.name, "author": self.author });
        for (k, c) in PARTS.iter().zip(self.colors) {
            v[*k] = json!(format!("#{c:06x}"));
        }
        let mut out = serde_json::to_vec_pretty(&v).unwrap_or_default();
        out.push(b'\n');
        out
    }
}

/// WCAG contrast of two colours, 1 to 21.
fn contrast(a: u32, b: u32) -> f32 {
    let light = |c: u32| {
        let ch = |s: u32| {
            let v = ((c >> s) & 255) as f32 / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
    };
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Text colour the launcher uses with this sidebar (see `ui::text_col`).
pub fn text_on(colors: &[u32; 4]) -> u32 {
    let c = colors[2];
    let part = |s: u32| ((c >> s) & 255) as f32;
    if 0.299 * part(16) + 0.587 * part(8) + 0.114 * part(0) > 140.0 {
        0x1c1f25
    } else {
        0xe2e6ec
    }
}

/// Whether the launcher's text can be read on every part of the theme.
pub fn readable(colors: &[u32; 4]) -> bool {
    let text = text_on(colors);
    colors[1..].iter().all(|&c| contrast(text, c) >= 4.5)
}

// ---------- the collection ----------

/// A theme in the collection. `id` is its file name without the ending.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub id: String,
    pub theme: Theme,
}

pub fn folder(base: &Path) -> PathBuf {
    base.join("workshop").join("themes")
}

fn file(base: &Path, id: &str) -> PathBuf {
    folder(base).join(format!("{id}.{EXT}"))
}

/// A file name for a player's own item. The catalogue's ids never start with
/// "own-", so the two can't replace each other.
pub fn own_id(name: &str) -> String {
    let mut s = "own-".to_string();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c.to_ascii_lowercase());
        } else if !s.ends_with('-') {
            s.push('-');
        }
    }
    let s = s.trim_end_matches('-');
    if s == "own" {
        "own-item".into()
    } else {
        s.to_string()
    }
}

/// Writes a theme under exactly this id.
pub fn store(base: &Path, id: &str, theme: &Theme) -> Result<(), String> {
    let write = || {
        fs::create_dir_all(folder(base))?;
        let tmp = folder(base).join(format!("{id}.part"));
        fs::write(&tmp, theme.to_bytes())?;
        fs::rename(&tmp, file(base, id))
    };
    write().map_err(|e| format!("Could not save the theme: {e}"))
}

/// Adds the player's own theme beside the others: the same theme again keeps
/// its file, another one with that name gets a number. Returns its id.
pub fn add_own(base: &Path, theme: &Theme) -> Result<String, String> {
    let first = own_id(&theme.name);
    let mut id = first.clone();
    let mut n = 2;
    while let Ok(have) = fs::read(file(base, &id)) {
        if Theme::parse(&have).as_ref() == Ok(theme) {
            return Ok(id);
        }
        id = format!("{first}-{n}");
        n += 1;
    }
    store(base, &id, theme)?;
    Ok(id)
}

pub fn remove(base: &Path, id: &str) -> Result<(), String> {
    match fs::remove_file(file(base, id)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("Could not remove the theme: {e}"))
        }
        _ => Ok(()),
    }
}

/// Every usable theme in the collection, by name.
pub fn collection(base: &Path) -> Vec<Saved> {
    let mut v: Vec<Saved> = fs::read_dir(folder(base))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            (p.extension()? == EXT).then_some(())?;
            let theme = Theme::parse(&read_limited(&p, MAX_BYTES).ok()?).ok()?;
            let id = p.file_stem()?.to_str()?.to_string();
            Some(Saved { id, theme })
        })
        .take(MAX_THEMES)
        .collect();
    v.sort_by_key(|s| (s.theme.name.to_lowercase(), s.id.clone()));
    v
}

/// Reads a file that must not be bigger than `max`.
pub fn read_limited(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(max + 1).read_to_end(&mut data))
        .map_err(|e| format!("Could not read the file: {e}"))?;
    if data.len() as u64 > max {
        return Err("This file is too big.".into());
    }
    Ok(data)
}

/// The main colours of a small picture of a theme: muted text on it.
pub fn faint(colors: &[u32; 4]) -> u32 {
    mix(colors[3], text_on(colors), 0.45)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme(name: &str) -> Theme {
        Theme {
            name: name.into(),
            author: "Pat".into(),
            colors: [0x102030, 0x0a0b0c, 0x010203, 0x111213],
        }
    }

    #[test]
    fn files_round_trip_and_bad_ones_are_refused() {
        let t = theme("Night sky");
        assert_eq!(Theme::parse(&t.to_bytes()), Ok(t.clone()));
        let text = String::from_utf8(t.to_bytes()).unwrap();
        let refused = |from: &str, to: &str| {
            assert!(text.contains(from));
            assert!(
                Theme::parse(text.replace(from, to).as_bytes()).is_err(),
                "{to}"
            );
        };
        refused("#102030", "#10203");
        refused("#102030", "#+10203");
        refused("#102030", "red");
        refused("\"version\": 1", "\"version\": 2");
        refused("\"format\": \"spicetheme\"", "\"format\": \"other\"");
        refused("Night sky", " \u{200b} ");
        refused("\"sidebar\"", "\"side\"");
        assert!(Theme::parse(b"").is_err() && Theme::parse(b"[]").is_err());
        assert!(Theme::parse(&vec![b' '; MAX_BYTES as usize + 1]).is_err());
    }

    #[test]
    fn built_in_themes_are_readable_and_unique() {
        assert!((10..=15).contains(&BUILT_IN.len()));
        let mut seen: Vec<&str> = crate::PRESETS.iter().map(|p| p.0).collect();
        for (name, colors) in BUILT_IN {
            assert!(readable(colors), "{name}");
            assert!(!seen.contains(name), "{name}");
            seen.push(name);
        }
        assert!(!readable(&[0, 0xffffff, 0, 0]));
    }

    #[test]
    fn collection_keeps_different_themes_with_one_name() {
        let base = std::env::temp_dir().join(format!("rios-themes-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let a = theme("Same name!");
        let b = Theme {
            colors: [1, 2, 3, 4],
            ..a.clone()
        };
        assert_eq!(add_own(&base, &a).unwrap(), "own-same-name");
        assert_eq!(add_own(&base, &a).unwrap(), "own-same-name");
        assert_eq!(add_own(&base, &b).unwrap(), "own-same-name-2");
        fs::write(folder(&base).join("junk.spicetheme"), "junk").unwrap();
        assert_eq!(collection(&base).len(), 2);
        remove(&base, "own-same-name").unwrap();
        assert_eq!(collection(&base)[0].theme, b);
        assert_eq!(own_id("../../\u{44f}"), "own-item");
        let _ = fs::remove_dir_all(&base);
    }
}
