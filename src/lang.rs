/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Translations, for the launcher and for the text this emulator draws over
//! the game, plus (as an option) the game's own text.
//!
//! Text is looked up where it is drawn, by its English wording, so code just
//! uses English strings. What has no translation stays English. Text a player
//! typed must not be looked up: wrap it in [raw].
//!
//! The tables are `res/lang/<code>.txt`, one `English == Translation` per line.
//! In the English part, `{n}` stands for a number, `{s}` for any text, and
//! `{t}` for any text that is translated itself; `{1}`, `{2}`... in the
//! translation put them back. Lines after `[game]` are for the game's text;
//! long ones are given by [hash] (`#1a2b3c4d == ...`) so that the game's
//! writing isn't copied here. `dev-scripts/lang-check.py` finds what is missing.

use rusttype::{Font, Point, PositionedGlyph, Scale};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

/// Who can draw a language: the fonts we ship, or one we have to find.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Script {
    Ours,
    Japanese,
    Korean,
    Chinese,
}

pub struct Language {
    pub code: &'static str,
    /// Its name, in the language itself.
    pub name: &'static str,
    script: Script,
    table: &'static str,
}

macro_rules! language {
    ($code:literal, $name:literal, $script:ident) => {
        Language {
            code: $code,
            name: $name,
            script: Script::$script,
            table: include_str!(concat!("../res/lang/", $code, ".txt")),
        }
    };
}

/// Every language. English comes first and has no table.
pub static LANGUAGES: [Language; 14] = [
    Language {
        code: "en",
        name: "English",
        script: Script::Ours,
        table: "",
    },
    language!("es", "Español", Ours),
    language!("pt", "Português (Brasil)", Ours),
    language!("fr", "Français", Ours),
    language!("de", "Deutsch", Ours),
    language!("it", "Italiano", Ours),
    language!("pl", "Polski", Ours),
    language!("lt", "Lietuvių", Ours),
    language!("tr", "Türkçe", Ours),
    language!("ru", "Русский", Ours),
    language!("uk", "Українська", Ours),
    language!("ja", "日本語", Japanese),
    language!("ko", "한국어", Korean),
    language!("zh", "简体中文", Chinese),
];

/// For the game: the language's code. The launcher sets it.
pub const ENV: &str = "TOUCHHLE_LANG";
/// For the game: `1` translates the game's own text too.
pub const GAME_ENV: &str = "TOUCHHLE_TRANSLATE_GAME";

const UNSET: usize = usize::MAX;
static CURRENT: AtomicUsize = AtomicUsize::new(UNSET);

fn current() -> usize {
    match CURRENT.load(Ordering::Relaxed) {
        UNSET => {
            let i = std::env::var(ENV).ok().and_then(|c| index_of(&c));
            let i = i.unwrap_or(0);
            CURRENT.store(i, Ordering::Relaxed);
            i
        }
        i => i,
    }
}

fn index_of(code: &str) -> Option<usize> {
    LANGUAGES.iter().position(|l| l.code == code.trim())
}

/// Switches to the language with this code, or to the system's language if
/// the code is empty or unknown.
pub fn set(code: &str) {
    let i = index_of(code)
        .filter(|&i| LANGUAGES[i].available())
        .or_else(system)
        .unwrap_or(0);
    CURRENT.store(i, Ordering::Relaxed);
}

pub fn code() -> &'static str {
    LANGUAGES[current()].code
}

/// Whether anything needs translating.
pub fn active() -> bool {
    current() != 0
}

/// The first language the system asks for that we have.
fn system() -> Option<usize> {
    static SYSTEM: OnceLock<Option<usize>> = OnceLock::new();
    *SYSTEM.get_or_init(|| {
        sdl2::locale::get_preferred_locales()
            .find_map(|l| from_locale(&l.lang, l.country.as_deref()))
            .filter(|&i| LANGUAGES[i].available())
    })
}

fn from_locale(lang: &str, country: Option<&str>) -> Option<usize> {
    // Traditional Chinese readers get English, not simplified Chinese.
    if lang == "zh" && matches!(country, Some("TW" | "HK" | "MO" | "Hant")) {
        return Some(0);
    }
    index_of(lang)
}

impl Language {
    /// Whether this computer can draw it.
    pub fn available(&self) -> bool {
        self.script == Script::Ours || font_file(self.script).is_some() && !failed(self.script)
    }
}

// ---- looking text up ----

/// Marks text that is never translated: names, file names, what players type.
/// Every place that draws launcher text knows the mark and leaves it out.
pub fn raw(s: &str) -> String {
    if active() {
        format!("{RAW}{s}")
    } else {
        s.to_string()
    }
}

/// A save's name: the player's own words, except for the first save's.
pub fn save_name(name: &str) -> String {
    if name == "Main" {
        name.to_string()
    } else {
        raw(name)
    }
}

const RAW: char = '\u{2060}';

/// `s` in the chosen language, or `s` itself.
pub fn tr(s: &str) -> Cow<'_, str> {
    if !active() {
        return Cow::Borrowed(s);
    }
    if let Some(s) = s.strip_prefix(RAW) {
        return Cow::Borrowed(s);
    }
    match cached(s, false) {
        Some(t) => Cow::Owned(t.to_string()),
        None => Cow::Borrowed(s),
    }
}

/// The game's own text in the chosen language, if there is a translation and
/// the player wants it.
pub fn game(s: &str) -> Option<Rc<str>> {
    static ON: OnceLock<bool> = OnceLock::new();
    let on = *ON.get_or_init(|| std::env::var(GAME_ENV).is_ok_and(|v| v == "1"));
    (on && game_can_draw()).then(|| cached(s, true)).flatten()
}

/// The game's text drawing has our fonts and Noto Sans JP only.
pub fn game_can_draw() -> bool {
    active() && matches!(LANGUAGES[current()].script, Script::Ours | Script::Japanese)
}

/// Upper case, the way the chosen language does it.
pub fn upper(s: &str) -> String {
    if code() == "tr" {
        s.replace('i', "İ").to_uppercase()
    } else {
        s.to_uppercase()
    }
}

fn cached(s: &str, game: bool) -> Option<Rc<str>> {
    type Cache = HashMap<String, Option<Rc<str>>>;
    thread_local! {
        /// The language, then the launcher's texts and the game's.
        static CACHE: RefCell<(usize, [Cache; 2])> = RefCell::default();
    }
    let lang = current();
    CACHE.with(|c| {
        let (of, caches) = &mut *c.borrow_mut();
        if *of != lang {
            *of = lang;
            caches.iter_mut().for_each(Cache::clear);
        }
        let cache = &mut caches[game as usize];
        if let Some(known) = cache.get(s) {
            return known.clone();
        }
        // Texts with counters in them come and go; don't keep them all.
        if cache.len() > 4000 {
            cache.clear();
        }
        let found = table(lang).section(game).find(s, 0).map(Rc::from);
        cache.insert(s.to_string(), found.clone());
        found
    })
}

struct Pattern {
    /// The text around the placeholders: one more than there are of them.
    text: Vec<&'static str>,
    kinds: Vec<u8>,
    to: &'static str,
}

#[derive(Default)]
struct Section {
    exact: HashMap<&'static str, &'static str>,
    /// The same in capitals, for text that is drawn in capitals.
    capitals: HashMap<String, &'static str>,
    hashed: HashMap<u32, &'static str>,
    /// The ones that say most first.
    patterns: Vec<Pattern>,
}

struct Table {
    launcher: Section,
    game: Section,
}

impl Table {
    fn section(&self, game: bool) -> &Section {
        if game {
            &self.game
        } else {
            &self.launcher
        }
    }
}

fn table(lang: usize) -> &'static Table {
    static TABLES: [OnceLock<Table>; LANGUAGES.len()] =
        [const { OnceLock::new() }; LANGUAGES.len()];
    TABLES[lang].get_or_init(|| {
        let text = LANGUAGES[lang].table;
        let (launcher, game) = text.split_once("\n[game]").unwrap_or((text, ""));
        Table {
            launcher: Section::parse(launcher),
            game: Section::parse(game),
        }
    })
}

/// Names a long text of the game in the tables (FNV-1a of its trimmed text).
pub fn hash(s: &str) -> u32 {
    s.bytes()
        .fold(0x811c_9dc5, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193))
}

impl Section {
    fn parse(text: &'static str) -> Section {
        let mut s = Section::default();
        for line in text.lines() {
            if line.starts_with("# ") {
                continue;
            }
            let Some((en, to)) = line.split_once(" == ") else {
                continue;
            };
            let (en, to) = (en.trim(), to.trim());
            if to.is_empty() {
                continue;
            }
            if let Some(h) = en.strip_prefix('#') {
                if let Ok(h) = u32::from_str_radix(h, 16) {
                    s.hashed.insert(h, to);
                }
            } else if let Some(p) = Pattern::parse(en, to) {
                s.patterns.push(p);
            } else {
                s.exact.insert(en, to);
                s.capitals.insert(en.to_uppercase(), to);
            }
        }
        s.patterns
            .sort_by_key(|p| std::cmp::Reverse(p.text.iter().map(|t| t.len()).sum::<usize>()));
        s
    }

    fn find(&self, s: &str, depth: u8) -> Option<String> {
        let core = s.trim();
        if core.is_empty() {
            return None;
        }
        let to = self.find_core(core, depth)?.replace("\\n", "\n");
        // Spaces around the text are part of the layout.
        let start = s.len() - s.trim_start().len();
        Some(format!("{}{to}{}", &s[..start], &s[start + core.len()..]))
    }

    fn find_core(&self, s: &str, depth: u8) -> Option<String> {
        if let Some(to) = self.exact.get(s) {
            return Some(to.to_string());
        }
        if !self.hashed.is_empty() {
            if let Some(to) = self.hashed.get(&hash(s)) {
                return Some(to.to_string());
            }
        }
        if s.chars().all(|c| !c.is_lowercase()) {
            if let Some(to) = self.capitals.get(s) {
                return Some(upper(to));
            }
        }
        self.patterns.iter().find_map(|p| {
            let holes = p.matches(s)?;
            let mut out = String::with_capacity(s.len() * 2);
            let mut rest = p.to;
            while let Some(at) = rest.find('{') {
                out.push_str(&rest[..at]);
                let i = rest
                    .as_bytes()
                    .get(at + 1)
                    .map_or(0, |b| b.wrapping_sub(b'1')) as usize;
                if let Some(h) = holes.get(i) {
                    let inner = (p.kinds[i] == b't' && depth < 3)
                        .then(|| self.find(h, depth + 1))
                        .flatten();
                    out.push_str(inner.as_deref().unwrap_or(h));
                }
                rest = rest.get(at + 3..).unwrap_or("");
            }
            out.push_str(rest);
            Some(out)
        })
    }
}

impl Pattern {
    /// None if there is no placeholder in it.
    fn parse(en: &'static str, to: &'static str) -> Option<Pattern> {
        let (mut text, mut kinds) = (Vec::new(), Vec::new());
        let (mut from, mut at) = (0, 0);
        while let Some(i) = en[at..].find('{') {
            let i = at + i;
            at = i + 1;
            let b = en.as_bytes();
            if matches!(b.get(i + 1), Some(b'n' | b's' | b't')) && b.get(i + 2) == Some(&b'}') {
                text.push(&en[from..i]);
                kinds.push(b[i + 1]);
                from = i + 3;
                at = from;
            }
        }
        text.push(&en[from..]);
        (!kinds.is_empty()).then_some(Pattern { text, kinds, to })
    }

    /// What is in the placeholders, if the text fits.
    fn matches<'a>(&self, s: &'a str) -> Option<Vec<&'a str>> {
        let rest = s.strip_prefix(self.text[0])?;
        if !rest.ends_with(self.text[self.text.len() - 1]) {
            return None;
        }
        let mut holes = Vec::with_capacity(self.kinds.len());
        self.fill(rest, 0, &mut holes).then_some(holes)
    }

    fn fill<'a>(&self, s: &'a str, i: usize, holes: &mut Vec<&'a str>) -> bool {
        let next = self.text[i + 1];
        let last = i + 1 == self.kinds.len();
        let ok = |h: &str| {
            !h.is_empty()
                && (self.kinds[i] != b'n'
                    || h.bytes().any(|b| b.is_ascii_digit())
                        && h.bytes()
                            .all(|b| b.is_ascii_digit() || b".,:%+-x/".contains(&b)))
        };
        if last {
            let h = s.strip_suffix(next).filter(|h| ok(h));
            holes.extend(h);
            return h.is_some();
        }
        if next.is_empty() {
            return false; // two placeholders in a row can't be told apart
        }
        for (at, _) in s.match_indices(next) {
            if ok(&s[..at]) {
                holes.push(&s[..at]);
                if self.fill(&s[at + next.len()..], i + 1, holes) {
                    return true;
                }
                holes.pop();
            }
        }
        false
    }
}

// ---- drawing scripts our fonts don't have ----

/// Whether it belongs to a script our Latin fonts can't draw.
pub fn is_wide(c: char) -> bool {
    c >= '\u{1100}'
        && matches!(c as u32, 0x1100..=0x11ff | 0x2e80..=0xd7ff | 0xf900..=0xfaff | 0xfe30..=0xfe4f | 0xff00..=0xffef | 0x20000..=0x3ffff)
}

/// Like [Font::layout], with the system's fonts for what `font` lacks.
pub fn layout<'f>(
    font: &Font<'f>,
    s: &str,
    scale: Scale,
    start: Point<f32>,
) -> Vec<PositionedGlyph<'f>> {
    if s.is_ascii() || !s.chars().any(is_wide) {
        return font.layout(s, scale, start).collect();
    }
    let em = |f: &Font| {
        let v = f.v_metrics_unscaled();
        f.units_per_em() as f32 / (v.ascent - v.descent).max(1.0)
    };
    let mut x = start.x;
    s.chars()
        .map(|c| {
            let other = if is_wide(c) { fallback(c) } else { None };
            let g = match other {
                // The same letter size, whatever line height the font asks for.
                Some(f) => f
                    .glyph(c)
                    .scaled(Scale::uniform(scale.y * em(font) / em(f))),
                None => font.glyph(c).scaled(scale),
            };
            let at = rusttype::point(x, start.y);
            x += g.h_metrics().advance_width;
            g.positioned(at)
        })
        .collect()
}

/// How wide `s` is when drawn with [layout].
pub fn width(font: &Font, s: &str, scale: Scale) -> f32 {
    layout(font, s, scale, rusttype::point(0.0, 0.0))
        .last()
        .map_or(0.0, |g| {
            g.position().x + g.unpositioned().h_metrics().advance_width
        })
}

fn fallback(c: char) -> Option<&'static Font<'static>> {
    let own = LANGUAGES[current()].script;
    [own, Script::Japanese, Script::Korean, Script::Chinese]
        .into_iter()
        .filter(|s| *s != Script::Ours)
        .find_map(|s| script_font(s).filter(|f| f.glyph(c).id().0 != 0))
}

fn slot(script: Script) -> &'static OnceLock<Option<Font<'static>>> {
    static FONTS: [OnceLock<Option<Font<'static>>>; 4] = [const { OnceLock::new() }; 4];
    &FONTS[script as usize]
}

/// Whether the font turned out not to work.
fn failed(script: Script) -> bool {
    matches!(slot(script).get(), Some(None))
}

/// The font for a script, read when it is first needed.
fn script_font(script: Script) -> Option<&'static Font<'static>> {
    slot(script)
        .get_or_init(|| {
            let bytes = match font_file(script)? {
                FontFile::Bundled(p) => {
                    let mut b = Vec::new();
                    let mut f = crate::paths::ResourceFile::open(p).ok()?;
                    f.get().read_to_end(&mut b).ok()?;
                    b
                }
                FontFile::System(p) => std::fs::read(p).ok()?,
            };
            let font = Font::try_from_vec_and_index(bytes, 0)?;
            // Its letters must be there and have a shape.
            let sample = LANGUAGES.iter().find(|l| l.script == script)?.name;
            sample
                .chars()
                .all(|c| {
                    let g = font.glyph(c);
                    g.id().0 != 0
                        && g.scaled(Scale::uniform(20.0))
                            .exact_bounding_box()
                            .is_some()
                })
                .then_some(font)
        })
        .as_ref()
}

enum FontFile {
    Bundled(&'static str),
    System(PathBuf),
}

/// The file to read a script's font from.
fn font_file(script: Script) -> Option<&'static FontFile> {
    static FILES: [OnceLock<Option<FontFile>>; 4] = [const { OnceLock::new() }; 4];
    FILES[script as usize]
        .get_or_init(|| {
            const NOTO_JP: &str = "touchHLE_fonts/NotoSansJP-Regular.otf";
            if script == Script::Japanese && crate::paths::ResourceFile::open(NOTO_JP).is_ok() {
                return Some(FontFile::Bundled(NOTO_JP));
            }
            system_font(script).map(FontFile::System)
        })
        .as_ref()
}

/// A font that comes with the system, best first.
fn system_font(script: Script) -> Option<PathBuf> {
    let names: &[&str] = match script {
        Script::Ours => &[],
        Script::Japanese => &[
            "YuGothM.ttc",
            "meiryo.ttc",
            "msgothic.ttc",
            "ヒラギノ角ゴシック W3.ttc",
            "NotoSansCJK-Regular.ttc",
            "NotoSansCJKjp-Regular.otf",
            "NotoSansJP-Regular.otf",
            "NotoSansJP-Regular.ttf",
            "ipag.ttf",
            "TakaoGothic.ttf",
            "VL-Gothic-Regular.ttf",
        ],
        Script::Korean => &[
            "malgun.ttf",
            "gulim.ttc",
            "AppleSDGothicNeo.ttc",
            "AppleGothic.ttf",
            "NotoSansCJK-Regular.ttc",
            "NotoSansCJKkr-Regular.otf",
            "NotoSansKR-Regular.otf",
            "NotoSansKR-Regular.ttf",
            "NanumGothic.ttf",
            "UnDotum.ttf",
        ],
        Script::Chinese => &[
            "msyh.ttc",
            "msyh.ttf",
            "simsun.ttc",
            "simhei.ttf",
            "PingFang.ttc",
            "Hiragino Sans GB.ttc",
            "STHeiti Light.ttc",
            "NotoSansCJK-Regular.ttc",
            "NotoSansCJKsc-Regular.otf",
            "NotoSansSC-Regular.otf",
            "NotoSansSC-Regular.ttf",
            "SourceHanSansCN-Regular.otf",
            "wqy-microhei.ttc",
            "wqy-zenhei.ttc",
            "DroidSansFallbackFull.ttf",
            "DroidSansFallback.ttf",
        ],
    };
    static INSTALLED: OnceLock<HashMap<String, PathBuf>> = OnceLock::new();
    let installed = INSTALLED.get_or_init(installed_fonts);
    names
        .iter()
        .find_map(|n| installed.get(&n.to_lowercase()).cloned())
}

/// Every font file of the system, by its name in lower case.
fn installed_fonts() -> HashMap<String, PathBuf> {
    let home = std::env::var_os(if cfg!(windows) {
        "LOCALAPPDATA"
    } else {
        "HOME"
    });
    let home = home.map(PathBuf::from).unwrap_or_default();
    let mut dirs: Vec<(PathBuf, u8)> = if cfg!(windows) {
        let win = std::env::var_os("SystemRoot").map_or_else(|| "C:/Windows".into(), PathBuf::from);
        vec![
            (win.join("Fonts"), 0),
            (home.join("Microsoft/Windows/Fonts"), 0),
        ]
    } else if cfg!(target_os = "macos") {
        vec![
            ("/System/Library/Fonts".into(), 1),
            ("/Library/Fonts".into(), 1),
            (home.join("Library/Fonts"), 1),
        ]
    } else {
        vec![
            ("/usr/share/fonts".into(), 5),
            ("/usr/local/share/fonts".into(), 5),
            (home.join(".local/share/fonts"), 5),
            (home.join(".fonts"), 5),
        ]
    };
    let mut out = HashMap::new();
    while let Some((dir, deeper)) = dirs.pop() {
        let Ok(files) = std::fs::read_dir(dir) else {
            continue;
        };
        for f in files.flatten() {
            let path = f.path();
            if path.is_dir() {
                if deeper > 0 {
                    dirs.push((path, deeper - 1));
                }
            } else {
                out.insert(f.file_name().to_string_lossy().to_lowercase(), path);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section() -> Section {
        Section::parse(
            "# note\nSettings == Ajustes\nLevel {n} == Nivel {1}\nMade \"{s}\" from {s}. == Hecho {2} de {1}.\n\
             {n} of {n} files == {2}: {1}\n{t} Go on. == {1} Sigue.\nOff == No\n#4b9f3f5e == x\n{s} is on == {1} va\nTwo\\n == Dos\\nlineas\n",
        )
    }

    #[test]
    fn finds_text_and_patterns() {
        let s = section();
        let f = |t: &str| s.find(t, 0);
        assert_eq!(f("Settings").as_deref(), Some("Ajustes"));
        assert_eq!(f("  Settings\n").as_deref(), Some("  Ajustes\n"));
        assert_eq!(f("SETTINGS").as_deref(), Some("AJUSTES"));
        assert_eq!(f("Level 12").as_deref(), Some("Nivel 12"));
        assert_eq!(f("Level up"), None);
        assert_eq!(f("3 of 1,200 files").as_deref(), Some("1,200: 3"));
        // Names are put back as they are; a translated part is translated.
        assert_eq!(
            f("Made \"Settings\" from Off.").as_deref(),
            Some("Hecho Off de Settings.")
        );
        assert_eq!(f("Level 3 Go on.").as_deref(), Some("Nivel 3 Sigue."));
        assert_eq!(f("Something else"), None);
        assert_eq!(f(""), None);
    }

    #[test]
    fn system_languages() {
        let code = |l, c| from_locale(l, c).map(|i| LANGUAGES[i].code);
        assert_eq!(code("lt", Some("LT")), Some("lt"));
        assert_eq!(code("pt", Some("PT")), Some("pt"));
        assert_eq!(code("zh", Some("TW")), Some("en"));
        assert_eq!(code("zh", Some("CN")), Some("zh"));
        assert_eq!(code("sv", None), None);
    }

    /// Every table reads, says the same things, and can be drawn.
    #[test]
    fn tables_are_sound() {
        let count = |s: &Section| s.exact.len() + s.patterns.len() + s.hashed.len();
        let latin: &[&[u8]] = &[
            include_bytes!("../touchHLE_fonts/LiberationSans-Regular.ttf"),
            include_bytes!("../touchHLE_fonts/LiberationSans-Bold.ttf"),
            include_bytes!("../touchHLE_fonts/Inter.ttf"),
        ];
        let latin: Vec<_> = latin
            .iter()
            .map(|b| Font::try_from_bytes(b).unwrap())
            .collect();
        let first = count(&table(1).launcher);
        let first_game = count(&table(1).game);
        assert!(first > 500 && first_game > 250);
        for (i, l) in LANGUAGES.iter().enumerate().skip(1) {
            let t = table(i);
            assert_eq!(count(&t.launcher), first, "{}", l.code);
            let in_game = matches!(l.script, Script::Ours | Script::Japanese);
            assert_eq!(count(&t.game), if in_game { first_game } else { 0 }, "{}", l.code);
            for s in [&t.launcher, &t.game] {
                let texts = s.exact.values().chain(s.hashed.values());
                for to in texts.chain(s.patterns.iter().map(|p| &p.to)) {
                    for c in to.chars().filter(|c| !is_wide(*c)) {
                        for f in &latin {
                            assert_ne!(f.glyph(c).id().0, 0, "{}: {c:?} in {to}", l.code);
                        }
                    }
                }
            }
        }
    }
}
