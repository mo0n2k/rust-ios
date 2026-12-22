//! Every service here listens on 127.0.0.1 only.

use super::*;

struct Pc {
    dir: PathBuf,
    s: Option<Service>,
    at: SocketAddr,
}

impl Pc {
    fn new(port: u16, lan: &[u16]) -> Pc {
        let dir = std::env::temp_dir().join(format!("friends-{}-{port}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut pc = Pc {
            dir,
            s: None,
            at: local(port),
        };
        pc.open(lan);
        pc
    }
    fn open(&mut self, lan: &[u16]) {
        let lan = lan.iter().map(|&p| local(p)).collect();
        let mut c = Config::load(&self.dir);
        c.port = self.at.port();
        self.s = Some(Service::start_at(&self.dir, c, Some(lan)).unwrap());
    }
    fn s(&self) -> &Service {
        self.s.as_ref().unwrap()
    }
    fn code(&self) -> String {
        self.s().code(&self.at.to_string())
    }
    fn add(&self, code: &str, name: &str) {
        let me = self.s().me();
        self.s().edit(|c| c.add(&me, code, name)).unwrap();
        self.s().check_now();
    }
    fn sees(&self, other: &Pc) -> Presence {
        self.s().view(&other.s().me()).presence
    }
    fn host(&self, on: bool) {
        let game = json!({"port": 32699, "proto": proto::PROTOCOL, "build": proto::build_id(),
            "mode": "Camps", "players": 1, "max": 4, "playing": false, "legit_only": false});
        self.s().inner.lock().set_hosting(on.then_some(game));
    }
}

impl Drop for Pc {
    fn drop(&mut self) {
        self.s = None;
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn local(port: u16) -> SocketAddr {
    (Ipv4Addr::LOCALHOST, port).into()
}

fn soon(what: &str, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(15), "never: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn pair(a: &Pc, b: &Pc) {
    a.add(&b.code(), "Bea");
    b.add(&a.code(), "Abe");
    soon("both online", || {
        a.sees(b) == Presence::Online && b.sees(a) == Presence::Online
    });
}

fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(&[n; 32])
}

fn public(n: u8) -> Key {
    key(n).verifying_key().to_bytes()
}

/// A hand-made client: signs with `with`, claims to be `from`.
fn call(to: &Pc, from: &Key, with: &SigningKey, body: &str) -> io::Result<State> {
    let me = to.s().me();
    let mut l = Link::new(TcpStream::connect(to.at)?)?;
    let mine = Fresh::new()?;
    l.put_hello(&mine.public)?;
    let theirs: Key = l.get()?;
    let nonces = [mine.public, theirs];
    let mut ch = mine.call(&theirs, &usable_key(&me).unwrap())?;
    let sign = |m: Vec<u8>| b32(&with.sign(&m).to_bytes());
    let sig = sign(signed(b'A', &nonces, from, &me, ""));
    let who = json!({"from": b32(from), "to": b32(&me), "sig": sig});
    l.put_sealed(&mut ch, &who)?;
    let m = l.get_sealed(&mut ch)?;
    let got = m["body"].as_str().unwrap();
    check(
        &me,
        &signed(b'L', &nonces, &me, from, got),
        &bytes(&m["sig"])?,
    )?;
    let sig = sign(signed(b'C', &nonces, from, &me, body));
    l.put_sealed(&mut ch, &json!({"body": body, "sig": sig}))?;
    let _ = l.s.read(&mut [0u8; 1]);
    read_state(got, IpAddr::V4(Ipv4Addr::LOCALHOST))
}

fn invite_body(id: u64) -> String {
    json!({"port": 32698, "at": "127.0.0.1", "invite": id, "host": {"port": 32697}}).to_string()
}

#[test]
fn codes_round_trip_and_catch_changes() {
    for address in [
        "",
        "192.168.1.20:8521",
        "203.0.113.7",
        "play.example.org:9000",
        "[2001:db8::1]:8521",
    ] {
        let code = make_code(&public(1), address);
        assert_eq!(read_code(&code).unwrap(), (public(1), address.to_string()));
        // Chat programs may change the case or wrap the line.
        let messy = format!(" {}\n{} ", &code.to_lowercase()[..20], &code[20..]);
        assert_eq!(read_code(&messy).unwrap().0, public(1));
        for i in CODE_START.len()..code.len() {
            let mut c = code.clone().into_bytes();
            c[i] = if c[i] == b'A' { b'B' } else { b'A' };
            assert!(
                read_code(std::str::from_utf8(&c).unwrap()).is_err(),
                "letter {i}"
            );
            assert!(read_code(&code[..i]).is_err());
        }
    }
    for junk in [
        "",
        "SPICE-",
        "hello",
        "SPICE-0189",
        "SPICE-\u{e9}\u{e9}",
        "\u{e9}PICE-AAAA",
    ] {
        assert!(read_code(junk).is_err());
    }
    // Weak keys, for which anyone can sign, and unsafe addresses.
    assert!(read_code(&make_code(&[0; 32], "")).is_err());
    let mut one = [0; 32];
    one[0] = 1;
    assert!(read_code(&make_code(&one, "")).is_err());
    for address in ["192.168.1.1:80", "a b", "x/y", "a:b:c", "http://x"] {
        assert!(
            read_code(&make_code(&public(1), address)).is_err(),
            "{address}"
        );
    }
}

#[test]
fn ports_in_addresses() {
    assert_eq!(parse("1.2.3.4"), Some(("1.2.3.4".into(), PORT)));
    assert_eq!(parse("1.2.3.4:8518"), Some(("1.2.3.4".into(), 8518)));
    assert_eq!(parse("fe80::1"), Some(("fe80::1".into(), PORT)));
    assert_eq!(parse("fe80::8518"), Some(("fe80::8518".into(), PORT)));
    assert_eq!(parse("[::1]:9000"), Some(("::1".into(), 9000)));
}

#[test]
fn list_is_kept_and_names_are_unique() {
    let dir = std::env::temp_dir().join(format!("friends-list-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    assert!(!Config::load(&dir).on, "off until the player turns it on");
    let mut c = Config {
        on: true,
        share: Share::Typed,
        address: "198.51.100.4".into(),
        ..Default::default()
    };
    let me = public(9);
    c.add(&me, &make_code(&public(1), "10.0.0.5:8521"), " Bea\t\n ")
        .unwrap();
    c.friends[0].last = Some(local(4000));
    c.friends[0].blocked = true;
    c.save(&dir).unwrap();
    assert_eq!(Config::load(&dir), c);
    assert_eq!(c.friends[0].name, "Bea");
    let e = c.add(&me, &make_code(&public(2), ""), "bea").unwrap_err();
    assert!(e.contains("already have"), "{e}");
    assert!(c
        .add(&me, &make_code(&public(1), ""), "Other")
        .unwrap_err()
        .contains("blocked"));
    assert!(c
        .add(&me, &make_code(&me, ""), "Me")
        .unwrap_err()
        .contains("your own"));
    c.friends[0].blocked = false;
    // A new code from the same person only brings the new address.
    c.add(&me, &make_code(&public(1), "10.0.0.6"), "").unwrap();
    assert_eq!(
        (c.friends.len(), c.friends[0].address.as_str()),
        (1, "10.0.0.6")
    );
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_private_key_stays_put() {
    let dir = std::env::temp_dir().join(format!("friends-key-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let k = load_key(&dir).unwrap();
    assert_eq!(load_key(&dir).unwrap().to_bytes(), k.to_bytes());
    let secret = b32(&k.to_bytes());
    let mut c = Config::default();
    c.add(
        &public(9),
        &make_code(&k.verifying_key().to_bytes(), ""),
        "Me",
    )
    .unwrap();
    c.save(&dir).unwrap();
    assert!(!fs::read_to_string(dir.join(FILE))
        .unwrap()
        .contains(&secret));
    assert!(!make_code(&k.verifying_key().to_bytes(), "").contains(&secret));
    assert!(!private_words(&dir).contains(&secret));
    // A damaged key is not silently replaced.
    fs::write(dir.join(KEY_FILE), "key=XX").unwrap();
    assert!(load_key(&dir).is_err());
    assert_eq!(fs::read_to_string(dir.join(KEY_FILE)).unwrap(), "key=XX");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn friends_see_invite_and_block_each_other() {
    let a = Pc::new(32611, &[]);
    let mut b = Pc::new(32612, &[]);
    // Only one of them added the other: no answer, and nothing is given away.
    a.add(&b.code(), "Bea");
    soon("a tried", || a.sees(&b) == Presence::NoAnswer);
    b.add(&a.code(), "Abe");
    a.s().check_now();
    soon("both online", || {
        a.sees(&b) == Presence::Online && b.sees(&a) == Presence::Online
    });

    // No invite without a game.
    a.s().invite(&b.s().me());
    assert_eq!(a.s().view(&b.s().me()).invited, None);
    a.host(true);
    soon("b sees the game", || {
        b.s().view(&a.s().me()).hosted.is_some()
    });
    assert!(b.s().pending().is_none(), "hosting alone shows no pop-up");
    a.s().invite(&b.s().me());
    soon("invite", || b.s().pending().is_some());
    soon("known to have arrived", || {
        a.s().view(&b.s().me()).invited == Some(true)
    });
    let i = b.s().pending().unwrap();
    assert_eq!(
        (i.name.as_str(), i.hosted.port, i.hosted.mode),
        ("Abe", 32699, Some("Camps"))
    );
    assert!(i.hosted.same_build);

    // Not now: it goes, and another one soon after stays away.
    b.s().close_invite(&i.key, true);
    a.s().invite(&b.s().me());
    soon("arrived again", || {
        a.s().view(&b.s().me()).invited == Some(true)
    });
    assert!(b.s().pending().is_none());

    // The game ends.
    a.host(false);
    soon("no game", || b.s().view(&a.s().me()).hosted.is_none());

    // Blocked: a gets no answer, b shows nothing.
    let ka = a.s().me();
    b.s()
        .edit(|c| {
            c.friends[0].blocked = true;
            Ok(())
        })
        .unwrap();
    a.host(true);
    a.s().invite(&b.s().me());
    a.s().check_now();
    soon("a gets no answer", || a.sees(&b) == Presence::NoAnswer);
    assert!(b.s().pending().is_none());
    assert_eq!(b.s().view(&ka).presence, Presence::Checking);

    // Unblocked, then b closes and comes back.
    b.s()
        .edit(|c| {
            c.friends[0].blocked = false;
            Ok(())
        })
        .unwrap();
    a.s().check_now();
    soon("back", || a.sees(&b) == Presence::Online);
    b.s = None;
    a.s().check_now();
    let kb = key_of(&b);
    soon("b closed", || {
        a.s().view(&kb).presence == Presence::NoAnswer
    });
    b.open(&[]);
    a.s().check_now();
    soon("b reopened", || {
        a.s().view(&kb).presence == Presence::Online
    });
}

fn key_of(pc: &Pc) -> Key {
    load_key(&pc.dir).unwrap().verifying_key().to_bytes()
}

#[test]
fn found_on_the_home_network_without_an_address() {
    let a = Pc::new(32614, &[32615]);
    let b = Pc::new(32615, &[]);
    a.add(&b.s().code(""), "Bea");
    b.add(&a.s().code(""), "Abe");
    // b learns the way back from a's call.
    soon("found", || {
        a.sees(&b) == Presence::Online && b.sees(&a) == Presence::Online
    });
}

#[test]
fn strangers_and_posers_get_nothing() {
    let a = Pc::new(32617, &[]);
    let b = Pc::new(32618, &[]);
    pair(&a, &b);
    a.host(true);
    let kb = b.s().me();
    // A stranger, a poser with Bea's key but not her private one, and one
    // whose own code was refused for using her name.
    assert!(call(&a, &public(1), &key(1), &invite_body(5)).is_err());
    assert!(call(&a, &kb, &key(1), &invite_body(5)).is_err());
    let me = a.s().me();
    assert!(a
        .s()
        .edit(|c| c.add(&me, &make_code(&public(1), ""), "Bea"))
        .is_err());
    assert!(a.s().pending().is_none());
    // A real friend does get in.
    a.add(&make_code(&public(1), ""), "Cat");
    assert!(call(&a, &public(1), &key(1), &invite_body(5))
        .unwrap()
        .hosted
        .is_some());
    soon("Cat's invite", || {
        a.s().pending().is_some_and(|i| i.name == "Cat")
    });
}

/// What someone between two launchers sees: every byte, both ways.
#[test]
fn nothing_readable_goes_over_the_wire() {
    let a = Pc::new(32629, &[]);
    let b = Pc::new(32630, &[]);
    a.host(true);
    let tap = TcpListener::bind(local(0)).unwrap();
    let through = tap.local_addr().unwrap();
    let behind = b.at;
    b.add(&a.s().code(""), "Abe");
    let seen = Arc::new(Mutex::new([Vec::new(), Vec::new()]));
    let log = seen.clone();
    std::thread::spawn(move || {
        for s in tap.incoming().take(4) {
            let (Ok(near), Ok(far)) = (s, TcpStream::connect(behind)) else {
                return;
            };
            let ways = [
                (near.try_clone().unwrap(), far.try_clone().unwrap()),
                (far, near),
            ];
            for (i, (mut from, mut to)) in ways.into_iter().enumerate() {
                let log = log.clone();
                std::thread::spawn(move || {
                    let mut buf = [0u8; 2048];
                    while let Ok(n @ 1..) = from.read(&mut buf) {
                        log.lock().unwrap()[i].extend_from_slice(&buf[..n]);
                        let _ = to.write_all(&buf[..n]);
                    }
                    let _ = to.shutdown(std::net::Shutdown::Write);
                });
            }
        }
    });
    a.add(&b.s().code(&through.to_string()), "Bea");
    soon("through the tap", || a.sees(&b) == Presence::Online);
    soon("b sees the game", || {
        b.s().view(&a.s().me()).hosted.is_some()
    });
    let seen = seen.lock().unwrap();
    assert!(seen.iter().all(|s| s.len() > SEALED));
    let (ka, kb) = (a.s().me(), b.s().me());
    let secret: [&[u8]; 9] = [
        &ka,
        &kb,
        &b32(&ka).into_bytes(),
        &b32(&kb).into_bytes(),
        b"host",
        b"Camps",
        b"from",
        b"port",
        b"127.0.0.1",
    ];
    for word in secret {
        for way in seen.iter() {
            assert!(!way.windows(word.len()).any(|w| w == word));
        }
    }
}

/// Launchers from before the encryption get a hang-up, not an answer.
#[test]
fn there_is_no_plain_way_in() {
    let a = Pc::new(32632, &[]);
    let old = br#"{"v":1,"n":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}"#;
    let mut v1 = [0u8; 33];
    v1[0] = 1;
    for hello in [&old[..], &v1[..], &[TALK_VERSION; 1]] {
        let mut l = Link::new(TcpStream::connect(a.at).unwrap()).unwrap();
        l.put(hello).unwrap();
        assert!(l.get::<32>().is_err());
    }
}

#[test]
fn a_friend_cannot_flood_with_invites() {
    let a = Pc::new(32620, &[]);
    a.add(&make_code(&public(1), ""), "Cat");
    let k = public(1);
    call(&a, &k, &key(1), &invite_body(1)).unwrap();
    soon("first", || a.s().pending().is_some());
    a.s().close_invite(&k, false);
    for id in 2..10 {
        call(&a, &k, &key(1), &invite_body(id)).unwrap();
        assert!(a.s().pending().is_none());
    }
}

#[test]
fn recorded_and_relayed_messages_fail() {
    let nonces = [[1; 32], [2; 32]];
    let (from, to) = (public(1), public(2));
    let m = signed(b'C', &nonces, &from, &to, "x");
    let sig = key(1).sign(&m).to_bytes();
    assert!(check(&from, &m, &sig).is_ok());
    // Another nonce, another receiver, another step, another body.
    assert!(check(
        &from,
        &signed(b'C', &[[1; 32], [3; 32]], &from, &to, "x"),
        &sig
    )
    .is_err());
    assert!(check(&from, &signed(b'C', &nonces, &from, &public(3), "x"), &sig).is_err());
    assert!(check(&from, &signed(b'L', &nonces, &from, &to, "x"), &sig).is_err());
    assert!(check(&from, &signed(b'C', &nonces, &from, &to, "y"), &sig).is_err());

    // Passed along by another PC on the network: the address gives it away.
    let body = json!({"port": 8521, "at": "192.168.1.20"}).to_string();
    let ip = |s: &str| s.parse::<IpAddr>().unwrap();
    assert!(read_state(&body, ip("192.168.1.20")).is_ok());
    assert!(read_state(&body, ip("192.168.1.66")).is_err());
    // A forwarded port on the Internet has another address by nature.
    assert!(read_state(&body, ip("203.0.113.7")).is_ok());
}

#[test]
fn hostile_states_are_cut_down() {
    let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let body = |host: Value| {
        json!({"port": 8521, "at": "127.0.0.1", "invite": 3, "host": host}).to_string()
    };
    let h = read_state(
        &body(json!({"port": 8518, "mode": "<Free spice!>", "players": -4,
        "max": 1e300, "playing": "yes", "build": [1]})),
        ip,
    )
    .unwrap()
    .hosted
    .unwrap();
    assert_eq!(
        (h.mode, h.players, h.max, h.playing, h.same_build),
        (None, 0, 0, false, false)
    );
    // An invite needs a game on a usable port.
    for host in [
        json!(null),
        json!({"port": 80}),
        json!({"port": 70000}),
        json!("x"),
    ] {
        let s = read_state(&body(host), ip).unwrap();
        assert_eq!((s.hosted, s.invite), (None, 0));
    }
    assert!(read_state("[1]", ip).is_err());
    assert!(read_state(&"[".repeat(5000), ip).is_err());
}

#[test]
fn a_flood_does_not_stop_the_list() {
    let a = Pc::new(32623, &[]);
    let b = Pc::new(32624, &[]);
    pair(&a, &b);
    let end = Instant::now() + Duration::from_secs(4);
    let at = a.at;
    let floods: Vec<_> = (0..6)
        .map(|n| {
            std::thread::spawn(move || {
                let mut held = Vec::new();
                while Instant::now() < end {
                    let Ok(mut s) = TcpStream::connect(at) else {
                        continue;
                    };
                    let _ = match n % 3 {
                        0 => s.write_all(&[0xff; 4096]),
                        1 => s.write_all(b"\x00\x04null"),
                        _ => s.write_all(b"\x01"), // And then nothing.
                    };
                    held.push(s);
                    held.truncate(50);
                }
            })
        })
        .collect();
    let udp = UdpSocket::bind(local(0)).unwrap();
    for _ in 0..5000 {
        let _ = udp.send_to(&[b'S'; 200], at);
    }
    for f in floods {
        f.join().unwrap();
    }
    let open: usize = a.s().inner.gate().open.values().sum();
    assert!(open <= MAX_CONNS_PER_IP);
    // Our own questions still go out, so friends are still seen.
    a.s().check_now();
    soon("still online", || a.sees(&b) == Presence::Online);
    // And everything is let go once it stops.
    soon("all closed", || a.s().inner.gate().open.is_empty());
}

#[test]
fn the_gate_counts_each_address() {
    let ip = |n: u8| IpAddr::V4(Ipv4Addr::new(10, 0, 0, n));
    let mut g = Gate::new();
    for _ in 0..RATE_PER_IP {
        assert!(g.enter(ip(1)));
        g.leave(ip(1));
    }
    assert!(!g.enter(ip(1)), "too often");
    assert!(g.enter(ip(2)), "others still get in");
    for _ in 1..MAX_CONNS_PER_IP {
        assert!(g.enter(ip(2)));
    }
    assert!(!g.enter(ip(2)), "too many at once");
    for n in 3..100 {
        let _ = g.enter(ip(n));
    }
    assert_eq!(g.open.values().sum::<usize>(), MAX_CONNS);
}

#[test]
fn lan_answers_are_small_and_rare() {
    let a = Pc::new(32627, &[]);
    // Its thread needs a moment to open the port.
    std::thread::sleep(Duration::from_millis(500));
    let udp = UdpSocket::bind(local(0)).unwrap();
    udp.set_read_timeout(Some(Duration::from_millis(700)))
        .unwrap();
    let mut ask = LAN_ASK.to_vec();
    ask.extend_from_slice(&[9; 32]);
    let mut buf = [0u8; 512];
    udp.send_to(&ask, a.at).unwrap();
    assert!(udp.recv_from(&mut buf).is_err(), "an unpadded question");
    ask.resize(LAN_ASK_LEN, 0);
    let mut answers = 0;
    for _ in 0..RATE_LAN + 20 {
        udp.send_to(&ask, a.at).unwrap();
        if let Ok((n, _)) = udp.recv_from(&mut buf) {
            assert!(n <= LAN_ASK_LEN);
            // The key itself isn't in there.
            assert!(!buf[..n].windows(32).any(|w| w == a.s().me()));
            answers += 1;
        } else {
            break;
        }
    }
    assert_eq!(answers, RATE_LAN);
}
