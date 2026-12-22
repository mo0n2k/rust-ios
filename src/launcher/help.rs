/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The "Help" page: docs/HELP.md (the single source of the guide, also read
//! on GitHub) built into the launcher and drawn with a small Markdown
//! subset: `##` sections (collapsible cards), `###` headings, paragraphs,
//! `*`/`-` and numbered lists, **bold**, `inline code` and [links](url)
//! (shown as their text). A search box shows only the sections that
//! contain every typed word, opened.

use crate::ui::*;
use std::cell::RefCell;

const HELP_MD: &str = include_str!("../../docs/HELP.md");

const SCROLL_ID: u32 = 950;
const SEARCH_ID: u32 = 951;

/// Body text size and line height.
const BODY: f32 = 13.0;
const LH: i32 = 20;
const HEAD: f32 = 14.0;
/// Section header height, inner padding and the gap between cards.
const HDR: i32 = 44;
const PAD: i32 = 18;
const GAP: i32 = 10;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Style {
    Normal,
    Bold,
    Code,
}

#[derive(Clone, Debug, PartialEq)]
struct Span {
    text: String,
    style: Style,
}

#[derive(Clone, Debug, PartialEq)]
enum Block {
    Heading(String),
    Para(String),
    /// A list item: nesting depth, marker ("" for a bullet, "1." etc.).
    Item(u8, String, String),
    Code(String),
}

struct Section {
    title: String,
    blocks: Vec<Block>,
    /// Lowercase plain text of the title and body, for search.
    haystack: String,
}

struct Doc {
    intro: Vec<Block>,
    sections: Vec<Section>,
}

/// Splits the guide into the text before the first `##` and its sections.
fn parse(md: &str) -> Doc {
    let mut intro = vec![];
    let mut sections: Vec<Section> = vec![];
    let mut in_code = false;
    // A paragraph or list item that the next plain line continues.
    let mut open = false;
    for raw in md.lines() {
        let blocks = match sections.last_mut() {
            Some(s) => &mut s.blocks,
            None => &mut intro,
        };
        let line = raw.trim_end();
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
            open = false;
            continue;
        }
        if in_code {
            blocks.push(Block::Code(line.to_string()));
            continue;
        }
        let t = line.trim_start();
        if t.is_empty() {
            open = false;
            continue;
        }
        let indent = ((line.len() - t.len()) / 2).min(3) as u8;
        if let Some(title) = t.strip_prefix("## ") {
            sections.push(Section {
                title: title.trim().to_string(),
                blocks: vec![],
                haystack: String::new(),
            });
            open = false;
        } else if t.starts_with("# ") {
            open = false; // The page title: the launcher shows its own.
        } else if let Some(h) = t.strip_prefix("### ") {
            blocks.push(Block::Heading(h.trim().to_string()));
            open = false;
        } else if let Some(rest) = t.strip_prefix("* ").or_else(|| t.strip_prefix("- ")) {
            blocks.push(Block::Item(indent, String::new(), rest.to_string()));
            open = true;
        } else if let Some((num, rest)) = numbered(t) {
            blocks.push(Block::Item(indent, num, rest.to_string()));
            open = true;
        } else if open {
            match blocks.last_mut() {
                Some(Block::Para(p)) | Some(Block::Item(_, _, p)) => {
                    p.push(' ');
                    p.push_str(t);
                }
                _ => blocks.push(Block::Para(t.to_string())),
            }
        } else {
            blocks.push(Block::Para(t.to_string()));
            open = true;
        }
    }
    for s in &mut sections {
        let mut h = plain(&s.title);
        for b in &s.blocks {
            h.push('\n');
            h.push_str(&plain(match b {
                Block::Heading(t) | Block::Para(t) | Block::Item(_, _, t) | Block::Code(t) => t,
            }));
        }
        s.haystack = h.to_lowercase();
    }
    Doc { intro, sections }
}

/// "12. text" -> ("12.", "text").
fn numbered(t: &str) -> Option<(String, &str)> {
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 || digits > 3 {
        return None;
    }
    let rest = t[digits..].strip_prefix(". ")?;
    Some((format!("{}.", &t[..digits]), rest))
}

/// Inline Markdown: **bold**, `code` and [text](url) (kept as text).
fn inline(s: &str) -> Vec<Span> {
    let mut out: Vec<Span> = vec![];
    let mut cur = String::new();
    let mut bold = false;
    let flush = |out: &mut Vec<Span>, cur: &mut String, style: Style| {
        if !cur.is_empty() {
            out.push(Span {
                text: std::mem::take(cur),
                style,
            });
        }
    };
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        let normal = if bold { Style::Bold } else { Style::Normal };
        if rest.starts_with("**") {
            flush(&mut out, &mut cur, normal);
            bold = !bold;
            i += 2;
            continue;
        }
        if let Some(after) = rest.strip_prefix('`') {
            if let Some(end) = after.find('`') {
                flush(&mut out, &mut cur, normal);
                out.push(Span {
                    text: after[..end].to_string(),
                    style: Style::Code,
                });
                i += end + 2;
                continue;
            }
        }
        if let Some(after) = rest.strip_prefix('[') {
            if let Some(mid) = after.find("](") {
                if let Some(end) = after[mid + 2..].find(')') {
                    cur.push_str(&after[..mid]);
                    i += 1 + mid + 2 + end + 1;
                    continue;
                }
            }
        }
        let ch = rest.chars().next().unwrap();
        cur.push(ch);
        i += ch.len_utf8();
    }
    let normal = if bold { Style::Bold } else { Style::Normal };
    flush(&mut out, &mut cur, normal);
    out
}

/// Text without the Markdown marks (for search).
fn plain(s: &str) -> String {
    inline(s).into_iter().map(|s| s.text).collect()
}

/// True if every word of the query is in the section.
fn matches(s: &Section, query: &str) -> bool {
    let q = query.to_lowercase();
    q.split_whitespace().all(|w| s.haystack.contains(w))
}

// ---------------------------------------------------------------- layout

#[derive(Clone, Debug)]
struct Run {
    x: i32,
    text: String,
    style: Style,
}

#[derive(Clone, Debug)]
enum Mark {
    None,
    Dot(i32),
    Text(i32, String),
}

#[derive(Clone, Debug)]
pub struct Line {
    y: i32,
    size: f32,
    runs: Vec<Run>,
    mark: Mark,
    muted: bool,
}

/// Breaks spans into lines at most `max_w` wide, starting at `x`.
fn wrap(
    c: &Canvas,
    spans: &[Span],
    size: f32,
    x: i32,
    max_w: i32,
    force_bold: bool,
) -> Vec<Vec<Run>> {
    let bold_of = |st: Style| force_bold || st == Style::Bold;
    let mut lines: Vec<Vec<Run>> = vec![vec![]];
    let mut lx = 0;
    let mut space = false;
    for sp in spans {
        let style = if force_bold && sp.style == Style::Normal {
            Style::Bold
        } else {
            sp.style
        };
        let bold = bold_of(style);
        let words = sp.text.split(' ').enumerate().flat_map(|(i, word)| {
            let parts = split_word(c, size, word, bold, max_w).into_iter();
            parts
                .enumerate()
                .map(move |(j, part)| (i > 0 && j == 0, j > 0, part))
        });
        for (after_space, cut, word) in words {
            space |= after_space;
            if word.is_empty() {
                continue;
            }
            let ww = c.raw_width(size, word, bold);
            let mut sw = if space && lx > 0 {
                (c.raw_width(size, "a a", bold) - c.raw_width(size, "aa", bold)).max(3)
            } else {
                0
            };
            // The full stop after a bold or code word stays on its line.
            let tail = !space
                && !cut
                && word.len() <= 2
                && word.chars().all(|ch| ch.is_ascii_punctuation());
            if lx > 0 && lx + sw + ww > max_w && !tail {
                lines.push(vec![]);
                lx = 0;
                sw = 0;
            }
            let line = lines.last_mut().unwrap();
            match line.last_mut() {
                Some(r) if r.style == style => {
                    if sw > 0 {
                        r.text.push(' ');
                    }
                    r.text.push_str(word);
                }
                _ => {
                    // A new run starts after the space, so code
                    // backgrounds don't cover it.
                    line.push(Run {
                        x: x + lx + sw,
                        text: word.to_string(),
                        style,
                    });
                }
            }
            // Measure the whole run, as it is drawn, so the next run starts
            // exactly where this one ends.
            let r = line.last().unwrap();
            lx = r.x - x + c.raw_width(size, &r.text, bold);
            space = false;
        }
    }
    lines
}

/// Cuts a word that is wider than a whole line into parts that fit.
fn split_word<'a>(c: &Canvas, size: f32, word: &'a str, bold: bool, max_w: i32) -> Vec<&'a str> {
    if c.raw_width(size, word, bold) <= max_w {
        return vec![word];
    }
    let mut parts = vec![];
    let (mut start, mut w) = (0, 0);
    for (i, ch) in word.char_indices() {
        let cw = c.raw_width(size, ch.encode_utf8(&mut [0; 4]), bold);
        if i > start && w + cw > max_w {
            parts.push(&word[start..i]);
            (start, w) = (i, 0);
        }
        w += cw;
    }
    parts.push(&word[start..]);
    parts
}

/// Lays out a news post (news.rs): the same Markdown, in one piece, with
/// every heading drawn small. Returns the lines and the total height.
pub fn post(c: &Canvas, md: &str, w: i32) -> (Vec<Line>, i32) {
    // parse() leaves out "# " lines, the guide's own title.
    let md: String = md
        .lines()
        .map(|l| format!("{}{l}\n", if l.starts_with("# ") { "#" } else { "" }))
        .collect();
    let doc = parse(&md);
    let mut blocks = doc.intro;
    for s in doc.sections {
        blocks.push(Block::Heading(s.title));
        blocks.extend(s.blocks);
    }
    layout(c, &blocks, w, false)
}

/// Lays out blocks in a column `w` wide. Returns the lines (y from 0) and
/// the total height.
fn layout(c: &Canvas, blocks: &[Block], w: i32, muted: bool) -> (Vec<Line>, i32) {
    let mut out = vec![];
    let mut y = 0;
    let mut prev: Option<&Block> = None;
    for b in blocks {
        let gap = match (prev, b) {
            (None, _) => 0,
            (_, Block::Heading(_)) => 14,
            (Some(Block::Heading(_)), _) => 4,
            (Some(Block::Item(..)), Block::Item(..)) => 3,
            (Some(Block::Code(_)), Block::Code(_)) => 0,
            _ => 9,
        };
        y += gap;
        match b {
            Block::Heading(t) => {
                for runs in wrap(c, &inline(t), HEAD, 0, w, true) {
                    out.push(Line {
                        y,
                        size: HEAD,
                        runs,
                        mark: Mark::None,
                        muted,
                    });
                    y += LH + 2;
                }
            }
            Block::Para(t) => {
                for runs in wrap(c, &inline(t), BODY, 0, w, false) {
                    out.push(Line {
                        y,
                        size: BODY,
                        runs,
                        mark: Mark::None,
                        muted,
                    });
                    y += LH;
                }
            }
            Block::Item(depth, marker, t) => {
                let ind = *depth as i32 * 18;
                let tx = if marker.is_empty() {
                    ind + 16
                } else {
                    ind + c.raw_width(BODY, marker, true).max(14) + 8
                };
                for (i, runs) in wrap(c, &inline(t), BODY, tx, w - tx, false)
                    .into_iter()
                    .enumerate()
                {
                    let mark = match (i, marker.is_empty()) {
                        (0, true) => Mark::Dot(ind + 5),
                        (0, false) => Mark::Text(ind, marker.clone()),
                        _ => Mark::None,
                    };
                    out.push(Line {
                        y,
                        size: BODY,
                        runs,
                        mark,
                        muted,
                    });
                    y += LH;
                }
            }
            Block::Code(t) => {
                out.push(Line {
                    y,
                    size: BODY,
                    runs: vec![Run {
                        x: 0,
                        text: t.clone(),
                        style: Style::Code,
                    }],
                    mark: Mark::None,
                    muted,
                });
                y += LH;
            }
        }
        prev = Some(b);
    }
    (out, y)
}

pub fn draw_lines(c: &mut Canvas, lines: &[Line], x: i32, y: i32, clip: (i32, i32)) {
    let body = mix(muted(), text_col(), 0.78);
    for l in lines {
        let ly = y + l.y;
        if ly + LH < clip.0 || ly > clip.1 {
            continue;
        }
        let ty = ly + (LH - l.size as i32) / 2 - 1;
        match &l.mark {
            Mark::None => {}
            Mark::Dot(dx) => c.circle((x + dx) as f32, ly as f32 + LH as f32 / 2.0, 2.4, accent()),
            Mark::Text(dx, t) => {
                c.text_raw(x + dx, ty, l.size, accent(), t, true);
            }
        }
        for r in &l.runs {
            match r.style {
                Style::Code => {
                    let w = c.raw_width(l.size, &r.text, false);
                    c.round_rect_a(x + r.x - 3, ly + 1, w + 6, LH - 2, 4, field(), 0.95);
                    c.round_border_a(x + r.x - 3, ly + 1, w + 6, LH - 2, 4, line_col(), 0.6);
                    c.text_raw(x + r.x, ty, l.size, accent(), &r.text, false);
                }
                Style::Bold => {
                    c.text_raw(x + r.x, ty, l.size, text_col(), &r.text, true);
                }
                Style::Normal => {
                    let col = if l.muted { muted() } else { body };
                    c.text_raw(x + r.x, ty, l.size, col, &r.text, false);
                }
            }
        }
    }
}

/// Release notes, laid out with the same Markdown subset (without tables).
pub struct Notes {
    lines: Vec<Line>,
    height: i32,
}

impl Notes {
    pub fn new(c: &Canvas, md: &str, w: i32) -> Notes {
        // Every heading becomes a small one, so it is all one block of text.
        let md: Vec<String> = md
            .lines()
            .filter(|l| !l.trim_start().starts_with(['|', '<']))
            .map(|l| l.chars().filter(|c| !c.is_control()).collect::<String>())
            .map(|l| match l.trim_start_matches('#') {
                t if t.len() < l.len() && t.starts_with(' ') => format!("###{t}"),
                _ => l,
            })
            .collect();
        let (lines, height) = layout(c, &parse(&md.join("\n")).intro, w, false);
        Notes { lines, height }
    }
    pub fn height(&self) -> i32 {
        self.height
    }
    /// Draws them at `(x, y)`, leaving out lines outside `clip` (top, bottom).
    pub fn draw(&self, c: &mut Canvas, x: i32, y: i32, clip: (i32, i32)) {
        draw_lines(c, &self.lines, x, y, clip);
    }
}

// ---------------------------------------------------------------- page

struct State {
    doc: Doc,
    open: Vec<bool>,
    query: String,
    /// Layouts for this text width: the intro, then each section's body.
    width: i32,
    intro: (Vec<Line>, i32),
    bodies: Vec<(Vec<Line>, i32)>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Draws the Help page in `(x0, top, w, h)`.
pub fn draw(ui: &mut Ui, area: (i32, i32, i32, i32)) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let st = s.get_or_insert_with(|| {
            let doc = parse(HELP_MD);
            let mut open = vec![false; doc.sections.len()];
            if let Some(first) = open.first_mut() {
                *first = true;
            }
            State {
                doc,
                open,
                query: String::new(),
                width: -1,
                intro: (vec![], 0),
                bodies: vec![],
            }
        });
        draw_page(ui, st, area);
    });
}

fn draw_page(ui: &mut Ui, st: &mut State, (x0, top, w, h): (i32, i32, i32, i32)) {
    // Search bar, the match count and Expand / Collapse all.
    let query = ui.search_field(SEARCH_ID, x0, top, 280, "Search help");
    let q = query.trim().to_string();
    if q != st.query {
        // A new search opens every section it finds; clearing it goes back
        // to just the first section open.
        for (i, s) in st.doc.sections.iter().enumerate() {
            st.open[i] = if q.is_empty() { i == 0 } else { matches(s, &q) };
        }
        st.query = q.clone();
    }
    let shown: Vec<usize> = (0..st.doc.sections.len())
        .filter(|&i| q.is_empty() || matches(&st.doc.sections[i], &q))
        .collect();
    let note = if q.is_empty() {
        format!("{} topics", shown.len())
    } else if shown.is_empty() {
        "No matches".to_string()
    } else if shown.len() == 1 {
        "1 topic matches".to_string()
    } else {
        format!("{} topics match", shown.len())
    };
    ui.canvas.text(
        x0 + 292,
        top + (SEARCH_H - 13) / 2 - 1,
        13.0,
        section_col(),
        &note,
        false,
    );
    let all_open = !shown.is_empty() && shown.iter().all(|&i| st.open[i]);
    let (pw, ph) = (112, 30);
    let label = if all_open {
        "Collapse all"
    } else {
        "Expand all"
    };
    if !shown.is_empty() && ui.pill(x0 + w - pw, top - 1, pw, ph, label, control_hi()) {
        for &i in &shown {
            st.open[i] = !all_open;
        }
    }

    // Layout (redone only when the width changes).
    let cw = w - 14; // room for the scrollbar
    let tw = cw - 2 * PAD;
    if st.width != tw {
        st.intro = layout(&ui.canvas, &st.doc.intro, cw - 4, true);
        st.bodies = st
            .doc
            .sections
            .iter()
            .map(|s| layout(&ui.canvas, &s.blocks, tw, false))
            .collect();
        st.width = tw;
    }

    let sy = top + SEARCH_H + 14;
    let sh = top + h - sy;
    let intro_h = if q.is_empty() { st.intro.1 + 14 } else { 0 };
    let content: i32 = intro_h
        + shown
            .iter()
            .map(|&i| {
                HDR + if st.open[i] {
                    st.bodies[i].1 + PAD + 8
                } else {
                    0
                } + GAP
            })
            .sum::<i32>();
    let off = ui.scroll_area(SCROLL_ID, x0, sy, w, sh, content);
    let clip = (sy, sy + sh);
    let mut y = sy - off;
    if q.is_empty() {
        draw_lines(&mut ui.canvas, &st.intro.0, x0 + 2, y, clip);
        y += intro_h;
    }
    if shown.is_empty() {
        ui.canvas.text(
            x0 + 2,
            sy + 4,
            13.0,
            muted(),
            "Nothing in the guide matches that search.",
            false,
        );
    }
    for &i in &shown {
        let open = st.open[i];
        let body_h = if open { st.bodies[i].1 + PAD + 8 } else { 0 };
        let card_h = HDR + body_h;
        if y + card_h >= clip.0 && y <= clip.1 {
            ui.canvas.glass_card(x0, y, cw, card_h, CARD_R);
            if ui.hover(x0, y, cw, HDR) {
                ui.canvas
                    .round_rect_a(x0 + 4, y + 4, cw - 8, HDR - 8, 7, card_hover(), 0.7);
            }
            let title = &st.doc.sections[i].title;
            ui.canvas.text(
                x0 + PAD,
                y + (HDR - 15) / 2 - 1,
                15.0,
                text_col(),
                title,
                true,
            );
            ui.canvas.chevron(
                (x0 + cw - 22) as f32,
                y as f32 + HDR as f32 / 2.0,
                open,
                if open { accent() } else { muted() },
            );
            if open {
                ui.canvas
                    .fill_rect_a(x0 + 14, y + HDR, cw - 28, 1, line_col(), 0.7);
                draw_lines(
                    &mut ui.canvas,
                    &st.bodies[i].0,
                    x0 + PAD,
                    y + HDR + 12,
                    clip,
                );
            }
            if ui.clicked(x0, y, cw, HDR) {
                st.open[i] = !open;
            }
        }
        y += card_h + GAP;
    }
    ui.end_scroll_area();
}

#[cfg(test)]
impl Line {
    /// Where the line's text ends.
    pub fn right(&self, c: &Canvas) -> i32 {
        let end = |r: &Run| r.x + c.raw_width(self.size, &r.text, r.style == Style::Bold);
        self.runs.iter().map(end).max().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guide_parses_into_sections() {
        let doc = parse(HELP_MD);
        assert!(doc.sections.len() >= 15);
        let titles: Vec<&str> = doc.sections.iter().map(|s| s.title.as_str()).collect();
        for want in [
            "Bring your own IPA",
            "Game patches",
            "Give yourself spice",
            "Buying spice in the Spicery",
            "Multiplayer and hosting",
            "Troubleshooting",
        ] {
            assert!(titles.contains(&want), "missing section {want}");
        }
        assert!(doc.sections.iter().all(|s| !s.blocks.is_empty()));
    }

    #[test]
    fn inline_marks() {
        let spans = inline("Press **Play**, then `cargo run` or [the guide](docs/HELP.md).");
        assert_eq!(
            spans,
            vec![
                Span {
                    text: "Press ".into(),
                    style: Style::Normal
                },
                Span {
                    text: "Play".into(),
                    style: Style::Bold
                },
                Span {
                    text: ", then ".into(),
                    style: Style::Normal
                },
                Span {
                    text: "cargo run".into(),
                    style: Style::Code
                },
                Span {
                    text: " or the guide.".into(),
                    style: Style::Normal
                },
            ]
        );
        assert_eq!(plain("a **b** `c`"), "a b c");
    }

    #[test]
    fn lists_and_continuations() {
        let doc = parse("## S\n\nText\nmore.\n\n* one\n  two\n  * nested\n1. first\n\n### H\n");
        assert_eq!(
            doc.sections[0].blocks,
            vec![
                Block::Para("Text more.".into()),
                Block::Item(0, String::new(), "one two".into()),
                Block::Item(1, String::new(), "nested".into()),
                Block::Item(0, "1.".into(), "first".into()),
                Block::Heading("H".into()),
            ]
        );
    }

    #[test]
    fn search_needs_every_word() {
        let doc = parse(HELP_MD);
        let hits: Vec<&str> = doc
            .sections
            .iter()
            .filter(|s| matches(s, "spicery FREE"))
            .map(|s| s.title.as_str())
            .collect();
        assert!(hits.contains(&"Buying spice in the Spicery"));
        assert!(!doc.sections.iter().any(|s| matches(s, "zzqqx")));
    }

    #[test]
    fn no_third_party_style_names() {
        let text = HELP_MD.to_lowercase();
        for name in [concat!("never", "lose"), concat!("game", "sense")] {
            assert!(!text.contains(name));
        }
    }
}
