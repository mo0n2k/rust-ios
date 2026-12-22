//! Discord's local connection: a named pipe on Windows, a Unix socket
//! elsewhere. Each message is an opcode and a length (u32, little endian)
//! followed by JSON. After a handshake with the application ID, SET_ACTIVITY
//! sets or clears the status.
//!
//! Everything runs on a background thread that never makes the game wait.
//! Discord may be missing, start later, close, or answer nonsense: the thread
//! drops the connection and tries again later. What Discord says about the
//! user's account is ignored and never logged.

use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const HANDSHAKE: u32 = 0;
const FRAME: u32 = 1;
const CLOSE: u32 = 2;
const PING: u32 = 3;
const PONG: u32 = 4;
/// Longer messages are nonsense (real ones are a few KB).
const MAX_FRAME: usize = 64 * 1024;
/// Close code for an application ID Discord doesn't know.
const INVALID_CLIENT_ID: i64 = 4000;

/// The two text lines of the status.
#[derive(Clone, Debug, PartialEq)]
pub struct Activity {
    pub details: String,
    pub state: String,
}

impl Activity {
    pub fn menus() -> Activity {
        Activity {
            details: "In the menus".into(),
            state: String::new(),
        }
    }
}

pub struct Config {
    paths: Vec<PathBuf>,
    client_id: String,
    /// When the game started, in Unix seconds (Discord shows the time since).
    start: u64,
    /// Shortest time between two updates.
    gap: Duration,
    /// Wait before looking for Discord again.
    retry: Duration,
    /// Longest wait for any answer.
    answer: Duration,
    /// The game counts as stuck or crashed when [Client::set] isn't called
    /// for this long; the status is cleared until it is.
    stall: Duration,
    poll: Duration,
}

impl Config {
    pub fn new(paths: Vec<PathBuf>, client_id: &str, start: u64) -> Config {
        Config {
            paths,
            client_id: client_id.into(),
            start,
            gap: Duration::from_secs(15),
            retry: Duration::from_secs(15),
            answer: Duration::from_secs(10),
            stall: Duration::from_secs(30),
            poll: Duration::from_millis(250),
        }
    }
}

/// Where the Discord app may be listening.
#[cfg(windows)]
pub fn paths() -> Vec<PathBuf> {
    (0..10)
        .map(|i| format!(r"\\.\pipe\discord-ipc-{i}").into())
        .collect()
}

/// Where the Discord app may be listening, Flatpak and Snap included.
#[cfg(unix)]
pub fn paths() -> Vec<PathBuf> {
    let dirs = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .chain([PathBuf::from("/tmp")]);
    unix_paths(dirs)
}

#[cfg(any(unix, test))]
fn unix_paths(dirs: impl Iterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for dir in dirs {
        for sub in [
            "",
            "app/com.discordapp.Discord",
            "app/com.discordapp.DiscordCanary",
            "snap.discord",
            "snap.discord-canary",
        ] {
            for i in 0..10 {
                let path = dir.join(sub).join(format!("discord-ipc-{i}"));
                if !out.contains(&path) {
                    out.push(path);
                }
            }
        }
    }
    out
}

struct Shared {
    want: Option<Activity>,
    /// Last call of [Client::set].
    beat: Instant,
    quit: bool,
    done: bool,
}

type Link = Arc<(Mutex<Shared>, Condvar)>;

fn lock(sync: &Link) -> MutexGuard<'_, Shared> {
    sync.0.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Client(Link);

impl Client {
    pub fn start(cfg: Config) -> Option<Client> {
        let shared = Shared {
            want: None,
            beat: Instant::now(),
            quit: false,
            done: false,
        };
        let sync: Link = Arc::new((Mutex::new(shared), Condvar::new()));
        let worker = sync.clone();
        std::thread::Builder::new()
            .name("discord".into())
            .spawn(move || {
                run(&cfg, &worker);
                lock(&worker).done = true;
                worker.1.notify_all();
            })
            .ok()?;
        Some(Client(sync))
    }

    /// The status to show from now on.
    pub fn set(&self, activity: Activity) {
        let mut s = lock(&self.0);
        s.want = Some(activity);
        s.beat = Instant::now();
    }

    /// Clears the status and ends the thread, waiting `wait` at most.
    pub fn stop(&self, wait: Duration) {
        let mut s = lock(&self.0);
        s.quit = true;
        self.0 .1.notify_all();
        let _ = self.0 .1.wait_timeout_while(s, wait, |s| !s.done);
    }
}

/// Sleeps, or returns true at once when the game is closing.
fn sleep(sync: &Link, time: Duration) -> bool {
    match sync.1.wait_timeout_while(lock(sync), time, |s| !s.quit) {
        Ok((s, _)) => s.quit,
        Err(_) => true,
    }
}

enum End {
    /// The game is closing.
    Quit,
    /// Discord doesn't know the application ID: no use trying again.
    Refused,
    /// The connection is gone or useless. True if it had worked.
    Lost(bool),
}

fn run(cfg: &Config, sync: &Link) {
    let mut last_sent = None;
    loop {
        for path in &cfg.paths {
            if lock(sync).quit {
                return;
            }
            let Ok(conn) = Conn::open(path) else {
                continue;
            };
            match talk(cfg, sync, conn, &mut last_sent) {
                End::Quit => return,
                End::Refused => {
                    log!("Discord status: Discord doesn't know this application ID, giving up");
                    return;
                }
                End::Lost(true) => {
                    log!("Discord status: disconnected");
                    break;
                }
                End::Lost(false) => (),
            }
        }
        if sleep(sync, cfg.retry) {
            return;
        }
    }
}

fn activity_message(cfg: &Config, activity: Option<&Activity>, nonce: u64) -> Value {
    let activity = activity.map(|a| {
        let mut v = json!({
            "type": 0,
            "timestamps": {"start": cfg.start},
            "assets": {"large_image": "spice_launcher", "large_text": "Spice Launcher"},
            "instance": false,
        });
        // Discord refuses texts under 2 or over 128 characters.
        for (key, text) in [("details", &a.details), ("state", &a.state)] {
            if text.chars().count() >= 2 {
                v[key] = json!(text.chars().take(128).collect::<String>());
            }
        }
        v
    });
    json!({
        "cmd": "SET_ACTIVITY",
        "args": {"pid": std::process::id(), "activity": activity},
        "nonce": nonce.to_string(),
    })
}

/// One connection, from the handshake until it ends.
fn talk(cfg: &Config, sync: &Link, mut conn: Conn, last_sent: &mut Option<Instant>) -> End {
    let hello = json!({"v": 1, "client_id": cfg.client_id});
    if conn.send(HANDSHAKE, hello.to_string().as_bytes()).is_err() {
        return End::Lost(false);
    }
    // When the answer being waited for was asked.
    let mut waiting = Some(Instant::now());
    let mut ready = false;
    let mut shown: Option<Activity> = None;
    let mut nonce = 0;
    let mut buf = Vec::new();
    loop {
        let open = conn.receive(&mut buf).is_ok();
        loop {
            let (op, body) = match take_frame(&mut buf) {
                Ok(Some(f)) => f,
                Ok(None) => break,
                Err(()) => return End::Lost(ready),
            };
            match op {
                FRAME => {
                    let Ok(msg @ Value::Object(_)) = serde_json::from_slice(&body) else {
                        return End::Lost(ready);
                    };
                    if !ready && msg["evt"] == "READY" {
                        log!("Discord status: connected");
                        ready = true;
                        waiting = None;
                    } else if ready && msg["cmd"] == "SET_ACTIVITY" {
                        if msg["evt"] == "ERROR" {
                            log!(
                                "Discord status: update refused, code {}",
                                msg["data"]["code"].as_i64().unwrap_or(0)
                            );
                        }
                        waiting = None;
                    }
                }
                CLOSE => {
                    let msg: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                    return if msg["code"].as_i64() == Some(INVALID_CLIENT_ID) {
                        End::Refused
                    } else {
                        End::Lost(ready)
                    };
                }
                PING => {
                    if conn.send(PONG, &body).is_err() {
                        return End::Lost(ready);
                    }
                }
                PONG => (),
                _ => return End::Lost(ready),
            }
        }
        if !open || waiting.is_some_and(|t| t.elapsed() >= cfg.answer) {
            return End::Lost(ready);
        }
        let (quit, want) = {
            let s = lock(sync);
            let fresh = s.beat.elapsed() < cfg.stall;
            (s.quit, s.want.clone().filter(|_| fresh))
        };
        if quit {
            if shown.is_some() {
                let msg = activity_message(cfg, None, nonce + 1);
                let _ = conn.send(FRAME, msg.to_string().as_bytes());
            }
            return End::Quit;
        }
        if ready && want != shown && last_sent.is_none_or(|t| t.elapsed() >= cfg.gap) {
            nonce += 1;
            let msg = activity_message(cfg, want.as_ref(), nonce);
            *last_sent = Some(Instant::now());
            if conn.send(FRAME, msg.to_string().as_bytes()).is_err() {
                return End::Lost(ready);
            }
            shown = want;
            waiting = Some(Instant::now());
        }
        sleep(sync, cfg.poll);
    }
}

/// Takes the first whole message out of `buf`. Err: not a message at all.
fn take_frame(buf: &mut Vec<u8>) -> Result<Option<(u32, Vec<u8>)>, ()> {
    if buf.len() < 8 {
        return Ok(None);
    }
    let word = |i: usize| u32::from_le_bytes([buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]);
    let (op, len) = (word(0), word(4) as usize);
    if op > PONG || len > MAX_FRAME {
        return Err(());
    }
    if buf.len() < 8 + len {
        return Ok(None);
    }
    let body = buf[8..8 + len].to_vec();
    buf.drain(..8 + len);
    Ok(Some((op, body)))
}

#[cfg(windows)]
type Stream = std::fs::File;
#[cfg(unix)]
type Stream = std::os::unix::net::UnixStream;

struct Conn(Stream);

impl Conn {
    #[cfg(windows)]
    fn open(path: &std::path::Path) -> std::io::Result<Conn> {
        use std::os::windows::fs::OpenOptionsExt;
        const SECURITY_IDENTIFICATION: u32 = 0x1_0000;
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            // Whoever owns the pipe may not act in this user's name.
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(path)
            .map(Conn)
    }

    #[cfg(unix)]
    fn open(path: &std::path::Path) -> std::io::Result<Conn> {
        let stream = Stream::connect(path)?;
        stream.set_nonblocking(true)?;
        Ok(Conn(stream))
    }

    fn send(&mut self, op: u32, body: &[u8]) -> std::io::Result<()> {
        use std::io::Write;
        let mut msg = Vec::with_capacity(8 + body.len());
        msg.extend(op.to_le_bytes());
        msg.extend((body.len() as u32).to_le_bytes());
        msg.extend(body);
        self.0.write_all(&msg)
    }

    /// Adds what has arrived to `buf`, without waiting. Err: disconnected.
    #[cfg(windows)]
    fn receive(&mut self, buf: &mut Vec<u8>) -> std::io::Result<()> {
        use std::io::Read;
        use std::os::windows::io::AsRawHandle;
        // A read on a pipe waits for data (and holds up writes), so ask
        // first how much there is.
        let mut ready = 0u32;
        // SAFETY: the handle is open, and `ready` is the only output asked
        // for.
        let ok = unsafe {
            PeekNamedPipe(
                self.0.as_raw_handle(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut ready,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let old = buf.len();
        buf.resize(old + (ready as usize).min(MAX_FRAME), 0);
        self.0.read_exact(&mut buf[old..])
    }

    /// Adds what has arrived to `buf`, without waiting. Err: disconnected.
    #[cfg(unix)]
    fn receive(&mut self, buf: &mut Vec<u8>) -> std::io::Result<()> {
        use std::io::{ErrorKind, Read};
        let mut part = [0; 4096];
        while buf.len() <= MAX_FRAME {
            match self.0.read(&mut part) {
                Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                Ok(n) => buf.extend(&part[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => (),
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn PeekNamedPipe(
        pipe: *mut std::ffi::c_void,
        buffer: *mut std::ffi::c_void,
        size: u32,
        read: *mut u32,
        available: *mut u32,
        left: *mut u32,
    ) -> i32;
}

#[cfg(test)]
mod tests;
