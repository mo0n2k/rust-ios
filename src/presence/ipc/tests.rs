//! Tests against a stand-in for the Discord app, on a pipe or socket of their
//! own. They never open Discord's real one.

use super::*;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU32, Ordering};

/// The stand-in: listens on its own path, one connection at a time.
struct Server {
    path: PathBuf,
    #[cfg(unix)]
    listener: std::os::unix::net::UnixListener,
}

fn new_path() -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let name = format!("spice-test-{}-{n}", std::process::id());
    if cfg!(windows) {
        format!(r"\\.\pipe\{name}").into()
    } else {
        std::env::temp_dir().join(name)
    }
}

#[cfg(unix)]
impl Server {
    fn new(path: PathBuf) -> Server {
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        Server { path, listener }
    }
    fn accept(&self) -> Stream {
        self.listener.accept().unwrap().0
    }
}

#[cfg(unix)]
impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn CreateNamedPipeW(
        name: *const u16,
        open_mode: u32,
        pipe_mode: u32,
        max_instances: u32,
        out_size: u32,
        in_size: u32,
        timeout: u32,
        security: *const std::ffi::c_void,
    ) -> *mut std::ffi::c_void;
    fn ConnectNamedPipe(pipe: *mut std::ffi::c_void, overlapped: *mut std::ffi::c_void) -> i32;
}

#[cfg(windows)]
impl Server {
    fn new(path: PathBuf) -> Server {
        Server { path }
    }
    fn accept(&self) -> Stream {
        use std::os::windows::ffi::OsStrExt;
        use std::os::windows::io::FromRawHandle;
        const PIPE_ACCESS_DUPLEX: u32 = 3;
        const ERROR_PIPE_CONNECTED: i32 = 535;
        let name: Vec<u16> = self.path.as_os_str().encode_wide().chain([0]).collect();
        let null = std::ptr::null_mut();
        // SAFETY: `name` ends in a zero, and the handle is checked before use.
        unsafe {
            let h = CreateNamedPipeW(name.as_ptr(), PIPE_ACCESS_DUPLEX, 0, 255, 64, 64, 0, null);
            assert!(h as isize != -1, "{}", std::io::Error::last_os_error());
            if ConnectNamedPipe(h, null) == 0 {
                let e = std::io::Error::last_os_error();
                assert_eq!(e.raw_os_error(), Some(ERROR_PIPE_CONNECTED), "{e}");
            }
            Stream::from_raw_handle(h)
        }
    }
}

fn frame(op: u32, body: &[u8]) -> Vec<u8> {
    let mut m = op.to_le_bytes().to_vec();
    m.extend((body.len() as u32).to_le_bytes());
    m.extend(body);
    m
}

/// None once the game has disconnected.
fn read_frame(s: &mut Stream) -> Option<(u32, Value)> {
    let mut head = [0; 8];
    s.read_exact(&mut head).ok()?;
    let len = u32::from_le_bytes(head[4..].try_into().unwrap());
    let mut body = vec![0; len as usize];
    s.read_exact(&mut body).ok()?;
    let op = u32::from_le_bytes(head[..4].try_into().unwrap());
    Some((op, serde_json::from_slice(&body).unwrap()))
}

const READY: &[u8] = br#"{"cmd":"DISPATCH","evt":"READY","data":{"v":1},"nonce":null}"#;

fn handshake(s: &mut Stream) {
    let hello = json!({"v": 1, "client_id": "42"});
    assert_eq!(read_frame(s), Some((HANDSHAKE, hello)));
    s.write_all(&frame(FRAME, READY)).unwrap();
}

/// The next SET_ACTIVITY's activity, answered as Discord does.
fn update(s: &mut Stream) -> Value {
    let (op, msg) = read_frame(s).unwrap();
    assert_eq!((op, &msg["cmd"]), (FRAME, &json!("SET_ACTIVITY")));
    assert_eq!(msg["args"]["pid"], std::process::id());
    let reply = json!({"cmd": "SET_ACTIVITY", "evt": null, "data": {}, "nonce": msg["nonce"]});
    // The game may have closed right after its last message.
    let _ = s.write_all(&frame(FRAME, reply.to_string().as_bytes()));
    msg["args"]["activity"].clone()
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn config(paths: &[&PathBuf]) -> Config {
    Config {
        paths: paths.iter().map(|p| p.to_path_buf()).collect(),
        client_id: "42".into(),
        start: 1000,
        gap: ms(0),
        retry: ms(20),
        answer: ms(5000),
        stall: ms(60_000),
        poll: ms(5),
    }
}

fn act(details: &str) -> Activity {
    Activity {
        details: details.into(),
        state: "Normal".into(),
    }
}

fn start(cfg: Config) -> Client {
    let client = Client::start(cfg).unwrap();
    client.set(act("One"));
    client
}

#[test]
fn shows_updates_and_clears() {
    let server = Server::new(new_path());
    let client = start(config(&[&server.path]));
    let mut s = server.accept();
    handshake(&mut s);
    let one = json!({
        "type": 0,
        "details": "One",
        "state": "Normal",
        "timestamps": {"start": 1000},
        "assets": {"large_image": "spice_launcher", "large_text": "Spice Launcher"},
        "instance": false,
    });
    assert_eq!(update(&mut s), one);
    // Discord checks the connection now and then.
    s.write_all(&frame(PING, br#"{"n":7}"#)).unwrap();
    assert_eq!(read_frame(&mut s), Some((PONG, json!({"n": 7}))));
    // The same status again sends nothing; an empty line is left out.
    client.set(act("One"));
    std::thread::sleep(ms(50));
    client.set(Activity::menus());
    let menus = update(&mut s);
    assert_eq!(menus["details"], "In the menus");
    assert_eq!(menus.get("state"), None);
    // Closing the game clears the status, then disconnects.
    let end = std::thread::spawn(move || (update(&mut s), read_frame(&mut s)));
    client.stop(ms(5000));
    assert!(lock(&client.0).done);
    assert_eq!(end.join().unwrap(), (Value::Null, None));
}

#[test]
fn keeps_the_gap_between_updates_and_sends_only_the_newest() {
    let server = Server::new(new_path());
    let mut cfg = config(&[&server.path]);
    cfg.gap = ms(400);
    let client = start(cfg);
    let mut s = server.accept();
    handshake(&mut s);
    assert_eq!(update(&mut s)["details"], "One");
    let first = Instant::now();
    client.set(act("Two"));
    client.set(act("Three"));
    assert_eq!(update(&mut s)["details"], "Three");
    assert!(first.elapsed() >= ms(350), "{:?}", first.elapsed());
    // A new connection doesn't get around the limit.
    let second = Instant::now();
    drop(s);
    let mut s = server.accept();
    handshake(&mut s);
    assert_eq!(update(&mut s)["details"], "Three");
    assert!(second.elapsed() >= ms(350), "{:?}", second.elapsed());
}

#[test]
fn discord_may_start_later_and_restart() {
    let path = new_path();
    let _client = start(config(&[&path]));
    std::thread::sleep(ms(80));
    let server = Server::new(path);
    for _ in 0..3 {
        let mut s = server.accept();
        handshake(&mut s);
        assert_eq!(update(&mut s)["details"], "One");
    }
}

#[test]
fn garbage_drops_the_connection() {
    let server = Server::new(new_path());
    let _client = start(config(&[&server.path]));
    for junk in [
        b"HTTP/1.1 400 Bad Request\r\n\r\n".to_vec(),
        frame(FRAME, b"not json"),
        frame(FRAME, b"[1,2]"),
        frame(FRAME, b"\xff\xfe"),
        frame(9, b"{}"),
        [FRAME.to_le_bytes(), u32::MAX.to_le_bytes()].concat(),
        frame(CLOSE, b"??"),
    ] {
        for ready in [false, true] {
            let mut s = server.accept();
            if ready {
                handshake(&mut s);
                assert_eq!(update(&mut s)["details"], "One");
            } else {
                read_frame(&mut s).unwrap();
            }
            s.write_all(&junk).unwrap();
            assert_eq!(read_frame(&mut s), None);
        }
    }
    // Messages that are only strange, not broken, are ignored.
    let mut s = server.accept();
    read_frame(&mut s).unwrap();
    s.write_all(&frame(FRAME, b"{}")).unwrap();
    s.write_all(&frame(PONG, b"")).unwrap();
    s.write_all(&frame(FRAME, READY)).unwrap();
    assert_eq!(update(&mut s)["details"], "One");
    // A message in pieces is put together.
    let ping = frame(PING, b"{}");
    s.write_all(&ping[..5]).unwrap();
    std::thread::sleep(ms(30));
    s.write_all(&ping[5..]).unwrap();
    assert_eq!(read_frame(&mut s).unwrap().0, PONG);
}

#[test]
fn a_client_that_never_answers_is_skipped() {
    let (silent, good) = (Server::new(new_path()), Server::new(new_path()));
    let mut cfg = config(&[&silent.path, &good.path]);
    cfg.answer = ms(150);
    let mute = std::thread::spawn(move || {
        let mut s = silent.accept();
        read_frame(&mut s).unwrap();
        // Says nothing; the game hangs up.
        read_frame(&mut s)
    });
    let _client = start(cfg);
    let mut s = good.accept();
    handshake(&mut s);
    // Going silent after an update is noticed too.
    read_frame(&mut s).unwrap();
    assert_eq!(read_frame(&mut s), None);
    assert_eq!(mute.join().unwrap(), None);
}

#[test]
fn never_holds_up_the_game() {
    let server = Server::new(new_path());
    let client = start(config(&[&server.path]));
    // Connected, but nothing is ever read or answered.
    let _s = server.accept();
    std::thread::sleep(ms(50));
    let t = Instant::now();
    for i in 0..1000 {
        client.set(act(&i.to_string()));
    }
    client.stop(ms(200));
    assert!(t.elapsed() < ms(1000), "{:?}", t.elapsed());
}

#[test]
fn an_unknown_application_id_stops_it() {
    let server = Server::new(new_path());
    let client = start(config(&[&server.path]));
    let mut s = server.accept();
    read_frame(&mut s).unwrap();
    let refusal = br#"{"code":4000,"message":"Invalid Client ID"}"#;
    s.write_all(&frame(CLOSE, refusal)).unwrap();
    let t = Instant::now();
    while !lock(&client.0).done {
        assert!(t.elapsed() < ms(5000));
        std::thread::sleep(ms(5));
    }
}

#[test]
fn a_stuck_game_clears_the_status() {
    let server = Server::new(new_path());
    let mut cfg = config(&[&server.path]);
    cfg.stall = ms(300);
    let client = start(cfg);
    let mut s = server.accept();
    handshake(&mut s);
    assert_eq!(update(&mut s)["details"], "One");
    assert_eq!(update(&mut s), Value::Null);
    client.set(act("Two"));
    assert_eq!(update(&mut s)["details"], "Two");
}

#[test]
fn long_and_short_texts_fit_discords_limits() {
    let a = Activity {
        details: "\u{e9}".repeat(300),
        state: "x".into(),
    };
    let msg = activity_message(&config(&[]), Some(&a), 1);
    let sent = &msg["args"]["activity"];
    assert_eq!(sent["details"].as_str().unwrap().chars().count(), 128);
    assert_eq!(sent.get("state"), None);
}

#[test]
fn looks_in_the_flatpak_and_snap_folders() {
    let dirs = ["/run/user/1000", "/tmp", "/tmp"].map(PathBuf::from);
    let paths = unix_paths(dirs.into_iter());
    for p in [
        "/run/user/1000/discord-ipc-0",
        "/run/user/1000/app/com.discordapp.Discord/discord-ipc-0",
        "/run/user/1000/snap.discord/discord-ipc-9",
        "/tmp/discord-ipc-3",
    ] {
        assert!(paths.contains(&PathBuf::from(p)), "{p}");
    }
    assert_eq!(paths.len(), 2 * 5 * 10);
}
