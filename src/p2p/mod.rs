//! Peer-to-peer multiplayer for Spice Bandits HD 1.14. The game's room
//! server (on-5.com) is gone, so one player hosts: their emulator runs a
//! small room server ([room]) and the others connect to it over TCP
//! ([net], [proto]). The game keeps talking to "its server" as before;
//! [game] catches those requests and feeds the answers and events back in
//! the way the game's own demo mode does (`-[O5Player processResponse:]`).
//!
//! Turned on by the launcher through the environment:
//! - `TOUCHHLE_MP_HOST=<port>`: host a game.
//! - `TOUCHHLE_MP_JOIN=<address>`: join one (`host`, `host:port`, `[v6]:port`).
//! - `TOUCHHLE_MP_LEGIT_ONLY=1`: as host, refuse players with edited saves.
//! - `TOUCHHLE_NET_STATS=0..3`: connection panel (off, simple, detailed, full).
//! - `TOUCHHLE_MP_NAME=<name>`: name shown to others (else the game's name).
//! - `TOUCHHLE_SPECTATORS=1`: as host, let others watch.
//! - `TOUCHHLE_MP_WATCH=1`: only watch the game being joined (see [watch]).
//! - `TOUCHHLE_REPLAY=<file>`: watch a replay.
//! - `TOUCHHLE_REPLAYS=1`: record levels as replays (see [record]).
//! - `TOUCHHLE_MP_SMOOTH=0`: the original game's enemy movement (see [enemies]).

pub mod competition;
pub mod enemies;
pub mod game;
pub mod legit;
pub mod net;
pub mod overlay;
pub mod proto;
pub mod record;
pub mod replay;
pub mod room;
pub mod stats;
pub mod watch;

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

static ACTIVE: AtomicBool = AtomicBool::new(false);

/// True when this run hosts or joins a multiplayer game.
pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Role {
    Host { port: u16 },
    Client { host: String, port: u16 },
    /// Nobody else: a replay plays (see [watch]).
    Replay,
}

/// Connection panel detail level (cycled in game with F2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Detail {
    Off,
    Simple,
    Detailed,
    Full,
}

impl Detail {
    pub fn from_index(i: u8) -> Detail {
        match i {
            1 => Detail::Simple,
            2 => Detail::Detailed,
            3 => Detail::Full,
            _ => Detail::Off,
        }
    }
    pub fn next(self) -> Detail {
        match self {
            Detail::Off => Detail::Simple,
            Detail::Simple => Detail::Detailed,
            Detail::Detailed => Detail::Full,
            Detail::Full => Detail::Off,
        }
    }
}

/// A snapshot of the connection for the in-game panel.
#[derive(Clone, Debug, Default)]
pub struct NetStats {
    pub host: bool,
    /// "Connecting", "Connected", "Hosting", "Reconnecting", "Disconnected", ...
    pub state: String,
    pub protocol: u32,
    pub build: String,
    /// Round trip to the host (client), or the worst player (host), in ms.
    pub ping: Option<f32>,
    pub ping_avg: Option<f32>,
    pub jitter: Option<f32>,
    /// Recent round trips, oldest first.
    pub history: Vec<f32>,
    /// Pings that got no answer, in percent.
    pub loss: f32,
    pub bytes_in: f32,
    pub bytes_out: f32,
    pub msgs_in: f32,
    pub msgs_out: f32,
    /// Seconds since the last game sync (snapshot) went out or came in.
    pub sync_age: Option<f32>,
    pub syncs: u32,
    pub sync_failures: u32,
    /// Desyncs found (by the checks, or by the game itself).
    pub desyncs: u32,
    /// Of those, how many a correction put right.
    pub repaired: u32,
    /// Seconds since the last correction landed.
    pub last_resync: Option<f32>,
    /// (name, slot, ping ms, unedited save) of each player.
    pub players: Vec<(String, u8, Option<f32>, bool)>,
}

/// Next connection panel level (Off, Simple, Detailed, Full); bound to F2
/// by default in the hotkeys.
pub fn cycle_net_stats() {
    overlay::cycle();
}

/// The connection right now, or None when not playing online.
pub fn net_stats() -> Option<NetStats> {
    if !active() {
        return None;
    }
    game::stats_snapshot()
}

/// Newest ping in ms while in a multiplayer game, else None. Lock-free, so
/// it is cheap enough to call every frame (the watermark bar uses it).
pub fn current_ping_ms() -> Option<u32> {
    if !active() || !game::in_game() {
        return None;
    }
    match stats::LAST_PING.load(Ordering::Relaxed) {
        u32::MAX => None,
        ms => Some(ms),
    }
}

/// The host's address while in an online game ("hosting :port" for a host).
pub fn current_address() -> Option<String> {
    if !active() || !game::in_game() {
        return None;
    }
    game::address()
}

/// Where the game's save lives, relative to the working folder.
pub fn sandbox_dir() -> PathBuf {
    crate::paths::user_data_base_path()
        .join(crate::paths::SANDBOX_DIR)
        .join("com.chillingo.spicepirateshd")
}

/// Status file the launcher's troubleshooter reads after a session.
pub fn status_file() -> PathBuf {
    crate::paths::user_data_base_path().join("touchHLE_multiplayer_status.txt")
}

pub(crate) fn write_status(state: &str, code: &str, msg: &str) {
    let text = format!(
        "state={}\ncode={}\nmsg={}\nbuild={}\nprotocol={}\n",
        state,
        code,
        msg.replace('\n', " "),
        proto::build_id(),
        proto::PROTOCOL
    );
    let _ = std::fs::write(status_file(), text);
}

/// Reads the environment and starts hosting or joining. Called once at
/// startup, before the app runs, with the app's IPA or .app path.
pub fn start(bundle_path: &Path) {
    let mut replay = None;
    let role = if let Some(file) = std::env::var_os("TOUCHHLE_REPLAY") {
        match replay::read(Path::new(&file)) {
            Ok(r) => replay = Some(r),
            Err(e) => {
                log!("Replays: {}", e);
                game::show_later(&e);
                return;
            }
        }
        Role::Replay
    } else if let Ok(port) = std::env::var("TOUCHHLE_MP_HOST") {
        Role::Host {
            port: port.trim().parse().unwrap_or(proto::DEFAULT_PORT),
        }
    } else if let Ok(addr) = std::env::var("TOUCHHLE_MP_JOIN") {
        match proto::parse_address(&addr) {
            Some((host, port)) => Role::Client { host, port },
            None => {
                log!("Multiplayer: can't read the address {:?}", addr);
                write_status("error", "address", "The host address could not be read.");
                return;
            }
        }
    } else {
        overlay::set_detail(Detail::Off);
        return;
    };
    let detail = std::env::var("TOUCHHLE_NET_STATS")
        .ok()
        .and_then(|v| v.trim().parse::<u8>().ok())
        .unwrap_or(0);
    overlay::set_detail(Detail::from_index(detail));
    let ipa = if bundle_path.is_file() {
        proto::sha1_file(bundle_path).unwrap_or_default()
    } else {
        String::new()
    };
    let legit = !legit::is_marked(&sandbox_dir());
    let legit_only = std::env::var("TOUCHHLE_MP_LEGIT_ONLY").is_ok_and(|v| v == "1");
    let name = std::env::var("TOUCHHLE_MP_NAME").ok().filter(|n| !n.trim().is_empty());
    log!(
        "Multiplayer: {:?}, build {}, IPA SHA-1 {}{}, save {}",
        role,
        proto::build_id(),
        ipa,
        if ipa == proto::STOCK_IPA_SHA1 { " (stock 1.14)" } else { "" },
        if legit { "unedited" } else { "edited" }
    );
    let watch = std::env::var("TOUCHHLE_MP_WATCH").is_ok_and(|v| v == "1");
    match role {
        Role::Client { .. } if watch => watch::begin(false),
        Role::Replay => watch::begin(true),
        _ => {}
    }
    match game::Session::start(role, ipa, legit, legit_only, name) {
        Ok(()) => {
            if let Some(replay) = replay {
                game::play_replay(replay);
            }
            ACTIVE.store(true, Ordering::Relaxed);
            // The frame-rate watermark shows our ping and the host's address.
            crate::perf_overlay::set_ping_source(current_ping_ms);
            crate::perf_overlay::set_address_source(current_address);
        }
        Err(e) => {
            log!("Multiplayer: {}", e);
            game::show_later(&e);
        }
    }
}

/// Plain number from a JSON value that may be a string.
pub(crate) fn int(v: &Value) -> i64 {
    match v {
        Value::Number(n) => n.as_i64().unwrap_or(n.as_f64().unwrap_or(0.0) as i64),
        Value::String(s) => s.trim().parse::<f64>().map_or(0, |f| f as i64),
        Value::Bool(b) => *b as i64,
        _ => 0,
    }
}

/// Taps the multiplayer code wants made on the game screen (fractions of the
/// visible screen); the window takes one at a time.
pub(crate) static TAPS: std::sync::Mutex<std::collections::VecDeque<(f32, f32, bool)>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());

/// The next scripted touch (x, y, down), if any; the window takes one per
/// poll, so a tap's down and up land in different frames.
pub fn take_tap() -> Option<(f32, f32, bool)> {
    if !ACTIVE.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    TAPS.lock().ok()?.pop_front()
}
