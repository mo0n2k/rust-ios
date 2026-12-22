//! Editing the text of the focused box: the caret, the selection and the
//! editing keys. Pure, so it is tested without a window. `ui.rs` feeds it
//! the frame's input and draws the result.

/// One input event for the focused box, in the order it happened.
#[derive(Clone, Debug, PartialEq)]
pub enum EditEv {
    /// Typed or pasted text.
    Text(String),
    /// A key, by its SDL name ("Left", "Home", "A"...). `cmd` is Ctrl, or
    /// Cmd on a Mac.
    Key {
        name: String,
        shift: bool,
        cmd: bool,
    },
}

impl EditEv {
    /// A key from a test hook such as "ctrl+a" or "shift+Left".
    pub fn parse_key(s: &str) -> EditEv {
        let mut parts: Vec<&str> = s.split('+').collect();
        let name = parts.pop().unwrap_or_default().to_string();
        let has = |m: &[&str]| {
            parts
                .iter()
                .any(|p| m.iter().any(|m| p.eq_ignore_ascii_case(m)))
        };
        EditEv::Key {
            name,
            shift: has(&["shift"]),
            cmd: has(&["ctrl", "cmd", "gui"]),
        }
    }
}

/// Caret and selection, as char indices. The selection runs between
/// `anchor` and `pos`; it is empty when they are equal.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Caret {
    pub pos: usize,
    pub anchor: usize,
}

impl Caret {
    pub fn at(pos: usize) -> Caret {
        Caret { pos, anchor: pos }
    }
    /// The selection as (start, end), start <= end.
    pub fn range(&self) -> (usize, usize) {
        (self.pos.min(self.anchor), self.pos.max(self.anchor))
    }
    pub fn has_selection(&self) -> bool {
        self.pos != self.anchor
    }
}

fn byte(s: &str, i: usize) -> usize {
    s.char_indices().nth(i).map_or(s.len(), |(b, _)| b)
}

/// The text between two char indices.
pub fn slice(s: &str, a: usize, b: usize) -> &str {
    &s[byte(s, a)..byte(s, b)]
}

fn delete_range(s: &mut String, c: &mut Caret) {
    let (a, b) = c.range();
    let (ba, bb) = (byte(s, a), byte(s, b));
    s.replace_range(ba..bb, "");
    *c = Caret::at(a);
}

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// The word (or run of other characters) around char index `i`.
pub fn word_at(s: &str, i: usize) -> (usize, usize) {
    let chars: Vec<char> = s.chars().collect();
    if chars.is_empty() {
        return (0, 0);
    }
    // Between two characters, prefer the one on the left at the end of text.
    let i = i.min(chars.len() - 1);
    let kind = |ch: char| {
        if is_word(ch) {
            0
        } else if ch.is_whitespace() {
            1
        } else {
            2
        }
    };
    let k = kind(chars[i]);
    let mut a = i;
    while a > 0 && kind(chars[a - 1]) == k {
        a -= 1;
    }
    let mut b = i + 1;
    while b < chars.len() && kind(chars[b]) == k {
        b += 1;
    }
    (a, b)
}

/// Caret index nearest to `x`, given the x of every caret stop (one more
/// than the number of chars; see `Canvas::caret_stops`).
pub fn index_at(stops: &[i32], x: i32) -> usize {
    let mut best = 0;
    for (i, s) in stops.iter().enumerate() {
        if (s - x).abs() < (stops[best] - x).abs() {
            best = i;
        }
    }
    best
}

/// What a box accepts: a char limit, which chars, and a mapping (e.g.
/// upper case for hex codes).
pub struct Rules<'a> {
    pub max: usize,
    pub allow: &'a dyn Fn(char) -> bool,
    pub map: fn(char) -> char,
}

fn insert(s: &mut String, c: &mut Caret, text: &str, r: &Rules) {
    if c.has_selection() {
        delete_range(s, c);
    }
    for ch in text.chars().filter(|ch| !ch.is_control() && (r.allow)(*ch)) {
        if s.chars().count() >= r.max {
            break;
        }
        let ch = (r.map)(ch);
        s.insert(byte(s, c.pos), ch);
        c.pos += 1;
        c.anchor = c.pos;
    }
}

/// Applies the frame's events to `s`. `typed`/`backspace` are used only
/// when `evs` holds none of their kind (the test hooks set those directly).
/// Returns text to copy to the clipboard (Ctrl+C or Ctrl+X).
pub fn apply(
    s: &mut String,
    c: &mut Caret,
    evs: &[EditEv],
    typed: &str,
    backspace: bool,
    r: &Rules,
) -> Option<String> {
    let n = s.chars().count();
    c.pos = c.pos.min(n);
    c.anchor = c.anchor.min(n);
    let mut copy = None;
    let mut saw_text = false;
    let mut saw_back = false;
    for ev in evs {
        match ev {
            EditEv::Text(t) => {
                saw_text = true;
                insert(s, c, t, r);
            }
            EditEv::Key { name, shift, cmd } => {
                let n = s.chars().count();
                let mv = |c: &mut Caret, to: usize| {
                    c.pos = to;
                    if !shift {
                        c.anchor = to;
                    }
                };
                match name.to_ascii_lowercase().as_str() {
                    "backspace" => {
                        saw_back = true;
                        if c.has_selection() {
                            delete_range(s, c);
                        } else if c.pos > 0 {
                            c.anchor = if *cmd { word_left(s, c.pos) } else { c.pos - 1 };
                            delete_range(s, c);
                        }
                    }
                    "delete" => {
                        if c.has_selection() {
                            delete_range(s, c);
                        } else if c.pos < n {
                            c.anchor = if *cmd {
                                word_right(s, c.pos)
                            } else {
                                c.pos + 1
                            };
                            delete_range(s, c);
                        }
                    }
                    "left" => {
                        let to = if *cmd {
                            word_left(s, c.pos)
                        } else if c.has_selection() && !shift {
                            c.range().0
                        } else {
                            c.pos.saturating_sub(1)
                        };
                        mv(c, to);
                    }
                    "right" => {
                        let to = if *cmd {
                            word_right(s, c.pos)
                        } else if c.has_selection() && !shift {
                            c.range().1
                        } else {
                            (c.pos + 1).min(n)
                        };
                        mv(c, to);
                    }
                    "home" | "up" => mv(c, 0),
                    "end" | "down" => mv(c, n),
                    "a" if *cmd => *c = Caret { pos: n, anchor: 0 },
                    "c" if *cmd && c.has_selection() => {
                        let (a, b) = c.range();
                        copy = Some(slice(s, a, b).to_string());
                    }
                    "x" if *cmd && c.has_selection() => {
                        let (a, b) = c.range();
                        copy = Some(slice(s, a, b).to_string());
                        delete_range(s, c);
                    }
                    _ => (),
                }
            }
        }
    }
    if !saw_text && !typed.is_empty() {
        insert(s, c, typed, r);
    }
    if !saw_back && backspace {
        apply(s, c, &[EditEv::parse_key("Backspace")], "", false, r);
    }
    copy
}

fn word_left(s: &str, i: usize) -> usize {
    let chars: Vec<char> = s.chars().collect();
    let mut i = i.min(chars.len());
    while i > 0 && !is_word(chars[i - 1]) {
        i -= 1;
    }
    while i > 0 && is_word(chars[i - 1]) {
        i -= 1;
    }
    i
}

fn word_right(s: &str, i: usize) -> usize {
    let chars: Vec<char> = s.chars().collect();
    let mut i = i.min(chars.len());
    while i < chars.len() && !is_word(chars[i]) {
        i += 1;
    }
    while i < chars.len() && is_word(chars[i]) {
        i += 1;
    }
    i
}

/// Horizontal scroll for a box `avail` wide holding text of caret stops
/// `stops`: keeps the caret at `pos` in view, moving `off` as little as it
/// can. Returns the new offset.
pub fn scroll_for(stops: &[i32], pos: usize, off: i32, avail: i32) -> i32 {
    let tw = *stops.last().unwrap_or(&0);
    let room = avail - 3;
    if tw <= room {
        return 0;
    }
    let cx = stops[pos.min(stops.len() - 1)];
    let mut off = off;
    if cx - off > room {
        off = cx - room;
    }
    if cx < off {
        off = cx;
    }
    off.clamp(0, tw - room)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn any(_: char) -> bool {
        true
    }
    fn same(c: char) -> char {
        c
    }
    const R: Rules = Rules {
        max: 400,
        allow: &any,
        map: same,
    };
    fn key(k: &str) -> EditEv {
        EditEv::parse_key(k)
    }
    fn run(s: &str, c: Caret, evs: &[EditEv]) -> (String, Caret, Option<String>) {
        let mut s = s.to_string();
        let mut c = c;
        let copy = apply(&mut s, &mut c, evs, "", false, &R);
        (s, c, copy)
    }

    #[test]
    fn select_all_then_delete_clears() {
        let (s, c, _) = run(
            "C:\\games\\x.ipa",
            Caret::at(3),
            &[key("ctrl+a"), key("Backspace")],
        );
        assert_eq!((s.as_str(), c), ("", Caret::at(0)));
        let (s, _, _) = run("abc", Caret::at(0), &[key("cmd+A"), key("Delete")]);
        assert_eq!(s, "");
    }

    #[test]
    fn typing_replaces_the_selection_and_inserts_at_the_caret() {
        let (s, c, _) = run(
            "hello world",
            Caret { pos: 5, anchor: 0 },
            &[EditEv::Text("bye".into())],
        );
        assert_eq!((s.as_str(), c.pos), ("bye world", 3));
        let (s, _, _) = run("ac", Caret::at(1), &[EditEv::Text("b".into())]);
        assert_eq!(s, "abc");
    }

    #[test]
    fn arrows_home_end_and_shift_select() {
        let (_, c, _) = run("abcd", Caret::at(2), &[key("Home")]);
        assert_eq!(c, Caret::at(0));
        let (_, c, _) = run("abcd", Caret::at(0), &[key("shift+End")]);
        assert_eq!(c.range(), (0, 4));
        let (_, c, _) = run(
            "abcd",
            Caret::at(3),
            &[key("shift+Left"), key("shift+Left")],
        );
        assert_eq!(c.range(), (1, 3));
        // An arrow without Shift collapses the selection to its edge.
        let (_, c, _) = run("abcd", Caret { pos: 3, anchor: 1 }, &[key("Left")]);
        assert_eq!(c, Caret::at(1));
        let (s, _, _) = run("abcd", Caret::at(1), &[key("Delete")]);
        assert_eq!(s, "acd");
    }

    #[test]
    fn copy_and_cut_the_selection() {
        let (s, _, copy) = run("one two", Caret { pos: 7, anchor: 4 }, &[key("ctrl+c")]);
        assert_eq!((s.as_str(), copy.as_deref()), ("one two", Some("two")));
        let (s, c, copy) = run("one two", Caret { pos: 3, anchor: 0 }, &[key("ctrl+x")]);
        assert_eq!(
            (s.as_str(), c, copy.as_deref()),
            (" two", Caret::at(0), Some("one"))
        );
        // Nothing selected: nothing copied.
        assert_eq!(run("one", Caret::at(1), &[key("ctrl+c")]).2, None);
    }

    #[test]
    fn words_limits_and_fallbacks() {
        assert_eq!(word_at("C:\\My Games\\x.ipa", 4), (3, 5));
        assert_eq!(word_at("abc", 9), (0, 3));
        assert_eq!(index_at(&[0, 8, 16, 24], 13), 2);
        // The limit and the filter hold for typing and pasting.
        let digits = |c: char| c.is_ascii_digit();
        let r = Rules {
            max: 3,
            allow: &digits,
            map: same,
        };
        let (mut s, mut c) = (String::new(), Caret::default());
        apply(
            &mut s,
            &mut c,
            &[EditEv::Text("1a2b34".into())],
            "",
            false,
            &r,
        );
        assert_eq!(s, "123");
        // Test hooks set typed/backspace without events.
        apply(&mut s, &mut c, &[], "", true, &r);
        assert_eq!(s, "12");
        apply(&mut s, &mut c, &[], "9", false, &r);
        assert_eq!(s, "129");
        // Multi-byte characters are counted as chars.
        let (s, _, _) = run("héllo", Caret::at(2), &[key("Backspace")]);
        assert_eq!(s, "hllo");
    }

    #[test]
    fn scrolling_keeps_the_caret_in_view() {
        let stops: Vec<i32> = (0..=100).map(|i| i * 10).collect();
        assert_eq!(scroll_for(&stops[..5], 4, 0, 200), 0);
        let off = scroll_for(&stops, 100, 0, 200);
        assert_eq!(off, 1000 - 197);
        // Moving home scrolls back to the start.
        assert_eq!(scroll_for(&stops, 0, off, 200), 0);
        // Inside the view: no change.
        assert_eq!(scroll_for(&stops, 90, off, 200), off);
    }
}
