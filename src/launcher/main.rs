/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! touchHLE launcher: a small desktop window with the game library, the
//! emulator settings and a debug menu (game patches and a save editor for
//! Spice Bandits). It starts touchHLE.exe, which must sit next to it.
//!
//! Drawn in software with SDL2 + rusttype, so it needs no extra crates.
#![allow(non_snake_case)]
#![windows_subsystem = "windows"]

mod achievements;
mod add_ipa;
mod assets;
mod avatar;
mod crash;
mod dirs;
mod discord;
mod extras;
mod editor;
mod editor_page;
mod first_save;
mod friends_crypto;
mod cosmetics;
mod friends_page;
mod help;
mod keybinds;
mod links;
mod links_page;
mod language;
mod level_editor;
mod level_files;
mod multiplayer;
mod news;
mod pad;
mod picker;
mod premade;
mod profile;
mod profiles;
mod real_friends;
mod real_friends_page;
mod replays;
mod season_page;
mod save;
mod scorecard;
mod setup;
mod shared_save;
mod stats;
mod sync;
mod sync_page;
mod textedit;
mod themes;
mod ui;
mod updater;
mod updater_page;
mod workshop;

use sdl2::event::{Event, WindowEvent};
use sdl2::keyboard::Keycode;
use sdl2::mouse::MouseButton;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use ui::*;

const W: u32 = 960;
const H: u32 = 720;
const SPICE: &str = "com.chillingo.spicepirateshd";

// ---------- settings ----------

/// How long Stop game waits for the game to save and close by itself.
const STOP_WAIT: Duration = Duration::from_secs(5);

#[derive(Clone)]
struct Settings {
    apps_dir: String,
    log_dir: String,
    render_scale: u32,
    texture_upscale: String,
    display: i32,
    window_pos: String,
    fullscreen: bool,
    stretch: bool,
    /// Game window size: "auto", "fit" or "WxH".
    resolution: String,
    /// Launcher glass shows the blurred desktop behind it.
    see_through: bool,
    /// On-screen frame rate counter and its look.
    /// Performance overlay level at start: 0 off, 1 simple (FPS), 2 detailed
    /// (frame times, CPU, memory), 3 full (plus graph and time split), 4 the
    /// watermark bar.
    fps_level: u8,
    fps_corner: u8,
    fps_size: u8,
    fps_color: u32,
    fps_bg: u8,
    /// Launcher colours: accent, panel, sidebar, cards.
    theme: [u32; 4],
    /// Launcher size in percent (the interface is drawn at 100% and scaled).
    ui_scale: u32,
    /// Game volume in percent: master, music, sound effects.
    volume: [u32; 3],
    fps_limit: String,
    no_ads: bool,
    skip_intro: bool,
    unlimited_money: bool,
    /// Fake "N online" counts on the level picker: off shows the real 0.
    fake_online: bool,
    /// Players shown on every mode when not randomised.
    fake_online_count: u32,
    /// Each mode gets its cached snapshot count, varied by up to 30%.
    fake_online_random: bool,
    /// Stand-in friends in the game's friends lists (display only).
    fake_friends: bool,
    /// How many, 3 to 20.
    fake_friends_count: u32,
    /// Changed by "Reroll"; mixed with the save profile's name.
    fake_friends_seed: u64,
    /// Kind of names: one of FRIEND_STYLES' ids.
    fake_friends_style: String,
    /// Show the friends from the editor (fake_friends.txt) instead.
    fake_friends_custom: bool,
    unlimited_spells: bool,
    /// Timed levels (Madagascar) end when all waves are cleared, not
    /// when the survival clock runs out.
    all_waves: bool,
    infinite_range: bool,
    art_2017: bool,
    offline_fix: bool,
    local_server: bool,
    diagnostics: bool,
    selected: String,
    /// In-game keyboard shortcuts (Hotkeys page), saved as key_<action>= lines.
    keys: keybinds::Keys,
    /// Profile picture: "" none, "p0".."p35" a preset, "custom" an upload.
    /// Either way the picture is avatar::FILE in the launcher folder.
    avatar: String,
    /// The News card on the Library page (off: nothing is fetched).
    news: bool,
    /// Show "Saved" in the game after each save.
    save_note: bool,
    /// The optional features on the Extras page.
    extras: extras::Choices,
    /// A code from [touchHLE::lang::LANGUAGES], or "" for the system's.
    language: String,
    /// Original mode: play without any extras. The switches keep their values;
    /// see [Settings::for_play].
    original: bool,
    /// Show what is being played on the Discord profile.
    discord: bool,
}

/// Shown when someone turns on "Play every wave on timed levels".
pub const ALL_WAVES_NOTE: &str =
    "Madagascar's 15:00 clock normally ends the level before the last waves. With this on, the level ends when all waves are cleared.";
/// Shown when someone turns on Infinite tower range.
pub const RANGE_NOTE: &str =
    "Infinite tower range on: every tower hits bandits anywhere on the map. The range circle keeps its normal size.";

/// Shown when someone turns the intro movies back on.
pub const INTRO_WARNING: &str =
    "Intro movies on. They can play a bit glitchy in the emulator, which is why they are skipped by default.";

impl Default for Settings {
    fn default() -> Self {
        Settings {
            apps_dir: "touchHLE_apps".into(),
            log_dir: "logs".into(),
            render_scale: 2,
            texture_upscale: "2x".into(),
            // -1: the monitor the launcher is on.
            display: -1,
            window_pos: "center".into(),
            // New installs play full screen, stretched. A settings file
            // always has both lines, so existing players keep their choice.
            fullscreen: true,
            stretch: true,
            resolution: "auto".into(),
            see_through: true,
            fps_level: 0,
            fps_corner: 0,
            fps_size: 1,
            fps_color: 0xffffff,
            fps_bg: 2,
            theme: DEFAULT_THEME,
            ui_scale: 100,
            volume: [100, 100, 100],
            fps_limit: "60".into(),
            no_ads: true,
            skip_intro: true,
            unlimited_money: false,
            fake_online: false,
            fake_online_count: 25,
            fake_online_random: true,
            fake_friends: false,
            fake_friends_count: 8,
            fake_friends_seed: 0,
            fake_friends_style: "mixed".into(),
            fake_friends_custom: false,
            unlimited_spells: false,
            all_waves: false,
            infinite_range: false,
            art_2017: false,
            offline_fix: true,
            local_server: true,
            diagnostics: false,
            selected: String::new(),
            keys: keybinds::Keys::default(),
            avatar: String::new(),
            news: true,
            save_note: true,
            extras: extras::Choices::default(),
            language: String::new(),
            original: false,
            discord: false,
        }
    }
}

/// The Display choice, short enough for a combo box. Full screen is always
/// borderless on the chosen monitor; there is no video mode change.
pub const DISPLAY_MODES: [&str; 3] = ["Full screen", "Letterboxed", "Window"];
/// What the Display choices do, two short lines shown under them.
pub const DISPLAY_NOTE: [&str; 2] = [
    "Full screen stretches the game to fill the monitor.",
    "Letterboxed is full screen in 4:3 with black bars.",
];

impl Settings {
    /// Index into DISPLAY_MODES.
    fn display_mode(&self) -> usize {
        match (self.fullscreen, self.stretch) {
            (true, true) => 0,
            (true, false) => 1,
            _ => 2,
        }
    }
    fn set_display_mode(&mut self, mode: usize) {
        self.fullscreen = mode < 2;
        self.stretch = mode == 0;
    }
    fn path(base: &Path) -> PathBuf {
        base.join("launcher_settings.txt")
    }
    fn load(base: &Path) -> Settings {
        let mut s = Settings::default();
        let Ok(text) = fs::read_to_string(Self::path(base)) else {
            if touchHLE::gamepad::steam_deck() {
                // Full screen already is the default.
                s.resolution = "1280x800".into();
                s.ui_scale = 110;
            }
            return s;
        };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let (k, v) = (k.trim(), v.trim().to_string());
            let b = v == "1" || v == "true";
            match k {
                "apps_dir" => s.apps_dir = v,
                "log_dir" => s.log_dir = v,
                "render_scale" => s.render_scale = v.parse().unwrap_or(2).clamp(1, 4),
                "texture_upscale" => s.texture_upscale = v,
                "display" => s.display = v.parse().unwrap_or(-1).max(-1),
                "window_pos" => s.window_pos = v,
                "fullscreen" => s.fullscreen = b,
                "stretch" => s.stretch = b,
                "resolution" => s.resolution = v,
                "see_through" => s.see_through = b,
                // Older settings: the on/off FPS counter is the simple level.
                "fps_show" => s.fps_level = u8::from(b),
                "fps_level" => s.fps_level = v.parse().unwrap_or(0).min(4),
                "fps_corner" => s.fps_corner = v.parse().unwrap_or(0).min(3),
                "fps_size" => s.fps_size = v.parse().unwrap_or(1).min(3),
                "fps_color" => s.fps_color = u32::from_str_radix(&v, 16).unwrap_or(0xffffff),
                "fps_bg" => s.fps_bg = v.parse().unwrap_or(2).min(4),
                "ui_scale" => s.ui_scale = v.parse().unwrap_or(100).clamp(50, 200),
                "volume" => {
                    for (i, x) in v.split(',').enumerate().take(3) {
                        if let Ok(x) = x.trim().parse::<u32>() {
                            s.volume[i] = x.min(100);
                        }
                    }
                }
                "theme" => {
                    for (i, c) in v.split(',').enumerate().take(4) {
                        if let Ok(c) = u32::from_str_radix(c.trim(), 16) {
                            s.theme[i] = c & 0xffffff;
                        }
                    }
                }
                "fps_limit" => s.fps_limit = v,
                "no_ads" => s.no_ads = b,
                "skip_intro" => s.skip_intro = b,
                "unlimited_money" => s.unlimited_money = b,
                "fake_online" => s.fake_online = b,
                "fake_online_count" => s.fake_online_count = v.parse().unwrap_or(25).min(99_999),
                "fake_online_random" => s.fake_online_random = b,
                "fake_friends" => s.fake_friends = b,
                "fake_friends_count" => s.fake_friends_count = v.parse().unwrap_or(8).clamp(3, 20),
                "fake_friends_seed" => s.fake_friends_seed = v.parse().unwrap_or(0),
                "fake_friends_style" => s.fake_friends_style = v,
                "fake_friends_custom" => s.fake_friends_custom = b,
                "unlimited_spells" => s.unlimited_spells = b,
                "all_waves" => s.all_waves = b,
                "infinite_range" => s.infinite_range = b,
                "art_2017" => s.art_2017 = b,
                "offline_fix" => s.offline_fix = b,
                "local_server" => s.local_server = b,
                "diagnostics" => s.diagnostics = b,
                "selected" => s.selected = v,
                "avatar" => s.avatar = v,
                "news" => s.news = b,
                "save_note" => s.save_note = b,
                k if s.extras.load_line(k, &v) => (),
                "language" => s.language = v,
                "original" => s.original = b,
                "discord" => s.discord = b,
                k if s.keys.load_line(k, &v) => (),
                _ => (),
            }
        }
        s
    }
    fn save(&self, base: &Path) {
        let b = |x: bool| if x { "1" } else { "0" };
        let text = format!(
            "# touchHLE launcher settings (edited by the launcher)\n\
             apps_dir={}\nlog_dir={}\nrender_scale={}\ntexture_upscale={}\n\
             display={}\nwindow_pos={}\nfullscreen={}\nstretch={}\nresolution={}\nsee_through={}\nfps_limit={}\n\
             no_ads={}\nskip_intro={}\nunlimited_money={}\nunlimited_spells={}\ninfinite_range={}\nart_2017={}\noffline_fix={}\nlocal_server={}\ndiagnostics={}\nselected={}\n",
            self.apps_dir,
            self.log_dir,
            self.render_scale,
            self.texture_upscale,
            self.display,
            self.window_pos,
            b(self.fullscreen),
            b(self.stretch),
            self.resolution,
            b(self.see_through),
            self.fps_limit,
            b(self.no_ads),
            b(self.skip_intro),
            b(self.unlimited_money),
            b(self.unlimited_spells),
            b(self.infinite_range),
            b(self.art_2017),
            b(self.offline_fix),
            b(self.local_server),
            b(self.diagnostics),
            self.selected,
        );
        let text = format!(
            "{text}all_waves={}\nfake_online={}\nfake_online_count={}\nfake_online_random={}\nfake_friends={}\nfake_friends_count={}\nfake_friends_seed={}\nfake_friends_style={}\nfake_friends_custom={}\nfps_level={}\nfps_corner={}\nfps_size={}\nfps_color={:06x}\nfps_bg={}\ntheme={}\nui_scale={}\nvolume={},{},{}\navatar={}\n",
            b(self.all_waves),
            b(self.fake_online),
            self.fake_online_count,
            b(self.fake_online_random),
            b(self.fake_friends),
            self.fake_friends_count,
            self.fake_friends_seed,
            self.fake_friends_style,
            b(self.fake_friends_custom),
            self.fps_level,
            self.fps_corner,
            self.fps_size,
            self.fps_color,
            self.fps_bg,
            self.theme
                .iter()
                .map(|c| format!("{c:06x}"))
                .collect::<Vec<_>>()
                .join(","),
            self.ui_scale,
            self.volume[0],
            self.volume[1],
            self.volume[2],
            self.avatar,
        );
        let text = format!("{text}{}", self.keys.save_lines());
        let text = format!("{text}news={}\n", b(self.news));
        let text = format!("{text}save_note={}\n", b(self.save_note));
        let text = format!("{text}{}", self.extras.save_lines());
        let text = format!("{text}language={}\n", self.language);
        let text = format!("{text}original={}\n", b(self.original));
        let text = format!("{text}discord={}\n", b(self.discord));
        let _ = fs::write(Self::path(base), text);
    }
}

// ---------- game library ----------

struct Game {
    path: PathBuf,
    name: String,
    bundle_id: String,
    version: String,
    icon: Option<Img>,
    /// A large picture from the bundle (launch image or the biggest art),
    /// shown blurred behind the launcher panel.
    backdrop: Option<Img>,
}

/// Size range (bytes on disk) of backdrop candidates. Smaller files are
/// placeholder launch images (Spice Bandits ships 2-6 KB black ones).
const BACKDROP_MIN_BYTES: u64 = 24 * 1024;
const BACKDROP_MAX_BYTES: u64 = 6 * 1024 * 1024;

/// Decodes a backdrop candidate. Rejects flat images (the black or
/// single-colour placeholder launch images many games ship), turns portrait
/// pictures on their side, and halves very large ones so blurring is cheap.
fn decode_backdrop(bytes: &[u8]) -> Option<Img> {
    let img = touchHLE::image::Image::from_bytes(bytes).ok()?;
    let (mut w, mut h) = img.dimensions();
    if w < 64 || h < 64 {
        return None;
    }
    let mut px: Vec<[u8; 4]> = img
        .pixels()
        .chunks_exact(4)
        .map(|p| [p[0], p[1], p[2], p[3]])
        .collect();
    // Flat check: luminance spread over a 16 x 16 sample grid.
    let (mut lo, mut hi) = (255u32, 0u32);
    for gy in 0..16 {
        for gx in 0..16 {
            let p = px[((gy * h / 16) * w + gx * w / 16) as usize];
            let l = (p[0] as u32 * 3 + p[1] as u32 * 6 + p[2] as u32) / 10;
            lo = lo.min(l);
            hi = hi.max(l);
        }
    }
    if hi - lo < 24 {
        return None;
    }
    // Portrait: rotate 90 degrees clockwise so it fills the wide window.
    if h > w {
        let mut out = vec![[0u8; 4]; px.len()];
        for y in 0..h {
            for x in 0..w {
                // (x, y) -> (h - 1 - y, x) in the new w' = h image.
                out[(x * h + (h - 1 - y)) as usize] = px[(y * w + x) as usize];
            }
        }
        px = out;
        std::mem::swap(&mut w, &mut h);
    }
    // Halve (2 x 2 box filter) while far bigger than the window.
    while w >= W * 2 && h >= H * 2 {
        let (nw, nh) = (w / 2, h / 2);
        let mut out = Vec::with_capacity((nw * nh) as usize);
        for y in 0..nh {
            for x in 0..nw {
                let mut s = [0u32; 4];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let p = px[((y * 2 + dy) * w + x * 2 + dx) as usize];
                    for k in 0..4 {
                        s[k] += p[k] as u32;
                    }
                }
                out.push(s.map(|v| ((v + 2) / 4) as u8));
            }
        }
        px = out;
        (w, h) = (nw, nh);
    }
    Some(Img::from_premultiplied((w, h), px.as_flattened()))
}

/// Picks the backdrop: the launch images first, then the largest pictures
/// in the bundle root. `files` lists the root's files with their sizes.
fn find_backdrop(
    info: &plist::Dictionary,
    files: &[(String, u64)],
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) -> Option<Img> {
    let mut names = Vec::new();
    if let Some(n) = info.get("UILaunchImageFile").and_then(|v| v.as_string()) {
        let stem = n.strip_suffix(".png").unwrap_or(n);
        for suffix in ["-Landscape~ipad", "-Landscape", "~ipad", "@2x", ""] {
            names.push(format!("{stem}{suffix}.png"));
        }
    }
    for n in [
        "Default-Landscape~ipad.png",
        "Default-Landscape.png",
        "Default~ipad.png",
        "Default.png",
        "Default@2x.png",
    ] {
        names.push(n.to_string());
    }
    let size_ok = |n: &str| {
        files
            .iter()
            .find(|(f, _)| f == n)
            .is_some_and(|(_, s)| (BACKDROP_MIN_BYTES..=BACKDROP_MAX_BYTES).contains(s))
    };
    for n in names.iter().filter(|n| size_ok(n)) {
        if let Some(img) = read(n).and_then(|b| decode_backdrop(&b)) {
            return Some(img);
        }
    }
    let mut big: Vec<&(String, u64)> = files
        .iter()
        .filter(|(n, s)| {
            let l = n.to_ascii_lowercase();
            (BACKDROP_MIN_BYTES..=BACKDROP_MAX_BYTES).contains(s)
                && (l.ends_with(".png") || l.ends_with(".jpg") || l.ends_with(".jpeg"))
                && !names.contains(n)
        })
        .collect();
    big.sort_by(|a, b| b.1.cmp(&a.1));
    big.iter()
        .take(6)
        .find_map(|(n, _)| read(n).and_then(|b| decode_backdrop(&b)))
}

fn read_plist_dict(bytes: &[u8]) -> Option<plist::Dictionary> {
    plist::Value::from_reader(std::io::Cursor::new(bytes))
        .ok()?
        .into_dictionary()
}

fn icon_names(info: &plist::Dictionary) -> Vec<String> {
    let mut names = Vec::new();
    let mut push_list = |v: Option<&plist::Value>| {
        if let Some(a) = v.and_then(|v| v.as_array()) {
            for n in a.iter().filter_map(|n| n.as_string()) {
                names.push(n.to_string());
            }
        }
    };
    push_list(
        info.get("CFBundleIcons")
            .and_then(|v| v.as_dictionary())
            .and_then(|d| d.get("CFBundlePrimaryIcon"))
            .and_then(|v| v.as_dictionary())
            .and_then(|d| d.get("CFBundleIconFiles")),
    );
    push_list(info.get("CFBundleIconFiles"));
    if let Some(n) = info.get("CFBundleIconFile").and_then(|v| v.as_string()) {
        names.push(n.to_string());
    }
    names.push("Icon.png".into());
    // Prefer the biggest: names with @2x and -72 first.
    names.sort_by_key(|n| {
        let mut score = 0;
        if n.contains("@2x") {
            score -= 2;
        }
        if n.contains("72") || n.contains("76") {
            score -= 1;
        }
        score
    });
    names
}

fn load_game(path: &Path) -> Option<Game> {
    let mut read: Box<dyn FnMut(&str) -> Option<Vec<u8>>>;
    // Files directly in the bundle root, with their sizes (for the backdrop).
    let files: Vec<(String, u64)>;
    let is_ipa = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ipa"));
    if is_ipa {
        let file = fs::File::open(path).ok()?;
        let mut zip = zip::ZipArchive::new(file).ok()?;
        let entries: Vec<(String, u64)> = (0..zip.len())
            .filter_map(|i| {
                zip.by_index(i)
                    .ok()
                    .map(|f| (f.name().to_string(), f.size()))
            })
            .collect();
        let app_dir = entries.iter().find_map(|(n, _)| {
            let rest = n.strip_prefix("Payload/")?;
            let end = rest.find(".app/")?;
            Some(format!("Payload/{}.app/", &rest[..end]))
        })?;
        files = entries
            .iter()
            .filter_map(|(n, s)| {
                let rest = n.strip_prefix(&app_dir)?;
                (!rest.is_empty() && !rest.contains('/')).then(|| (rest.to_string(), *s))
            })
            .collect();
        read = Box::new(move |name: &str| {
            use std::io::Read;
            let mut f = zip.by_name(&format!("{app_dir}{name}")).ok()?;
            let mut v = Vec::new();
            f.read_to_end(&mut v).ok()?;
            Some(v)
        });
    } else {
        let dir = path.to_path_buf();
        files = fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let meta = e.metadata().ok()?;
                meta.is_file()
                    .then(|| (e.file_name().to_string_lossy().into_owned(), meta.len()))
            })
            .collect();
        read = Box::new(move |name: &str| fs::read(dir.join(name)).ok());
    }
    let info = read_plist_dict(&read("Info.plist")?)?;
    let s = |k: &str| {
        info.get(k)
            .and_then(|v| v.as_string())
            .unwrap_or("")
            .to_string()
    };
    let mut name = s("CFBundleDisplayName");
    if name.is_empty() {
        name = s("CFBundleName");
    }
    if name.is_empty() {
        name = path.file_stem()?.to_string_lossy().into();
    }
    let mut icon = None;
    for n in icon_names(&info) {
        let candidates = if n.ends_with(".png") {
            vec![n.clone()]
        } else {
            vec![format!("{n}.png"), n.clone()]
        };
        if let Some(bytes) = candidates.iter().find_map(|c| read(c)) {
            if let Ok(mut img) = touchHLE::image::Image::from_bytes(&bytes) {
                let (w, _) = img.dimensions();
                img.round_corners(w as f32 * 0.18, true, false);
                icon = Some(Img::from_premultiplied(img.dimensions(), img.pixels()));
                break;
            }
        }
    }
    let backdrop = find_backdrop(&info, &files, &mut *read);
    Some(Game {
        path: path.to_path_buf(),
        name,
        bundle_id: s("CFBundleIdentifier"),
        version: s("CFBundleShortVersionString"),
        icon,
        backdrop,
    })
}

fn scan_games(base: &Path, apps_dir: &str) -> Vec<Game> {
    let dir = base.join(apps_dir);
    let mut games: Vec<Game> = fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("ipa") || e.eq_ignore_ascii_case("app"))
        })
        .filter_map(|p| load_game(&p))
        .collect();
    games.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    games
}

// ---------- the app ----------

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Library,
    Achievements,
    Settings,
    Customise,
    Debug,
    /// The fake friends editor, opened from the Debug page.
    Friends,
    Editor,
    Assets,
    Help,
    Keybinds,
    Multiplayer,
    Extras,
    /// Themes and shared files, opened from the Extras page.
    Workshop,
    /// Invite links, opened from the Extras page.
    Links,
    Replays,
    /// Save sync, opened from the Extras page.
    Sync,
    /// Custom levels, opened from the Extras page.
    Levels,
    /// Opened from the Extras page, like Season.
    Cosmetics,
    Season,
}

enum Modification {
    Launch,
    Save(save::Action),
    Apply,
    Bulk(String, String),
}

impl Settings {
    /// The settings a game starts with. In Original mode that is the game as
    /// it was, plus what it needs to work and save without its servers. How
    /// the window looks and sounds stays the player's choice.
    fn for_play(&self) -> Settings {
        let s = self.clone();
        if !s.original {
            return s;
        }
        Settings {
            offline_fix: true,
            local_server: true,
            no_ads: true,
            skip_intro: false,
            unlimited_money: false,
            unlimited_spells: false,
            infinite_range: false,
            all_waves: false,
            fake_online: false,
            fake_friends: false,
            art_2017: false,
            texture_upscale: "off".into(),
            fps_level: 0,
            extras: s.extras.for_original(),
            ..s
        }
    }

    fn affects_progress(&self) -> bool {
        self.unlimited_money || self.unlimited_spells || self.infinite_range || self.all_waves
    }
}

struct App {
    modification: Option<Modification>,
    base: PathBuf,
    /// The launcher's own icon, shown at the top left.
    logo: Option<Img>,
    settings: Settings,
    games: Vec<Game>,
    /// An .ipa being copied in from the Library page or a drop.
    adder: add_ipa::Adder,
    tab: Tab,
    child: Option<(Child, String)>,
    /// When Stop game asked the game to quit. It is only killed if it hasn't
    /// closed by itself after `STOP_WAIT`.
    stop_asked: Option<Instant>,
    crash: crash::State,
    status: String,
    status_ok: bool,
    status_at: Instant,
    /// Monitor choices: "Same as the launcher", then each display.
    displays: Vec<String>,
    /// The display the launcher window is on, for "Same as the launcher".
    launcher_display: i32,
    save_info: Option<save::Info>,
    /// Before the game's first save: the new player it would make (read
    /// from this game file), shown on the Debug page.
    new_player: Option<(PathBuf, Option<save::Info>)>,
    /// Backups card (Debug page): this profile's backups, newest first,
    /// and the one waiting for a second click (true: restore, false: delete).
    backups: Vec<save::BackupEntry>,
    backup_ask: Option<(PathBuf, bool)>,
    log_scroll: usize,
    /// Game whose picture is the current backdrop (None: not set yet).
    backdrop_for: Option<PathBuf>,
    /// Save switcher (bottom-left corner).
    prof_open: bool,
    /// 0 list, 1 new fresh save, 2 copy of this save, 3 rename.
    prof_mode: u8,
    /// Pre-made saves / Add new save menu, while it is open.
    premade: Option<premade::Menu>,
    prof_names: Vec<String>,
    prof_active: String,
    want_minimize: bool,
    want_quit: bool,
    /// Open properties panel: which one, and the row it belongs to (x, y, w).
    popup: Option<(Popup, i32, i32, i32)>,
    /// Customise tab: which colour is being edited, and its HSV.
    edit_color: usize,
    edit_hsv: (f32, f32, f32),
    /// Profile picture: the saved one, the preset thumbnails, a picture
    /// being cropped (with where a drag on it started), and the last message.
    avatar_img: Option<Img>,
    avatar_presets: Vec<(String, Img)>,
    crop: Option<avatar::Crop>,
    crop_drag: Option<((i32, i32), (f32, f32))>,
    avatar_msg: Option<(bool, String)>,
    /// Save editor page: loaded fields and changes not applied yet.
    editor: editor_page::EditorState,
    /// Fake friends editor.
    friends: friends_page::Page,
    /// Custom levels and their editor.
    levels: level_editor::Page,
    cosmetics: cosmetics::Page,
    season: season_page::Page,
    /// Server files page (download, import, mirror).
    assets: assets::Page,
    /// First-time setup guide, while it is open.
    setup: Option<setup::Setup>,
    /// Achievements page (medals, records, friends' score cards).
    achievements: achievements::Page,
    /// Hotkeys page (in-game keyboard shortcuts).
    keybinds: keybinds::Page,
    /// Multiplayer page (server browser, hosting), and the variables the
    /// next launch passes for it.
    mp: multiplayer::Page,
    replays: replays::Page,
    mp_env: Vec<(&'static str, String)>,
    /// Invite links: their page, and the question before joining.
    links: links_page::Page,
    /// News card on the Library page.
    news: news::News,
    updater: updater_page::Updater,
    workshop: workshop::Page,
    /// Save sync between computers.
    sync: sync_page::Page,
}

#[derive(Clone, Copy, PartialEq)]
enum Popup {
    Fps,
    Volume,
    Online,
    Friends,
}

/// Name styles of the fake friends: (id passed to the game, label).
const FRIEND_STYLES: [(&str, &str); 8] = [
    ("mixed", "Mixed"),
    ("normal", "Normal names"),
    ("first", "First names only"),
    ("gamer", "Gamer usernames"),
    ("hvh", "HvH-style tags"),
    ("gd", "Geometry Dash-style"),
    ("furry", "Furry-style"),
    ("pirate", "Pirate crew"),
];

/// The fake friends' seed: each save profile gets its own friends, and
/// "Reroll" changes them.
fn friends_seed(profile: &str, reroll: u64) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in profile.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    h ^ reroll.wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

/// The window's own minimise and close buttons, and the parts you can drag
/// it by (used by the hit test).
const CLOSE_W: i32 = 92;
/// Scroll area id of the Debug page's left column.
const DEBUG_SCROLL_ID: u32 = 901;
/// Most backups listed on the Debug page (the rest are in the folder).
const BACKUPS_SHOWN: usize = 40;
/// Game window sizes offered in Settings: (setting value, label).
const RESOLUTIONS: [(&str, &str); 11] = [
    ("auto", "Automatic"),
    ("fit", "Fit the screen"),
    ("1024x768", "1024 x 768"),
    ("1280x960", "1280 x 960"),
    ("1600x1200", "1600 x 1200"),
    ("2048x1536", "2048 x 1536"),
    ("1280x720", "1280 x 720"),
    ("1280x800", "1280 x 800"),
    ("1920x1080", "1920 x 1080"),
    ("2560x1440", "2560 x 1440"),
    ("3840x2160", "3840 x 2160"),
];
/// Launcher sizes offered in Settings, in percent.
const UI_SCALES: [u32; 8] = [75, 90, 100, 110, 125, 150, 175, 200];
/// Launcher size chosen at startup, in percent (window = canvas * this).
static UI_SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(100);
fn ui_scale() -> f32 {
    UI_SCALE.load(std::sync::atomic::Ordering::Relaxed) as f32 / 100.0
}
/// Overlay levels in the order the menu lists them (the saved numbers are
/// the game's: 4 is the watermark, added after Full).
const FPS_LEVELS: [u8; 5] = [0, 1, 4, 2, 3];
/// Font pixel size of the FPS counter for each size choice.
const FPS_SIZES: [u32; 4] = [2, 3, 4, 6];
/// Text colours offered for the FPS counter.
const FPS_COLORS: [u32; 6] = [0xffffff, 0x4f7dff, 0x5fcf8a, 0xffd24a, 0xec6a63, 0xc77dff];
/// Colour presets in the Customise tab: name, then accent, panel, sidebar, cards.
const PRESETS: [(&str, [u32; 4]); 9] = [
    ("Default", DEFAULT_THEME),
    ("Ocean", [0x2fb5d6, 0x0b1418, 0x050b0f, 0x121d22]),
    ("Ember", [0xf0703c, 0x16100d, 0x0b0705, 0x1f1612]),
    ("Forest", [0x4fc27a, 0x0d140f, 0x060a07, 0x131d16]),
    ("Rose", [0xe8608f, 0x160d12, 0x0b0609, 0x1f1319]),
    ("Violet", [0x9a6cf0, 0x110e18, 0x08060d, 0x191524]),
    ("Gold", [0xe0b040, 0x14120b, 0x0a0905, 0x1d1a10]),
    ("Mono", [0xd8dbe2, 0x111113, 0x08080a, 0x18181b]),
    ("Light", [0x4f7cf0, 0xf4f5f7, 0xe4e6ea, 0xffffff]),
];
/// Corner radius of the main panel (and the window).
const PANEL_R: i32 = 14;
const DRAG_H: i32 = 72;

impl App {
    fn selected(&self) -> Option<&Game> {
        self.games
            .iter()
            .find(|g| g.path.to_string_lossy() == self.settings.selected)
            .or(self.games.first())
    }

    fn sandbox(&self, bundle_id: &str) -> PathBuf {
        self.base.join("touchHLE_sandbox").join(bundle_id)
    }

    fn set_status(&mut self, ok: bool, text: impl Into<String>) {
        self.status = text.into();
        self.status_ok = ok;
        self.status_at = Instant::now();
    }

    fn running(&mut self) -> bool {
        if let Some((child, name)) = &mut self.child {
            if self.stop_asked.is_some_and(|t| t.elapsed() > STOP_WAIT) {
                let _ = child.kill();
            }
            match child.try_wait() {
                Ok(None) => return true,
                Ok(Some(code)) => {
                    let name = name.clone();
                    self.child = None;
                    self.refresh_save();
                    if self.game_ended(code, &name) {
                        self.set_status(false, format!("{name} crashed. Its log is in the logs folder."));
                    } else {
                        self.set_status(true, format!("{name} closed."));
                    }
                    self.sync_after_game();
                }
                Err(_) => self.child = None,
            }
        }
        false
    }

    fn profiles(&self) -> Option<profiles::Profiles> {
        let g = self.selected()?;
        Some(profiles::Profiles::new(
            &self.base,
            &g.bundle_id,
            self.sandbox(&g.bundle_id),
        ))
    }

    /// Loads the saved profile picture, if one is set.
    fn load_avatar(&mut self) {
        self.avatar_img = if self.settings.avatar.is_empty() {
            None
        } else {
            avatar::load(&self.base.join(avatar::FILE))
                .ok()
                .map(|p| Img::from_rgba(p.w, p.h, p.px))
        };
    }

    /// Makes `pic` (SIZE x SIZE) the profile picture.
    fn set_avatar(&mut self, which: String, pic: &avatar::Pic) {
        match avatar::save(&self.base, pic) {
            Ok(()) => {
                self.settings.avatar = which;
                self.settings.save(&self.base);
                self.load_avatar();
                self.avatar_msg = Some((true, "Profile picture saved.".into()));
            }
            Err(e) => self.avatar_msg = Some((false, format!("Could not save it: {e}"))),
        }
    }

    fn refresh_profiles(&mut self) {
        match self.profiles() {
            Some(p) => {
                self.prof_names = p.list();
                self.prof_active = p.active();
            }
            None => {
                self.prof_names.clear();
                self.prof_active = profiles::DEFAULT.into();
            }
        }
    }

    fn profile_result(&mut self, r: Result<String, String>) {
        match r {
            Ok(m) => self.set_status(true, m),
            Err(e) => self.set_status(false, e),
        }
        // Unapplied editor changes belonged to the save that was showing.
        self.editor.drop_pending();
        self.refresh_profiles();
        self.refresh_save();
    }

    /// Reads the new player of the selected game once (see first_save.rs).
    fn load_new_player(&mut self) {
        let Some(game) = self.selected().filter(|g| g.bundle_id == SPICE) else {
            return;
        };
        if self.new_player.as_ref().is_some_and(|(p, _)| *p == game.path) {
            return;
        }
        let path = game.path.clone();
        let info = first_save::new_player(&path).ok().map(|u| save::Info::of(&u));
        self.new_player = Some((path, info));
    }

    fn refresh_save(&mut self) {
        let sandbox = self.sandbox(SPICE);
        self.save_info = save::Info::read(&sandbox);
        self.editor.reload(&sandbox);
        self.achievements.refresh();
        let profile = profiles::Profiles::new(&self.base, SPICE, sandbox).active();
        self.backups = save::list_backups(&self.base.join("save-backups"), &profile);
        self.backup_ask = None;
    }

    /// Backups card buttons. Restoring needs the game closed (it would
    /// write over the restored save); it backs up the current save first.
    fn backup_action(&mut self, which: Option<PathBuf>, restore: bool) {
        let backups = self.base.join("save-backups");
        let sandbox = self.sandbox(SPICE);
        let r = match which {
            None if self.child.is_some() => Err("Close the game before backing up.".into()),
            None => save::backup(&sandbox, &backups, "manual")
                .map(|_| "Backed up the save.".to_string()),
            Some(_) if restore && self.child.is_some() => {
                Err("Close the game before restoring a backup.".into())
            }
            Some(p) if restore => save::restore(&sandbox, &backups, &p),
            Some(p) => save::delete_backup(&backups, &p),
        };
        match r {
            Ok(m) => self.set_status(true, m),
            Err(e) => self.set_status(false, e),
        }
        self.refresh_save();
    }

    fn launch(&mut self) {
        let Some(game) = self.selected() else {
            return;
        };
        let (path, name, id) = (game.path.clone(), game.name.clone(), game.bundle_id.clone());
        let exe = dirs::emulator();
        if !exe.exists() {
            self.set_status(
                false,
                "The emulator (touchHLE) was not found next to the launcher.",
            );
            return;
        }
        let s = self.settings.for_play();
        if id == SPICE && s.affects_progress() && self.needs_confirmation() {
            self.modification = Some(Modification::Launch);
            return;
        }
        if id == SPICE && !self.sync_before_play() {
            return;
        }
        if id == SPICE && s.local_server {
            if let Err(e) = save::sync_before_launch(&self.sandbox(SPICE)) {
                self.set_status(false, format!("Could not prepare the save: {e}"));
                return;
            }
        }
        let log_dir = self.base.join(&s.log_dir);
        let _ = fs::create_dir_all(&log_dir);
        let log_path = log_dir.join(format!("play-{}.log", save::local_stamp()));
        let Ok(log) = fs::File::create(&log_path) else {
            self.set_status(false, "Could not create the log file.");
            return;
        };
        let mut cmd = Command::new(exe);
        cmd.current_dir(&self.base)
            // The same folder as the launcher's, on every system.
            .env("TOUCHHLE_DATA_DIR", &self.base)
            .arg(&path)
            .arg(format!("--render-scale={}", s.render_scale))
            .arg(format!("--texture-upscale={}", s.texture_upscale))
            .stdout(Stdio::from(log.try_clone().unwrap()))
            .stderr(Stdio::from(log))
            // Stop game asks the game to quit through this pipe.
            .stdin(Stdio::piped())
            .env("TOUCHHLE_QUIT_ON_STDIN", "1")
            // The launcher shows crashes itself.
            .arg("--no-error-popup");
        if s.stretch {
            cmd.arg("--stretch");
        }
        if s.fullscreen {
            cmd.arg("--fullscreen");
        } else if s.resolution == "fit" {
            cmd.arg("--window-scale=fit");
        } else if s.resolution != "auto" && !s.resolution.is_empty() {
            cmd.arg(format!("--window-size={}", s.resolution));
        }
        if s.fps_limit != "60" {
            cmd.arg(format!("--fps-limit={}", s.fps_limit));
        }
        if s.volume != [100, 100, 100] {
            cmd.arg(format!(
                "--volume={},{},{}",
                s.volume[0] as f32 / 100.0,
                s.volume[1] as f32 / 100.0,
                s.volume[2] as f32 / 100.0
            ));
        }
        // The performance overlay: its look is always passed so F1 can show
        // it during play; the level picks how much it shows at start.
        cmd.arg(format!(
            "--show-fps={},{},{:06x},{}",
            s.fps_corner,
            FPS_SIZES[s.fps_size as usize % 4],
            s.fps_color,
            s.fps_bg as f32 / 4.0
        ));
        for v in [
            "TOUCHHLE_WINDOW_POS",
            "TOUCHHLE_TAP_FILE",
            "TOUCHHLE_VIEW_DUMP",
            "TOUCHHLE_TRACE_CLASS",
            "TOUCHHLE_TRACE_PC",
            "TOUCHHLE_COMPOSITION_DUMP",
            "TOUCHHLE_FRAME_DUMP",
            "SPICE_NO_ADS",
            "TOUCHHLE_SKIP_MOVIES",
            "TOUCHHLE_UNLIMITED_MONEY",
            "TOUCHHLE_FAKE_ONLINE",
            "TOUCHHLE_FAKE_ONLINE_RANDOM",
            "TOUCHHLE_FAKE_FRIENDS",
            "TOUCHHLE_FAKE_FRIENDS_SEED",
            "TOUCHHLE_FAKE_FRIENDS_STYLE",
            "TOUCHHLE_FAKE_FRIENDS_FILE",
            "TOUCHHLE_UNLIMITED_SPELLS",
            "TOUCHHLE_ALL_WAVES",
            "TOUCHHLE_INFINITE_RANGE",
            "TOUCHHLE_ART_2017",
            "SPICE_ONLINE",
            "SPICE_LOCAL_SERVER",
            "TOUCHHLE_KEYBINDS",
            "TOUCHHLE_PERF_LEVEL",
            "TOUCHHLE_ACCENT",
            "TOUCHHLE_PLAYER_NAME",
            "TOUCHHLE_AVATAR",
            discord::ENV,
            touchHLE::custom_levels::ENV,
        ]
        .into_iter()
        .chain(multiplayer::ENV_VARS)
        {
            cmd.env_remove(v);
        }
        // Multiplayer: host or join (only for a launch from that page), and
        // the connection panel level for every launch.
        let mp_env = std::mem::take(&mut self.mp_env);
        self.mp.friends.launched(&mp_env);
        let mp_stats = self.mp.stats_env();
        for (k, v) in mp_env.iter().chain(mp_stats.iter()) {
            cmd.env(k, v);
        }
        cmd.env("RUST_BACKTRACE", "full")
            .env(
                "TOUCHHLE_WINDOW_DISPLAY",
                if s.display < 0 { self.launcher_display } else { s.display }.to_string(),
            )
            .env("TOUCHHLE_PERF_LEVEL", s.fps_level.to_string())
            .env("TOUCHHLE_ACCENT", format!("{:06x}", s.theme[0]));
        // The watermark shows the player's name.
        if let Some(info) = self.save_info.as_ref().filter(|i| !i.name.trim().is_empty()) {
            cmd.env("TOUCHHLE_PLAYER_NAME", info.name.trim());
        }
        // And the profile picture, in place of its badge.
        let avatar = self.base.join(avatar::FILE);
        if !s.avatar.is_empty() && avatar.is_file() {
            cmd.env("TOUCHHLE_AVATAR", avatar);
        }
        if !s.save_note {
            cmd.env("TOUCHHLE_SAVE_NOTE", "0");
        }
        cmd.envs(s.extras.env());
        cmd.env(touchHLE::lang::ENV, touchHLE::lang::code());
        if s.discord {
            cmd.env(discord::ENV, "1");
        }
        if s.window_pos == "bottom" {
            cmd.env("TOUCHHLE_WINDOW_POS", "bottom");
        }
        if !s.no_ads {
            cmd.env("SPICE_NO_ADS", "0");
        }
        if let Some(binds) = s.keys.env() {
            cmd.env("TOUCHHLE_KEYBINDS", binds);
        }
        if s.skip_intro {
            cmd.env("TOUCHHLE_SKIP_MOVIES", "1");
        }
        if s.unlimited_money {
            cmd.env("TOUCHHLE_UNLIMITED_MONEY", "1");
        }
        if s.fake_online {
            cmd.env("TOUCHHLE_FAKE_ONLINE", s.fake_online_count.to_string());
            if s.fake_online_random {
                cmd.env("TOUCHHLE_FAKE_ONLINE_RANDOM", "1");
            }
        }
        if s.fake_friends {
            cmd.env("TOUCHHLE_FAKE_FRIENDS", s.fake_friends_count.to_string()).env(
                "TOUCHHLE_FAKE_FRIENDS_SEED",
                friends_seed(&self.prof_active, s.fake_friends_seed).to_string(),
            )
            .env("TOUCHHLE_FAKE_FRIENDS_STYLE", &s.fake_friends_style);
            if s.fake_friends_custom {
                cmd.env("TOUCHHLE_FAKE_FRIENDS_FILE", self.friends_file());
            }
        }
        if s.unlimited_spells {
            cmd.env("TOUCHHLE_UNLIMITED_SPELLS", "1");
        }
        if s.all_waves {
            cmd.env("TOUCHHLE_ALL_WAVES", "1");
        }
        if s.infinite_range {
            cmd.env("TOUCHHLE_INFINITE_RANGE", "1");
        }
        if s.art_2017 {
            cmd.env("TOUCHHLE_ART_2017", "1");
        }
        if !s.offline_fix {
            cmd.env("SPICE_ONLINE", "0");
        }
        if !s.local_server {
            cmd.env("SPICE_LOCAL_SERVER", "0");
        }
        if s.diagnostics {
            cmd.env("TOUCHHLE_TRACE_PC", "1")
                .env("TOUCHHLE_VIEW_DUMP", "1")
                .env("TOUCHHLE_COMPOSITION_DUMP", log_dir.join("last-screen.bmp"));
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        if id == SPICE {
            self.sync.starting(&mut cmd);
        }
        match cmd.spawn() {
            Ok(child) => {
                if id == SPICE {
                    self.sync.started(self.prof_active.clone());
                }
                self.crash.game_started(&log_path, &s, &mp_env);
                self.set_status(true, format!("{name} is running."));
                self.child = Some((child, name));
                self.stop_asked = None;
            }
            Err(e) => self.set_status(false, format!("Could not start touchHLE: {e}")),
        }
    }

    fn save_action(&mut self, action: save::Action) {
        if self.child.is_some() {
            self.set_status(
                false,
                "Close the game first: it would write over these changes.",
            );
            return;
        }
        use save::Action::*;
        if !matches!(action, None | OpenFolder | OpenLogs(_) | Backup | RestoreNewest) {
            // No save yet: make the new player's save the game would make on
            // its first start, then change that.
            let sandbox = self.sandbox(SPICE);
            let game = self.selected().filter(|g| g.bundle_id == SPICE).map(|g| g.path.clone());
            if let Some(game) = game.filter(|_| self.save_info.is_none()) {
                if let Err(e) = first_save::create(&sandbox, &game) {
                    self.set_status(false, e);
                    return;
                }
                self.refresh_save();
            }
        }
        if !matches!(action, None | OpenFolder | OpenLogs(_) | Backup | RestoreNewest | SetName(_))
            && self.needs_confirmation()
        {
            self.modification = Some(Modification::Save(action));
            return;
        }
        match save::apply(
            &self.sandbox(SPICE),
            &self.base.join("save-backups"),
            action,
        ) {
            Ok(msg) => self.set_status(true, msg),
            Err(e) => self.set_status(false, e),
        }
        self.refresh_save();
    }

    fn needs_confirmation(&self) -> bool {
        !touchHLE::p2p::legit::is_marked(&self.sandbox(SPICE))
    }

    fn draw_modification(&mut self, ui: &mut Ui) {
        let (w, h) = (W as i32, H as i32);
        let (x, y) = (w / 2 - 250, h / 2 - 95);
        let c = &mut ui.canvas;
        c.glass_window(0, 0, w, h, PANEL_R, 0);
        c.round_rect(x, y, 500, 190, 14, popup_bg());
        c.text(x + 24, y + 22, 18.0, text_col(), "This marks your save as modified", true);
        c.text(x + 24, y + 60, 14.0, text_col(), "You won’t be able to join legit-only multiplayer rooms.", false);
        c.text(x + 24, y + 85, 14.0, muted(), "Restoring a backup won’t remove the mark.", false);
        if ui.escape || ui.pill(x + 228, y + 131, 112, 34, "Cancel", control()) {
            self.modification = None;
            self.mp_env.clear();
            return;
        }
        if !ui.pill(x + 352, y + 131, 124, 34, "Continue", accent()) {
            return;
        }
        let action = self.modification.take().unwrap();
        let sandbox = self.sandbox(SPICE);
        if self.child.is_some() {
            self.mp_env.clear();
            self.set_status(false, "Close the game first.");
            return;
        }
        let result = if sandbox.exists() {
            save::backup(&sandbox, &self.base.join("save-backups"), "before-mark").map(|_| ())
        } else {
            Ok(())
        };
        if let Err(e) = result.and_then(|_| touchHLE::p2p::legit::mark(&sandbox)) {
            self.mp_env.clear();
            self.set_status(false, format!("Could not prepare the save: {e}"));
            return;
        }
        match action {
            Modification::Launch => self.launch(),
            Modification::Save(a) => self.save_action(a),
            Modification::Apply => self.editor_apply(),
            Modification::Bulk(section, action) => self.editor_bulk(&section, &action),
        }
    }

    // ---------- drawing ----------

    fn draw(&mut self, ui: &mut Ui) {
        let running = self.running();
        self.season_tick();
        self.mp.friends.tick(&self.base, running);
        self.workshop_frame(ui);
        if let Some(why) = self.links.tick(&self.base) {
            self.set_status(false, why);
        }
        if self.tab != Tab::Links {
            self.links.left();
        }
        self.sync_tick(running);
        let (w, h) = (W as i32, H as i32);
        let side = 200;
        // Margin around the floating panel, where the blurred backdrop shows.
        // The panel fills the window: no frame of backdrop around it.
        let m = 0;

        // ---- backdrop wiring (ui.rs glass theme API) ----
        // Re-blur only when the selected game changes (and at start).
        let sel = self.selected().map(|g| g.path.clone());
        if sel != self.backdrop_for {
            ui.set_backdrop(self.selected().and_then(|g| g.backdrop.as_ref()));
            self.backdrop_for = sel;
        }
        // The window background is just the (blurred) backdrop.
        ui.canvas.draw_backdrop();
        if self.crash.open() {
            self.draw_crash(ui);
            ui.end_frame();
            return;
        }
        if self.modification.is_some() {
            return self.draw_modification(ui);
        }
        if self.sync.modal() {
            self.draw_sync_modal(ui);
            return ui.end_frame();
        }
        if self.premade.is_some() {
            self.draw_premade(ui);
            return ui.end_frame();
        }
        if let Some((ok, msg)) = self.updater.poll() {
            self.set_status(ok, msg);
        }
        if self.setup.is_none() && self.updater.open(running) {
            let busy = if running {
                Some("Close the game first.")
            } else if self.assets.busy() {
                Some("Wait for the server files to finish first.")
            } else if self.editor.has_pending() {
                Some("Apply or undo your changes in the save editor first.")
            } else {
                None
            };
            self.updater.draw(ui, (w, h), PANEL_R, busy);
            return ui.end_frame();
        }
        // ---- end backdrop wiring ----

        {
            let c = &mut ui.canvas;
            c.glass_window(m, m, w - 2 * m, h - 2 * m, PANEL_R, side - m);

            // Logo.
            if let Some(logo) = &self.logo {
                c.blit(logo, 22, 24, 40, 40);
            } else {
                c.round_rect(24, 26, 36, 36, 9, 0x1d2433);
                c.round_border(24, 26, 36, 36, 9, 0x2a3346);
                c.text_centered(42, 36, 15.0, 0xffffff, "RI", true);
            }
            c.text(72, 28, 15.0, text_col(), "Rust iOS", true);
            c.text(72, 47, 11.0, section_col(), touchHLE::VERSION.trim(), false);
        }

        // The first-time setup guide replaces the pages while it is open.
        if self.setup.is_some() {
            self.draw_setup(ui);
            ui.end_frame();
            return;
        }

        self.mp.friends.hold_click(ui);
        self.links.hold_click(ui);
        // While the save switcher is open it takes the clicks.
        let pop = self.popover_rect(h, m);
        let held_click = ui.click;
        if self.prof_open {
            ui.click = None;
        }
        // An open properties panel only takes the clicks that land on it;
        // the rest of the window keeps working.
        let popup_rect = self.popup.map(|(kind, rx, ry, rw)| {
            let pw = if kind == Popup::Fps { 360 } else { 350 };
            let ph = match kind {
                Popup::Fps => 5 * ROW + 60 + 22,
                Popup::Volume => 3 * ROW + 60,
                Popup::Online => 2 * ROW + 60 + 34,
                Popup::Friends => 5 * ROW + 60 + 34,
            };
            let px = (rx + rw + 10).min(w - pw - 10).max(10);
            let py = (ry - 20).min(h - ph - 10).max(10);
            (px, py, pw, ph)
        });
        let on_popup = |pt: Option<(i32, i32)>| {
            popup_rect.is_some_and(|(px, py, pw, ph)| {
                pt.is_some_and(|(cx, cy)| cx >= px && cy >= py && cx < px + pw && cy < py + ph)
            })
        };
        if on_popup(held_click) {
            ui.click = None;
        }
        if on_popup(ui.rclick) {
            ui.rclick = None;
        }

        // Navigation.
        let nav = [
            (Some("Games"), Tab::Library, "Library"),
            (None, Tab::Multiplayer, "Multiplayer"),
            (None, Tab::Achievements, "Achievements"),
            (Some("Emulator"), Tab::Settings, "Settings"),
            (None, Tab::Keybinds, "Hotkeys"),
            (None, Tab::Extras, "Extras"),
            (Some("Look"), Tab::Customise, "Customise"),
            (Some("Tools"), Tab::Debug, "Debug"),
            (None, Tab::Editor, "Save editor"),
            (None, Tab::Assets, "Server files"),
            (None, Tab::Help, "Help"),
        ];
        let mut y = 88;
        for (section, tab, label) in nav {
            if let Some(section) = section {
                ui.section(20, y, section);
                y += 20;
            } else {
                // Same group as the item above: no heading, closer.
                y -= 6;
            }
            let active = self.tab == tab
                || (tab == Tab::Debug && self.tab == Tab::Friends)
                || (tab == Tab::Extras && extras::PAGES.iter().any(|p| p.1 == self.tab));
            let clicked = ui.nav_item(m + 12, y, side - m - 24, 38, label, active);
            draw_icon(
                &mut ui.canvas,
                tab,
                (m + 33) as f32,
                y as f32 + 19.0,
                if active { accent() } else { mix(muted(), accent(), 0.55) },
            );
            if clicked {
                self.tab = tab;
                if matches!(tab, Tab::Debug | Tab::Editor | Tab::Achievements) {
                    self.refresh_save();
                }
            }
            y += 52;
        }

        // Bottom-left: the game and the save being played. Opens the
        // save switcher.
        if let Some(g) = self.selected() {
            let name = g.name.clone();
            let by = h - m - 60;
            let (bx, bw) = (m + 8, side - m - 16);
            ui.canvas.fill_rect(m + 12, by - 8, bw - 8, 1, line_col());
            ui.highlight(bx, by, bw, 48, 9, self.prof_open);
            // The player's picture when one is set, else the game's icon.
            if let Some(img) = self
                .avatar_img
                .as_ref()
                .or(self.selected().unwrap().icon.as_ref())
            {
                ui.canvas.blit(img, bx + 8, by + 7, 34, 34);
            }
            ui.canvas.text(bx + 52, by + 8, 13.0, text_col(), &name, true);
            let sub = if running {
                format!("{} \u{00b7} running", self.prof_active)
            } else {
                format!("Save: {}", self.prof_active)
            };
            ui.canvas.text(
                bx + 52,
                by + 26,
                11.0,
                if running { GOOD } else { muted() },
                &sub,
                false,
            );
            ui.canvas.chevron(
                (bx + bw - 14) as f32,
                by as f32 + 24.0,
                !self.prof_open,
                muted(),
            );
            let hit =
                held_click.is_some_and(|(x, y)| x >= bx && y >= by && x < bx + bw && y < by + 48);
            if hit {
                self.prof_open = !self.prof_open;
                self.prof_mode = 0;
                self.refresh_profiles();
            } else if self.prof_open
                && held_click.is_some_and(|(x, y)| {
                    !(x >= pop.0 && y >= pop.1 && x < pop.0 + pop.2 && y < pop.1 + pop.3)
                })
            {
                self.prof_open = false;
            }
        }

        // Top bar.
        let x0 = side + 14;
        let cw = w - m - x0 - 14;
        let (title, sub) = match self.tab {
            Tab::Library => ("Library", "Your games"),
            Tab::Achievements => ("Achievements", "Profiles, medals, records and friends"),
            Tab::Settings => ("Settings", "How games run"),
            Tab::Customise => ("Customise", "Colours and profile picture"),
            Tab::Debug => ("Debug", "Patches and quick save changes"),
            Tab::Cosmetics => ("Cosmetics", "Colours and clothes for your character"),
            Tab::Season => ("Season", "Ranked and rewards, new every month"),
            Tab::Friends => ("Fake friends", "Display only, never in multiplayer"),
            Tab::Editor => ("Save editor", "Every value in the save"),
            Tab::Assets => ("Server files", "Item and level downloads"),
            Tab::Help => ("Help", "Guides and how-tos"),
            Tab::Keybinds => ("Hotkeys", "Keyboard shortcuts in game"),
            Tab::Links => ("Invite links", "Send a link to your game, or join with one"),
            Tab::Extras => ("Extras", "Optional features, each with its own switch"),
            Tab::Workshop => ("Workshop", "Themes and files made by players"),
            Tab::Replays => ("Replays", "Watch your levels again"),
            Tab::Sync => ("Save sync", "The same save on each of your computers"),
            Tab::Levels => ("Custom levels", "Build your own and play them"),
            Tab::Multiplayer => ("Multiplayer", "Play online with friends, peer to peer"),
        };
        ui.canvas.text(x0, 28, 17.0, text_col(), title, true);
        let tw = ui.canvas.text_width(17.0, title, true);
        ui.canvas.text(x0 + tw + 12, 32, 12.0, section_col(), sub, false);
        // Minimise and close, top right.
        let (wx, wy) = (w - m - CLOSE_W + 18, 30);
        for (i, close) in [(0, false), (1, true)] {
            let cx = wx + i * 34;
            let t = ui.hover_t(cx - 13, wy - 13, 26, 26);
            if t > 0.0 {
                ui.canvas.circle_a(
                    cx as f32,
                    wy as f32 + 8.0,
                    13.0,
                    if close { 0xc0443c } else { control() },
                    t,
                );
            }
            let col = mix(muted(), if is_light() { text_col() } else { 0xffffff }, t);
            let (fx, fy) = (cx as f32, wy as f32 + 8.0);
            if close {
                ui.canvas
                    .line(fx - 4.5, fy - 4.5, fx + 4.5, fy + 4.5, 1.6, col);
                ui.canvas
                    .line(fx - 4.5, fy + 4.5, fx + 4.5, fy - 4.5, 1.6, col);
            } else {
                ui.canvas.line(fx - 5.0, fy, fx + 5.0, fy, 1.6, col);
            }
            if ui.clicked(cx - 13, wy - 5, 26, 26) {
                if close {
                    self.want_quit = true;
                } else {
                    self.want_minimize = true;
                }
            }
        }
        let px = w - m - CLOSE_W - 116;
        // Hotkeys: opens the keyboard shortcuts list straight away.
        if self.tab != Tab::Keybinds && ui.pill(px - 104, 22, 96, 32, "Hotkeys", control()) {
            self.tab = Tab::Keybinds;
        }
        if running {
            let stopping = self.stop_asked.is_some();
            let label = if stopping { "Stopping..." } else { "Stop game" };
            if ui.pill(px, 22, 110, 32, label, 0xb4403a) && !stopping {
                if let Some((child, _)) = &mut self.child {
                    // Quit like closing the window does, so the game saves.
                    let asked = child
                        .stdin
                        .as_mut()
                        .is_some_and(|pipe| pipe.write_all(b"quit\n").is_ok());
                    if !asked {
                        let _ = child.kill();
                    }
                    self.stop_asked = Some(Instant::now());
                    self.crash.stop_pressed();
                }
            }
        } else if self.selected().is_some() && ui.pill(px, 22, 110, 32, "Play", accent()) {
            self.launch();
        }
        ui.canvas
            .fill_rect(side + 1, 70, w - m - 1 - side - 1, 1, line_col());

        // Status line at the bottom.
        if !self.status.is_empty() {
            let col = if self.status_ok { GOOD } else { BAD };
            ui.canvas.circle(x0 as f32 + 4.0, (h - 31) as f32, 3.5, col);
            ui.canvas
                .text(x0 + 14, h - 39, 13.0, muted(), &self.status.clone(), false);
        }

        let area = (x0, 92, cw, h - 92 - 56);
        match self.tab {
            Tab::Library => self.draw_library(ui, area),
            Tab::Settings => {
                let (x, y, w, h) = area;
                let off = ui.scroll_area(1992, x, y, w + 12, h, 730);
                self.draw_settings(ui, (x, y - off, w, h));
                ui.end_scroll_area();
            }
            Tab::Customise => self.draw_customise(ui, area),
            Tab::Debug => self.draw_debug(ui, area, running),
            Tab::Friends => self.draw_friends(ui, area),
            Tab::Cosmetics => self.draw_cosmetics(ui, area),
            Tab::Season => self.draw_season(ui, area),
            Tab::Editor => self.draw_editor(ui, area, running),
            Tab::Assets => {
                // The selected game if it is Spice Bandits, else the first copy.
                let game = self
                    .selected()
                    .filter(|g| g.bundle_id == SPICE)
                    .or_else(|| self.games.iter().find(|g| g.bundle_id == SPICE))
                    .map(|g| g.path.clone());
                if let Some((ok, msg)) =
                    self.assets
                        .draw(ui, area, &self.base.clone(), game.as_deref())
                {
                    self.set_status(ok, msg);
                }
            }
            Tab::Achievements => {
                let (base, sandbox) = (self.base.clone(), self.sandbox(SPICE));
                let game = self.games.iter().find(|g| g.bundle_id == SPICE).map(|g| g.path.clone());
                let said = self.achievements.draw(ui, area, &base, &sandbox, game.as_deref());
                if let Some((ok, msg)) = said {
                    self.set_status(ok, msg);
                }
            }
            Tab::Help => help::draw(ui, area),
            Tab::Extras => self.draw_extras(ui, area),
            Tab::Workshop => self.draw_workshop(ui, area),
            Tab::Links => {
                let (lan_ip, port) = self.mp.host_at(&self.base);
                let a = links_page::Around { base: &self.base, lan_ip: lan_ip.as_deref(), port };
                self.links.draw(ui, area, &a);
            }
            Tab::Replays => {
                let game = self.games.iter().find(|g| g.bundle_id == SPICE).map(|g| g.path.clone());
                let on = self.settings.extras.get("replays") == 1;
                let can_watch = !running && game.is_some();
                match self.replays.draw(ui, area, &self.base, on, can_watch) {
                    Some(replays::Did::Watch(act)) => self.play_online(Some(act), game),
                    Some(replays::Did::Say(ok, msg)) => self.set_status(ok, msg),
                    Some(replays::Did::Record(on)) => {
                        self.settings.extras.set("replays", on.into());
                        self.settings.save(&self.base);
                    }
                    None => (),
                }
            }
            Tab::Sync => self.draw_sync(ui, area, running),
            Tab::Levels => self.draw_levels(ui, area, running),
            Tab::Multiplayer => {
                let game = self.games.iter().find(|g| g.bundle_id == SPICE).map(|g| g.path.clone());
                let sandbox = self.sandbox(SPICE);
                let base = self.base.clone();
                let act = self.mp.draw(ui, area, &base, game.as_deref(), &sandbox, running);
                self.play_online(act, game);
            }
            Tab::Keybinds => {
                let pressed = ui.key.take();
                if self
                    .keybinds
                    .draw(ui, area, &mut self.settings.keys, pressed.as_deref())
                {
                    self.settings.save(&self.base);
                }
            }
        }
        if self.prof_open {
            ui.click = held_click;
            self.draw_profiles(ui, pop, running);
        }
        if let (Some((kind, rx, ry, rw)), Some((px, py, pw, ph))) = (self.popup, popup_rect) {
            ui.click = held_click;
            if ui.escape
                || held_click.is_some_and(|(cx, cy)| {
                    !(cx >= px && cy >= py && cx < px + pw && cy < py + ph)
                        && !(cx >= rx && cy >= ry && cx < rx + rw && cy < ry + ROW)
                })
            {
                self.popup = None;
            } else {
                match kind {
                    Popup::Fps => self.draw_fps_popup(ui, (px, py, pw, ph)),
                    Popup::Volume => self.draw_volume_popup(ui, (px, py, pw, ph)),
                    Popup::Online => self.draw_online_popup(ui, (px, py, pw, ph)),
                    Popup::Friends => self.draw_friends_popup(ui, (px, py, pw, ph)),
                }
            }
        }
        // A friend's invite, on top of whatever page is open.
        let game = self.games.iter().find(|g| g.bundle_id == SPICE).map(|g| g.path.clone());
        let (base, sandbox) = (self.base.clone(), self.sandbox(SPICE));
        let act = self.mp.draw_invite(ui, &base, game.is_some(), &sandbox, running);
        self.play_online(act, game.clone());
        // A game from an invite link.
        if let Some(addr) = self.links.draw_ask(ui, game.is_some(), running) {
            let act = self.mp.join_link(&base, &addr);
            self.play_online(act, game);
        }
        ui.end_frame();
    }

    /// Hosts or joins, when the player asked for it.
    fn play_online(&mut self, act: Option<multiplayer::Action>, game: Option<PathBuf>) {
        let (env, msg) = match act {
            Some(multiplayer::Action::Launch(env, msg)) => (env, msg),
            Some(multiplayer::Action::Links) => return self.tab = Tab::Links,
            Some(multiplayer::Action::Ask(link)) => {
                if let Err(why) = self.links.ask(&link) {
                    self.set_status(false, why);
                }
                return;
            }
            None => return,
        };
        if let Some(g) = game {
            self.settings.selected = g.to_string_lossy().into_owned();
        }
        self.mp_env = env;
        self.launch();
        if self.child.is_some() {
            self.set_status(true, msg);
        }
    }

    /// Where the save switcher sits: above the bottom-left corner.
    fn popover_rect(&self, h: i32, m: i32) -> (i32, i32, i32, i32) {
        let rows = self.prof_names.len().max(1) as i32;
        let ph = 44 + rows * 34 + 10 + if self.prof_mode == 0 { 4 * 34 } else { 76 } + 10;
        (m + 8, h - m - 76 - ph, 300, ph)
    }

    fn draw_profiles(&mut self, ui: &mut Ui, (x, y, w, h): (i32, i32, i32, i32), running: bool) {
        let c = &mut ui.canvas;
        c.frost(x, y, w, h, 12);
        ui.section(x + 14, y + 14, "Save games");
        let mut ry = y + 36;
        let names = self.prof_names.clone();
        let mut act: Option<Result<String, String>> = None;
        for n in &names {
            let active = *n == self.prof_active;
            ui.highlight(x + 6, ry, w - 12, 32, 8, active);
            if active {
                ui.canvas
                    .circle((x + 22) as f32, ry as f32 + 16.0, 4.0, accent());
            }
            ui.canvas
                .row_text(x + 36, ry, 32, if active { text_col() } else { muted() }, &touchHLE::lang::save_name(n), active);
            if active {
                let t = "Playing";
                let tw = ui.canvas.text_width(11.0, t, false);
                ui.canvas
                    .text(x + w - 18 - tw, ry + 10, 11.0, section_col(), t, false);
            }
            // Delete (x) on hover for saves not being played.
            let (dx, dy) = (x + w - 26, ry + 16);
            let mut deleted = false;
            if !active && ui.hover(x + 6, ry, w - 12, 32) {
                let t = ui.hover_t(dx - 10, dy - 10, 20, 20);
                let col = mix(section_col(), BAD, t);
                ui.canvas.line(
                    dx as f32 - 4.0,
                    dy as f32 - 4.0,
                    dx as f32 + 4.0,
                    dy as f32 + 4.0,
                    1.5,
                    col,
                );
                ui.canvas.line(
                    dx as f32 - 4.0,
                    dy as f32 + 4.0,
                    dx as f32 + 4.0,
                    dy as f32 - 4.0,
                    1.5,
                    col,
                );
                if ui.clicked(dx - 10, dy - 10, 20, 20) {
                    deleted = true;
                    if running {
                        act = Some(Err("Close the game before deleting saves.".into()));
                    } else if let Some(p) = self.profiles() {
                        act = Some(p.delete(n, &self.base.join("save-backups")));
                    }
                }
            }
            if !active && !deleted && ui.clicked(x + 6, ry, w - 12, 32) {
                if running {
                    act = Some(Err("Close the game before switching saves.".into()));
                } else if let Some(p) = self.profiles() {
                    act = Some(p.switch(n));
                }
            }
            ry += 34;
        }
        ui.canvas.fill_rect(x + 14, ry + 4, w - 28, 1, line_col());
        ry += 12;
        if self.prof_mode == 0 {
            let enabled = !running;
            let items = [
                ("New save (fresh start)", 1u8),
                ("Copy this save", 2),
                ("Rename this save", 3),
            ];
            for (label, mode) in items {
                if ui.action_row(x, ry, w, label, enabled) {
                    self.prof_mode = mode;
                    let prefill = if mode == 3 {
                        self.prof_active.clone()
                    } else {
                        String::new()
                    };
                    ui.focus_text(100, &prefill);
                }
                ry += 34;
            }
            if ui.action_row(x, ry, w, "Pre-made saves...", enabled) {
                self.premade = Some(premade::Menu::premade());
                self.prof_open = false;
            }
        } else {
            let (title, hint) = match self.prof_mode {
                1 => ("Name for the new save", "e.g. Story"),
                2 => ("Name for the copy", "e.g. Max level"),
                _ => ("New name", ""),
            };
            ui.canvas.text(x + 14, ry, 12.0, muted(), title, false);
            if let Some(name) = ui.text_field(100, x + 14, ry + 18, w - 28 - 70, hint) {
                if let Some(p) = self.profiles() {
                    act = Some(match self.prof_mode {
                        1 => p.create(&name, false),
                        2 => p.create(&name, true),
                        _ => p.rename(&self.prof_active.clone(), &name),
                    });
                }
                self.prof_mode = 0;
            }
            if ui.pill(x + w - 14 - 62, ry + 18, 62, 30, "Cancel", 0x2a3040) {
                self.prof_mode = 0;
                ui.escape = true;
            }
            if self.prof_mode != 0 && !ui.typing() {
                self.prof_mode = 0;
            }
        }
        if let Some(r) = act {
            self.profile_result(r);
        }
    }

    fn draw_library(&mut self, ui: &mut Ui, (x0, y0, w, h): (i32, i32, i32, i32)) {
        let colw = (w - 12) / 2;
        ui.section(x0, y0, "Installed games");
        let n = self.games.len().max(1) as i32;
        let cy = y0 + 18;
        ui.canvas.glass_card(x0, cy, colw, n * 60 + 12, 9);
        if self.games.is_empty() {
            ui.canvas.row_text(
                x0 + 14,
                cy + 18,
                30,
                muted(),
                "No games yet: drop an .ipa here.",
                false,
            );
        }
        let mut clicked = None;
        let mut launch = false;
        let sel_path = self.selected().map(|g| g.path.clone());
        for (i, g) in self.games.iter().enumerate() {
            let ry = cy + 6 + i as i32 * 60;
            let selected = sel_path.as_ref() == Some(&g.path);
            ui.highlight(x0 + 6, ry + 2, colw - 12, 56, 8, selected);
            if let Some(img) = &g.icon {
                ui.canvas.blit(img, x0 + 16, ry + 10, 40, 40);
            }
            ui.canvas.text_raw(x0 + 68, ry + 13, FONT, text_col(), &g.name, true);
            let sub = if g.version.is_empty() {
                g.bundle_id.clone()
            } else {
                format!("Version {}", g.version)
            };
            ui.canvas.text(x0 + 68, ry + 32, 12.0, muted(), &sub, false);
            if selected {
                ui.canvas
                    .circle((x0 + colw - 22) as f32, ry as f32 + 30.0, 4.0, accent());
            }
            if ui.clicked(x0 + 4, ry, colw - 8, 60) {
                clicked = Some(g.path.to_string_lossy().to_string());
                launch = ui.double;
            }
        }
        if let Some(p) = clicked {
            self.settings.selected = p;
            self.settings.save(&self.base);
            if launch && self.child.is_none() {
                self.launch();
            }
        }

        let rx = x0 + colw + 12;
        ui.section(rx, y0, "Selected game");
        let s = self.settings.clone();
        if let Some(g) = self.selected() {
            let (name, ver, id) = (g.name.clone(), g.version.clone(), g.bundle_id.clone());
            let top = y0 + 18;
            ui.canvas.glass_card(rx, top, colw, 132, 9);
            if let Some(img) = &self.selected().unwrap().icon {
                ui.canvas.blit(img, rx + 18, top + 18, 96, 96);
            }
            ui.canvas.text_raw(rx + 132, top + 30, 17.0, text_col(), &name, true);
            ui.canvas.text(
                rx + 132,
                top + 56,
                12.0,
                muted(),
                &format!("Version {ver}"),
                false,
            );
            ui.canvas.text(rx + 132, top + 74, 12.0, muted(), &id, false);
            let fps = if s.fps_limit == "off" {
                "no limit".to_string()
            } else {
                format!("{} fps", s.fps_limit)
            };
            ui.canvas.text(
                rx + 132,
                top + 92,
                12.0,
                muted(),
                &format!("{}x HD  ·  {}", s.render_scale, fps),
                false,
            );
        }
        // Plain buttons under the selected game, shown even when the library is
        // empty: that's when a new player needs them.
        // Add a game: the system's file window (or drop an .ipa anywhere).
        const ID_ADD: u32 = 7390;
        let by = y0 + 18 + 132 + 10;
        let label = if self.adder.busy() {
            "Copying the game..."
        } else {
            "Add a game (.ipa), or drop one here"
        };
        let add = if self.games.is_empty() { accent() } else { control() };
        if ui.pill(rx, by, colw, 34, label, add) && !self.adder.busy() {
            ui.open_picker(ID_ADD, picker::Kind::Ipa);
        }
        if let Some(p) = ui.picked(ID_ADD) {
            self.add_game(&p);
        }
        let by = by + 44;
        let bw = (colw - 10) / 2;
        if ui.pill(rx, by, bw, 34, "Refresh library", control()) {
            self.games = scan_games(&self.base, &self.settings.apps_dir);
            self.backdrop_for = None;
            self.set_status(true, format!("Found {} game(s).", self.games.len()));
        }
        if ui.pill(rx + bw + 10, by, bw, 34, "Open games folder", control()) {
            save::open(&self.base.join(&self.settings.apps_dir));
        }
        // Original mode, right under Play.
        let by = by + 34 + 24;
        ui.section(rx, by, "How to play");
        let ry = ui.card(rx, by + 18, colw, 1);
        ui.canvas
            .text(rx + 18, ry + (ROW - 18) / 2, FONT, text_col(), "Original mode", false);
        if ui.toggle(rx, ry, colw, self.settings.original) {
            self.settings.original = !self.settings.original;
            self.settings.save(&self.base);
        }
        let hint = if self.settings.original {
            "On: no hacks or extras, only the offline fixes and no ads."
        } else {
            "The game as it was, with only the offline fixes and no ads."
        };
        let by = by + 18 + ROW + 4 + 8;
        ui.canvas.text(rx + 2, by, 12.0, section_col(), hint, false);
        if self.settings.news {
            let ny = by + 32;
            self.news
                .draw(ui, (rx, ny, colw, y0 + h - ny), &self.base);
        }

        // Notes about the selected game's version.
        let note = self
            .selected()
            .and_then(|g| version_note(&g.bundle_id, &g.version));
        if let Some(lines) = note {
            let ny = y0 + 18 + n * 60 + 12 + 26;
            ui.section(x0, ny, "About this version");
            let top = ny + 18;
            let h = 20 + lines.len() as i32 * 19;
            ui.canvas.glass_card(x0, top, colw, h, 9);
            for (i, (line, strong)) in lines.iter().enumerate() {
                let col = if *strong { text_col() } else { muted() };
                ui.canvas
                    .text(x0 + 14, top + 12 + i as i32 * 19, 12.5, col, line, *strong);
            }
            let r = ui.card(x0, top + h + 8, colw, 1);
            if ui.action_row(x0, r, colw, "Get the other maps (Server files)", true) {
                self.tab = Tab::Assets;
            }
        }
    }

    fn draw_settings(&mut self, ui: &mut Ui, (x0, y0, w, _h): (i32, i32, i32, i32)) {
        let colw = (w - 12) / 2;
        let strings = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let mut changed = false;

        ui.section(x0, y0, "Display");
        let r = ui.card(x0, y0 + 18, colw, 4);
        {
            let s = &mut self.settings;
            ui.row(x0, r, colw, "HD rendering", true);
            let label = format!("{}x", s.render_scale);
            if let Some(v) = ui.slider(1, x0, r, colw, 4, s.render_scale as usize - 1, &label) {
                s.render_scale = v as u32 + 1;
                changed = true;
            }
            ui.row(x0, r + ROW, colw, "Texture upscaling", true);
            let ups = ["off", "2x", "3x", "4x"];
            let cur = ups
                .iter()
                .position(|u| *u == s.texture_upscale)
                .unwrap_or(1);
            if let Some(v) = ui.combo(
                2,
                x0,
                r + ROW,
                colw,
                &strings(&["Off", "2x", "3x", "4x"]),
                cur,
            ) {
                s.texture_upscale = ups[v].into();
                changed = true;
            }
            ui.row(x0, r + 2 * ROW, colw, "Frame rate limit", true);
            let fps = ["30", "60", "120", "off"];
            let cur = fps.iter().position(|f| *f == s.fps_limit).unwrap_or(1);
            if let Some(v) = ui.combo(
                3,
                x0,
                r + 2 * ROW,
                colw,
                &strings(&["30 fps", "60 fps", "120 fps", "No limit"]),
                cur,
            ) {
                s.fps_limit = fps[v].into();
                changed = true;
            }
        }
        {
            ui.row(x0, r + 3 * ROW, colw, "Performance overlay", true);
            let open = self.popup.is_some_and(|p| p.0 == Popup::Fps);
            // The level it starts at (F1 cycles them in game); the dots open
            // its look.
            if ui.dots_button(x0 + colw - 18 - 180 - 10, r + 3 * ROW, open)
                || ui.right_clicked(x0, r + 3 * ROW, colw, ROW)
            {
                self.popup = if open {
                    None
                } else {
                    Some((Popup::Fps, x0, r + 3 * ROW, colw))
                };
            } else if let Some(v) = ui.combo(
                44,
                x0,
                r + 3 * ROW,
                colw,
                &strings(&["Off", "Simple", "Watermark", "Detailed", "Full"]),
                FPS_LEVELS
                    .iter()
                    .position(|&l| l == self.settings.fps_level)
                    .unwrap_or(0),
            ) {
                self.settings.fps_level = FPS_LEVELS[v];
                changed = true;
            }
        }

        let wy = y0 + 18 + 4 * ROW + 12 + 26;
        ui.section(x0, wy, "Window");
        let r = ui.card(x0, wy + 18, colw, 4);
        for (i, line) in DISPLAY_NOTE.iter().enumerate() {
            ui.canvas.text(
                x0 + 2,
                r + 4 * ROW + 10 + i as i32 * 17,
                12.0,
                section_col(),
                line,
                false,
            );
        }
        // In the game: under the Window card and its note.
        let gy = r + 4 * ROW + 10 + 2 * 17 + 18;
        ui.section(x0, gy, "In the game");
        let rg = ui.card(x0, gy + 18, colw, 1);
        ui.row(x0, rg, colw, "Say when the game has saved", true);
        if ui.toggle(x0, rg, colw, self.settings.save_note) {
            self.settings.save_note = !self.settings.save_note;
            changed = true;
        }
        self.draw_language(ui, x0, gy + 18 + ROW + 4 + 26, colw);
        {
            let s = &mut self.settings;
            ui.row(x0, r, colw, "Display", true);
            if let Some(v) = ui.combo(
                11,
                x0,
                r,
                colw,
                &strings(&DISPLAY_MODES),
                s.display_mode(),
            ) {
                s.set_display_mode(v);
                changed = true;
            }
            ui.row(x0, r + ROW, colw, "Monitor", true);
            let cur = ((s.display + 1).max(0) as usize).min(self.displays.len().saturating_sub(1));
            if let Some(v) = ui.combo(4, x0, r + ROW, colw, &self.displays, cur) {
                s.display = v as i32 - 1;
                changed = true;
            }
            ui.row(x0, r + 2 * ROW, colw, "Window position", !s.fullscreen);
            let cur = usize::from(s.window_pos == "bottom");
            if let Some(v) = ui.combo(
                5,
                x0,
                r + 2 * ROW,
                colw,
                &strings(&["Centred", "Bottom half"]),
                cur,
            ) {
                s.window_pos = if v == 1 { "bottom" } else { "center" }.into();
                changed = true;
            }
            ui.row(x0, r + 3 * ROW, colw, "Window size", !s.fullscreen);
            let cur = RESOLUTIONS
                .iter()
                .position(|(v, _)| *v == s.resolution)
                .unwrap_or(0);
            let labels: Vec<String> = RESOLUTIONS.iter().map(|(_, l)| l.to_string()).collect();
            if let Some(v) = ui.combo(9, x0, r + 3 * ROW, colw, &labels, cur) {
                s.resolution = RESOLUTIONS[v].0.into();
                changed = true;
            }
        }
        if changed {
            self.settings.save(&self.base);
        }

        let rx = x0 + colw + 12;
        ui.section(rx, y0, "Folders");
        let r = ui.card(rx, y0 + 18, colw, 3);
        if ui.action_row(rx, r, colw, "Open games folder", true) {
            save::open(&self.base.join(&self.settings.apps_dir));
        }
        if ui.action_row(rx, r + ROW, colw, "Open logs folder", true) {
            save::open(&self.base.join(&self.settings.log_dir));
        }
        if ui.action_row(rx, r + 2 * ROW, colw, "Open save backups", true) {
            save::open(&self.base.join("save-backups"));
        }
        ui.canvas.text(
            rx + 2,
            y0 + 18 + 3 * ROW + 24,
            12.0,
            section_col(),
            "Changes apply the next time a game starts.",
            false,
        );

        let ay = y0 + 18 + 3 * ROW + 12 + 26 + 20;
        ui.section(rx, ay, "Launcher");
        let r = ui.card(rx, ay + 18, colw, 4);
        ui.row(rx, r + 3 * ROW, colw, "News on the Library page", true);
        if ui.toggle(rx, r + 3 * ROW, colw, self.settings.news) {
            self.settings.news = !self.settings.news;
            self.settings.save(&self.base);
        }
        if ui.action_row(rx, r + 2 * ROW, colw, "Run setup again", true) {
            self.setup = Some(Default::default());
        }
        ui.row(rx, r + ROW, colw, "Launcher size", true);
        let cur = UI_SCALES
            .iter()
            .position(|v| *v == self.settings.ui_scale)
            .unwrap_or(2);
        let labels: Vec<String> = UI_SCALES.iter().map(|v| format!("{v}%")).collect();
        if let Some(v) = ui.combo(10, rx, r + ROW, colw, &labels, cur) {
            self.settings.ui_scale = UI_SCALES[v];
            self.settings.save(&self.base);
            self.set_status(true, "Restart the launcher to change its size.");
        }
        let sy = ay + 18 + 4 * ROW + 4 + 26;
        ui.section(rx, sy, "Sound");
        let r2 = ui.card(rx, sy + 18, colw, 1);
        ui.row(rx, r2, colw, "Game volume", true);
        let open = self.popup.is_some_and(|p| p.0 == Popup::Volume);
        let label = format!("{}%", self.settings.volume[0]);
        let tw = ui.canvas.text_width(FONT, &label, false);
        ui.canvas
            .row_text(rx + colw - 18 - tw, r2, ROW, muted(), &label, false);
        if ui.dots_button(rx + colw - 18 - tw - 10, r2, open)
            || ui.right_clicked(rx, r2, colw, ROW)
            || ui.clicked(rx, r2, colw, ROW)
        {
            self.popup = if open {
                None
            } else {
                Some((Popup::Volume, rx, r2, colw))
            };
        }
        let uy = sy + 18 + ROW + 4 + 26;
        ui.section(rx, uy, "Updates");
        let r3 = ui.card(rx, uy + 18, colw, 1);
        self.updater.draw_row(ui, rx, r3, colw);
        ui.row(rx, r, colw, "See-through glass", true);
        if ui.toggle(rx, r, colw, self.settings.see_through) {
            self.settings.see_through = !self.settings.see_through;
            self.settings.save(&self.base);
            self.set_status(true, "Restart the launcher to switch the glass.");
        }
        self.draw_discord(ui, rx, uy + 18 + ROW + 4 + 26, colw);
    }

    /// Properties of the performance overlay, in a floating panel.
    fn draw_fps_popup(&mut self, ui: &mut Ui, (x, y, w, h): (i32, i32, i32, i32)) {
        let c = &mut ui.canvas;
        c.frost(x, y, w, h, 14);
        c.text(x + 18, y + 16, 15.0, text_col(), "Performance overlay", true);
        let s = &mut self.settings;
        let mut changed = false;
        let r = y + 46;
        ui.row(x, r, w, "Corner", true);
        let opts = ["TL", "TR", "BL", "BR"];
        let sw = ui.segmented_width(&opts);
        if let Some(v) = ui.segmented(30, x + w - 18 - sw, r + (ROW - SEG_H) / 2, &opts, s.fps_corner as usize) {
            s.fps_corner = v as u8;
            changed = true;
        }
        ui.row(x, r + ROW, w, "Size", true);
        let names = ["S", "M", "L", "XL"];
        let sw = ui.segmented_width(&names);
        if let Some(v) = ui.segmented(31, x + w - 18 - sw, r + ROW + (ROW - SEG_H) / 2, &names, s.fps_size as usize) {
            s.fps_size = v as u8;
            changed = true;
        }
        ui.row(x, r + 2 * ROW, w, "Colour", true);
        let mut sx = x + w - 18 - FPS_COLORS.len() as i32 * 24 + 4;
        for col in FPS_COLORS {
            if ui.swatch(sx, r + 2 * ROW + (ROW - 20) / 2, 20, col, s.fps_color == col) {
                s.fps_color = col;
                changed = true;
            }
            sx += 24;
        }
        ui.row(x, r + 3 * ROW, w, "Background", true);
        let label = format!("{}%", s.fps_bg as u32 * 25);
        if let Some(v) = ui.slider(32, x, r + 3 * ROW, w, 5, s.fps_bg as usize, &label) {
            s.fps_bg = v as u8;
            changed = true;
        }
        // The watermark is dragged in game; this puts it back under the
        // money counter.
        let wm_file = self.base.join("touchHLE_overlay.txt");
        if ui.action_row(x, r + 4 * ROW, w, "Reset watermark position", wm_file.exists()) {
            let _ = std::fs::remove_file(&wm_file);
        }
        ui.canvas.text(
            x + 18,
            r + 5 * ROW + 6,
            12.0,
            muted(),
            "F1 in game cycles Off, Simple, Watermark, Detailed, Full.",
            false,
        );
        if changed {
            self.settings.save(&self.base);
        }
    }

    /// Game volume sliders, in a floating panel.
    fn draw_volume_popup(&mut self, ui: &mut Ui, (x, y, w, h): (i32, i32, i32, i32)) {
        let c = &mut ui.canvas;
        c.frost(x, y, w, h, 14);
        c.text(x + 18, y + 16, 15.0, text_col(), "Volume", true);
        let mut changed = false;
        for (i, name) in ["Master", "Music", "Sound effects"].into_iter().enumerate() {
            let r = y + 46 + i as i32 * ROW;
            ui.row(x, r, w, name, true);
            let v = self.settings.volume[i];
            let label = format!("{v}%");
            if let Some(n) = ui.slider(50 + i as u32, x, r, w, 21, (v / 5) as usize, &label) {
                self.settings.volume[i] = n as u32 * 5;
                changed = true;
            }
        }
        if changed {
            self.settings.save(&self.base);
        }
    }

    /// Options of the fake online player counts, in a floating panel.
    fn draw_online_popup(&mut self, ui: &mut Ui, (x, y, w, h): (i32, i32, i32, i32)) {
        let c = &mut ui.canvas;
        c.frost(x, y, w, h, 14);
        c.text(x + 18, y + 16, 15.0, text_col(), "Online player counts", true);
        let s = &mut self.settings;
        let mut changed = false;
        let r = y + 46;
        ui.row(x, r, w, "Randomize per stage", true);
        if ui.toggle(x, r, w, s.fake_online_random) {
            s.fake_online_random = !s.fake_online_random;
            changed = true;
        }
        let fixed = !s.fake_online_random;
        ui.row(x, r + ROW, w, "Players per mode", fixed);
        let value = s.fake_online_count.to_string();
        if let Some(v) = ui.number_field(60, x, r + ROW, w, &value, fixed) {
            if let Ok(n) = v.trim().parse::<u32>() {
                s.fake_online_count = n.min(99_999);
                changed = true;
            }
        }
        let note = if s.fake_online_random {
            "Each mode: its last real count, \u{00b1}30%."
        } else {
            "Every mode shows this number."
        };
        ui.canvas
            .text(x + 18, r + 2 * ROW + 8, 12.0, section_col(), note, false);
        if changed {
            self.settings.save(&self.base);
        }
    }

    /// Options of the fake friends, in a floating panel.
    fn draw_friends_popup(&mut self, ui: &mut Ui, (x, y, w, h): (i32, i32, i32, i32)) {
        let c = &mut ui.canvas;
        c.frost(x, y, w, h, 14);
        c.text(x + 18, y + 16, 15.0, text_col(), "Fake friends", true);
        let s = &mut self.settings;
        let mut changed = false;
        let r = y + 46;
        // The first three make friends up; the edited ones don't need them.
        let edited = self.base.join(touchHLE::fake_friends::FILE).is_file();
        let random = !(s.fake_friends_custom && edited);
        ui.row(x, r, w, "Friends (3 to 20)", random);
        let value = s.fake_friends_count.to_string();
        if let Some(v) = ui.number_field(61, x, r, w, &value, random) {
            if let Ok(n) = v.trim().parse::<u32>() {
                s.fake_friends_count = n.clamp(3, 20);
                changed = true;
            }
        }
        ui.row(x, r + ROW, w, "Name style", true);
        let labels: Vec<String> = FRIEND_STYLES.iter().map(|s| s.1.to_string()).collect();
        let cur = FRIEND_STYLES
            .iter()
            .position(|st| st.0 == s.fake_friends_style)
            .unwrap_or(0);
        if let Some(i) = ui.combo(62, x, r + ROW, w, &labels, cur) {
            // Another style gives the same friends new names.
            s.fake_friends_style = FRIEND_STYLES[i.min(FRIEND_STYLES.len() - 1)].0.into();
            changed = true;
        }
        let rerolled =
            ui.action_row(x, r + 2 * ROW, w, "Reroll names, outfits and stats", random);
        if rerolled {
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(1, |d| d.as_nanos() as u64);
            s.fake_friends_seed = s.fake_friends_seed.wrapping_add(t | 1);
            changed = true;
        }
        ui.row(x, r + 3 * ROW, w, "Use my edited friends", edited);
        if ui.toggle(x, r + 3 * ROW, w, !random) && edited {
            s.fake_friends_custom = !s.fake_friends_custom;
            changed = true;
        }
        let edit = ui.action_row(x, r + 4 * ROW, w, "Edit friends", true);
        let note = "Display only. Applies on the next launch.";
        ui.canvas
            .text(x + 18, r + 5 * ROW + 8, 12.0, section_col(), note, false);
        if changed {
            self.settings.save(&self.base);
        }
        if rerolled {
            self.set_status(true, "New fake friends on the next launch.");
        }
        if edit {
            self.popup = None;
            self.open_friends();
        }
    }

    /// Customise: the profile picture (shown here and in the game's
    /// watermark): presets, or an upload of the player's own.
    fn draw_avatar_card(&mut self, ui: &mut Ui, x0: i32, y0: i32, colw: i32) {
        const PER: i32 = 6;
        const TILE: i32 = 38;
        const GAP: i32 = 8;
        const ID_PATH: u32 = 260;
        const ID_SCROLL: u32 = 262;
        ui.section(x0, y0, "Profile picture");
        let rows = (self.avatar_presets.len() as i32 + PER - 1) / PER;
        // The presets scroll: two rows and a bit of the next are shown.
        let view_h = 10 + 2 * (TILE + GAP) + 14;
        let content_h = 10 + rows * (TILE + GAP) - GAP + 10;
        let grid_h = view_h + 6;
        let top = y0 + 18;
        let hint = crate::picker::path_hint();
        let hint_h = ui.canvas.wrap_lines(12.0, hint, colw - 36).len() as i32 * 16;
        ui.canvas
            .glass_card(x0, top, colw, grid_h + 30 + 8 + 2 + 6 + hint_h, CARD_R);
        let gx = x0 + (colw - (PER * TILE + (PER - 1) * GAP)) / 2;
        let off = ui.scroll_area(ID_SCROLL, x0 + 2, top + 2, colw - 4, view_h, content_h);
        let mut pick = None;
        for (i, (name, img)) in self.avatar_presets.iter().enumerate() {
            let (tx, ty) = (
                gx + (i as i32 % PER) * (TILE + GAP),
                top + 2 + 10 - off + (i as i32 / PER) * (TILE + GAP),
            );
            if self.settings.avatar == *name {
                ui.canvas
                    .border_impl(tx - 3, ty - 3, TILE + 6, TILE + 6, 9, 2.0, |_| accent());
            } else if ui.hover(tx, ty, TILE, TILE) {
                ui.canvas
                    .border_impl(tx - 3, ty - 3, TILE + 6, TILE + 6, 9, 1.0, |_| edge());
            }
            ui.canvas.blit(img, tx, ty, TILE, TILE);
            if ui.clicked(tx, ty, TILE, TILE) {
                pick = Some(name.clone());
            }
        }
        ui.end_scroll_area();
        if let Some(name) = pick {
            match avatar::choices(&self.base).into_iter().find(|c| c.0 == name) {
                Some((name, pic)) => self.set_avatar(name, &pic),
                None => self.avatar_msg = Some((false, "That picture is gone.".into())),
            }
        }

        // Upload: Browse, or a path (pasted or typed), then the crop step.
        let ry = top + grid_h;
        let bw = 76;
        let set = !self.settings.avatar.is_empty();
        let fw = colw - 28 - (bw + 8) * if set { 3 } else { 2 };
        let (path, entered) = ui.path_field(ID_PATH, x0 + 14, ry, fw, "Path to a PNG or JPG");
        let picked = ui.browse(ID_PATH, x0 + 14 + fw + 8, ry, bw, 30, "Browse...", crate::picker::Kind::Image);
        let fw = fw + bw + 8;
        let upload = ui.pill(x0 + 14 + fw + 8, ry, bw, 30, "Upload", accent());
        if set && ui.pill(x0 + colw - 14 - bw, ry, bw, 30, "Remove", control()) {
            self.settings.avatar.clear();
            self.settings.save(&self.base);
            self.avatar_img = None;
            self.avatar_msg = Some((true, "Profile picture removed.".into()));
        }
        let go = upload || entered || picked.is_some();
        let path = crate::picker::clean_path(&picked.unwrap_or(path));
        if go && !path.is_empty() {
            match avatar::load(Path::new(&path)) {
                Ok(p) => {
                    self.crop = Some(avatar::Crop::new(avatar::shrink(p, 1024)));
                    self.crop_drag = None;
                    self.avatar_msg = None;
                    ui.set_search_text(ID_PATH, "");
                }
                Err(e) => self.avatar_msg = Some((false, e)),
            }
        }
        // A message from the last upload, or how to copy a path.
        match self.avatar_msg.clone() {
            Some((ok, msg)) => {
                let col = if ok { section_col() } else { BAD };
                ui.canvas.text_wrapped(x0 + 18, ry + 38, colw - 36, 12.0, col, &msg, 16);
            }
            None => {
                ui.canvas
                    .text_wrapped(x0 + 18, ry + 38, colw - 36, 12.0, section_col(), hint, 16);
            }
        }
    }

    /// The crop step for an uploaded picture: drag it to place it in the
    /// square, zoom with the slider, then save.
    fn draw_crop(&mut self, ui: &mut Ui, x0: i32, y0: i32, colw: i32) {
        const PV: i32 = 220;
        ui.section(x0, y0, "Crop to a square");
        let top = y0 + 18;
        ui.canvas
            .glass_card(x0, top, colw, 14 + PV + 14 + ROW + 10 + 32 + 16, CARD_R);
        let (px, py) = (x0 + (colw - PV) / 2, top + 14);
        let Some(crop) = self.crop.as_mut() else {
            return;
        };
        if ui.clicked(px, py, PV, PV) {
            self.crop_drag = Some((ui.mouse, (crop.cx, crop.cy)));
        }
        if !ui.mouse_down {
            self.crop_drag = None;
        }
        if let Some((start, c0)) = self.crop_drag {
            let scale = crop.side() / PV as f32;
            crop.cx = c0.0 - (ui.mouse.0 - start.0) as f32 * scale;
            crop.cy = c0.1 - (ui.mouse.1 - start.1) as f32 * scale;
            crop.clamp();
        }
        let shown = crop.render(PV as u32);
        ui.canvas
            .blit(&Img::from_rgba(shown.w, shown.h, shown.px), px, py, PV, PV);
        ui.canvas
            .border_impl(px - 1, py - 1, PV + 2, PV + 2, 2, 1.0, |_| edge());

        let r = py + PV + 14;
        ui.row(x0, r, colw, "Zoom", true);
        let cur = ((crop.zoom - 1.0) / 0.25).round() as usize;
        if let Some(v) = ui.slider(261, x0, r, colw, 13, cur, &format!("{:.2}x", crop.zoom)) {
            crop.zoom = 1.0 + v as f32 * 0.25;
            crop.clamp();
        }
        let by = r + ROW + 10;
        let save = ui.pill(x0 + colw - 14 - 100, by, 100, 32, "Save", accent());
        let cancel = ui.pill(x0 + colw - 14 - 208, by, 100, 32, "Cancel", control());
        if save {
            let out = crop.render(avatar::SIZE);
            self.crop = None;
            self.set_avatar("custom".into(), &out);
        } else if cancel {
            self.crop = None;
        }
    }

    /// Customise: a colour picker for the launcher's colours, and presets.
    fn draw_customise(&mut self, ui: &mut Ui, (x0, y0, w, _h): (i32, i32, i32, i32)) {
        let colw = (w - 12) / 2;
        let names = ["Accent", "Panel", "Sidebar", "Cards"];
        ui.section(x0, y0, "Colour");
        let ph = 190;
        let card_h = 2 + 50 + ph + 24 + 12 + ROW + 6;
        ui.canvas.glass_card(x0, y0 + 18, colw, card_h, CARD_R);
        let top = y0 + 18;
        // Which colour: swatch tabs along the top.
        let sw = ui.segmented_width(&names);
        if let Some(v) = ui.segmented(40, x0 + (colw - sw) / 2, top + 14, &names, self.edit_color) {
            self.edit_color = v;
            self.edit_hsv = rgb_to_hsv(theme_color(v));
        }
        let (px, py, pw) = (x0 + 16, top + 52, colw - 32);
        let mut hsv = self.edit_hsv;
        let mut new = None;
        if ui.color_picker(41, px, py, pw, ph, &mut hsv) {
            self.edit_hsv = hsv;
            new = Some(hsv_to_rgb(hsv.0, hsv.1, hsv.2));
        }
        let hr = py + ph + 24 + 6;
        ui.row(x0, hr, colw, "HEX", true);
        let cur = theme_color(self.edit_color);
        if let Some(v) = ui.hex_inline(42, x0, hr, colw, cur) {
            self.edit_hsv = rgb_to_hsv(v);
            new = Some(v);
        }
        if let Some(c) = new {
            set_theme_color(self.edit_color, c);
            self.settings.theme[self.edit_color] = c;
        }
        if new.is_some() && !ui.mouse_down {
            self.settings.save(&self.base);
        }
        // Save once a drag ends.
        if !ui.mouse_down && self.settings.theme != Settings::load(&self.base).theme {
            self.settings.save(&self.base);
        }

        self.draw_avatar_card(ui, x0, y0 + 18 + card_h + 14, colw);
        if self.crop.is_some() {
            self.draw_crop(ui, x0 + colw + 12, y0, colw);
            return;
        }

        let rx = x0 + colw + 12;
        ui.section(rx, y0, "Presets");
        let r = ui.card(rx, y0 + 18, colw, PRESETS.len() as i32);
        for (i, (name, cols)) in PRESETS.iter().enumerate() {
            let ry = r + i as i32 * ROW;
            let active = self.settings.theme == *cols;
            ui.highlight(rx + 6, ry + 4, colw - 12, ROW - 8, 8, active);
            if active {
                ui.canvas.border_impl(rx + 6, ry + 4, colw - 12, ROW - 8, 8, 1.0, |_| accent());
            }
            ui.row(rx, ry, colw, name, true);
            let mut sx = rx + colw - 18 - 4 * 18;
            for c in cols {
                ui.canvas.round_rect(sx, ry + (ROW - 14) / 2, 14, 14, 4, *c);
                ui.canvas.border_impl(sx, ry + (ROW - 14) / 2, 14, 14, 4, 0.4, |_| edge());
                sx += 18;
            }
            if ui.clicked(rx, ry, colw, ROW) {
                for (k, c) in cols.iter().enumerate() {
                    set_theme_color(k, *c);
                }
                self.settings.theme = *cols;
                self.edit_hsv = rgb_to_hsv(cols[self.edit_color]);
                self.settings.save(&self.base);
            }
        }
    }

    fn draw_debug(&mut self, ui: &mut Ui, (x0, top, w, h): (i32, i32, i32, i32), running: bool) {
        let y0 = top;
        let colw = (w - 12) / 2;
        let is_spice = self.selected().is_some_and(|g| g.bundle_id == SPICE);
        if !is_spice {
            ui.canvas.text(
                x0,
                y0,
                FONT,
                muted(),
                "There are no debug options for this game yet.",
                false,
            );
            return;
        }
        let mut act = None;

        // Patches and save file. With the online counts row this column is
        // taller than the page, so it scrolls.
        const PATCH_ROWS: i32 = 12;
        let shown = self.backups.len().min(BACKUPS_SHOWN).max(1) as i32;
        let content =
            18 + PATCH_ROWS * ROW + 4 + 38 + 18 + 3 * ROW + 4 + 38 + 18 + (1 + shown) * ROW + 4;
        let off = ui.scroll_area(DEBUG_SCROLL_ID, x0, top, colw + 12, h, content);
        let y0 = top - off;
        let title = if self.settings.original {
            "Game patches (Original mode is on)"
        } else {
            "Game patches"
        };
        ui.section(x0, y0, title);
        let r = ui.card(x0, y0 + 18, colw, PATCH_ROWS);
        let mut changed = false;
        {
            let s = &mut self.settings;
            let patches: [(&str, &mut bool); 10] = [
                ("No ads", &mut s.no_ads),
                ("Skip intro movies", &mut s.skip_intro),
                ("Unlimited money", &mut s.unlimited_money),
                ("Unlimited spells", &mut s.unlimited_spells),
                ("Play every wave on timed levels", &mut s.all_waves),
                ("Infinite tower range", &mut s.infinite_range),
                ("2017 menu art", &mut s.art_2017),
                ("Offline fix (shops, fitting room)", &mut s.offline_fix),
                ("Offline levelling", &mut s.local_server),
                ("Diagnostics logging", &mut s.diagnostics),
            ];
            let mut intro_on = false;
            let mut all_waves_on = false;
            let mut range_on = false;
            for (i, (label, val)) in patches.into_iter().enumerate() {
                let ry = r + i as i32 * ROW;
                ui.row(x0, ry, colw, label, true);
                if ui.toggle(x0, ry, colw, *val) {
                    *val = !*val;
                    changed = true;
                    intro_on |= i == 1 && !*val;
                    all_waves_on |= i == 4 && *val;
                    range_on |= i == 5 && *val;
                }
            }
            if intro_on {
                self.set_status(false, INTRO_WARNING);
            } else if all_waves_on {
                self.set_status(true, ALL_WAVES_NOTE);
            }
            if range_on {
                self.set_status(true, RANGE_NOTE);
            }
        }
        {
            // Fake "N online" counts; the dots open their options.
            let ry = r + 10 * ROW;
            ui.row(x0, ry, colw, "Fake online player counts", true);
            let open = self.popup.is_some_and(|p| p.0 == Popup::Online);
            if ui.dots_button(x0 + colw - 18 - 38 - 10, ry, open)
                || ui.right_clicked(x0, ry, colw, ROW)
            {
                self.popup = if open {
                    None
                } else {
                    Some((Popup::Online, x0, ry, colw))
                };
            } else if ui.toggle(x0, ry, colw, self.settings.fake_online) {
                self.settings.fake_online = !self.settings.fake_online;
                changed = true;
            }
        }
        {
            // Stand-in friends; the dots open their options.
            let ry = r + 11 * ROW;
            ui.row(x0, ry, colw, "Fake friends", true);
            let open = self.popup.is_some_and(|p| p.0 == Popup::Friends);
            if ui.dots_button(x0 + colw - 18 - 38 - 10, ry, open)
                || ui.right_clicked(x0, ry, colw, ROW)
            {
                self.popup = if open {
                    None
                } else {
                    Some((Popup::Friends, x0, ry, colw))
                };
            } else if ui.toggle(x0, ry, colw, self.settings.fake_friends) {
                self.settings.fake_friends = !self.settings.fake_friends;
                changed = true;
            }
        }
        if changed {
            self.settings.save(&self.base);
        }

        let sy = y0 + 18 + PATCH_ROWS * ROW + 12 + 26;
        ui.section(x0, sy, "Save file");
        let r = ui.card(x0, sy + 18, colw, 3);
        if ui.action_row(x0, r, colw, "Restore newest backup", !running) {
            act = Some(save::Action::RestoreNewest);
        }
        if ui.action_row(x0, r + ROW, colw, "Open save folder", true) {
            act = Some(save::Action::OpenFolder);
        }
        if ui.action_row(x0, r + 2 * ROW, colw, "Open backups folder", true) {
            save::open(&self.base.join("save-backups"));
        }

        // Backups of this save profile: the launcher's, the save editor's
        // and the game's own (made before an in-game "reset progress").
        let by = sy + 18 + 3 * ROW + 12 + 26;
        ui.section(x0, by, &format!("Backups \u{00b7} {}", self.prof_active));
        let shown = self.backups.len().min(BACKUPS_SHOWN);
        let r = ui.card(x0, by + 18, colw, 1 + shown.max(1) as i32);
        let mut backup_act: Option<(Option<PathBuf>, bool)> = None;
        if ui.action_row(x0, r, colw, "Back up now", !running) {
            backup_act = Some((None, false));
        }
        if shown == 0 {
            ui.canvas.row_text(
                x0 + 18,
                r + ROW,
                ROW,
                muted(),
                "No backups of this save yet.",
                false,
            );
        }
        let list: Vec<(PathBuf, String, String)> = self
            .backups
            .iter()
            .take(shown)
            .map(|b| (b.path.clone(), b.when.clone(), b.kind.clone()))
            .collect();
        for (i, (path, when, kind)) in list.into_iter().enumerate() {
            let ry = r + (i as i32 + 1) * ROW;
            ui.canvas.text(x0 + 18, ry + 7, 13.0, text_col(), &when, true);
            ui.canvas.text(x0 + 18, ry + 25, 11.0, muted(), &kind, false);
            let ask = self
                .backup_ask
                .as_ref()
                .filter(|(p, _)| *p == path)
                .map(|(_, restore)| *restore);
            let pill_w = |ui: &Ui, s: &str| ui.canvas.text_width(FONT, s, true) + 22;
            let (ph, py) = (28, ry + (ROW - 28) / 2);
            let mut px = x0 + colw - 14;
            match ask {
                None => {
                    for (label, restore) in [("Delete", false), ("Restore", true)] {
                        let pw = pill_w(ui, label);
                        px -= pw;
                        if ui.pill(px, py, pw, ph, label, control()) {
                            if restore && running {
                                self.set_status(
                                    false,
                                    "Close the game before restoring a backup.",
                                );
                            } else {
                                self.backup_ask = Some((path.clone(), restore));
                            }
                        }
                        px -= 8;
                    }
                }
                Some(restore) => {
                    let yes = if restore { "Restore it" } else { "Delete it" };
                    let pw = pill_w(ui, "Cancel");
                    px -= pw;
                    if ui.pill(px, py, pw, ph, "Cancel", control()) {
                        self.backup_ask = None;
                    }
                    let pw = pill_w(ui, yes);
                    px -= pw + 8;
                    if ui.pill(px, py, pw, ph, yes, accent()) {
                        backup_act = Some((Some(path.clone()), restore));
                    }
                }
            }
        }
        ui.end_scroll_area();
        if let Some((which, restore)) = backup_act {
            self.backup_action(which, restore);
        }
        let y0 = top;

        // Player. Before the game's first save this shows the new player it
        // would make; the first change here makes that save.
        let rx = x0 + colw + 12;
        if self.save_info.is_none() {
            self.load_new_player();
        }
        let info = self
            .save_info
            .as_ref()
            .or_else(|| self.new_player.as_ref().and_then(|(_, i)| i.as_ref()));
        let enabled = !running && info.is_some();
        ui.section(rx, y0, "Player");
        let r = ui.card(rx, y0 + 18, colw, 5);
        let name = info.map(|i| i.name.clone()).unwrap_or_else(|| "-".into());
        let (rank, level, xp, spice, points) = match info {
            Some(i) => (
                title_case(&i.rank),
                i.level.to_string(),
                format!("{}", i.xp as i64),
                i.spice.to_string(),
                i.specpoints.to_string(),
            ),
            None => ("-".into(), "-".into(), "-".into(), "-".into(), "-".into()),
        };
        ui.row(rx, r, colw, "Name", enabled);
        if let Some(v) = ui.name_field(13, rx, r, colw, &name, enabled) {
            act = Some(save::Action::SetName(v));
        }
        let fields: [(&str, u32, &str); 3] = [
            ("Level", 10, &level),
            ("Spice", 11, &spice),
            ("Upgrade points", 12, &points),
        ];
        for (i, (label, id, value)) in fields.into_iter().enumerate() {
            let ry = r + (i as i32 + 1) * ROW;
            ui.row(rx, ry, colw, label, enabled);
            if let Some(v) = ui.number_field(id, rx, ry, colw, value, enabled) {
                if let Ok(n) = v.parse::<i64>() {
                    act = Some(match id {
                        10 => save::Action::SetLevel(n),
                        11 => save::Action::SetSpice(n),
                        _ => save::Action::SetUpgradePoints(n),
                    });
                }
            }
        }
        ui.row(rx, r + 4 * ROW, colw, "Rank and XP", true);
        let xp = format!("{rank} \u{00b7} {xp}");
        let tw = ui.canvas.text_width(13.0, &xp, false);
        ui.canvas.text(
            rx + colw - 24 - tw,
            r + 4 * ROW + 10,
            13.0,
            muted(),
            &xp,
            false,
        );

        let uy = y0 + 18 + 5 * ROW + 12 + 26;
        ui.section(rx, uy, "Unlocks");
        let r = ui.card(rx, uy + 18, colw, 5);
        let note = match (&self.save_info, info) {
            (Some(i), _) => format!(
                "{} of {} map locations open. A backup is made first.",
                i.levels_unlocked, i.levels_total
            ),
            (None, Some(_)) => "No save yet: a change here makes the first save.".into(),
            (None, None) => "No save yet: play the game once first.".into(),
        };
        let (lv, all, up, fr, st) = info.map_or((false, false, false, false, false), |i| {
                (
                    i.all_levels,
                    i.all_unlocked,
                    i.upgrades_maxed,
                    i.friends_maxed,
                    i.all_stars,
                )
            });
        let unlocks: [(&str, bool, save::Action); 5] = [
            ("All levels open (unbeaten)", lv, save::Action::UnlockLevels),
            ("All towers, items and outfits", all, save::Action::UnlockEverything),
            ("Upgrades yard skills maxed", up, save::Action::MaxUpgrades),
            ("Friend Power maxed", fr, save::Action::MaxFriendPower),
            ("Stars on every beaten level", st, save::Action::StarsOnBeaten),
        ];
        for (i, (label, on, action)) in unlocks.into_iter().enumerate() {
            let ry = r + i as i32 * ROW;
            ui.row(rx, ry, colw, label, enabled);
            if ui.toggle(rx, ry, colw, on) && enabled {
                if on {
                    self.set_status(
                        false,
                        "That's already done. To undo it, use Restore newest backup.",
                    );
                } else {
                    act = Some(action);
                }
            }
        }
        let note_y = uy + 18 + 5 * ROW + 24;
        if running {
            ui.canvas.text(
                rx + 2,
                note_y,
                12.0,
                BAD,
                "Close the game to change the save.",
                false,
            );
        } else {
            ui.canvas.text(rx + 2, note_y, 12.0, section_col(), &note, false);
        }
        if let Some(a) = act {
            self.save_action(a);
        }
    }
}

/// What is in a known game version, shown on the library page.
fn version_note(bundle_id: &str, version: &str) -> Option<Vec<(&'static str, bool)>> {
    if bundle_id != SPICE || version != "1.14" {
        return None;
    }
    Some(vec![
        ("Version 1.14 includes 8 of the 54 levels.", true),
        ("Playable: Tutorial, Desert Freighter, Silver mine,", false),
        ("Barricade, Buenos Aires Airport, Line, The Cave,", false),
        ("Pillar Garden.", false),
        ("The other 46 maps were downloads from the old", false),
        ("server, which is gone. Their waves are still in", false),
        (
            "the game, so they only need the map and its picture.",
            false,
        ),
        ("You can get all of them back: Server files downloads", true),
        ("every map, preview and costume from the original", true),
        ("servers' archive, and the levels become playable.", true),
    ])
}

/// Small nav icons, drawn with shapes.
fn draw_icon(c: &mut Canvas, tab: Tab, cx: f32, cy: f32, col: u32) {
    match tab {
        Tab::Library => {
            for (dx, dy) in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
                c.round_rect(
                    cx as i32 + dx * 4 - 3 + if dx > 0 { 0 } else { -1 },
                    cy as i32 + dy * 4 - 3 + if dy > 0 { 0 } else { -1 },
                    6,
                    6,
                    1,
                    col,
                );
            }
        }
        Tab::Achievements => {
            // A medal: two ribbons over a disc.
            c.line(cx - 4.5, cy - 7.0, cx - 1.0, cy - 1.0, 2.2, col);
            c.line(cx + 4.5, cy - 7.0, cx + 1.0, cy - 1.0, 2.2, col);
            c.ring(cx, cy + 3.0, 4.5, 2.0, col);
        }
        Tab::Settings => {
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::PI / 4.0;
                let (s, co) = a.sin_cos();
                c.line(
                    cx + co * 5.0,
                    cy + s * 5.0,
                    cx + co * 7.5,
                    cy + s * 7.5,
                    2.6,
                    col,
                );
            }
            c.ring(cx, cy, 6.0, 2.6, col);
        }
        Tab::Customise => {
            // A palette: a ring with three paint dots.
            c.ring(cx, cy, 7.0, 1.8, col);
            for (dx, dy) in [(-2.8, -2.0), (2.6, -2.4), (-0.6, 3.2)] {
                c.circle(cx + dx, cy + dy, 1.6, col);
            }
        }
        Tab::Debug => {
            // A ring spanner: round head at the top right, handle to the
            // bottom left.
            c.ring(cx + 3.5, cy - 3.5, 3.8, 1.8, col);
            c.line(cx + 0.8, cy - 0.8, cx - 6.5, cy + 6.5, 3.0, col);
        }
        // Not in the sidebar.
        Tab::Friends
        | Tab::Workshop
        | Tab::Links
        | Tab::Replays
        | Tab::Levels
        | Tab::Cosmetics
        | Tab::Season => (),
        Tab::Extras | Tab::Sync => {
            // A plus.
            c.line(cx - 6.5, cy, cx + 6.5, cy, 2.6, col);
            c.line(cx, cy - 6.5, cx, cy + 6.5, 2.6, col);
        }
        Tab::Editor => {
            // A pencil: body from the top right, a small tip at the bottom
            // left, and a line it has drawn.
            c.line(cx + 5.5, cy - 5.5, cx - 2.5, cy + 2.5, 3.2, col);
            c.line(cx - 3.6, cy + 3.6, cx - 5.8, cy + 5.8, 1.6, col);
            c.line(cx - 1.0, cy + 7.0, cx + 7.0, cy + 7.0, 1.4, col);
        }
        Tab::Assets => {
            // A download arrow over a tray.
            c.line(cx, cy - 7.0, cx, cy + 2.5, 2.0, col);
            c.line(cx - 4.0, cy - 1.5, cx, cy + 2.5, 2.0, col);
            c.line(cx + 4.0, cy - 1.5, cx, cy + 2.5, 2.0, col);
            c.line(cx - 7.0, cy + 6.5, cx + 7.0, cy + 6.5, 2.0, col);
        }
        Tab::Keybinds => {
            // A keyboard: a rounded outline with two rows of keys and a space bar.
            c.round_border(cx as i32 - 8, cy as i32 - 6, 17, 12, 2, col);
            for k in 0..4 {
                let kx = cx - 5.0 + k as f32 * 3.4;
                c.fill_rect(kx as i32, cy as i32 - 3, 2, 2, col);
                c.fill_rect(kx as i32, cy as i32, 2, 2, col);
            }
            c.fill_rect(cx as i32 - 4, cy as i32 + 3, 9, 1, col);
        }
        Tab::Multiplayer => {
            // Two people: heads and shoulders, one behind the other.
            c.ring(cx - 3.0, cy - 3.0, 2.6, 1.6, col);
            c.ring(cx + 3.5, cy - 2.0, 2.6, 1.6, col);
            c.line(cx - 7.5, cy + 6.0, cx + 1.5, cy + 6.0, 1.8, col);
            c.line(cx - 7.5, cy + 6.0, cx - 6.0, cy + 2.2, 1.8, col);
            c.line(cx + 1.5, cy + 6.0, cx, cy + 2.2, 1.8, col);
            c.line(cx + 3.0, cy + 6.5, cx + 7.8, cy + 6.5, 1.6, col);
            c.line(cx + 7.8, cy + 6.5, cx + 6.8, cy + 3.2, 1.6, col);
        }
        Tab::Help => {
            // A question mark in a ring.
            c.ring(cx, cy, 7.5, 1.8, col);
            // Drawn from blocks, not the font, so it sits exactly in the
            // middle of the ring whatever the font's metrics are.
            let (x, y) = (cx.round() as i32, cy.round() as i32);
            c.fill_rect(x - 2, y - 5, 4, 2, col); // top
            c.fill_rect(x - 3, y - 4, 2, 2, col); // left curl
            c.fill_rect(x + 1, y - 4, 2, 3, col); // right side
            c.fill_rect(x, y - 2, 2, 2, col);
            c.fill_rect(x - 1, y - 1, 2, 3, col); // stem
            c.fill_rect(x - 1, y + 3, 2, 2, col); // dot
        }
    }
}

fn title_case(s: &str) -> String {
    s.split(' ')
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn main() {
    // The updater asks a new launcher this before installing it.
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("{}", updater::VERSION);
        return;
    }
    let base = dirs::data_dir();
    // Opened by an invite link: a launcher that is open already takes it.
    let args: Vec<String> = std::env::args_os().map(|a| a.to_string_lossy().into_owned()).collect();
    let link = links::from_args(&args);
    let mut door = links::Door::new(&base);
    if link.is_some_and(|l| door.hand_over(l)) {
        return;
    }
    let first_run = setup::first_run(&Settings::path(&base));
    let settings = Settings::load(&base);
    touchHLE::lang::set(&settings.language);
    for (i, c) in settings.theme.iter().enumerate() {
        set_theme_color(i, *c);
    }
    let sdl = sdl2::init().unwrap();
    let video = sdl.video().unwrap();
    let displays = (0..video.num_video_displays().unwrap_or(1))
        .map(|i| {
            let name = video.display_name(i).unwrap_or_default();
            match video.display_bounds(i) {
                Ok(b) => format!(
                    "{}. {}{}",
                    i + 1,
                    name,
                    if b.height() > b.width() {
                        " (vertical)"
                    } else {
                        ""
                    }
                ),
                Err(_) => name,
            }
        })
        .collect::<Vec<_>>();
    // Settings > Monitor: the first choice follows the launcher.
    let displays: Vec<String> = std::iter::once("Same as the launcher".to_string())
        .chain(displays)
        .collect();
    // Testing hooks (same names as touchHLE's): TOUCHHLE_WINDOW_DISPLAY and
    // TOUCHHLE_WINDOW_POS=bottom place the window, TOUCHHLE_TAP_FILE takes
    // "fx,fy" clicks, TOUCHHLE_LAUNCHER_DUMP saves each frame as a BMP.
    let env = |k: &str| std::env::var(k).ok();
    UI_SCALE.store(settings.ui_scale, std::sync::atomic::Ordering::Relaxed);
    let (ww, wh) = (
        (W as f32 * ui_scale()).round() as u32,
        (H as f32 * ui_scale()).round() as u32,
    );
    let mut builder = video.window("Rust iOS", ww, wh);
    match env("TOUCHHLE_WINDOW_DISPLAY")
        .and_then(|d| d.parse::<i32>().ok())
        .and_then(|d| video.display_usable_bounds(d).ok())
    {
        Some(b) => {
            let bottom = env("TOUCHHLE_WINDOW_POS").as_deref() == Some("bottom");
            let y = if bottom {
                b.y() + b.height() as i32 * 3 / 4 - wh as i32 / 2
            } else {
                b.y() + (b.height() as i32 - wh as i32) / 2
            };
            builder.position(b.x() + (b.width() as i32 - ww as i32) / 2, y)
        }
        None => builder.position_centered(),
    };
    builder.borderless();
    let mut window = builder.build().unwrap();
    native::menu_window(&mut window);
    let tap_file = env("TOUCHHLE_TAP_FILE");
    let dump_file = env("TOUCHHLE_LAUNCHER_DUMP");
    // Frames are copied straight into the window surface (GDI), which keeps
    // their alpha: with the blur on, transparent pixels show the desktop.
    let see_through = settings.see_through && native::blur_behind(&window);
    let games = scan_games(&base, &settings.apps_dir);
    // The Spice Launcher icon: the window/taskbar icon and the in-app logo.
    // The 256 px copy is plenty for both and keeps the binary small.
    let icon_png: &[u8] = include_bytes!("../../res/icons/hicolor/256x256/apps/spice-launcher.png");
    let icon = touchHLE::image::Image::from_bytes(icon_png).ok();
    if let Some(img) = &icon {
        let (iw, ih) = img.dimensions();
        let mut px = img.pixels().to_vec();
        let surf = sdl2::surface::Surface::from_data(
            &mut px,
            iw,
            ih,
            iw * 4,
            sdl2::pixels::PixelFormatEnum::ABGR8888,
        );
        if let Ok(surf) = surf {
            window.set_icon(surf);
        }
    }
    let logo = icon.map(|img| Img::from_premultiplied(img.dimensions(), img.pixels()));
    let avatar_presets = avatar::choices(&base)
        .into_iter()
        .map(|(name, p)| (name, Img::from_rgba(p.w, p.h, p.px)))
        .collect();
    let updater = updater_page::Updater::new(&base);
    let mut app = App {
        updater,
        sync: sync_page::Page::new(&base),
        base,
        logo,
        settings,
        games,
        tab: Tab::Library,
        keybinds: keybinds::Page::default(),
        mp: multiplayer::Page::default(),
        replays: Default::default(),
        news: Default::default(),
        workshop: Default::default(),
        modification: None,
        mp_env: Vec::new(),
        links: links_page::Page::new(door),
        child: None,
        stop_asked: None,
        crash: Default::default(),
        status: String::new(),
        status_ok: true,
        status_at: Instant::now(),
        displays,
        launcher_display: 0,
        save_info: None,
        new_player: None,
        backups: Vec::new(),
        backup_ask: None,
        log_scroll: 0,
        backdrop_for: None,
        prof_open: false,
        prof_mode: 0,
        premade: None,
        prof_names: Vec::new(),
        prof_active: profiles::DEFAULT.into(),
        want_minimize: false,
        want_quit: false,
        popup: None,
        edit_color: 0,
        edit_hsv: rgb_to_hsv(accent()),
        avatar_img: None,
        avatar_presets,
        crop: None,
        crop_drag: None,
        avatar_msg: None,
        editor: Default::default(),
        friends: Default::default(),
        levels: Default::default(),
        cosmetics: Default::default(),
        season: Default::default(),
        assets: Default::default(),
        achievements: Default::default(),
        setup: first_run.then(Default::default),
        adder: Default::default(),
    };
    app.load_avatar();
    app.refresh_profiles();
    if let Some(old) = dirs::old_mac_dir() {
        match save::adopt_old(&old, &app.base) {
            Ok(Some(text)) => app.set_status(true, text),
            Ok(None) => {}
            Err(e) => app.set_status(false, e),
        }
    }
    app.refresh_save();
    app.check_launcher_crash();
    if let Some(why) = link.and_then(|l| app.links.opened(&app.base, l)) {
        app.set_status(false, why);
    }
    app.sync_at_start();
    extras::apply_here(&app.settings.extras);
    let mut ui = Ui::new(W, H);
    ui.canvas.see_through = see_through;
    video.text_input().start();
    let mut pump = sdl.event_pump().unwrap();
    let mut pad = pad::Pad::default();
    // Window size in pixels can differ from W x H on scaled displays.
    let mut scale = (1.0 / ui_scale(), 1.0 / ui_scale());
    loop {
        ui.begin_frame();
        app.launcher_display = window.display_index().unwrap_or(0);
        // The game has the controllers while it runs.
        let extras = &app.settings.extras;
        let (pad_on, pad_speed) = (extras.get("controller") == 1, extras.get("controller_speed"));
        pad.listen(&sdl, pad_on && app.child.is_none(), pad_speed, &mut ui);
        if let Some(f) = &tap_file {
            if let Some(k) = fs::read_to_string(f)
                .ok()
                .and_then(|t| t.trim().strip_prefix("key:").map(String::from))
            {
                // Test hook: "key:F5" presses a key (Escape also sets escape);
                // "key:ctrl+a" or "key:shift+Left" edits the focused text box.
                ui.escape = k == "Escape";
                ui.edits.push(textedit::EditEv::parse_key(&k));
                if !k.contains('+') {
                    ui.key = Some(k);
                }
                let _ = fs::write(f, "");
            } else if let Some(text) = fs::read_to_string(f)
                .ok()
                .and_then(|t| t.trim().strip_prefix("type:").map(String::from))
            {
                // Test hook: "type:123" types, "type:\n" presses Enter.
                ui.typed = text.replace("\\n", "");
                ui.enter = text.contains("\\n");
                let _ = fs::write(f, "");
            } else if let Some(v) = fs::read_to_string(f).ok().and_then(|t| {
                let v: Vec<f32> = t
                    .trim()
                    .strip_prefix("wheel:")?
                    .split(',')
                    .filter_map(|v| v.trim().parse().ok())
                    .collect();
                (v.len() == 3).then_some(v)
            }) {
                // Test hook: "wheel:-3,fx,fy" scrolls down three notches
                // with the mouse at (fx, fy).
                ui.mouse = ((v[1] * W as f32) as i32, (v[2] * H as f32) as i32);
                ui.wheel = v[0] as i32;
                let _ = fs::write(f, "");
            } else if let Ok(t) = fs::read_to_string(f) {
                let right = t.trim().starts_with('r');
                let mut it = t
                    .trim()
                    .trim_start_matches('r')
                    .split(',')
                    .filter_map(|v| v.trim().parse::<f32>().ok());
                // "fx,fy,down", "fx,fy,move" and "fx,fy,up" drag.
                let phase = t.trim().split(',').nth(2).map(|s| s.trim().to_string());
                if let (Some(fx), Some(fy)) = (it.next(), it.next()) {
                    ui.mouse = ((fx * W as f32) as i32, (fy * H as f32) as i32);
                    if let Some(p) = phase {
                        if p == "down" {
                            ui.click = Some(ui.mouse);
                        }
                        ui.mouse_down = p != "up";
                    } else if right {
                        ui.rclick = Some(ui.mouse);
                    } else {
                        ui.click = Some(ui.mouse);
                    }
                    let _ = fs::write(f, "");
                }
            }
        }
        // ~60 fps while the UI animates, otherwise wake up for events (and
        // the game-exit check) every 250 ms. (ui.animating(): glass theme API.)
        let first = pump.wait_event_timeout(if ui.animating() || (pad.moving() && window.has_input_focus()) { 16 } else { 250 });
        for ev in first
            .into_iter()
            .chain(pump.poll_iter().collect::<Vec<_>>())
        {
            pad.event(&ev, &mut ui);
            match ev {
                Event::Quit { .. } => {
                    app.settings.save(&app.base);
                    window.hide();
                    app.sync_finish();
                    return;
                }
                Event::MouseMotion { x, y, .. } => {
                    ui.mouse = ((x as f32 * scale.0) as i32, (y as f32 * scale.1) as i32)
                }
                Event::MouseButtonDown {
                    mouse_btn: MouseButton::Left,
                    x,
                    y,
                    clicks,
                    ..
                } => {
                    ui.mouse = ((x as f32 * scale.0) as i32, (y as f32 * scale.1) as i32);
                    ui.click = Some(ui.mouse);
                    ui.mouse_down = true;
                    ui.double = clicks >= 2;
                }
                Event::MouseButtonDown {
                    mouse_btn: MouseButton::Right,
                    x,
                    y,
                    ..
                } => {
                    ui.mouse = ((x as f32 * scale.0) as i32, (y as f32 * scale.1) as i32);
                    ui.rclick = Some(ui.mouse);
                }
                Event::MouseButtonUp {
                    mouse_btn: MouseButton::Left,
                    ..
                } => ui.mouse_down = false,
                Event::MouseWheel { y, .. } => ui.wheel += y,
                // A file dropped on the window: an .ipa to add.
                // On a Mac, invite links come this way too.
                Event::DropFile { filename, .. } if links::is_link(&filename) => {
                    if let Some(why) = app.links.opened(&app.base, &filename) {
                        app.set_status(false, why);
                    }
                }
                Event::DropFile { filename, .. } => ui.dropped = Some(filename),
                Event::TextInput { text, .. } => {
                    ui.typed.push_str(&text);
                    ui.edits.push(textedit::EditEv::Text(text));
                }
                Event::KeyDown {
                    keycode: Some(k),
                    keymod,
                    ..
                } => match {
                    // Editing keys for the focused text box; Cmd works like Ctrl.
                    use sdl2::keyboard::Mod;
                    ui.edits.push(textedit::EditEv::Key {
                        name: k.name(),
                        shift: keymod.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD),
                        cmd: keymod.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD | Mod::LGUIMOD | Mod::RGUIMOD),
                    });
                    // Ctrl with another key is a launcher shortcut; Ctrl alone is a key.
                    let ctrl = matches!(k, Keycode::LCtrl | Keycode::RCtrl);
                    if ctrl || !keymod.intersects(sdl2::keyboard::Mod::LCTRLMOD | sdl2::keyboard::Mod::RCTRLMOD | sdl2::keyboard::Mod::LGUIMOD | sdl2::keyboard::Mod::RGUIMOD) {
                        ui.key = Some(touchHLE::hotkey_actions::key_name(&k.name()).to_string());
                    }
                    k
                } {
                    Keycode::Backspace => ui.backspace = true,
                    Keycode::Return | Keycode::KpEnter => ui.enter = true,
                    Keycode::Escape => ui.escape = true,
                    // Paste (paths and addresses on the Server files page).
                    Keycode::V if keymod.intersects(sdl2::keyboard::Mod::LCTRLMOD | sdl2::keyboard::Mod::RCTRLMOD | sdl2::keyboard::Mod::LGUIMOD | sdl2::keyboard::Mod::RGUIMOD) => {
                        if let Ok(t) = video.clipboard().clipboard_text() {
                            ui.typed.push_str(t.trim());
                            ui.edits.push(textedit::EditEv::Text(t.trim().to_string()));
                        }
                    }
                    _ => (),
                },
                Event::Window {
                    win_event: WindowEvent::SizeChanged(w, h),
                    ..
                } => scale = (W as f32 / w as f32, H as f32 / h as f32),
                _ => (),
            }
        }
        pad.tick(&sdl, window.has_input_focus(), &mut ui);
        if pad.take_back() {
            app.go_back(&mut ui);
        }
        ui.route_input();
        if !app.status.is_empty()
            && app.child.is_none()
            && app.status_at.elapsed() > Duration::from_secs(12)
        {
            app.status.clear();
        }
        crash::test_hook();
        app.draw(&mut ui);
        pad.draw(&mut ui);
        // A drop the page did not take (the setup guide takes its own).
        if let Some(f) = ui.dropped.take() {
            app.add_game(&f);
        }
        app.poll_add_game();
        if let Some(n) = ui.notice.take() {
            app.set_status(false, n);
        }
        if std::mem::take(&mut app.crash.raise) && window.is_minimized() {
            window.restore();
        }
        if let Some(t) = ui.copy.take() {
            // Tests write it to a file, so the player's clipboard is left alone.
            match std::env::var_os("TOUCHHLE_LAUNCHER_COPY_LOG") {
                Some(f) => {
                    let _ = fs::write(f, &t);
                }
                None => {
                    let _ = video.clipboard().set_clipboard_text(&t);
                }
            }
        }
        if app.mp.friends.take_alert() {
            let _ = window.flash(sdl2::video::FlashOperation::UntilFocused);
        }
        if app.links.take_alert() {
            // Not over a game that is being played.
            if app.child.is_some() {
                let _ = window.flash(sdl2::video::FlashOperation::UntilFocused);
            } else {
                if window.is_minimized() {
                    window.restore();
                }
                window.raise();
            }
        }
        if app.want_quit || app.updater.wants_restart() {
            app.settings.save(&app.base);
            window.hide();
            app.sync_finish();
            app.updater.restart();
            return;
        }
        if app.want_minimize {
            app.want_minimize = false;
            window.minimize();
        }
        if let Some(f) = &dump_file {
            ui.canvas.save_bmp(Path::new(f));
        }
        if let Ok(mut surface) = window.surface(&pump) {
            let pitch = surface.pitch() as usize;
            let (dw, dh) = (surface.width() as usize, surface.height() as usize);
            let src = ui.canvas.bytes();
            let row = W as usize * 4;
            if (dw, dh) == (W as usize, H as usize) {
                surface.with_lock_mut(|dst| {
                    for y in 0..H as usize {
                        dst[y * pitch..y * pitch + row]
                            .copy_from_slice(&src[y * row..(y + 1) * row]);
                    }
                });
            } else {
                // Launcher size other than 100%: resample (bilinear).
                let (sw, sh) = (W as usize, H as usize);
                surface.with_lock_mut(|dst| {
                    for y in 0..dh {
                        let fy = ((y as f32 + 0.5) * sh as f32 / dh as f32 - 0.5).max(0.0);
                        let y0 = (fy as usize).min(sh - 1);
                        let y1 = (y0 + 1).min(sh - 1);
                        let ty = fy - y0 as f32;
                        for x in 0..dw {
                            let fx = ((x as f32 + 0.5) * sw as f32 / dw as f32 - 0.5).max(0.0);
                            let x0 = (fx as usize).min(sw - 1);
                            let x1 = (x0 + 1).min(sw - 1);
                            let tx = fx - x0 as f32;
                            for k in 0..4 {
                                let p = |xx: usize, yy: usize| src[yy * row + xx * 4 + k] as f32;
                                let top = p(x0, y0) * (1.0 - tx) + p(x1, y0) * tx;
                                let bot = p(x0, y1) * (1.0 - tx) + p(x1, y1) * tx;
                                dst[y * pitch + x * 4 + k] = (top * (1.0 - ty) + bot * ty).round() as u8;
                            }
                        }
                    }
                });
            }
            let _ = surface.update_window();
        }
    }
}

/// A borderless window with rounded corners that drags by its top bar.
mod native {
    use super::{CLOSE_W, DRAG_H, H, W};
    use sdl2::sys as s;
    use std::os::raw::{c_int, c_void};

    unsafe extern "C" fn hit_test(
        _win: *mut s::SDL_Window,
        p: *const s::SDL_Point,
        _data: *mut c_void,
    ) -> s::SDL_HitTestResult {
        let (x, y) = unsafe { ((*p).x, (*p).y) };
        let (x, y) = (
            (x as f32 / super::ui_scale()) as i32,
            (y as f32 / super::ui_scale()) as i32,
        );
        // The top bar and the logo corner drag the window; the buttons at
        // the top right (Play, minimise, close) stay clickable.
        let buttons = x > W as i32 - CLOSE_W - 150;
        if (y < DRAG_H && !buttons) || (x < 200 && y < 80) {
            s::SDL_HitTestResult::SDL_HITTEST_DRAGGABLE
        } else {
            s::SDL_HitTestResult::SDL_HITTEST_NORMAL
        }
    }

    #[cfg(windows)]
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateRoundRectRgn(
            x1: c_int,
            y1: c_int,
            x2: c_int,
            y2: c_int,
            w: c_int,
            h: c_int,
        ) -> *mut c_void;
    }
    #[cfg(windows)]
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetWindowRgn(hwnd: *mut c_void, rgn: *mut c_void, redraw: c_int) -> c_int;
    }
    #[cfg(windows)]
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleA(name: *const u8) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    }
    #[cfg(windows)]
    #[repr(C)]
    struct AccentPolicy {
        state: u32,
        flags: u32,
        gradient: u32,
        animation: u32,
    }
    #[cfg(windows)]
    #[repr(C)]
    struct CompositionData {
        attrib: u32,
        data: *mut c_void,
        size: usize,
    }

    #[cfg(windows)]
    unsafe fn hwnd_of(window: &sdl2::video::Window) -> Option<*mut c_void> {
        let mut info: s::SDL_SysWMinfo = unsafe { std::mem::zeroed() };
        unsafe { s::SDL_GetVersion(&mut info.version) };
        if unsafe { s::SDL_GetWindowWMInfo(window.raw(), &mut info) } == s::SDL_bool::SDL_TRUE {
            // On Windows the union starts with the HWND.
            Some(unsafe { *(info.info.dummy.as_ptr() as *const *mut c_void) })
        } else {
            None
        }
    }

    /// Asks Windows to blur whatever is behind the window (acrylic). Where the
    /// launcher draws transparent pixels the blurred desktop shows through.
    /// Returns false where that isn't available.
    pub fn blur_behind(window: &sdl2::video::Window) -> bool {
        #[cfg(windows)]
        unsafe {
            let Some(hwnd) = hwnd_of(window) else {
                return false;
            };
            let mut policy = AccentPolicy {
                state: 4, // ACCENT_ENABLE_ACRYLICBLURBEHIND
                flags: 0,
                // AABBGGRR tint; nearly clear, the panels add their own colour.
                gradient: 0x10080706,
                animation: 0,
            };
            let mut data = CompositionData {
                attrib: 19, // WCA_ACCENT_POLICY
                data: &mut policy as *mut _ as *mut c_void,
                size: std::mem::size_of::<AccentPolicy>(),
            };
            // Not in the import library: look it up at run time.
            let f = GetProcAddress(
                GetModuleHandleA(b"user32.dll\0".as_ptr()),
                b"SetWindowCompositionAttribute\0".as_ptr(),
            );
            if f.is_null() {
                return false;
            }
            let f: unsafe extern "system" fn(*mut c_void, *mut CompositionData) -> c_int =
                std::mem::transmute(f);
            f(hwnd, &mut data) != 0
        }
        #[cfg(not(windows))]
        {
            let _ = window;
            false
        }
    }

    pub fn menu_window(window: &mut sdl2::video::Window) {
        unsafe {
            s::SDL_SetWindowHitTest(window.raw(), Some(hit_test), std::ptr::null_mut());
        }
        #[cfg(windows)]
        unsafe {
            if let Some(hwnd) = hwnd_of(window) {
                let (w, h) = window.size();
                let _ = (W, H);
                // Round the window to match the panel's corners.
                let r = (2.0 * super::PANEL_R as f32 * super::ui_scale()) as i32;
                let rgn = CreateRoundRectRgn(0, 0, w as c_int + 1, h as c_int + 1, r, r);
                SetWindowRgn(hwnd, rgn, 1);
            }
        }
    }
}

#[cfg(test)]
mod display_tests {
    use super::*;

    #[test]
    fn display_choice_and_old_settings() {
        let dir = std::env::temp_dir().join(format!("thle-display-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = Settings::path(&dir);
        // A new install: full screen, stretched.
        let _ = fs::remove_file(&f);
        let s = Settings::load(&dir);
        assert_eq!((s.fullscreen, s.stretch, s.display_mode()), (true, true, 0));
        // ...on the launcher's monitor; an older file keeps its monitor.
        assert_eq!(s.display, -1);
        fs::write(&f, "display=0\n").unwrap();
        assert_eq!(Settings::load(&dir).display, 0);
        // An older file keeps what it had.
        fs::write(&f, "fullscreen=0\nstretch=0\n").unwrap();
        assert_eq!(Settings::load(&dir).display_mode(), 2);
        fs::write(&f, "fullscreen=1\nstretch=0\n").unwrap();
        assert_eq!(Settings::load(&dir).display_mode(), 1);
        // A window that was set to stretch keeps stretching.
        fs::write(&f, "fullscreen=0\nstretch=1\n").unwrap();
        let mut s = Settings::load(&dir);
        assert!(s.stretch && s.display_mode() == 2);
        // Each choice saves and loads back.
        for m in 0..3 {
            s.set_display_mode(m);
            s.save(&dir);
            assert_eq!(Settings::load(&dir).display_mode(), m);
        }
        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod original_mode_tests {
    use super::*;

    #[test]
    fn turns_extras_off_for_the_run_only() {
        let mut s = Settings::default();
        (s.unlimited_money, s.fake_friends, s.art_2017) = (true, true, true);
        (s.offline_fix, s.local_server, s.no_ads) = (false, false, false);
        (s.fps_level, s.render_scale, s.volume) = (3, 3, [40, 50, 60]);
        assert!(s.for_play().affects_progress());
        s.original = true;
        let p = s.for_play();
        assert!(!p.affects_progress() && !p.fake_friends && !p.art_2017 && !p.skip_intro);
        assert_eq!((p.extras.get("wave_preview"), s.extras.get("wave_preview")), (0, 1));
        assert!(p.offline_fix && p.local_server && p.no_ads);
        assert_eq!((p.fps_level, p.texture_upscale.as_str()), (0, "off"));
        assert_eq!((p.render_scale, p.volume), (3, [40, 50, 60]));
        // The player's own choices are untouched.
        assert!(s.unlimited_money && !s.offline_fix && s.fps_level == 3);
    }
}
