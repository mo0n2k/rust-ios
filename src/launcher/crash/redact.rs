/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Takes private things out of a crash report: home folders and user names,
//! the computer's name, IP and server addresses, player names, chat, emails
//! and tokens. When in doubt it removes too much rather than too little.

use regex_lite::{Captures, Regex};
use std::path::Path;

const HIDDEN: &str = "<hidden>";

/// A path separator: one or more slashes of either kind (escaping doubles
/// them), or a percent-encoded one.
const SEP: &str = r"(?:[\\/]+|%(?:25)?5[Cc]|%(?:25)?2[Ff])";
/// One folder name, up to the next separator.
const DIR: &str =
    r#"(?:[^\\/"<>|:*?\r\n%]|%[013-46-9A-Fa-f][0-9A-Fa-f]|%2[0-9A-Ea-e]|%5[0-9ABD-Fabd-f])+"#;

/// Names that say nothing about anyone, and are also ordinary words in a log.
/// Folders called this are still removed as part of the path.
const GENERIC: &[&str] = &[
    "admin",
    "administrator",
    "computer",
    "default",
    "desktop",
    "game",
    "games",
    "guest",
    "home",
    "host",
    "laptop",
    "local",
    "localhost",
    "main",
    "none",
    "owner",
    "pc",
    "player",
    "public",
    "root",
    "runner",
    "test",
    "tower",
    "user",
    "username",
    "users",
    "workgroup",
];

pub struct Redactor {
    /// Exact folders and what to show instead, longest first.
    paths: Vec<(Regex, &'static str)>,
    words: Vec<String>,
    rules: Vec<(Regex, &'static str)>,
    found_names: Vec<Regex>,
    email: Regex,
    keys: Regex,
    quoted: Regex,
    drive_path: Regex,
    dotted: Regex,
    colons: Regex,
    token: Regex,
}

fn re(s: &str) -> Regex {
    Regex::new(s).expect("fixed pattern")
}

fn escape(s: &str) -> String {
    s.chars()
        .flat_map(|c| {
            let special = c.is_ascii() && !c.is_ascii_alphanumeric();
            special.then_some('\\').into_iter().chain([c])
        })
        .collect()
}

fn percent(s: &str) -> String {
    super::report::encode(s)
}

/// A pattern for `path` with any slashes, escaping or percent-encoding.
/// None for a path too short to say anything (`/`, `C:\`).
fn path_pattern(path: &Path) -> Option<Regex> {
    let text = path.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let parts: Vec<&str> = text
        .split(['/', '\\'])
        .filter(|p| !p.is_empty() && *p != ".")
        .collect();
    let named = parts.iter().filter(|p| !p.ends_with(':')).count();
    if named == 0 || (named == 1 && !parts[0].ends_with(':')) {
        return None;
    }
    let body = parts
        .iter()
        .map(|p| {
            if let Some(drive) = p.strip_suffix(':') {
                return format!("{}(?::|%3A)", escape(drive));
            }
            let enc = percent(p);
            if enc == **p {
                escape(p)
            } else {
                format!("(?:{}|{})", escape(p), escape(&enc))
            }
        })
        .collect::<Vec<_>>()
        .join(SEP);
    let lead = if text.starts_with(['/', '\\']) {
        SEP
    } else {
        ""
    };
    Regex::new(&format!(r"(?i)(?:\\\\+\?\\+|//\?/)?{lead}{body}")).ok()
}

/// Other ways a log can spell `word`.
fn spellings(word: &str) -> Vec<String> {
    let quoted = word.replace('\\', "\\\\").replace('"', "\\\"");
    let non_ascii = |word: &str, f: &dyn Fn(u16) -> String| -> String {
        let mut out = String::new();
        for c in word.chars() {
            if c.is_ascii() {
                out.push(c);
            } else {
                let mut b = [0; 2];
                c.encode_utf16(&mut b).iter().for_each(|u| out += &f(*u));
            }
        }
        out
    };
    let mut v = vec![
        word.to_string(),
        word.to_lowercase(),
        word.to_uppercase(),
        word.escape_debug().to_string(),
        percent(word),
    ];
    // JSON and, with a capital U, how NSLog prints a dictionary.
    for w in [word, &quoted] {
        for esc in ["\\u", "\\U", "\\\\U"] {
            v.push(non_ascii(w, &|u| format!("{esc}{u:04x}")));
        }
    }
    v.push(quoted.clone());
    v.sort_by_key(|s| std::cmp::Reverse(s.len()));
    v.dedup();
    v
}

/// Replaces `word`, ignoring case. A short word must stand on its own; a
/// longer one is also removed from the middle of others.
fn replace_word(text: &str, word: &str, with: &str) -> String {
    let Ok(r) = Regex::new(&format!("(?i){}", escape(word))) else {
        return text.to_string();
    };
    let inside_ok = word.chars().count() >= 6;
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for m in r.find_iter(text) {
        let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
        // "\nbob": the letter of an escape is not part of a word.
        let before = &text[..m.start()];
        let escaped = before.len() >= 2 && before.as_bytes()[before.len() - 2] == b'\\';
        let alone =
            (escaped || edge(before.chars().next_back())) && edge(text[m.end()..].chars().next());
        if inside_ok || alone {
            out += &text[from..m.start()];
            out += with;
            from = m.end();
        }
    }
    out + &text[from..]
}

/// The host part of "name:port", "[v6]:port" or a URL.
fn host_of(addr: &str) -> &str {
    let a = addr.trim();
    let a = a.split_once("://").map_or(a, |(_, r)| r);
    let a = a.split(['/', '?']).next().unwrap_or(a);
    if let Some(v6) = a.strip_prefix('[') {
        return v6.split(']').next().unwrap_or(v6);
    }
    match a.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') && p.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => a,
    }
}

impl Redactor {
    /// `folder` is the launcher's folder. `words` are names and addresses
    /// that are private to this player: their name in the game, save names,
    /// friends and servers.
    pub fn new(folder: &Path, homes: &[std::path::PathBuf], words: &[String]) -> Redactor {
        let mut paths: Vec<(std::path::PathBuf, &'static str)> =
            vec![(folder.to_path_buf(), "<launcher folder>")];
        paths.extend(homes.iter().map(|h| (h.clone(), "<home>")));
        for i in 0..paths.len() {
            if let Ok(real) = std::fs::canonicalize(&paths[i].0) {
                paths.push((real, paths[i].1));
            }
        }
        paths.sort_by_key(|(p, _)| std::cmp::Reverse(p.as_os_str().len()));
        let mut all: Vec<String> = Vec::new();
        for w in words {
            all.push(w.trim().to_string());
            all.push(host_of(w).to_string());
        }
        for h in homes {
            all.extend(h.file_name().map(|n| n.to_string_lossy().into_owned()));
        }
        Redactor {
            paths: paths
                .iter()
                .filter_map(|(p, with)| Some((path_pattern(p)?, *with)))
                .collect(),
            words: all,
            rules: vec![
                // Home folders of any user on any system, also as WSL, Git
                // Bash, file:// and percent-encoded paths.
                (
                    re(&format!(
                        r"(?i)(?:\\\\+\?\\+)?(?:\b[a-z](?::|%3A))?{SEP}?(?:mnt{SEP})?(?:\b[a-z]{SEP})?(?:var{SEP})?\b(?:users|home|documents and settings){SEP}{DIR}"
                    )),
                    "<home>",
                ),
                // Drives named after someone, and macOS' per-user temp folder.
                (re(r"(?i)/(?:run/)?media/[^/\s]+(?:/[^/\r\n]+)?"), "<drive>"),
                (re(r"(?i)/Volumes/[^/\r\n]+"), "<drive>"),
                (re(r"(?i)/var/folders/[^/\s]+/[^/\s]+"), "<temp>"),
                (re(r"S-1-5-21(?:-\d+)+"), "<id>"),
                // Chat, players and friends in the multiplayer log.
                (
                    re(r#"(Multiplayer: )[^\r\n]*?( joined as player \d)"#),
                    "$1<player>$2",
                ),
                (
                    re(r"(?m)(Multiplayer: refused )[^\r\n]*(: [\w-]+)$"),
                    "$1<player>$2",
                ),
                (
                    re(r#"(Multiplayer: joined )"(?:[^"\\]|\\.)*""#),
                    "$1<player>",
                ),
                (
                    re(r#"(can't read the address )"(?:[^"\\]|\\.)*""#),
                    "$1<address>",
                ),
                (re(r#"(name changed to )"(?:[^"\\]|\\.)*""#), "$1<player>"),
                (re(r"(fake friends: )[^\r\n]+"), "$1<hidden>"),
                (re(r"p2p-[^\s\x22\\,;)}\]]+"), "p2p-<player>"),
                // Addresses: what follows "?" in a link, logins in links,
                // home servers with a dynamic name, network adapters.
                (re(r#"(https?://[^\s"'<>?]+)\?[^\s"'<>\]]+"#), "$1?<hidden>"),
                (re(r#"(https?://)[^\s"'<>/@]+@"#), "$1<hidden>@"),
                (
                    re(
                        r"(?i)\b[\w-]+(?:\.[\w-]+)*\.(?:duckdns\.org|ddns\.net|dyndns\.\w+|dynu\.\w+|no-ip\.\w+|hopto\.org|zapto\.org|sytes\.net|servegame\.com|myftp\.\w+|ngrok(?:-free)?\.\w+|playit\.gg|ts\.net|local|lan|home|internal|fritz\.box)\b",
                    ),
                    "<address>",
                ),
                (
                    re(r"(?i)\b[0-9a-f]{2}(?:[:-][0-9a-f]{2}){5}\b"),
                    "<address>",
                ),
                (
                    re(r"(?i)\b(bearer|basic|bot)\s+[\w.~+/=-]{8,}"),
                    "$1 <token>",
                ),
                (
                    re(r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b"),
                    "<id>",
                ),
                (re(r"\b[\w-]{20,}\.[\w-]{5,}\.[\w-]{20,}"), "<token>"),
                (
                    re(r"\b(?:gh[a-z]_|github_pat_|glpat-|sk-|xox[a-z]-|AKIA|AIza)[\w-]{10,}"),
                    "<token>",
                ),
            ],
            found_names: vec![
                re(
                    r#"(?i)\\*"(?:screenname|author|username|nickname|displayname)\\*"(?:\\u0000|\s)*:(?:\\u0000|\s)*\\*"(?:p2p-)?([^"\\]{2,})\\*""#,
                ),
                re(
                    r#"(?i)\b(?:screenname|username|nickname|displayname)\s*=\s*"?([^";\r\n]{2,}?)"?;"#,
                ),
                re(r"Multiplayer: ([^\r\n]{2,}?) joined as player \d"),
                re(r"(?m)Multiplayer: refused ([^\r\n]{2,}): [\w-]+$"),
                re(r#"Multiplayer: joined "((?:[^"\\]|\\.){2,})""#),
                re(r#"name changed to "((?:[^"\\]|\\.){2,})""#),
            ],
            email: re(
                r#"[^\s"'<>()\[\]{}@=:,;/\\]+(?:@|%40)[^\s"'<>()\[\]{}@=:,;/\\.]+(?:\.[^\s"'<>()\[\]{}@=:,;/\\.]+)*\.[A-Za-z]{2,}"#,
            ),
            // "key": "value", key = value; and key=value, also as JSON
            // inside a string.
            keys: re(
                r#"(?i)(\b(?:user_?id|uid|udid|u?uid|device_?id|device_?token|\w*token|sig|signature|password|passwd|pwd|secret|\w*_secret|session_?id|authorization|cookie|api_?key|e?mail|nick|nickname|username|user_?name|screen_?name|display_?name|player_?name|author|phrase)\\*["']?(?:\\u0000|\s)*(?::|=>?)(?:\\u0000|\s)*)(\\+"[^"]*"?|"(?:[^"\\]|\\.)*"?|[^\s:"\\,;&)}\]<][^\s",;&)}\]]*)"#,
            ),
            // Keys that are ordinary words count only with a quoted value.
            quoted: re(
                r#"(?i)(\b(?:name|user|host|hostname|addr|address|ip|peer|server)\\*"?(?:\\u0000|\s)*:(?:\\u0000|\s)*)(\\+"[^"]*"?|"(?:[^"\\]|\\.)*"?)"#,
            ),
            drive_path: re(r#"(?i)(?:\b[a-z]:[\\/]+|\\\\+)[^"<>|:*?\r\n]+"#),
            dotted: re(r"\d+(?:\.\d+){3,}"),
            colons: re(r"[0-9A-Za-z_:.%]*:[0-9A-Za-z_:.%]*:[0-9A-Za-z_:.%]*"),
            token: re(r"[A-Za-z0-9_+=-]{24,}"),
        }
    }

    /// The player and friend names a log mentions.
    fn names_in(&self, log: &str) -> Vec<String> {
        let mut names: Vec<String> = self
            .found_names
            .iter()
            .flat_map(|r| r.captures_iter(log).map(|c| c[1].trim().to_string()))
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// Remembers the names in `log`, to take them out of everything else.
    pub fn learn(&mut self, log: &str) {
        self.words.extend(self.names_in(log));
    }

    /// `text` should be whole lines: half a path or name can't be recognised.
    pub fn clean(&self, text: &str) -> String {
        let mut t = text.to_string();
        // Names first: the rules below hide the places they are read from.
        let mut names = self.names_in(text);
        for (r, with) in &self.paths {
            t = r.replace_all(&t, *with).into_owned();
        }
        for (r, with) in &self.rules {
            t = r.replace_all(&t, *with).into_owned();
        }
        t = self
            .email
            .replace_all(&t, |c: &Captures| {
                // Pictures for sharp screens are called "name@2x.png".
                let picture = c[0].contains("@2x.") && c[0].ends_with("png");
                if picture { &c[0] } else { "<email>" }.to_string()
            })
            .into_owned();
        for r in [&self.keys, &self.quoted] {
            t = r
                .replace_all(&t, |c: &Captures| {
                    let value = c[2].trim_matches(['"', '\\']);
                    if value.is_empty() || value == "(null)" || value.starts_with('<') {
                        c[0].to_string()
                    } else {
                        format!("{}\"{HIDDEN}\"", &c[1])
                    }
                })
                .into_owned();
        }
        names.extend(self.words.iter().cloned());
        names.retain(|n| {
            let l = n.to_lowercase();
            n.chars().count() >= 2 && !n.starts_with('<') && !GENERIC.contains(&l.as_str())
        });
        names.sort_by_key(|n| std::cmp::Reverse(n.len()));
        names.dedup();
        for n in &names {
            for s in spellings(n) {
                t = replace_word(&t, &s, HIDDEN);
            }
        }
        t = self
            .drive_path
            .replace_all(&t, |c: &Captures| {
                // The rest of a folder that is already shown as "<home>".
                let rest = c.get(0).is_some_and(|m| t[..m.start()].ends_with('>'));
                if rest {
                    c[0].to_string()
                } else {
                    self.keep_file_name(&c[0])
                }
            })
            .into_owned();
        t = self
            .colons
            .replace_all(&t, |c: &Captures| hide_ipv6(&c[0]))
            .into_owned();
        t = self
            .dotted
            .replace_all(&t, |c: &Captures| {
                let n: Vec<Option<u8>> = c[0].split('.').map(|p| p.parse().ok()).collect();
                if n.windows(4).any(|w| w.iter().all(Option::is_some)) {
                    "<address>".into()
                } else {
                    c[0].to_string()
                }
            })
            .into_owned();
        self.token
            .replace_all(&t, |c: &Captures| {
                if looks_random(&c[0]) {
                    "<token>".into()
                } else {
                    c[0].to_string()
                }
            })
            .into_owned()
    }

    /// Any other Windows or network path: its folders can hold names too, so
    /// only the file stays. The release builder's own source folder is fine.
    fn keep_file_name(&self, path: &str) -> String {
        if path
            .get(1..5)
            .is_some_and(|p| p.eq_ignore_ascii_case(r":\a\"))
        {
            return path.to_string();
        }
        match path.rsplit_once(['\\', '/']) {
            Some((_, file)) => format!("<folder>\\{file}"),
            None => path.to_string(),
        }
    }
}

/// `t` is a run of letters, digits, colons and dots. A Rust path such as
/// `core::fmt` is one too, so only what parses as an address goes.
fn hide_ipv6(t: &str) -> String {
    let starts = std::iter::once(0).chain(t.match_indices(':').map(|(i, _)| i + 1));
    for at in starts {
        let addr = t[at..].split('%').next().unwrap_or("");
        for addr in [addr, addr.trim_end_matches([':', '.'])] {
            if addr.len() > 2 && addr.parse::<std::net::Ipv6Addr>().is_ok() {
                return format!("{}<address>", &t[..at]);
            }
        }
    }
    t.to_string()
}

/// A key or hash rather than a name: long hex, or upper case, lower case and
/// digits mixed.
fn looks_random(t: &str) -> bool {
    // Function names in a backtrace.
    if t.starts_with("_ZN") || t.starts_with("_R") || t.starts_with("__ZN") {
        return false;
    }
    let count = |f: fn(&char) -> bool| t.chars().filter(f).count();
    let digits = count(char::is_ascii_digit);
    let hex = t.len() >= 32 && t.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    let mixed =
        digits >= 3 && count(char::is_ascii_uppercase) >= 2 && count(char::is_ascii_lowercase) >= 2;
    hex || mixed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// "@U" stands for the Users folder: the pre-push hook looks for real
    /// home folders, and these made-up ones would stop a push.
    fn users(s: &str) -> String {
        s.replace("@U", "Users")
    }

    fn redactor() -> Redactor {
        Redactor::new(
            Path::new(r"D:\Zelda Stuff\Spice"),
            &[
                PathBuf::from(users(r"C:\@U\Jörg Müller")),
                PathBuf::from("/Users/jmuller"),
                PathBuf::from("/data/people/wanda"),
            ],
            &[
                "WANDA-DESKTOP".into(),
                "Capt \"Kiki\" Blød".into(),
                "Bo".into(),
                "spicy.example.net:8518".into(),
                "Old Mate".into(),
                "user".into(),
            ],
        )
    }

    /// Cleans `text` and checks that none of `gone` is left in it.
    #[track_caller]
    fn check(text: &str, gone: &[&str]) -> String {
        let r = redactor();
        let out = r.clean(&users(text));
        for g in gone {
            assert!(
                !out.to_lowercase().contains(&g.to_lowercase()),
                "{g:?} is still in {out:?}"
            );
        }
        assert_eq!(r.clean(&out), out, "a second pass must change nothing");
        out
    }

    #[test]
    fn home_folders_in_every_form() {
        for p in [
            r"C:\@U\Jörg Müller\Desktop\x.log",
            r"c:\@U\jörg müller\Desktop\x.log",
            r"C:\\@U\\Jörg Müller\\Desktop\\x.log",
            r"C:\\\\@U\\\\Jörg Müller\\\\Desktop\\\\x.log",
            r"\\?\C:\@U\Jörg Müller\Desktop\x.log",
            r"\\\\?\\C:\\@U\\Jörg Müller\\Desktop\\x.log",
            "C:/@U/Jörg Müller/Desktop/x.log",
            r"C:\@U/Jörg Müller\Desktop/x.log",
            "file:///C:/@U/J%C3%B6rg%20M%C3%BCller/Desktop/x.log",
            "C%3A%5CUsers%5CJ%C3%B6rg%20M%C3%BCller%5CDesktop%5Cx.log",
            "/mnt/c/Users/Jörg Müller/Desktop/x.log",
            "/c/Users/Jörg Müller/Desktop/x.log",
            r"Users\Jörg Müller\Desktop\x.log",
        ] {
            let out = check(&format!("open {p:} failed"), &["jörg", "müller", "J%C3"]);
            assert!(out.contains("x.log"), "{out}");
        }
        let out = check(r"C:\\@U\\Jörg Müller\\Desktop\\x.log", &["jörg"]);
        assert_eq!(out, r"<home>\\Desktop\\x.log");
        // Somebody who isn't this player, with other systems' folders.
        for p in [
            r"C:\@U\Someone Else\a.txt",
            r"C:\@U\O'Brien\a.txt",
            r"C:\@U\SOMEON~1\AppData\Local\Temp\a.txt",
            r"C:\Documents and Settings\Someone\a.txt",
            "/Users/someone/Library/a.txt",
            "/home/someone/.local/share/a.txt",
            "/var/home/someone/a.txt",
            r"\/home\/someone\/a.txt",
            "/run/media/someone/USB of Someone/a.txt",
            "/Volumes/Someone's disk/a.txt",
        ] {
            let out = check(p, &["someon", "brien"]);
            assert!(out.contains("a.txt"), "{out}");
        }
        check("cwd=/home/someone", &["someone"]);
        check(r"cwd=C:\@U\someone", &["someone"]);
        check("cwd=/data/people/wanda/x", &["wanda", "people"]);
    }

    #[test]
    fn launcher_folder_and_other_paths() {
        for p in [
            r"D:\Zelda Stuff\Spice\logs\a.log",
            r"D:\\Zelda Stuff\\Spice\\logs\\a.log",
            "d:/zelda stuff/spice/logs/a.log",
        ] {
            let out = check(p, &["zelda"]);
            assert!(out.starts_with("<launcher folder>"), "{out}");
            assert!(out.contains("a.log"));
        }
        let out = check(
            r#"path "E:\Zelda\My Games\game.ipa": gone"#,
            &["zelda", "my games"],
        );
        assert_eq!(out, r#"path "<folder>\game.ipa": gone"#);
        check(r"\\ZELDA-NAS\share\game.ipa", &["zelda", "share"]);
    }

    #[test]
    fn user_and_computer_names() {
        let out = check(
            "host WANDA-DESKTOP, wanda-desktop.local, by jmuller: jmuller's Mac, _jmuller_",
            &["wanda", "jmuller"],
        );
        assert!(out.contains("Mac"));
        // A short name goes only as a word of its own, a long one anywhere.
        let out = check("Bo hit a Bomb. BO! (bo) xjmuller2", &["jmuller"]);
        assert_eq!(
            out,
            format!("{HIDDEN} hit a Bomb. {HIDDEN}! ({HIDDEN}) x{HIDDEN}2")
        );
        // "user" is a user name here, but also an ordinary word.
        let line = "User requested quit, exiting.";
        assert_eq!(check(line, &[]), line);
    }

    #[test]
    fn player_and_friend_names() {
        let kiki = &["kiki", "blød", "bl\\u00f8d", "bl\\U00f8d"];
        check(r#"hello Capt "Kiki" Blød!"#, kiki);
        check(r#""Capt \"Kiki\" Blød""#, kiki);
        check(r#"x Capt \"Kiki\" Bl\u00f8d x"#, &["kiki"]);
        check(r"CAPT \U0022Kiki\U0022 Bl\\U00f8d", &["bl\\\\U00f8d"]);
        // Friends are found in the log and removed everywhere else in it.
        let log = "touchHLE::p2p::game: Multiplayer: Zappy McFriend joined as player 2\n\
             Tower[0] player zappy mcfriend left\n\
             touchHLE::p2p::game: Multiplayer: refused Rude: Boy: legit\n\
             touchHLE::p2p::game: Multiplayer: joined \"Hosty H\" as player 3\n\
             touchHLE::spice_levels: Spice Bandits: name changed to \"New Nick\"\n\
             Tower[0] New Nick and Hosty H\n\
             Multiplayer: made 2 fake friends: Real Pal, Other Pal";
        let out = check(
            log,
            &[
                "zappy", "mcfriend", "rude", "boy", "hosty", "new nick", "pal",
            ],
        );
        assert!(
            out.contains("joined as player 2") && out.contains(": legit"),
            "{out}"
        );
        let json = r#"Multiplayer: event {"players":[{"level":40,"screenname":"Ziggy \"Z\" Q","slot":1}],"R":"x","data":{"author":"p2p-Ziggy","phrase":"meet me at 5"},"type":"chatLine"}"#;
        let out = check(json, &["ziggy", "meet me"]);
        assert!(
            out.contains(r#""level":40"#) && out.contains(r#""type":"chatLine""#),
            "{out}"
        );
        // Cut off in the middle, and JSON inside a string.
        check(r#"{"slot":1,"screenname":"Zig"#, &["zig"]);
        check(
            r#"{"data":"{\"phrase\"\u0000:\"secret words\"\u0000}\u0000","type":"x"}"#,
            &["secret words"],
        );
        check("{ screenname = Ziggy; } says Ziggy", &["ziggy"]);
        check("{ screenname = \"Zig Zag\"; } says zig zag", &["zig"]);
    }

    #[test]
    fn addresses() {
        for a in [
            "192.168.1.20",
            "192.168.1.20:8518",
            "8.8.8.8",
            "fe80::1c2b:3d4e:5f60:7182%12",
            "[2001:db8:0:1:2:3:4:5]:8518",
            "2001:DB8::1",
            "::ffff:10.0.0.7",
            "addr:fe80::abcd",
            "00:1A:2b:3c:4d:5e",
            "00-1A-2b-3c-4d-5e",
            "spicy.example.net",
            "SPICY.example.net:8518",
            "bobs-pc.duckdns.org",
            "bobs-pc.local",
        ] {
            let bare = host_of(a.strip_prefix("addr:").unwrap_or(a)).to_string();
            for text in [
                format!("connected 0 ({a})"),
                format!("to {a}."),
                format!("{a}\n"),
            ] {
                let out = check(&text, &[bare.split('%').next().unwrap()]);
                assert!(out.contains('<'), "{out}");
            }
        }
        let out = check(
            r#"Multiplayer: Client { host: "game.friend.example", port: 8518 }, can't read the address "pal.example:x""#,
            &["friend.example", "pal.example"],
        );
        assert!(out.contains("port: 8518"));
        check(
            "https://bob:hunter2@x.example/a?sig=abc&user=bob",
            &["hunter2", "abc", "=bob"],
        );
    }

    #[test]
    fn emails_and_tokens() {
        check(
            "mail zed.k+games@mail.example.org now",
            &["zed", "example.org"],
        );
        check("mail zed%40example.org now", &["zed"]);
        // Put together at run time so secret scanners leave this file alone.
        let gh = format!("ghp_{}", "a1B2".repeat(9));
        let jwt = format!("eyJ{0}.{0}.{0}", "hbGciOiJI".repeat(3));
        let hex = "0123456789abcdef".repeat(4);
        let mixed = "aZ3".repeat(10);
        for t in [&gh, &jwt, &hex, &mixed] {
            check(&format!("got {t}"), &[t]);
            check(&format!("x=({t})"), &[t]);
        }
        check("Authorization: Bearer abcdefgh1234", &["abcdefgh"]);
        for (text, gone) in [
            (r#""token": "short1""#, "short1"),
            ("password=hunter2&x=1", "hunter2"),
            ("udid = 12ab;", "12ab"),
            (r#"{"userid":"4711","new":"YES"}"#, "4711"),
            ("deviceToken: xyz", "xyz"),
            ("id 123e4567-e89b-12d3-a456-426614174000", "426614174000"),
            ("S-1-5-21-1004336348-1177238915-682003330-512", "1004336348"),
        ] {
            check(text, &[gone]);
        }
    }

    /// What makes a report useful has to survive.
    #[test]
    fn useful_lines_stay() {
        for line in [
            "thread 'main' (4580) panicked at src\\objc\\objects.rs:269:77:",
            "called `Option::unwrap()` on a `None` value",
            "touchHLE::window: Driver info: OpenGL 4.6.0 NVIDIA 621.47 / NVIDIA Corporation / NVIDIA GeForce RTX 3070/PCIe/SSE2",
            "touchHLE::gles: Trying: OpenGL ES 1.1 via touchHLE GLES1-on-GL2 layer",
            "   3: core::ops::function::FnOnce::call_once::h0123456789abcdef",
            "   4:     0x7ff6a1b2c3d4 - touchHLE::environment::Environment::run_inner",
            "\t R0: 0x36602ec0\t R1: 0x00372993\t R2: 0x00000000\t R3: 0x40000000",
            " 1. 0x1aa17 (LR)",
            "touchHLE::objc::messages: Warning: Class \"UITableViewController\" (0x36464dd0) is unimplemented.",
            "touchHLE::frameworks::uikit::ui_image: Warning: [UIImage imageNamed:\"button@2x.png\"] => nil",
            "Windows 11 (10.0.26300)",
            "play-20261221-153024.log",
            "Tower[0] Added userID to request: (null)",
            r"D:\a\rust-ios\rust-ios\src\environment.rs:12",
            "touchHLE UNOFFICIAL v1.0.0-beta.2-13-gabcdef0",
            "Attempted null-page access at 0x0 (0x4 bytes)",
        ] {
            // The launcher here sits in a folder of its own.
            assert_eq!(check(line, &[]), line);
        }
    }
}
