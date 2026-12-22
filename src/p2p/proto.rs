//! Wire format of peer-to-peer multiplayer, shared by the emulator and the
//! launcher. Plain TCP; every message is a 4-byte big-endian length followed
//! by that many bytes of UTF-8 JSON (one object with a "t" field naming the
//! message). Nothing here depends on the platform, so Windows, macOS and
//! Linux builds talk to each other.
//!
//! Messages (client = a player who joined, host = the player hosting):
//! - client -> host `hello {proto, build, ipa, name, legit, profile}`
//! - host -> client `welcome {slot, host, build}` or `refuse {code, msg}`
//! - client -> host `req {module, params}`: a request the game sent to its
//!   (gone) server; the host's room server answers it.
//! - host -> client `evt {type, data}`: a server event, fed to the game.
//! - host -> client `resp {body}`: a server response (roomData/userData).
//! - both ways `ping {n, t}` / `pong {n, t}` for latency, `bye {msg}`.
//! - host -> client `info {msg}`: a message to show in the game.
//! - host -> client `peers {list}`: players and their pings, for the stats.
//!
//! Someone who only watches says so in `hello {.., watch: true}`. They get the
//! `resp` and `evt` messages the host's own game gets, and `over {}` when the
//! host leaves the level. All the host takes from them is that their lobby is
//! open and that their level is ready.

use serde_json::{json, Value};
use std::io::{self, Read, Write};

/// Bump when the messages or the room rules change incompatibly.
pub const PROTOCOL: u32 = 1;
/// Default TCP port for hosting.
pub const DEFAULT_PORT: u16 = 8518;
/// UDP port hosts answer LAN discovery on.
pub const DISCOVERY_PORT: u16 = 8519;
/// SHA-1 of the stock Spice Bandits HD 1.14 IPA.
pub const STOCK_IPA_SHA1: &str = "d9cb9ec934ca04db541ccf8d35927f7ed7013611";
/// Largest frame accepted (snapshots are a few KB; this is generous).
pub const MAX_FRAME: usize = 8 * 1024 * 1024;
/// UDP discovery request text.
pub const DISCOVERY_ASK: &[u8] = b"SPICE-BANDITS-MP?";

/// The emulator build both sides must share (git describe of the build).
pub fn build_id() -> &'static str {
    touchHLE_version::VERSION.trim()
}

pub fn encode(msg: &Value) -> Vec<u8> {
    let body = serde_json::to_vec(msg).unwrap_or_default();
    let mut buf = Vec::with_capacity(body.len() + 4);
    buf.extend_from_slice(&(body.len() as u32).to_be_bytes());
    buf.extend_from_slice(&body);
    buf
}

pub fn write_frame(w: &mut impl Write, msg: &Value) -> io::Result<usize> {
    let buf = encode(msg);
    w.write_all(&buf)?;
    w.flush()?;
    Ok(buf.len())
}

/// Reads one frame. Returns the message and its size on the wire.
pub fn read_frame(r: &mut impl Read) -> io::Result<(Value, usize)> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too large"));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body)?;
    let v: Value = serde_json::from_slice(&body)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if !v.is_object() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "not an object"));
    }
    Ok((v, len + 4))
}

/// Why a host turns a player away. The text is shown to the player.
#[derive(Debug, Clone, PartialEq)]
pub enum Refusal {
    Protocol { host: u32, you: u32 },
    Build { host: String, you: String },
    Ipa { host: String, you: String },
    Legit,
    Full,
    Started,
    NoWatching,
    WatchersFull,
}

impl Refusal {
    pub fn code(&self) -> &'static str {
        match self {
            Refusal::Protocol { .. } => "protocol",
            Refusal::Build { .. } => "build",
            Refusal::Ipa { .. } => "ipa",
            Refusal::Legit => "legit",
            Refusal::Full => "full",
            Refusal::Started => "started",
            Refusal::NoWatching => "no_watching",
            Refusal::WatchersFull => "watchers_full",
        }
    }
    pub fn message(&self) -> String {
        match self {
            Refusal::Protocol { host, you } => format!(
                "The host's multiplayer version is {host} and yours is {you}. {} needs to update: both players need the same touchHLE build.",
                if host > you { "You" } else { "The host" }
            ),
            Refusal::Build { host, you } => format!(
                "You and the host run different touchHLE builds (host {host}, you {you}). Both players need the same build: update with the launcher, or use the same release."
            ),
            Refusal::Ipa { host, you } => format!(
                "You and the host use different copies of the game (host {}, you {}). Both players need the stock Spice Bandits HD 1.14 IPA.",
                short(host),
                short(you)
            ),
            Refusal::Legit => "Sorry, this host only lets in players with unedited saves (Only legit players is on). Your save was changed by the save editor or a gameplay hack, so you can't join this game. Try another host.".to_string(),
            Refusal::Full => "This game is full.".to_string(),
            Refusal::Started => "This game has already started. Wait for the next one.".to_string(),
            Refusal::NoWatching => "This host does not let others watch.".to_string(),
            Refusal::WatchersFull => "Too many people are watching this game already.".to_string(),
        }
    }
    pub fn to_msg(&self) -> Value {
        json!({"t": "refuse", "code": self.code(), "msg": self.message()})
    }
}

fn short(sha: &str) -> String {
    if sha == STOCK_IPA_SHA1 {
        "stock 1.14".into()
    } else if sha.is_empty() {
        "unknown".into()
    } else {
        format!("SHA-1 {}...", &sha[..sha.len().min(8)])
    }
}

/// The checks a host runs on a hello. `legit_only`: refuse marked saves.
pub fn check_hello(hello: &Value, my_ipa: &str, legit_only: bool) -> Result<(), Refusal> {
    let proto = hello["proto"].as_u64().unwrap_or(0) as u32;
    if proto != PROTOCOL {
        return Err(Refusal::Protocol { host: PROTOCOL, you: proto });
    }
    let build = hello["build"].as_str().unwrap_or("");
    if build != build_id() {
        return Err(Refusal::Build { host: build_id().into(), you: build.into() });
    }
    let ipa = hello["ipa"].as_str().unwrap_or("");
    if ipa != my_ipa {
        return Err(Refusal::Ipa { host: my_ipa.into(), you: ipa.into() });
    }
    if legit_only && !hello["legit"].as_bool().unwrap_or(false) {
        return Err(Refusal::Legit);
    }
    Ok(())
}

/// SHA-1 of a file as lowercase hex.
pub fn sha1_file(path: &std::path::Path) -> io::Result<String> {
    use sha1::{Digest, Sha1};
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha1::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Parses "host", "host:port", "[v6]:port" into something to connect to.
pub fn parse_address(text: &str) -> Option<(String, u16)> {
    let t = text.trim().trim_start_matches("tcp://");
    if t.is_empty() {
        return None;
    }
    if let Some(rest) = t.strip_prefix('[') {
        let (h, p) = rest.split_once(']')?;
        let port = match p.strip_prefix(':') {
            Some(p) => p.parse().ok()?,
            None => DEFAULT_PORT,
        };
        return Some((h.to_string(), port));
    }
    match t.rsplit_once(':') {
        // More than one colon and no brackets: a bare IPv6 address.
        Some((h, _)) if h.contains(':') => Some((t.to_string(), DEFAULT_PORT)),
        Some((h, p)) => Some((h.to_string(), p.parse().ok()?)),
        None => Some((t.to_string(), DEFAULT_PORT)),
    }
}

/// Connects to "host:port" (names are resolved), trying every address.
pub fn connect(host: &str, port: u16, timeout: std::time::Duration) -> io::Result<std::net::TcpStream> {
    use std::net::ToSocketAddrs;
    let mut last = io::Error::new(io::ErrorKind::NotFound, "address not found");
    for addr in (host, port).to_socket_addrs()? {
        match std::net::TcpStream::connect_timeout(&addr, timeout) {
            Ok(s) => return Ok(s),
            Err(e) => last = e,
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip() {
        let mut buf = Vec::new();
        let msg = json!({"t": "evt", "type": "waveLaunched", "data": {}});
        let n = write_frame(&mut buf, &msg).unwrap();
        assert_eq!(n, buf.len());
        let (back, m) = read_frame(&mut &buf[..]).unwrap();
        assert_eq!(back, msg);
        assert_eq!(m, n);
    }

    #[test]
    fn hello_checks() {
        let ok = json!({"proto": PROTOCOL, "build": build_id(), "ipa": STOCK_IPA_SHA1, "legit": true});
        assert!(check_hello(&ok, STOCK_IPA_SHA1, true).is_ok());
        let mut old = ok.clone();
        old["proto"] = json!(0);
        assert_eq!(check_hello(&old, STOCK_IPA_SHA1, false).unwrap_err().code(), "protocol");
        let mut other = ok.clone();
        other["ipa"] = json!("abc");
        assert_eq!(check_hello(&other, STOCK_IPA_SHA1, false).unwrap_err().code(), "ipa");
        let mut marked = ok.clone();
        marked["legit"] = json!(false);
        assert!(check_hello(&marked, STOCK_IPA_SHA1, false).is_ok());
        assert_eq!(check_hello(&marked, STOCK_IPA_SHA1, true).unwrap_err(), Refusal::Legit);
    }

    #[test]
    fn addresses() {
        assert_eq!(parse_address("192.168.1.5"), Some(("192.168.1.5".into(), 8518)));
        assert_eq!(parse_address(" 1.2.3.4:9000 "), Some(("1.2.3.4".into(), 9000)));
        assert_eq!(parse_address("[::1]:7"), Some(("::1".into(), 7)));
        assert_eq!(parse_address("fe80::1"), Some(("fe80::1".into(), 8518)));
        assert_eq!(parse_address("example.org"), Some(("example.org".into(), 8518)));
        assert_eq!(parse_address("x:notaport"), None);
        assert_eq!(parse_address(""), None);
    }
}
