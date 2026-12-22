/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The News card on the Library page: the project's latest updates, read from
//! the public `docs/news.json` on the repo's `main` branch.
//!
//! ```json
//! { "version": 1, "posts": [ {
//!     "id": "v1.0.0-beta.1",         // unique: letters, digits, . _ -
//!     "date": "2026-12-21",          // YYYY-MM-DD
//!     "title": "Short title",        // plain text, up to 100 characters
//!     "body": "Text with **bold**",  // Markdown (see help.rs), up to 4000
//!     "link": "https://..."          // optional, https only
//! } ] }
//! ```
//!
//! Newest first; only the first [SHOWN] posts are used. The file is fetched
//! with the system's curl in the background, at most once an hour. It is
//! treated as untrusted: posts that break the rules are skipped, long text is
//! cut, and if the file as a whole is unusable the last good copy stays.

use crate::{assets, help, ui::*};
use serde_json::{json, Value};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::{Duration, Instant, SystemTime};

const BASE_URL: &str = "https://raw.githubusercontent.com/mo0n2k/rust-ios/main/docs";
/// The last good posts, the read ones and the time of the last check.
const CACHE_FILE: &str = "launcher_news.json";
const EVERY: Duration = Duration::from_secs(3600);
const VERSION: u64 = 1;
const MAX_BYTES: u64 = 256 * 1024;
const SHOWN: usize = 5;
const MAX_ID: usize = 64;
const MAX_TITLE: usize = 100;
const MAX_BODY: usize = 4000;
const MAX_LINK: usize = 300;
/// Read posts remembered, so an old post that returns isn't new again.
const MAX_READ: usize = 100;

const SCROLL_ID: u32 = 960;

#[derive(Clone, Debug, PartialEq)]
struct Post {
    id: String,
    date: String,
    title: String,
    body: String,
    link: Option<String>,
}

// ---------- reading the file ----------

/// Drops control and invisible formatting characters (line breaks stay if
/// `lines`) and cuts the text at `max` characters.
pub(crate) fn clean(s: &str, max: usize, lines: bool) -> String {
    let mut chars = s
        .chars()
        .map(|c| if c == '\t' { ' ' } else { c })
        .filter(|&c| (lines && c == '\n') || !c.is_control())
        .filter(|c| {
            !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}')
        });
    let mut out: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        out.pop();
        out.push('\u{2026}');
    }
    out.trim().to_string()
}

/// "2026-12-21" -> "21 Dec 2026".
fn nice_date(s: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let b = s.as_bytes();
    let shape = b.len() == 10
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            _ => c.is_ascii_digit(),
        });
    if !shape {
        return None;
    }
    let month: usize = s[5..7].parse().ok()?;
    let day: u32 = s[8..].parse().ok()?;
    let name = MONTHS.get(month.checked_sub(1)?)?;
    (1..=31)
        .contains(&day)
        .then(|| format!("{day} {name} {}", &s[..4]))
}

/// The host of a plain https address, or None if it isn't one.
fn https_host(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    let ok = url.len() <= MAX_LINK
        && url
            .chars()
            .all(|c| c.is_ascii_graphic() && !"\"'<>\\^`{|}".contains(c))
        && host.contains('.')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    ok.then_some(host)
}

fn post(v: &Value) -> Option<Post> {
    let text = |k: &str| v.get(k).and_then(Value::as_str);
    let id = text("id")?;
    let id_ok = (1..=MAX_ID).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    let date = text("date")?;
    nice_date(date)?;
    let title = clean(text("title")?, MAX_TITLE, false);
    (id_ok && !title.is_empty()).then(|| Post {
        id: id.to_string(),
        date: date.to_string(),
        title,
        body: clean(text("body").unwrap_or(""), MAX_BODY, true),
        link: text("link")
            .filter(|l| https_host(l).is_some())
            .map(String::from),
    })
}

/// The newest posts, or None if this isn't a news file we understand.
fn posts(v: &Value) -> Option<Vec<Post>> {
    if v.get("version")?.as_u64()? != VERSION {
        return None;
    }
    let mut out: Vec<Post> = Vec::new();
    for p in v.get("posts")?.as_array()?.iter().filter_map(post) {
        if out.len() < SHOWN && out.iter().all(|o| o.id != p.id) {
            out.push(p);
        }
    }
    Some(out)
}

// ---------- fetching ----------

/// Test hook: TOUCHHLE_NEWS_BASE=http://127.0.0.1:<port> reads these files from
/// a server on this computer. Any other address is ignored.
fn base_url(hook: Option<String>) -> String {
    hook.filter(|u| {
        u.strip_prefix("http://127.0.0.1:")
            .is_some_and(|port| port.parse::<u16>().is_ok())
    })
    .unwrap_or_else(|| BASE_URL.to_string())
}

fn fetch() -> Option<Vec<Post>> {
    posts(&serde_json::from_slice(&download("news.json", MAX_BYTES, &[])?).ok()?)
}

/// Downloads a file from the repo's `docs` folder, at most `max` bytes.
/// `extra` options of curl come last, so they win over the usual ones.
pub(crate) fn download(file: &str, max: u64, extra: &[&str]) -> Option<Vec<u8>> {
    let base = base_url(std::env::var("TOUCHHLE_NEWS_BASE").ok());
    let proto = if base.starts_with("https:") {
        "=https"
    } else {
        "=http"
    };
    let mut child = assets::curl()
        .args(["-f", "--max-time", "20", "--proto", proto])
        .args(["--max-filesize", &max.to_string()])
        .args(extra)
        .arg(format!("{base}/{file}"))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // Older curls only check the size a server announces, so count here too.
    let mut data = Vec::new();
    let read = child
        .stdout
        .take()?
        .take(max + 1)
        .read_to_end(&mut data);
    if read.is_err() || data.len() as u64 > max {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }
    child.wait().ok()?.success().then_some(data)
}

// ---------- cache ----------

#[derive(Default)]
struct Cache {
    posts: Vec<Post>,
    read: Vec<String>,
    /// Unix time of the last check, whether or not it worked.
    checked: u64,
}

impl Cache {
    fn load(base: &Path) -> Cache {
        let mut data = Vec::new();
        let ok = fs::File::open(base.join(CACHE_FILE))
            .and_then(|f| f.take(MAX_BYTES).read_to_end(&mut data));
        let Some(v) = ok
            .ok()
            .and_then(|_| serde_json::from_slice::<Value>(&data).ok())
        else {
            return Cache::default();
        };
        Cache {
            posts: posts(&v).unwrap_or_default(),
            read: v
                .get("read")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|r| r.as_str().map(String::from))
                .take(MAX_READ)
                .collect(),
            checked: v.get("checked").and_then(Value::as_u64).unwrap_or(0),
        }
    }

    fn save(&self, base: &Path) {
        let posts: Vec<Value> = self
            .posts
            .iter()
            .map(|p| {
                json!({ "id": p.id, "date": p.date, "title": p.title,
                    "body": p.body, "link": p.link })
            })
            .collect();
        let v = json!({ "version": VERSION, "checked": self.checked,
            "read": self.read, "posts": posts });
        // Through a temporary file, so a crash can't leave half a cache.
        let tmp = base.join(format!("{CACHE_FILE}.part"));
        if fs::write(&tmp, v.to_string()).is_ok() {
            let _ = fs::rename(&tmp, base.join(CACHE_FILE));
        }
    }

    fn mark_read(&mut self, id: &str) {
        if !self.read.iter().any(|r| r == id) {
            self.read.insert(0, id.to_string());
            self.read.truncate(MAX_READ);
        }
    }
}

pub(crate) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// How long until the next check. A clock that was set back checks now.
pub(crate) fn wait_left(checked: u64, now: u64) -> Duration {
    match now.checked_sub(checked) {
        Some(ago) => EVERY.saturating_sub(Duration::from_secs(ago)),
        None => Duration::ZERO,
    }
}

// ---------- the card ----------

#[derive(Default)]
pub struct News {
    cache: Option<Cache>,
    /// When to check next (this run; the cache keeps it between runs).
    next: Option<Instant>,
    incoming: Option<Receiver<Option<Vec<Post>>>>,
    failed: bool,
    /// The opened post and its laid out text.
    open: Option<String>,
    text: Option<(Vec<help::Line>, i32)>,
}

impl News {
    /// Loads the cache, starts a check when one is due and takes its result.
    fn update(&mut self, base: &Path) {
        let now = unix_now();
        let cache = self.cache.get_or_insert_with(|| Cache::load(base));
        let next = *self
            .next
            .get_or_insert_with(|| Instant::now() + wait_left(cache.checked, now));
        if self.incoming.is_none() && Instant::now() >= next {
            self.next = Some(Instant::now() + EVERY);
            cache.checked = now;
            cache.save(base);
            let (tx, rx) = channel();
            std::thread::spawn(move || tx.send(fetch()));
            self.incoming = Some(rx);
        }
        let Some(rx) = &self.incoming else { return };
        let result = match rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(r) => r,
            Err(TryRecvError::Disconnected) => None,
        };
        self.incoming = None;
        self.failed = result.is_none();
        if let Some(posts) = result {
            cache.posts = posts;
            cache.save(base);
            self.text = None;
        }
    }

    /// Draws the card with its heading in a column `w` wide, at most `h` high.
    pub fn draw(&mut self, ui: &mut Ui, (x, y, w, h): (i32, i32, i32, i32), base: &Path) {
        self.update(base);
        let Some(cache) = &mut self.cache else { return };
        ui.section(x, y, "News");
        let (top, max_h) = (y + 18, h - 18);
        if cache.posts.is_empty() {
            let r = ui.card(x, top, w, 1);
            let note = if self.incoming.is_some() {
                "Checking for news..."
            } else if self.failed {
                "The news could not be loaded."
            } else {
                "No news yet."
            };
            ui.canvas.row_text(x + 18, r, ROW, muted(), note, false);
            return;
        }

        // The opened post's text, with its whole title if the row cuts it.
        const TITLE: f32 = 13.0;
        let title_w = w - 18 - 50;
        let opened = cache
            .posts
            .iter()
            .find(|p| Some(&p.id) == self.open.as_ref());
        let mut body_h = 0;
        if let Some(p) = opened {
            let (_, text_h) = self.text.get_or_insert_with(|| {
                let title = drawable(&ui.canvas, &p.title);
                let mut md = drawable(&ui.canvas, &p.body);
                if ui.canvas.text_width(TITLE, &title, true) > title_w {
                    md = format!("### {title}\n\n{md}");
                }
                help::post(&ui.canvas, &md, w - 36)
            });
            body_h = 6 + *text_h + if p.link.is_some() { ROW } else { 14 };
        }

        let content = cache.posts.len() as i32 * ROW + body_h + 4;
        let card_h = content.min(max_h);
        ui.canvas.glass_card(x, top, w, card_h, CARD_R);
        let off = ui.scroll_area(SCROLL_ID, x, top, w, card_h, content);
        let mut ry = top + 2 - off;
        let mut toggled = None;
        for (i, p) in cache.posts.iter().enumerate() {
            let open = Some(&p.id) == self.open.as_ref();
            if i > 0 {
                ui.canvas
                    .fill_rect_a(x + 14, ry, w - 28, 1, line_col(), 0.7);
            }
            if ui.hover(x, ry, w, ROW) {
                ui.canvas
                    .round_rect_a(x + 4, ry + 1, w - 8, ROW - 2, 7, card_hover(), 0.7);
            }
            let title = fit(
                &ui.canvas,
                &drawable(&ui.canvas, &p.title),
                TITLE,
                true,
                title_w,
            );
            ui.canvas
                .text(x + 18, ry + 7, TITLE, text_col(), &title, true);
            let date = nice_date(&p.date).unwrap_or_default();
            ui.canvas.text(x + 18, ry + 25, 11.0, muted(), &date, false);
            let cy = ry as f32 + ROW as f32 / 2.0;
            if !cache.read.contains(&p.id) {
                ui.canvas.circle((x + w - 38) as f32, cy, 4.0, accent());
            }
            ui.canvas.chevron((x + w - 20) as f32, cy, open, muted());
            if ui.clicked(x, ry, w, ROW) {
                toggled = Some(p.id.clone());
            }
            ry += ROW;
            if let (true, Some((lines, text_h))) = (open, &self.text) {
                help::draw_lines(&mut ui.canvas, lines, x + 18, ry + 6, (top, top + card_h));
                if let Some(link) = &p.link {
                    let label = format!("Open {}", https_host(link).unwrap_or("link"));
                    let label = fit(&ui.canvas, &label, FONT, false, w - 60);
                    if ui.action_row(x, ry + 6 + text_h, w, &label, true) {
                        assets::open_url(link);
                    }
                }
                ry += body_h;
            }
        }
        ui.end_scroll_area();
        if let Some(id) = toggled {
            cache.mark_read(&id);
            cache.save(base);
            self.text = None;
            self.open = (self.open.as_ref() != Some(&id)).then_some(id);
        }
    }
}

/// Text without the symbols the launcher's font lacks (mostly emoji), which
/// would show as boxes. Letters stay, so a missing alphabet is noticeable.
pub(crate) fn drawable(c: &Canvas, s: &str) -> String {
    let s: String = s
        .chars()
        .filter(|&ch| ch == '\n' || ch.is_alphanumeric() || c.has_glyph(ch))
        .collect();
    s.trim().to_string()
}

/// `s` cut with an ellipsis to fit `max_w`.
pub(crate) fn fit(c: &Canvas, s: &str, size: f32, bold: bool, max_w: i32) -> String {
    use touchHLE::lang::{raw, tr};
    if c.text_width(size, s, bold) <= max_w {
        return s.to_string();
    }
    // Cut the translation, as the cut English has none.
    let mut s = tr(s).into_owned();
    while !s.is_empty() && c.text_width(size, &raw(&format!("{s}\u{2026}")), bold) > max_w {
        s.pop();
    }
    raw(&format!("{}\u{2026}", s.trim_end()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Option<Vec<Post>> {
        posts(&serde_json::from_str(s).ok()?)
    }

    fn one(id: &str, title: &str, body: &str, link: &str) -> Value {
        json!({ "id": id, "date": "2026-12-21", "title": title, "body": body, "link": link })
    }

    /// The file every launcher reads: each entry must be used exactly as
    /// written, so a mistake in it fails the build.
    #[test]
    fn committed_news_is_valid() {
        let text = include_str!("../../docs/news.json");
        assert!(text.len() as u64 <= MAX_BYTES, "news.json is too big");
        let v: Value = serde_json::from_str(text).expect("news.json is not valid JSON");
        assert!(!posts(&v).expect("wrong version or no posts").is_empty());
        let (mut ids, mut last) = (Vec::new(), "9999-99-99".to_string());
        for raw in v["posts"].as_array().unwrap() {
            let p = post(raw).unwrap_or_else(|| panic!("bad post: {raw}"));
            assert_eq!(raw["title"], p.title, "{}: title too long or odd", p.id);
            assert_eq!(raw["body"], p.body, "{}: body too long or odd", p.id);
            assert_eq!(
                raw.get("link"),
                p.link.clone().map(Value::from).as_ref(),
                "{}: the link must be https",
                p.id
            );
            assert!(p.date <= last, "{}: newest first", p.id);
            assert!(!ids.contains(&p.id), "{}: used twice", p.id);
            last = p.date;
            ids.push(p.id);
        }
    }

    #[test]
    fn unusable_files_are_refused() {
        for bad in [
            "",
            "{",
            "null",
            "[]",
            "{\"version\":1}",
            "{\"version\":2,\"posts\":[]}",
            "{\"version\":\"1\",\"posts\":[]}",
            "{\"version\":1,\"posts\":{}}",
            "<html>404</html>",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert_eq!(parse(&"[".repeat(200_000)), None);
        assert_eq!(parse("{\"version\":1,\"posts\":[]}"), Some(vec![]));
    }

    #[test]
    fn bad_posts_are_skipped_and_long_ones_cut() {
        let mut list = vec![
            json!(7),
            json!({ "id": "no-date", "title": "x" }),
            json!({ "id": "bad-date", "date": "2026-13-01", "title": "x" }),
            one("bad id", "x", "", ""),
            one("blank", "\u{202e}\u{0}\n", "", ""),
            one(
                "long",
                &"\u{00e9}".repeat(5000),
                &"\u{1f600}".repeat(50_000),
                "",
            ),
            one("long", "same id", "", ""),
        ];
        list.extend((0..50).map(|i| one(&format!("p{i}"), "x", "a\r\n\u{7}b", "")));
        let p = posts(&json!({ "version": 1, "posts": list })).unwrap();
        assert_eq!(p.len(), SHOWN);
        assert_eq!(p[0].id, "long");
        assert_eq!(p[0].title.chars().count(), MAX_TITLE);
        assert_eq!(p[0].body.chars().count(), MAX_BODY);
        assert_eq!(p[1].body, "a\nb");
    }

    #[test]
    fn only_plain_https_links_survive() {
        let link = |l: &str| post(&one("a", "t", "", l)).unwrap().link;
        assert!(link("https://github.com/mo0n2k/rust-ios/releases/tag/v1").is_some());
        for bad in [
            "http://github.com/",
            "file:///C:/Windows",
            "javascript:alert(1)",
            "https://",
            "https://github.com@evil.example/",
            "https://a.example/\" --flag",
            "https://a.example/\n",
        ] {
            assert_eq!(link(bad), None, "{bad}");
        }
        assert_eq!(
            link(&format!("https://a.example/{}", "x".repeat(400))),
            None
        );
    }

    #[test]
    fn test_address_must_be_this_computer() {
        let base = |s: &str| base_url(Some(s.to_string()));
        assert_eq!(base("http://127.0.0.1:8000"), "http://127.0.0.1:8000");
        for other in [
            "http://127.0.0.1:80@evil.example",
            "http://evil.example",
            "https://evil.example",
        ] {
            assert_eq!(base(other), BASE_URL);
        }
        assert_eq!(base_url(None), BASE_URL);
    }

    #[test]
    fn checks_at_most_once_an_hour() {
        assert_eq!(wait_left(0, 1_800_000_000), Duration::ZERO);
        assert_eq!(wait_left(1000, 1000), EVERY);
        assert_eq!(wait_left(1000, 4599), Duration::from_secs(1));
        assert_eq!(wait_left(1000, 4600), Duration::ZERO);
        assert_eq!(wait_left(5000, 1000), Duration::ZERO);
    }

    #[test]
    fn cache_round_trip() {
        let dir = std::env::temp_dir().join(format!("news-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut c = Cache::load(&dir);
        assert!(c.posts.is_empty() && c.checked == 0);
        c.posts = vec![post(&one("a", "T", "b\n\nc", "https://a.example/")).unwrap()];
        c.checked = 42;
        c.mark_read("a");
        c.mark_read("a");
        c.save(&dir);
        let d = Cache::load(&dir);
        assert_eq!((d.posts, d.checked), (c.posts, 42));
        assert_eq!(d.read, ["a"]);
        fs::write(dir.join(CACHE_FILE), "{broken").unwrap();
        assert!(Cache::load(&dir).posts.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn huge_posts_lay_out_inside_the_card() {
        let c = Canvas::new(960, 720);
        for body in [
            "W".repeat(MAX_BODY),
            "[".repeat(MAX_BODY),
            "- a\n".repeat(1000),
        ] {
            let (lines, h) = help::post(&c, &body, 324);
            assert!(h > 0 && lines.iter().all(|l| l.right(&c) <= 324));
        }
        assert_eq!(drawable(&c, "Out now \u{1f389}"), "Out now");
        let cut = fit(&c, &"W".repeat(100), 13.0, true, 200);
        assert!(c.text_width(13.0, &cut, true) <= 200);
    }
}
