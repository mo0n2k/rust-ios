//! Sockets for multiplayer: one reader and one writer thread per
//! connection, feeding a channel the emulator's main thread drains between
//! frames (the game itself is only ever touched from the main thread).
//! Pings are answered straight from the reader thread so latency figures
//! don't include frame time.

use super::proto::{self, DISCOVERY_ASK, DISCOVERY_PORT};
use super::stats;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{self, BufReader, BufWriter};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub enum NetEvent {
    Connected { id: u32, peer: SocketAddr },
    Msg { id: u32, msg: Value },
    Closed { id: u32, why: String },
}

struct Conn {
    tx: Sender<Vec<u8>>,
    stream: TcpStream,
}

pub struct Net {
    pub rx: Receiver<NetEvent>,
    events: Sender<NetEvent>,
    conns: Arc<Mutex<HashMap<u32, Conn>>>,
    /// What LAN discovery answers (host only).
    pub beacon: Arc<Mutex<Value>>,
}

/// Milliseconds on a monotonic clock shared by both threads here.
pub fn now_ms() -> f64 {
    use std::sync::OnceLock;
    use std::time::Instant;
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
}

fn test_delay() -> Option<(f64, f64)> {
    let v = std::env::var("TOUCHHLE_MP_TEST_DELAY").ok()?;
    let (base, jitter) = v.split_once(',')?;
    Some((base.parse().ok()?, jitter.parse().ok()?))
}

fn start_conn(
    id: u32,
    stream: TcpStream,
    events: Sender<NetEvent>,
    conns: Arc<Mutex<HashMap<u32, Conn>>>,
) -> io::Result<()> {
    let _ = stream.set_nodelay(true);
    let peer = stream.peer_addr()?;
    let (tx, wrx) = channel::<Vec<u8>>();
    let mut writer = BufWriter::new(stream.try_clone()?);
    std::thread::Builder::new()
        .name(format!("mp-write-{id}"))
        .spawn(move || {
            use std::io::Write;
            while let Ok(buf) = wrx.recv() {
                // Test aid: TOUCHHLE_MP_TEST_DELAY=60,40 holds each message
                // back 60 ms plus up to 40 ms, like a slower network.
                if let Some((base, jitter)) = test_delay() {
                    let wait = base + jitter * now_ms().fract();
                    std::thread::sleep(Duration::from_secs_f64(wait / 1000.0));
                }
                if writer.write_all(&buf).and_then(|_| writer.flush()).is_err() {
                    break;
                }
                stats::sent(buf.len());
            }
        })?;
    let reader_stream = stream.try_clone()?;
    conns.lock().unwrap().insert(id, Conn { tx: tx.clone(), stream });
    let _ = events.send(NetEvent::Connected { id, peer });
    std::thread::Builder::new()
        .name(format!("mp-read-{id}"))
        .spawn(move || {
            let mut reader = BufReader::new(reader_stream);
            let why = loop {
                match proto::read_frame(&mut reader) {
                    Ok((msg, n)) => {
                        stats::received(n);
                        if msg["t"] == "ping" {
                            let pong = json!({"t": "pong", "n": msg["n"], "t0": msg["t0"]});
                            let _ = tx.send(proto::encode(&pong));
                            continue;
                        }
                        if msg["t"] == "pong" {
                            let t0 = msg["t0"].as_f64().unwrap_or(0.0);
                            stats::pong(id, msg["n"].as_u64().unwrap_or(0), now_ms() - t0);
                            continue;
                        }
                        if events.send(NetEvent::Msg { id, msg }).is_err() {
                            break "closed".to_string();
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                        break "the other side closed the connection".to_string()
                    }
                    Err(e) => break e.to_string(),
                }
            };
            conns.lock().unwrap().remove(&id);
            let _ = events.send(NetEvent::Closed { id, why });
        })?;
    Ok(())
}

impl Net {
    /// Connected to nobody.
    pub fn empty() -> Net {
        let (events, rx) = channel();
        Net {
            rx,
            events,
            conns: Arc::new(Mutex::new(HashMap::new())),
            beacon: Arc::new(Mutex::new(Value::Null)),
        }
    }

    /// Listens for players on `port` (all interfaces, IPv4 and, where it
    /// works, IPv6), and answers LAN discovery.
    pub fn host(port: u16) -> io::Result<Net> {
        let net = Net::empty();
        let v4 = TcpListener::bind((listen_ip(), port))?;
        let mut listeners = vec![v4];
        if !local_only() {
            if let Ok(v6) = TcpListener::bind(("::", port)) {
                listeners.push(v6);
            }
        }
        let next = Arc::new(std::sync::atomic::AtomicU32::new(1));
        for l in listeners {
            let events = net.events.clone();
            let conns = net.conns.clone();
            let next = next.clone();
            std::thread::Builder::new().name("mp-accept".into()).spawn(move || {
                for stream in l.incoming() {
                    let Ok(stream) = stream else { continue };
                    let id = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let _ = start_conn(id, stream, events.clone(), conns.clone());
                }
            })?;
        }
        let beacon = net.beacon.clone();
        if let Ok(udp) = UdpSocket::bind((listen_ip(), DISCOVERY_PORT)) {
            std::thread::Builder::new().name("mp-discovery".into()).spawn(move || {
                let mut buf = [0u8; 256];
                loop {
                    let Ok((n, from)) = udp.recv_from(&mut buf) else { continue };
                    if &buf[..n] != DISCOVERY_ASK {
                        continue;
                    }
                    let info = beacon.lock().unwrap().clone();
                    if info.is_null() {
                        continue;
                    }
                    let _ = udp.send_to(&serde_json::to_vec(&info).unwrap_or_default(), from);
                }
            })?;
        }
        Ok(net)
    }

    /// Connects to a host in the background; its connection gets id 0.
    pub fn join(host: String, port: u16) -> Net {
        let net = Net::empty();
        net.connect(host, port);
        net
    }

    /// (Re)connects to the host as connection 0.
    pub fn connect(&self, host: String, port: u16) {
        let events = self.events.clone();
        let conns = self.conns.clone();
        let _ = std::thread::Builder::new().name("mp-connect".into()).spawn(move || {
            match proto::connect(&host, port, Duration::from_secs(8)) {
                Ok(s) => {
                    if let Err(e) = start_conn(0, s, events.clone(), conns) {
                        let _ = events.send(NetEvent::Closed { id: 0, why: e.to_string() });
                    }
                }
                Err(e) => {
                    let _ = events.send(NetEvent::Closed { id: 0, why: e.to_string() });
                }
            }
        });
    }

    pub fn send(&self, id: u32, msg: &Value) {
        if let Some(c) = self.conns.lock().unwrap().get(&id) {
            let _ = c.tx.send(proto::encode(msg));
            stats::count_out();
        }
    }

    pub fn close(&self, id: u32) {
        if let Some(c) = self.conns.lock().unwrap().remove(&id) {
            let _ = c.stream.shutdown(Shutdown::Both);
        }
    }

    /// Sends `msg` and closes the connection once it has gone out.
    pub fn send_and_close(&self, id: u32, msg: &Value) {
        let conn = self.conns.lock().unwrap().remove(&id);
        if let Some(c) = conn {
            let _ = c.tx.send(proto::encode(msg));
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(500));
                let _ = c.stream.shutdown(Shutdown::Both);
            });
        }
    }
}

/// Test runs set TOUCHHLE_LOCAL_ONLY=1: everything listens on 127.0.0.1 only,
/// so the firewall has nothing to ask about.
pub fn local_only() -> bool {
    cfg!(test) || std::env::var("TOUCHHLE_LOCAL_ONLY").is_ok_and(|v| v == "1")
}

/// The address every listener binds: all of this PC's, or only itself in
/// [local_only] mode.
pub fn listen_ip() -> std::net::Ipv4Addr {
    if local_only() {
        std::net::Ipv4Addr::LOCALHOST
    } else {
        std::net::Ipv4Addr::UNSPECIFIED
    }
}

/// Asks the LAN for hosts and collects answers for `wait`.
/// Returns (address, info) pairs; info is the host's beacon.
pub fn discover(wait: Duration) -> Vec<(SocketAddr, Value)> {
    let mut found: Vec<(SocketAddr, Value)> = Vec::new();
    let Ok(udp) = UdpSocket::bind((listen_ip(), 0)) else {
        return found;
    };
    if !local_only() {
        let _ = udp.set_broadcast(true);
        let _ = udp.send_to(DISCOVERY_ASK, ("255.255.255.255", DISCOVERY_PORT));
    }
    // Also this PC, for a host running on the same machine.
    let _ = udp.send_to(DISCOVERY_ASK, ("127.0.0.1", DISCOVERY_PORT));
    let start = std::time::Instant::now();
    let end = start + wait;
    let mut buf = [0u8; 2048];
    loop {
        let left = end.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            break;
        }
        let _ = udp.set_read_timeout(Some(left));
        let Ok((n, from)) = udp.recv_from(&mut buf) else { break };
        let Ok(mut info) = serde_json::from_slice::<Value>(&buf[..n]) else { continue };
        // Reply time, a rough ping for the server list.
        info["rtt"] = serde_json::json!(start.elapsed().as_secs_f64() * 1000.0);
        let port = info["port"].as_u64().unwrap_or(proto::DEFAULT_PORT as u64) as u16;
        let addr = SocketAddr::new(from.ip(), port);
        // The same host answers on loopback and on the LAN: keep one.
        let same = |a: &SocketAddr, i: &Value| i["id"] == info["id"] && a.port() == port;
        if let Some(i) = found.iter().position(|(a, i)| same(a, i)) {
            if found[i].0.ip().is_loopback() && !from.ip().is_loopback() {
                found[i] = (addr, info);
            }
            continue;
        }
        found.push((addr, info));
    }
    found
}
