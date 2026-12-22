/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The real friends list: who is around, who hosts, and invites, straight
//! between two launchers. There is no server. (The game's fake friends are
//! something else and share nothing with this.)
//!
//! **Identity.** Each player has an Ed25519 key pair (`ed25519-dalek`). A
//! friend code holds the public key and, if the player wants, an address.
//! The private key stays in its own file and is never sent, shown or logged.
//!
//! **One exchange**, over TCP, in frames with a 2-byte length (C connects to
//! L; each signature covers both fresh keys and both players' keys):
//! 1. C: the version and a key made for this connection, no name or code.
//! 2. L: a key made for this connection.
//!
//!    From here on it is JSON, encrypted and all of one size
//!    (`friends_crypto.rs`). Only the friend C means to call can read 3.
//! 3. C: `{from, to, sig}`. L hangs up unless `to` is its own key, `from` is
//!    a friend who isn't blocked, and the signature is right. Strangers and
//!    blocked people see the same hang-up.
//! 4. L: `{body, sig}`: its state (hosting? an invite?).
//! 5. C: `{body, sig}`: the same from the other side.
//!
//! Either side's connection carries both states, so two players hear from
//! each other when at least one can be reached. Someone on the path sees that
//! two PCs talk, but not whose they are, what they say, or who hosts. There is
//! no unencrypted way in: launchers from before this (version 1) are refused.
//!
//! **Finding friends at home**: a UDP question with a nonce; every launcher
//! with the list on answers with its port and a signature over the nonce.
//! Only someone who already has a player's code can tell whose it is.
//!
//! Nothing received can start, stop or change anything: the most a friend
//! can do is show an invite with two buttons.

use crate::friends_crypto::{Channel, Fresh, SEALED};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::io::{self, Read, Write};
use std::net::{
    IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};
use touchHLE::p2p::{net, proto};

const FILE: &str = "launcher_friends.txt";
const KEY_FILE: &str = "launcher_friends_key.txt";
/// TCP port of the friends list by default, and the UDP port for finding
/// friends on the home network. (Games use 8518 and 8519.)
pub const PORT: u16 = 8521;
/// Of friend codes, and of the messages.
const VERSION: u8 = 1;
const TALK_VERSION: u8 = 2;
const CODE_START: &str = "SPICE-";
const MAX_FRIENDS: usize = 100;
const MAX_NAME: usize = 24;
const MAX_ADDRESS: usize = 80;

/// How long one exchange may take.
const EXCHANGE_TIME: Duration = Duration::from_secs(3);
const CONNECT_TIME: Duration = Duration::from_secs(2);
/// Connections handled at once: in all, and from one address.
const MAX_CONNS: usize = 16;
const MAX_CONNS_PER_IP: usize = 4;
/// New connections allowed from one address, and from everyone, per window.
const RATE_WINDOW: Duration = Duration::from_secs(10);
const RATE_PER_IP: u32 = 20;
const RATE_TOTAL: u32 = 200;
/// Answers to "who is on this network?" per window.
const RATE_LAN: u32 = 50;

/// How often a friend is asked: while they answer, and while they don't.
const ASK_ONLINE: Duration = Duration::from_secs(8);
const ASK_AWAY: Duration = Duration::from_secs(30);
const LAN_EVERY: Duration = Duration::from_secs(10);
const HOST_EVERY: Duration = Duration::from_secs(3);
/// A friend not heard from for this long is no longer shown as online.
const STALE: Duration = Duration::from_secs(25);
const MAX_DIALS: usize = 8;

/// An invite is offered for this long.
const INVITE_LIFE: Duration = Duration::from_secs(120);
/// At most one invite from a friend per this long.
const INVITE_GAP: Duration = Duration::from_secs(30);
/// "Not now" keeps that friend's invites away for this long.
const NOT_NOW: Duration = Duration::from_secs(300);

const LAN_ASK: &[u8] = b"SPICE-FRIENDS-1?";
const LAN_ANSWER: &[u8] = b"SPICE-FRIENDS-1!";
/// The question is padded so an answer is never larger than what was asked.
const LAN_ASK_LEN: usize = 96;

pub type Key = [u8; 32];

// ---- friend codes ----

const B32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

fn b32(bytes: &[u8]) -> String {
    let mut out = String::new();
    let (mut acc, mut bits) = (0u32, 0);
    for &b in bytes {
        acc = acc << 8 | b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(B32[(acc >> bits) as usize & 31] as char);
        }
        acc &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(B32[(acc << (5 - bits)) as usize & 31] as char);
    }
    out
}

fn un_b32(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for c in text.bytes() {
        let v = B32.iter().position(|&b| b == c.to_ascii_uppercase())?;
        acc = acc << 5 | v as u32;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
        acc &= (1 << bits) - 1;
    }
    (acc == 0 && bits < 5).then_some(out)
}

/// Catches typing and copying mistakes. It is not what proves identity.
fn checksum(bytes: &[u8]) -> [u8; 4] {
    use sha1::{Digest, Sha1};
    let d = Sha1::digest(bytes);
    [d[0], d[1], d[2], d[3]]
}

/// A key that can really check signatures (not one of the weak points for
/// which anybody can make one).
fn usable_key(key: &Key) -> Option<VerifyingKey> {
    VerifyingKey::from_bytes(key).ok().filter(|k| !k.is_weak())
}

fn make_code(key: &Key, address: &str) -> String {
    let mut b = vec![VERSION];
    b.extend_from_slice(key);
    b.extend_from_slice(address.as_bytes());
    let sum = checksum(&b);
    b.extend_from_slice(&sum);
    format!("{CODE_START}{}", b32(&b))
}

/// Reads a friend code: the key and the address in it (may be empty).
pub fn read_code(text: &str) -> Result<(Key, String), &'static str> {
    const DAMAGED: &str = "This code is incomplete or changed. Ask for it again.";
    let t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let head = t.get(..CODE_START.len()).unwrap_or("");
    if !head.eq_ignore_ascii_case(CODE_START) {
        return Err("That is not a friend code. Codes start with SPICE-");
    }
    if t.len() > 400 {
        return Err(DAMAGED);
    }
    let b = un_b32(&t[head.len()..]).ok_or(DAMAGED)?;
    if b.len() < 1 + 32 + 4 {
        return Err(DAMAGED);
    }
    let (body, sum) = b.split_at(b.len() - 4);
    if checksum(body) != sum {
        return Err(DAMAGED);
    }
    if body[0] != VERSION {
        return Err("This code is from a different launcher version. Update both.");
    }
    let key: Key = body[1..33].try_into().unwrap();
    usable_key(&key).ok_or("This code has no valid key in it.")?;
    let address = std::str::from_utf8(&body[33..]).map_err(|_| DAMAGED)?;
    if !address.is_empty() {
        clean_address(address)?;
    }
    Ok((key, address.to_string()))
}

/// Checks an address someone typed or put in a code: `host` or `host:port`.
pub fn clean_address(text: &str) -> Result<String, &'static str> {
    let t = text.trim();
    let ok_chars = |c: char| c.is_ascii_alphanumeric() || ".-:[]".contains(c);
    match parse(t).filter(|_| t.len() <= MAX_ADDRESS && t.chars().all(ok_chars)) {
        None => Err("Use an IP or a name, like 203.0.113.7 or 203.0.113.7:8521"),
        // A code must not point the launcher at a PC's system services.
        Some((_, p)) if p < 1024 => Err("The port in the address must be 1024 or higher."),
        Some(_) => Ok(t.to_string()),
    }
}

/// `host[:port]`, with the friends port when none is given.
fn parse(text: &str) -> Option<(String, u16)> {
    let (host, port) = proto::parse_address(text)?;
    if host.contains(':') && host.parse::<Ipv6Addr>().is_err() {
        return None;
    }
    let has_port = text.ends_with(&format!(":{port}")) && text.parse::<Ipv6Addr>().is_err();
    Some((host, if has_port { port } else { PORT }))
}

pub fn clean_name(text: &str) -> String {
    let t: String = text.chars().filter(|c| !c.is_control()).collect();
    let t: String = t.trim().chars().take(MAX_NAME).collect();
    t.trim_end().to_string()
}

// ---- the list on disk ----

#[derive(Clone, Debug, PartialEq)]
pub struct Friend {
    pub name: String,
    pub key: Key,
    /// From their code. May be empty.
    pub address: String,
    /// Where they last answered.
    pub last: Option<SocketAddr>,
    pub blocked: bool,
}

/// Which address goes in the player's own code.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Share {
    Nothing,
    Home,
    Typed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub on: bool,
    pub port: u16,
    pub share: Share,
    /// The typed address for the code.
    pub address: String,
    pub friends: Vec<Friend>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            on: false,
            port: PORT,
            share: Share::Nothing,
            address: String::new(),
            friends: Vec::new(),
        }
    }
}

impl Config {
    pub fn load(base: &Path) -> Config {
        let mut c = Config::default();
        let text = fs::read_to_string(base.join(FILE)).unwrap_or_default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            match k {
                "on" => c.on = v == "1",
                "port" => c.port = v.parse().ok().filter(|&p| p >= 1024).unwrap_or(PORT),
                "share" => {
                    c.share = match v {
                        "home" => Share::Home,
                        "typed" => Share::Typed,
                        _ => Share::Nothing,
                    }
                }
                "address" => c.address = clean_address(v).unwrap_or_default(),
                "friend" => c.friends.extend(Config::read_friend(v)),
                _ => {}
            }
        }
        c
    }

    fn read_friend(v: &str) -> Option<Friend> {
        let p: Vec<&str> = v.split('\t').collect();
        let [name, key, address, last, blocked] = p[..] else {
            return None;
        };
        let key = Key::try_from(un_b32(key)?).ok()?;
        usable_key(&key)?;
        Some(Friend {
            name: clean_name(name),
            key,
            address: clean_address(address).unwrap_or_default(),
            last: last.parse().ok(),
            blocked: blocked == "1",
        })
    }

    pub fn save(&self, base: &Path) -> Result<(), String> {
        let share = match self.share {
            Share::Nothing => "nothing",
            Share::Home => "home",
            Share::Typed => "typed",
        };
        let mut t = format!(
            "on={}\nport={}\nshare={share}\naddress={}\n",
            self.on as u8, self.port, self.address
        );
        for f in &self.friends {
            let last = f.last.map(|a| a.to_string()).unwrap_or_default();
            t += &format!(
                "friend={}\t{}\t{}\t{last}\t{}\n",
                f.name,
                b32(&f.key),
                f.address,
                f.blocked as u8
            );
        }
        write_whole(&base.join(FILE), &t)
            .map_err(|e| format!("Could not save the friends list: {e}."))
    }

    /// Adds a friend from their code. Returns what happened.
    pub fn add(&mut self, me: &Key, code: &str, name: &str) -> Result<String, String> {
        let (key, address) = read_code(code)?;
        if key == *me {
            return Err("That is your own code. Send it to your friend.".into());
        }
        if let Some(f) = self.friends.iter_mut().find(|f| f.key == key) {
            if f.blocked {
                return Err(format!("This is {}, who is blocked.", f.name));
            }
            // The same person with a new address: keep the player's name.
            if !address.is_empty() && f.address != address {
                f.address = address;
                return Ok(format!("{}'s address is updated.", f.name));
            }
            return Err(format!("This code is already in your list: {}.", f.name));
        }
        let name = clean_name(name);
        if name.is_empty() {
            return Err("Give this friend a name first.".into());
        }
        self.name_free(&name, None)?;
        if self.friends.len() >= MAX_FRIENDS {
            return Err(format!("The list is full ({MAX_FRIENDS} friends)."));
        }
        let done = format!("{name} is added. They must add your code too.");
        self.friends.push(Friend {
            name,
            key,
            address,
            last: None,
            blocked: false,
        });
        Ok(done)
    }

    /// Two entries with one name would let a newcomer pass for an old friend.
    pub fn name_free(&self, name: &str, but: Option<&Key>) -> Result<(), String> {
        let name = name.to_lowercase();
        let mut others = self.friends.iter().filter(|f| Some(&f.key) != but);
        match others.find(|f| f.name.to_lowercase() == name) {
            Some(f) => Err(format!("You already have a {} with another code.", f.name)),
            None => Ok(()),
        }
    }
}

/// Writes through a temporary file, so a crash can't leave half a file. On
/// Unix only the player's own account can read it.
fn write_whole(path: &Path, text: &str) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    let _ = fs::remove_file(&tmp);
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    drop(f);
    fs::rename(&tmp, path)
}

fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).map_err(|_| io::Error::other("no random numbers"))?;
    Ok(b)
}

/// The player's key, made on first use. A damaged file is reported, never
/// replaced: a new key would make the player a stranger to their friends.
fn load_key(base: &Path) -> Result<SigningKey, String> {
    let path = base.join(KEY_FILE);
    match fs::read_to_string(&path) {
        Ok(t) => t
            .lines()
            .find_map(|l| l.strip_prefix("key="))
            .and_then(|v| un_b32(v.trim()))
            .and_then(|v| Key::try_from(v).ok())
            .map(|v| SigningKey::from_bytes(&v))
            .ok_or_else(|| format!("{KEY_FILE} is damaged. Delete it to start with a new code.")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let seed: Key = random().map_err(|e| format!("Could not make your key: {e}."))?;
            let text = format!(
                "Private: whoever has this file can pose as you to your friends. Never share it.\n\
                 key={}\n",
                b32(&seed)
            );
            write_whole(&path, &text).map_err(|e| format!("Could not save your key: {e}."))?;
            Ok(SigningKey::from_bytes(&seed))
        }
        Err(e) => Err(format!("Could not read {KEY_FILE}: {e}.")),
    }
}

/// Names, addresses and keys in the friends file, for the crash reporter to
/// take out of its reports.
#[allow(dead_code)]
pub fn private_words(base: &Path) -> Vec<String> {
    let c = Config::load(base);
    let mut out = vec![c.address];
    for f in c.friends {
        out.extend([f.name, f.address, b32(&f.key)]);
        out.extend(f.last.map(|a| a.ip().to_string()));
    }
    out.retain(|w| !w.is_empty());
    out
}

// ---- messages ----

fn bad(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

/// A connection with one deadline for everything, so a peer that sends a
/// byte now and then can't hold it open.
struct Link {
    s: TcpStream,
    end: Instant,
}

impl Link {
    fn new(s: TcpStream) -> io::Result<Link> {
        // Accepted sockets inherit "nonblocking" on some systems.
        s.set_nonblocking(false)?;
        let _ = s.set_nodelay(true);
        let end = Instant::now() + EXCHANGE_TIME;
        Ok(Link { s, end })
    }

    fn left(&self) -> io::Result<Duration> {
        let left = self.end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(left)
    }

    fn fill(&mut self, buf: &mut [u8]) -> io::Result<()> {
        let mut got = 0;
        while got < buf.len() {
            self.s.set_read_timeout(Some(self.left()?))?;
            match self.s.read(&mut buf[got..])? {
                0 => return Err(io::ErrorKind::UnexpectedEof.into()),
                n => got += n,
            }
        }
        Ok(())
    }

    /// Every message has a known size.
    fn get<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let mut len = [0u8; 2];
        self.fill(&mut len)?;
        if u16::from_be_bytes(len) as usize != N {
            return Err(bad("wrong size"));
        }
        let mut b = [0u8; N];
        self.fill(&mut b)?;
        Ok(b)
    }

    fn put(&mut self, body: &[u8]) -> io::Result<()> {
        let len = u16::try_from(body.len()).map_err(|_| bad("too long"))?;
        let mut b = len.to_be_bytes().to_vec();
        b.extend_from_slice(body);
        self.s.set_write_timeout(Some(self.left()?))?;
        self.s.write_all(&b)
    }

    /// The first message: the version and the caller's fresh key.
    fn put_hello(&mut self, key: &Key) -> io::Result<()> {
        self.put(&[&[TALK_VERSION], &key[..]].concat())
    }

    fn get_hello(&mut self) -> io::Result<Key> {
        let b: [u8; 33] = self.get()?;
        if b[0] != TALK_VERSION {
            return Err(bad("version"));
        }
        Ok(b[1..].try_into().unwrap())
    }

    fn get_sealed(&mut self, ch: &mut Channel) -> io::Result<Value> {
        let b = ch.open(&self.get::<SEALED>()?)?;
        serde_json::from_slice(&b).map_err(|_| bad("not JSON"))
    }

    fn put_sealed(&mut self, ch: &mut Channel, v: &Value) -> io::Result<()> {
        self.put(&ch.seal(&serde_json::to_vec(v)?)?)
    }
}

fn bytes<const N: usize>(v: &Value) -> io::Result<[u8; N]> {
    v.as_str()
        .filter(|s| s.len() <= 2 * N)
        .and_then(un_b32)
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| bad("bad field"))
}

const SIGNED: &[u8] = b"spice-launcher friends 2 ";

/// What a signature covers. `fresh` are the caller's and the listener's keys
/// for this connection. The role letter keeps one message from being
/// used as another; everything before `body` has a fixed length.
fn signed(role: u8, fresh: &[Key; 2], signer: &Key, other: &Key, body: &str) -> Vec<u8> {
    let mut m = SIGNED.to_vec();
    m.push(role);
    for part in [&fresh[0], &fresh[1], signer, other] {
        m.extend_from_slice(part);
    }
    m.extend_from_slice(body.as_bytes());
    m
}

/// The same for an answer to a question on the home network.
fn lan_signed(nonce: &[u8], port: [u8; 2]) -> Vec<u8> {
    let mut m = SIGNED.to_vec();
    m.push(b'D');
    m.extend_from_slice(nonce);
    m.extend_from_slice(&port);
    m
}

fn check(key: &Key, msg: &[u8], sig: &[u8; 64]) -> io::Result<()> {
    usable_key(key)
        .and_then(|k| k.verify_strict(msg, &Signature::from_bytes(sig)).ok())
        .ok_or_else(|| bad("wrong signature"))
}

/// A game a friend hosts.
#[derive(Clone, Debug, PartialEq)]
pub struct Hosted {
    pub port: u16,
    pub mode: Option<&'static str>,
    pub players: u64,
    pub max: u64,
    pub playing: bool,
    pub legit_only: bool,
    pub same_build: bool,
}

/// The other side's state. Only these checked values are kept, so nothing a
/// peer writes is ever shown as text.
#[derive(Clone, Debug, PartialEq)]
struct State {
    port: u16,
    hosted: Option<Hosted>,
    invite: u64,
}

fn read_state(body: &str, peer: IpAddr) -> io::Result<State> {
    let v: Value = serde_json::from_str(body).map_err(|_| bad("not JSON"))?;
    let port = |v: &Value| {
        let p = v.as_u64().filter(|p| (1024..=65535).contains(p))?;
        Some(p as u16)
    };
    // On a home network the address they answer on must be the one we see.
    // Otherwise someone is passing messages along to pose as their PC.
    if is_home(peer) && v["at"].as_str() != Some(&peer.to_string()) {
        return Err(bad("passed along"));
    }
    let h = &v["host"];
    let hosted = port(&h["port"]).map(|port| Hosted {
        port,
        mode: ["Cooperative", "Competition", "Camps"]
            .into_iter()
            .find(|m| h["mode"].as_str() == Some(m)),
        players: h["players"].as_u64().unwrap_or(0).min(99),
        max: h["max"].as_u64().unwrap_or(0).min(99),
        playing: h["playing"].as_bool().unwrap_or(false),
        legit_only: h["legit_only"].as_bool().unwrap_or(false),
        same_build: h["build"].as_str() == Some(proto::build_id())
            && h["proto"].as_u64() == Some(proto::PROTOCOL as u64),
    });
    let invite = v["invite"].as_u64().unwrap_or(0);
    Ok(State {
        port: port(&v["port"]).ok_or_else(|| bad("no port"))?,
        invite: if hosted.is_some() { invite } else { 0 },
        hosted,
    })
}

/// An address on the home network or this PC.
fn is_home(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() || v.is_loopback() || v.is_link_local(),
        IpAddr::V6(v) => {
            let s = v.segments()[0];
            v.is_loopback() || s & 0xfe00 == 0xfc00 || s & 0xffc0 == 0xfe80
        }
    }
}

// ---- the running service ----

/// What is known about a friend right now.
#[derive(Clone, Default)]
struct Live {
    /// When we last got through to them, and where.
    reached: Option<(SocketAddr, Instant)>,
    /// When they last got through to us.
    heard: Option<(IpAddr, Instant)>,
    hosted: Option<Hosted>,
    /// Where they are on this network, or where they called from.
    lan: Option<SocketAddr>,
    next: Option<Instant>,
    dialing: bool,
    tried: bool,
    last_invite: u64,
    quiet_until: Option<Instant>,
}

/// How a friend is shown.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Presence {
    Checking,
    /// No answer. That is all we know, so it is never called "offline".
    NoAnswer,
    Online,
    /// They reach us, but we can't reach them.
    OneWay,
}

#[derive(Clone)]
pub struct View {
    pub presence: Presence,
    pub ip: Option<IpAddr>,
    pub hosted: Option<Hosted>,
    /// Our invite to them, and whether it has arrived.
    pub invited: Option<bool>,
}

/// An invite to show.
#[derive(Clone)]
pub struct Invite {
    pub key: Key,
    pub name: String,
    pub ip: IpAddr,
    pub hosted: Hosted,
    at: Instant,
}

struct OutInvite {
    id: u64,
    at: Instant,
    arrived: bool,
}

struct Shared {
    config: Config,
    live: HashMap<Key, Live>,
    out: HashMap<Key, OutInvite>,
    invites: Vec<Invite>,
    /// The port of the game started to host, and when that was.
    host: Option<(u16, SystemTime)>,
    /// That game as friends are told about it, once it listens.
    hosting: Option<Value>,
}

/// Connection counting for the listener.
struct Gate {
    window: Instant,
    total: u32,
    seen: HashMap<IpAddr, u32>,
    open: HashMap<IpAddr, usize>,
}

impl Gate {
    fn new() -> Gate {
        Gate {
            window: Instant::now(),
            total: 0,
            seen: HashMap::new(),
            open: HashMap::new(),
        }
    }

    fn enter(&mut self, ip: IpAddr) -> bool {
        if self.window.elapsed() >= RATE_WINDOW {
            self.window = Instant::now();
            self.total = 0;
            self.seen.clear();
        }
        let n = self.seen.get(&ip).copied().unwrap_or(0);
        let here = self.open.get(&ip).copied().unwrap_or(0);
        // One address over its limit doesn't use up everybody's.
        if n >= RATE_PER_IP
            || here >= MAX_CONNS_PER_IP
            || self.total >= RATE_TOTAL
            || self.open.values().sum::<usize>() >= MAX_CONNS
        {
            return false;
        }
        self.total += 1;
        self.seen.insert(ip, n + 1);
        self.open.insert(ip, here + 1);
        true
    }

    fn leave(&mut self, ip: IpAddr) {
        if let Some(n) = self.open.get_mut(&ip) {
            *n -= 1;
            if *n == 0 {
                self.open.remove(&ip);
            }
        }
    }
}

struct Inner {
    base: PathBuf,
    key: SigningKey,
    me: Key,
    shared: Mutex<Shared>,
    gate: Mutex<Gate>,
    dials: AtomicUsize,
    stop: AtomicBool,
    /// Where questions to the home network go.
    lan: Vec<SocketAddr>,
    /// Where questions from it come in. (Launchers on one test PC can't
    /// share a port, so there it is the TCP port.)
    udp: SocketAddr,
}

/// The friends list while it is switched on. Dropping it stops everything.
pub struct Service {
    inner: Arc<Inner>,
}

impl Service {
    pub fn start(base: &Path, config: Config) -> Result<Service, String> {
        // Test runs stay on this PC, where TOUCHHLE_FRIENDS_LAN (ip:port,...)
        // stands in for the home network.
        let lan = net::local_only().then(|| {
            let v = std::env::var("TOUCHHLE_FRIENDS_LAN").unwrap_or_default();
            v.split(',').filter_map(|a| a.trim().parse().ok()).collect()
        });
        Service::start_at(base, config, lan)
    }

    fn start_at(
        base: &Path,
        config: Config,
        lan: Option<Vec<SocketAddr>>,
    ) -> Result<Service, String> {
        let key = load_key(base)?;
        let me = key.verifying_key().to_bytes();
        let ip = if lan.is_some() {
            Ipv4Addr::LOCALHOST
        } else {
            net::listen_ip()
        };
        let at = SocketAddr::from((ip, config.port));
        // A list that was just switched off needs a moment to let go.
        let mut tries = 0;
        let v4 = loop {
            match TcpListener::bind(at) {
                Ok(l) => break l,
                Err(_) if tries < 10 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(_) => {
                    return Err(format!(
                        "Port {} is in use, maybe by another launcher. Pick another port.",
                        at.port()
                    ))
                }
            }
        };
        let mut listeners = vec![v4];
        if lan.is_none() {
            // Where the system gives IPv6 its own socket (as for games).
            listeners.extend(TcpListener::bind((Ipv6Addr::UNSPECIFIED, at.port())));
        }
        let service = Service {
            inner: Arc::new(Inner {
                base: base.to_path_buf(),
                key,
                me,
                shared: Mutex::new(Shared {
                    config,
                    live: HashMap::new(),
                    out: HashMap::new(),
                    invites: Vec::new(),
                    host: None,
                    hosting: None,
                }),
                gate: Mutex::new(Gate::new()),
                dials: AtomicUsize::new(0),
                stop: AtomicBool::new(false),
                udp: (ip, if lan.is_some() { at.port() } else { PORT }).into(),
                lan: lan.unwrap_or_else(|| vec![(Ipv4Addr::BROADCAST, PORT).into()]),
            }),
        };
        let fail = |e: io::Error| format!("Could not start the friends list: {e}.");
        for l in listeners {
            l.set_nonblocking(true).map_err(fail)?;
            let i = service.inner.clone();
            spawn(move || i.accept(l)).map_err(fail)?;
        }
        let i = service.inner.clone();
        spawn(move || i.answer_lan()).map_err(fail)?;
        let i = service.inner.clone();
        spawn(move || i.run()).map_err(fail)?;
        Ok(service)
    }

    pub fn config(&self) -> Config {
        self.inner.lock().config.clone()
    }

    /// Changes the list and saves it. On an error nothing changes.
    pub fn edit<T>(&self, f: impl FnOnce(&mut Config) -> Result<T, String>) -> Result<T, String> {
        let mut s = self.inner.lock();
        let mut c = s.config.clone();
        let done = f(&mut c)?;
        c.save(&self.inner.base)?;
        s.config = c;
        // Removed and blocked people leave nothing on screen.
        let ok: Vec<Key> = allowed(&s.config).map(|f| f.key).collect();
        s.live.retain(|k, _| ok.contains(k));
        s.out.retain(|k, _| ok.contains(k));
        s.invites.retain(|i| ok.contains(&i.key));
        Ok(done)
    }

    /// Our own code, with `address` in it.
    pub fn code(&self, address: &str) -> String {
        make_code(&self.inner.me, address)
    }

    pub fn me(&self) -> Key {
        self.inner.me
    }

    pub fn view(&self, key: &Key) -> View {
        self.inner.lock().view(key)
    }

    pub fn check_now(&self) {
        for l in self.inner.lock().live.values_mut() {
            l.next = None;
        }
    }

    /// The port of the game just started to host, or None when none runs.
    pub fn set_host(&self, port: Option<u16>) {
        let mut s = self.inner.lock();
        if s.host.map(|h| h.0) != port {
            s.host = port.map(|p| (p, SystemTime::now()));
            s.set_hosting(None);
        }
    }

    /// Whether our own game is up, so friends can be invited.
    pub fn hosting(&self) -> bool {
        self.inner.lock().hosting.is_some()
    }

    pub fn invite(&self, key: &Key) {
        let Ok(id) = random::<8>() else { return };
        let mut s = self.inner.lock();
        if s.hosting.is_none() {
            return;
        }
        let out = OutInvite {
            id: u64::from_le_bytes(id) | 1, // 0 means no invite.
            at: Instant::now(),
            arrived: false,
        };
        s.out.insert(*key, out);
        s.live.entry(*key).or_default().next = None;
    }

    /// The invite to show now, if any.
    pub fn pending(&self) -> Option<Invite> {
        let mut s = self.inner.lock();
        s.invites.retain(|i| i.at.elapsed() < INVITE_LIFE);
        s.invites.first().cloned()
    }

    /// Takes an invite down. `not_now` keeps that friend quiet for a while.
    pub fn close_invite(&self, key: &Key, not_now: bool) {
        let mut s = self.inner.lock();
        s.invites.retain(|i| i.key != *key);
        if let Some(l) = s.live.get_mut(key).filter(|_| not_now) {
            l.quiet_until = Some(Instant::now() + NOT_NOW);
        }
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.inner.stop.store(true, Ordering::Relaxed);
    }
}

fn spawn(f: impl FnOnce() + Send + 'static) -> io::Result<()> {
    let t = std::thread::Builder::new().name("friends".into());
    t.spawn(f).map(|_| ())
}

/// The friends to talk to: everyone who isn't blocked.
fn allowed(c: &Config) -> impl Iterator<Item = &Friend> {
    c.friends.iter().filter(|f| !f.blocked)
}

impl Shared {
    fn view(&self, key: &Key) -> View {
        let l = self.live.get(key).cloned().unwrap_or_default();
        let reached = l.reached.filter(|(_, t)| t.elapsed() < STALE);
        let heard = l.heard.filter(|(_, t)| t.elapsed() < STALE);
        let presence = match (&reached, &heard) {
            (Some(_), _) => Presence::Online,
            (None, Some(_)) => Presence::OneWay,
            _ if !l.tried => Presence::Checking,
            _ => Presence::NoAnswer,
        };
        let ip = reached.map(|(a, _)| a.ip()).or(heard.map(|(ip, _)| ip));
        let out = self.out.get(key).filter(|o| o.at.elapsed() < INVITE_LIFE);
        View {
            presence,
            ip,
            hosted: l.hosted.filter(|_| ip.is_some()),
            invited: out.map(|o| o.arrived),
        }
    }

    fn set_hosting(&mut self, game: Option<Value>) {
        if self.hosting.is_some() != game.is_some() {
            if game.is_none() {
                self.out.clear();
            }
            // Friends who are around hear at once.
            for l in self.live.values_mut().filter(|l| l.reached.is_some()) {
                l.next = None;
            }
        }
        self.hosting = game;
    }

    /// What `key` is told, and the invite in it (0: none). `at` is the
    /// address of ours that this connection uses.
    fn state_for(&self, key: &Key, at: IpAddr) -> (String, u64) {
        let invite = self
            .out
            .get(key)
            .filter(|o| o.at.elapsed() < INVITE_LIFE && self.hosting.is_some())
            .map_or(0, |o| o.id);
        let body = json!({
            "port": self.config.port,
            "at": at.to_string(),
            "host": self.hosting,
            "invite": invite,
            "season": crate::season_page::public(),
        });
        (body.to_string(), invite)
    }

    fn arrived(&mut self, key: &Key, id: u64) {
        if let Some(o) = self.out.get_mut(key).filter(|o| o.id == id) {
            o.arrived = true;
        }
    }

    /// A friend's proven state came in from `ip`.
    fn heard(&mut self, key: &Key, ip: IpAddr, st: &State) {
        // They may have been removed or blocked while we talked.
        let Some(f) = allowed(&self.config).find(|f| f.key == *key) else {
            return;
        };
        let l = self.live.entry(*key).or_default();
        l.hosted = st.hosted.clone();
        let Some(h) = &st.hosted else {
            // No game any more: an invite to it goes too.
            self.invites.retain(|i| i.key != *key);
            return;
        };
        let now = Instant::now();
        if st.invite != 0 && st.invite != l.last_invite {
            l.last_invite = st.invite;
            if l.quiet_until.is_none_or(|t| now >= t) {
                l.quiet_until = Some(now + INVITE_GAP);
                self.invites.retain(|i| i.key != *key);
                self.invites.push(Invite {
                    key: *key,
                    name: f.name.clone(),
                    ip,
                    hosted: h.clone(),
                    at: now,
                });
            }
        } else if let Some(i) = self.invites.iter_mut().find(|i| i.key == *key) {
            i.hosted = h.clone();
        }
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn gate(&self) -> MutexGuard<'_, Gate> {
        self.gate.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn sign(&self, msg: &[u8]) -> [u8; 64] {
        self.key.sign(msg).to_bytes()
    }

    fn is_friend(&self, key: &Key) -> bool {
        allowed(&self.lock().config).any(|f| f.key == *key)
    }

    // ---- listening ----

    fn accept(self: Arc<Self>, l: TcpListener) {
        while !self.stopped() {
            let Ok((s, peer)) = l.accept() else {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            };
            let ip = peer.ip().to_canonical();
            if !self.gate().enter(ip) {
                continue; // Hangs up.
            }
            let i = self.clone();
            let started = spawn(move || {
                let _ = i.serve(s, ip);
                i.gate().leave(ip);
            });
            if started.is_err() {
                self.gate().leave(ip);
            }
        }
    }

    fn serve(&self, s: TcpStream, ip: IpAddr) -> io::Result<()> {
        let at = s.local_addr()?.ip().to_canonical();
        let mut link = Link::new(s)?;
        let theirs = link.get_hello()?;
        let mine = Fresh::new()?;
        let fresh = [theirs, mine.public];
        link.put(&mine.public)?;
        let mut ch = mine.answer(&theirs, &self.key)?;
        let who = link.get_sealed(&mut ch)?;
        let from: Key = bytes(&who["from"])?;
        if bytes::<32>(&who["to"])? != self.me || !self.is_friend(&from) {
            return Err(bad("stranger"));
        }
        let proof = signed(b'A', &fresh, &from, &self.me, "");
        check(&from, &proof, &bytes(&who["sig"])?)?;
        let (body, invite) = self.lock().state_for(&from, at);
        let sig = self.sign(&signed(b'L', &fresh, &self.me, &from, &body));
        link.put_sealed(&mut ch, &json!({"body": body, "sig": b32(&sig)}))?;
        let m = link.get_sealed(&mut ch)?;
        let st = self.read_body(&m, b'C', &fresh, &from, ip)?;
        let mut s = self.lock();
        if !allowed(&s.config).any(|f| f.key == from) {
            return Ok(());
        }
        s.arrived(&from, invite);
        let l = s.live.entry(from).or_default();
        l.heard = Some((ip, Instant::now()));
        // Try the way back to them soon, if it isn't open already.
        if l.reached.is_none() {
            l.lan = Some(SocketAddr::new(ip, st.port));
            l.next = None;
        }
        s.heard(&from, ip, &st);
        Ok(())
    }

    fn read_body(
        &self,
        m: &Value,
        role: u8,
        fresh: &[Key; 2],
        from: &Key,
        ip: IpAddr,
    ) -> io::Result<State> {
        let body = m["body"].as_str().ok_or_else(|| bad("no body"))?;
        let proof = signed(role, fresh, from, &self.me, body);
        check(from, &proof, &bytes(&m["sig"])?)?;
        let state = read_state(body, ip)?;
        crate::season_page::heard(from, body);
        Ok(state)
    }

    /// Answers launchers on the home network that look for their friends.
    fn answer_lan(&self) {
        // Another launcher on this PC may have the port. Without it, only
        // being found on the home network doesn't work.
        let udp = loop {
            match UdpSocket::bind(self.udp) {
                Ok(u) => break u,
                Err(_) if self.stopped() => return,
                Err(_) => std::thread::sleep(Duration::from_millis(500)),
            }
        };
        let _ = udp.set_read_timeout(Some(Duration::from_millis(500)));
        let mut buf = [0u8; 256];
        let (mut window, mut n) = (Instant::now(), 0);
        while !self.stopped() {
            let Ok((len, from)) = udp.recv_from(&mut buf) else {
                continue;
            };
            if window.elapsed() >= RATE_WINDOW {
                (window, n) = (Instant::now(), 0);
            }
            let asked = len == LAN_ASK_LEN && buf.starts_with(LAN_ASK);
            if !asked || n >= RATE_LAN || !is_home(from.ip()) {
                continue;
            }
            n += 1;
            let nonce = &buf[LAN_ASK.len()..LAN_ASK.len() + 32];
            let port = self.lock().config.port.to_be_bytes();
            let mut out = LAN_ANSWER.to_vec();
            out.extend_from_slice(&port);
            out.extend_from_slice(&self.sign(&lan_signed(nonce, port)));
            let _ = udp.send_to(&out, from);
        }
    }

    // ---- asking ----

    fn run(self: Arc<Self>) {
        let (mut asked, mut looked): (Option<Instant>, Option<Instant>) = (None, None);
        while !self.stopped() {
            if asked.is_none_or(|t| t.elapsed() >= LAN_EVERY) {
                asked = Some(Instant::now());
                let i = self.clone();
                let _ = spawn(move || {
                    let _ = i.ask_lan();
                });
            }
            let host = self.lock().host;
            if let Some((port, since)) =
                host.filter(|_| looked.is_none_or(|t| t.elapsed() >= HOST_EVERY))
            {
                let game = own_game(&self.base, port, since);
                let mut s = self.lock();
                if s.host == host {
                    s.set_hosting(game);
                }
                looked = Some(Instant::now());
            }
            for (key, to) in self.due() {
                self.dials.fetch_add(1, Ordering::Relaxed);
                let i = self.clone();
                let started = spawn(move || {
                    i.dial_all(&key, &to);
                    i.dials.fetch_sub(1, Ordering::Relaxed);
                });
                if started.is_err() {
                    self.dials.fetch_sub(1, Ordering::Relaxed);
                    self.lock().live.entry(key).or_default().dialing = false;
                }
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// Friends whose turn it is, with the places to try.
    fn due(&self) -> Vec<(Key, Vec<String>)> {
        let mut s = self.lock();
        let s = &mut *s;
        let now = Instant::now();
        let free = MAX_DIALS.saturating_sub(self.dials.load(Ordering::Relaxed));
        let mut out = Vec::new();
        for f in allowed(&s.config) {
            let l = s.live.entry(f.key).or_default();
            if out.len() >= free || l.dialing || l.next.is_some_and(|t| now < t) {
                continue;
            }
            let known = [l.reached.map(|r| r.0), l.lan, f.last];
            let mut to: Vec<String> = Vec::new();
            for a in known.into_iter().flatten().map(|a| a.to_string()) {
                if !to.contains(&a) {
                    to.push(a);
                }
            }
            if !f.address.is_empty() && !to.contains(&f.address) {
                to.push(f.address.clone());
            }
            l.dialing = true;
            out.push((f.key, to));
        }
        out
    }

    fn dial_all(&self, key: &Key, to: &[String]) {
        let started = Instant::now();
        let got = to.iter().find_map(|a| self.dial_one(key, a).ok());
        let mut s = self.lock();
        let s = &mut *s;
        let mut friends = s.config.friends.iter_mut();
        let Some(f) = friends.find(|f| f.key == *key && !f.blocked) else {
            s.live.remove(key);
            return;
        };
        let l = s.live.entry(*key).or_default();
        l.dialing = false;
        l.tried = true;
        // An invite made while we were talking goes out straight away.
        let newer = s.out.get(key).is_some_and(|o| o.at > started && !o.arrived);
        let wait = if got.is_some() { ASK_ONLINE } else { ASK_AWAY };
        l.next = (!newer).then(|| Instant::now() + wait);
        let Some((addr, st)) = got else {
            // The other launcher is gone, unless it calls us again.
            if l.reached.take().is_some() {
                l.heard = None;
            }
            if l.lan.is_some_and(|a| to.contains(&a.to_string())) {
                l.lan = None;
            }
            if l.heard.is_none() {
                l.hosted = None;
                s.invites.retain(|i| i.key != *key);
            }
            return;
        };
        l.reached = Some((addr, Instant::now()));
        if f.last != Some(addr) {
            f.last = Some(addr);
            let _ = s.config.save(&self.base);
        }
        s.heard(key, addr.ip(), &st);
    }

    fn dial_one(&self, key: &Key, to: &str) -> io::Result<(SocketAddr, State)> {
        let (host, port) = parse(to).ok_or_else(|| bad("address"))?;
        let mut last = io::ErrorKind::NotFound.into();
        // A name may have several addresses; a few are plenty.
        for a in (host.as_str(), port).to_socket_addrs()?.take(4) {
            if self.stopped() {
                break;
            }
            match self.dial(key, a) {
                Ok(st) => return Ok((SocketAddr::new(a.ip().to_canonical(), a.port()), st)),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn dial(&self, key: &Key, to: SocketAddr) -> io::Result<State> {
        let friend = usable_key(key).ok_or_else(|| bad("weak key"))?;
        let s = TcpStream::connect_timeout(&to, CONNECT_TIME)?;
        let at = s.local_addr()?.ip().to_canonical();
        let mut link = Link::new(s)?;
        let mine = Fresh::new()?;
        link.put_hello(&mine.public)?;
        let theirs: Key = link.get()?;
        let fresh = [mine.public, theirs];
        let mut ch = mine.call(&theirs, &friend)?;
        let sig = self.sign(&signed(b'A', &fresh, &self.me, key, ""));
        let who = json!({"from": b32(&self.me), "to": b32(key), "sig": b32(&sig)});
        link.put_sealed(&mut ch, &who)?;
        let m = link.get_sealed(&mut ch)?;
        let st = self.read_body(&m, b'L', &fresh, key, to.ip().to_canonical())?;
        if !self.is_friend(key) {
            return Err(bad("no longer a friend"));
        }
        let (body, invite) = self.lock().state_for(key, at);
        let sig = self.sign(&signed(b'C', &fresh, &self.me, key, &body));
        link.put_sealed(&mut ch, &json!({"body": body, "sig": b32(&sig)}))?;
        // A clean goodbye means they read it all.
        if invite != 0 {
            link.s.set_read_timeout(Some(link.left()?))?;
            if matches!(link.s.read(&mut [0u8; 1]), Ok(0)) {
                self.lock().arrived(key, invite);
            }
        }
        Ok(st)
    }

    /// Looks for friends on the home network.
    fn ask_lan(&self) -> io::Result<()> {
        let udp = UdpSocket::bind((self.udp.ip(), 0))?;
        let _ = udp.set_broadcast(true);
        let nonce: Key = random()?;
        let mut ask = LAN_ASK.to_vec();
        ask.extend_from_slice(&nonce);
        ask.resize(LAN_ASK_LEN, 0);
        for a in &self.lan {
            let _ = udp.send_to(&ask, a);
        }
        let friends: Vec<Key> = allowed(&self.lock().config).map(|f| f.key).collect();
        let end = Instant::now() + Duration::from_secs(1);
        let mut buf = [0u8; 128];
        // A flood of answers must not keep us busy.
        for _ in 0..64 {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            udp.set_read_timeout(Some(left))?;
            // Windows reports a closed port on another PC as an error here.
            let Ok((n, from)) = udp.recv_from(&mut buf) else {
                continue;
            };
            let head = LAN_ANSWER.len();
            if n != head + 2 + 64 || !buf.starts_with(LAN_ANSWER) {
                continue;
            }
            let port = [buf[head], buf[head + 1]];
            let sig: [u8; 64] = buf[head + 2..n].try_into().unwrap();
            let addr = SocketAddr::new(from.ip(), u16::from_be_bytes(port));
            if addr.port() < 1024 || !is_home(addr.ip()) {
                continue;
            }
            let msg = lan_signed(&nonce, port);
            let Some(key) = friends.iter().find(|k| check(k, &msg, &sig).is_ok()) else {
                continue;
            };
            let mut s = self.lock();
            let l = s.live.entry(*key).or_default();
            // Only a place to try: the exchange proves who is there.
            if l.reached.is_none() {
                l.next = None;
            }
            l.lan = Some(addr);
        }
        Ok(())
    }
}

/// Asks the game on this PC what it hosts on `port`. None until it listens.
/// `since`: when it was started (an older status file doesn't count).
fn own_game(base: &Path, port: u16, since: SystemTime) -> Option<Value> {
    let mut game = json!({"port": port, "proto": proto::PROTOCOL, "build": proto::build_id()});
    let beacon = || -> Option<Value> {
        let here = Ipv4Addr::LOCALHOST;
        let udp = UdpSocket::bind((here, 0)).ok()?;
        udp.set_read_timeout(Some(Duration::from_millis(300)))
            .ok()?;
        udp.send_to(proto::DISCOVERY_ASK, (here, proto::DISCOVERY_PORT))
            .ok()?;
        let mut buf = [0u8; 2048];
        let (n, _) = udp.recv_from(&mut buf).ok()?;
        let v: Value = serde_json::from_slice(&buf[..n]).ok()?;
        (v["port"].as_u64() == Some(port as u64)).then_some(v)
    };
    if let Some(v) = beacon() {
        for k in ["mode", "players", "max", "playing", "legit_only"] {
            game[k] = v[k].clone();
        }
        return Some(game);
    }
    // Another game may hold the discovery port: the status file still says
    // whether ours is hosting.
    let status = base.join("touchHLE_multiplayer_status.txt");
    let changed = fs::metadata(&status).and_then(|m| m.modified()).ok()?;
    let text = fs::read_to_string(&status).ok()?;
    (changed >= since && text.starts_with("state=hosting")).then_some(game)
}

#[cfg(test)]
#[path = "real_friends_tests.rs"]
mod tests;
