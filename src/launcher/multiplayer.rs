//! Multiplayer page: a server browser (games found on this network, saved
//! servers, recent ones, direct connect), hosting, the in-game connection
//! panel level, and an "It's not working" troubleshooter.
//!
//! Peer to peer: the host's own game is the server. Nothing here touches the
//! router or the firewall; the page only explains what to change.

use crate::real_friends_page;
use crate::ui::*;
use std::fs;
use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};
use touchHLE::p2p::{legit, net, proto};

const FILE: &str = "launcher_multiplayer.txt";
/// How often the network is searched for games while the page is open.
const SCAN_EVERY: Duration = Duration::from_secs(3);
/// A game that stopped answering is dropped after this long.
const FORGET_AFTER: Duration = Duration::from_secs(10);

/// What the page asks the launcher to do.
pub enum Action {
    /// Start the game with these environment variables.
    Launch(Vec<(&'static str, String)>, String),
    /// Open the invite links page.
    Links,
    /// Ask about the game in this invite link.
    Ask(String),
}

/// Every variable the page may set, so a launch can clear them first.
pub const ENV_VARS: [&str; 8] = [
    "TOUCHHLE_MP_AUTO_LOBBY",
    "TOUCHHLE_MP_HOST",
    "TOUCHHLE_MP_JOIN",
    "TOUCHHLE_MP_LEGIT_ONLY",
    "TOUCHHLE_NET_STATS",
    "TOUCHHLE_MP_NAME",
    "TOUCHHLE_MP_WATCH",
    "TOUCHHLE_REPLAY",
];

#[derive(Clone)]
struct Saved {
    name: String,
    addr: String,
    fav: bool,
}

/// A game found on this network.
struct Found {
    addr: SocketAddr,
    name: String,
    mode: Option<String>,
    players: u64,
    max: u64,
    rtt: f64,
    /// Why it can't be joined, if it can't.
    blocked: Option<String>,
    /// Its host lets others watch, also while it is being played.
    watch: bool,
    legit_only: bool,
    seen: Instant,
}

/// One troubleshooter finding: did it pass, what was checked, what to do.
struct Finding {
    ok: bool,
    title: String,
    fix: String,
}

pub struct Page {
    loaded: bool,
    /// The real friends list, and whether it is the side being shown.
    pub friends: real_friends_page::Page,
    show_friends: bool,
    port: String,
    internet: bool,
    legit_only: bool,
    /// Connection panel at start: 0 off, 1 simple, 2 detailed, 3 full.
    pub stats: u8,
    direct: String,
    saved: Vec<Saved>,
    recent: Vec<String>,
    found: Vec<Found>,
    selected: Option<String>,
    scan: Option<Receiver<Vec<(SocketAddr, serde_json::Value)>>>,
    last_scan: Option<Instant>,
    /// The selected game's IPA hash (worked out once, in the background).
    ipa: Option<String>,
    ipa_rx: Option<Receiver<String>>,
    lan_ip: Option<String>,
    /// Troubleshooter: open, running, and what it found.
    trouble: bool,
    trouble_rx: Option<Receiver<Vec<Finding>>>,
    findings: Vec<Finding>,
    note: Option<(bool, String)>,
}

impl Default for Page {
    fn default() -> Self {
        Page {
            loaded: false,
            friends: Default::default(),
            show_friends: false,
            port: proto::DEFAULT_PORT.to_string(),
            internet: false,
            legit_only: false,
            stats: 0,
            direct: String::new(),
            saved: Vec::new(),
            recent: Vec::new(),
            found: Vec::new(),
            selected: None,
            scan: None,
            last_scan: None,
            ipa: None,
            ipa_rx: None,
            lan_ip: None,
            trouble: false,
            trouble_rx: None,
            findings: Vec::new(),
            note: None,
        }
    }
}

/// This PC's address on the local network (no packet is sent: connecting a
/// UDP socket only picks the outgoing interface).
fn lan_ip() -> Option<String> {
    let s = UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    s.connect(("192.0.2.1", 9)).ok()?;
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_unspecified() && !ip.is_loopback()).then(|| ip.to_string())
}

fn is_private(host: &str) -> bool {
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(v)) => v.is_private() || v.is_loopback() || v.is_link_local(),
        Ok(std::net::IpAddr::V6(v)) => v.is_loopback() || (v.segments()[0] & 0xfe00) == 0xfc00,
        Err(_) => host == "localhost",
    }
}

fn probe(host: &str, port: u16, timeout: Duration) -> bool {
    proto::connect(host, port, timeout).is_ok()
}

/// Names and addresses of the player's saved and recent servers, for the
/// crash reporter to take out of its reports.
pub fn private_words(base: &Path) -> Vec<String> {
    let mut page = Page::default();
    page.load(base);
    let saved = page.saved.into_iter().flat_map(|s| [s.name, s.addr]);
    saved
        .chain(page.recent)
        .chain([page.direct])
        .chain(page.lan_ip)
        .collect()
}

impl Page {
    fn path(base: &Path) -> PathBuf {
        base.join(FILE)
    }

    fn load(&mut self, base: &Path) {
        self.loaded = true;
        self.lan_ip = lan_ip();
        let Ok(text) = fs::read_to_string(Self::path(base)) else { return };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            match k {
                "port" => self.port = v.to_string(),
                "internet" => self.internet = v == "1",
                "legit_only" => self.legit_only = v == "1",
                "stats" => self.stats = v.parse().unwrap_or(0).min(3),
                "direct" => self.direct = v.to_string(),
                "saved" => {
                    let mut p = v.split('\t');
                    if let (Some(name), Some(addr)) = (p.next(), p.next()) {
                        let fav = p.next() == Some("1");
                        self.saved.push(Saved { name: name.into(), addr: addr.into(), fav });
                    }
                }
                "recent" => self.recent.push(v.to_string()),
                _ => {}
            }
        }
    }

    fn save(&self, base: &Path) {
        let mut t = format!(
            "port={}\ninternet={}\nlegit_only={}\nstats={}\ndirect={}\n",
            self.port,
            self.internet as u8,
            self.legit_only as u8,
            self.stats,
            self.direct
        );
        for s in &self.saved {
            t += &format!("saved={}\t{}\t{}\n", s.name, s.addr, s.fav as u8);
        }
        for r in &self.recent {
            t += &format!("recent={r}\n");
        }
        let _ = fs::write(Self::path(base), t);
    }

    fn port(&self) -> u16 {
        self.port.trim().parse().ok().filter(|&p| p > 0).unwrap_or(proto::DEFAULT_PORT)
    }

    /// Environment for the in-game connection panel, on every launch.
    pub fn stats_env(&self) -> Vec<(&'static str, String)> {
        if self.stats == 0 {
            Vec::new()
        } else {
            vec![("TOUCHHLE_NET_STATS", self.stats.to_string())]
        }
    }

    fn join(&mut self, base: &Path, addr: &str) -> Option<Action> {
        if crate::links::is_link(addr) {
            return Some(Action::Ask(addr.to_string()));
        }
        let Some((host, port)) = proto::parse_address(addr) else {
            self.note = Some((false, format!("\"{addr}\" is not an address. Use IP or IP:port.")));
            return None;
        };
        let shown = if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
        self.recent.retain(|r| *r != shown);
        self.recent.insert(0, shown.clone());
        self.recent.truncate(8);
        self.save(base);
        let mut env = vec![("TOUCHHLE_MP_JOIN", shown.clone()), ("TOUCHHLE_MP_AUTO_LOBBY", "1".into())];
        env.extend(self.stats_env());
        Some(Action::Launch(env, format!("Joining {shown}...")))
    }

    /// The same, only to look.
    fn watch(&mut self, base: &Path, addr: &str) -> Option<Action> {
        let mut env = match self.join(base, addr)? {
            Action::Launch(env, _) => env,
            // An invite link: its own question comes first.
            other => return Some(other),
        };
        env.push(("TOUCHHLE_MP_WATCH", "1".into()));
        Some(Action::Launch(env, "Opening the game to watch...".into()))
    }

    fn host(&mut self, base: &Path) -> Option<Action> {
        let port = self.port();
        self.save(base);
        let mut env = vec![("TOUCHHLE_MP_HOST", port.to_string())];
        if self.legit_only {
            env.push(("TOUCHHLE_MP_LEGIT_ONLY", "1".into()));
        }
        env.extend(self.stats_env());
        Some(Action::Launch(env, format!("Hosting on port {port}...")))
    }

    /// Search the network now and then; fold in what came back.
    fn poll_scan(&mut self, my_legit: bool) {
        if let Some(rx) = &self.scan {
            if let Ok(list) = rx.try_recv() {
                self.scan = None;
                let now = Instant::now();
                for (addr, info) in list {
                    let build = info["build"].as_str().unwrap_or("");
                    let proto_v = info["proto"].as_u64().unwrap_or(0);
                    let ipa = info["ipa"].as_str().unwrap_or("");
                    let players = info["players"].as_u64().unwrap_or(0);
                    let max = info["max"].as_u64().unwrap_or(0);
                    let legit_only = info["legit_only"].as_bool().unwrap_or(false);
                    let same_ipa = self.ipa.as_deref().is_none_or(|m| ipa.is_empty() || m == ipa);
                    let same = proto_v == proto::PROTOCOL as u64 && build == proto::build_id();
                    let watch = info["watch"].as_bool() == Some(true) && same && same_ipa;
                    let blocked = if proto_v != proto::PROTOCOL as u64 || build != proto::build_id() {
                        Some(format!("Different version ({build}); update both to the same build"))
                    } else if self.ipa.as_deref().is_some_and(|m| !ipa.is_empty() && m != ipa) {
                        Some("Different game file; both need the stock 1.14 IPA".into())
                    } else if legit_only && !my_legit {
                        Some("Only legit players; your save is marked as modified".into())
                    } else if info["playing"].as_bool() == Some(true) {
                        Some("Match in progress".into())
                    } else if max > 0 && players >= max {
                        Some("Lobby is full".into())
                    } else {
                        None
                    };
                    let f = Found {
                        addr,
                        name: info["name"].as_str().unwrap_or("Host").to_string(),
                        mode: info["mode"].as_str().map(str::to_string),
                        players,
                        max,
                        rtt: info["rtt"].as_f64().unwrap_or(0.0),
                        blocked,
                        watch,
                        legit_only,
                        seen: now,
                    };
                    match self.found.iter_mut().find(|g| g.addr == f.addr) {
                        Some(g) => *g = f,
                        None => self.found.push(f),
                    }
                }
                self.found.retain(|g| now.duration_since(g.seen) < FORGET_AFTER);
            }
        }
        if self.scan.is_none() && self.last_scan.is_none_or(|t| t.elapsed() >= SCAN_EVERY) {
            self.last_scan = Some(Instant::now());
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let _ = tx.send(net::discover(Duration::from_millis(700)));
            });
            self.scan = Some(rx);
        }
    }

    fn poll_ipa(&mut self, game: Option<&Path>) {
        if let Some(rx) = &self.ipa_rx {
            if let Ok(h) = rx.try_recv() {
                self.ipa = Some(h);
                self.ipa_rx = None;
            }
        } else if self.ipa.is_none() {
            if let Some(p) = game.filter(|p| p.is_file()).map(Path::to_path_buf) {
                let (tx, rx) = channel();
                std::thread::spawn(move || {
                    let _ = tx.send(proto::sha1_file(&p).unwrap_or_default());
                });
                self.ipa_rx = Some(rx);
            }
        }
    }

    /// Draw the page. `game` is the Spice Bandits copy, `sandbox` its save
    /// folder, `running` whether a game is open.
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        (x0, y0, w, h): (i32, i32, i32, i32),
        base: &Path,
        game: Option<&Path>,
        sandbox: &Path,
        running: bool,
    ) -> Option<Action> {
        if !self.loaded {
            self.load(base);
        }
        let my_legit = !legit::is_marked(sandbox);
        self.poll_ipa(game);
        self.poll_scan(my_legit);
        if let Some(rx) = &self.trouble_rx {
            if let Ok(f) = rx.try_recv() {
                self.findings = f;
                self.trouble_rx = None;
            }
        }
        let mut act = None;
        let colw = (w - 12) / 2;
        let xr = x0 + colw + 12;

        // Games or friends.
        let around = self.friends.around();
        let label = if around > 0 { format!("Friends ({around})") } else { "Friends".into() };
        let opts = ["Games", label.as_str()];
        let sw = ui.segmented_width(&opts);
        if let Some(v) = ui.segmented(907, x0 + colw - sw, y0 - 13, &opts, self.show_friends as usize) {
            self.show_friends = v == 1;
        }
        if self.show_friends {
            let a = real_friends_page::Around {
                base,
                running,
                has_game: game.is_some(),
                my_legit,
                lan_ip: self.lan_ip.as_deref(),
                game_port: self.port(),
            };
            let addr = self.friends.draw(ui, (x0, y0, w, h), &a)?;
            return self.join(base, &addr);
        }

        // ---- left: find and join ----
        ui.section(x0, y0, "Join a game");
        let r = ui.card(x0, y0 + 18, colw, 2);
        ui.canvas.row_text(x0 + 18, r, ROW, text_col(), "Address", false);
        let fx = x0 + 110;
        let fw = colw - 110 - 18 - 76;
        let fy = r + (ROW - 30) / 2;
        let typing_here = ui.typing() && ui.hover(fx, fy, fw, 30);
        if ui.clicked(fx, fy, fw, 30) && !ui.typing() {
            ui.focus_text(901, &self.direct);
        }
        let placeholder = if self.direct.is_empty() {
            format!("IP or IP:port, {} pastes", crate::ui::shortcut("V"))
        } else {
            self.direct.clone()
        };
        let submitted = ui.text_field(901, fx, fy, fw, &placeholder);
        let _ = typing_here;
        if let Some(t) = &submitted {
            self.direct = t.clone();
            self.save(base);
        }
        let can_join = !running && game.is_some();
        let jx = x0 + colw - 18 - 66;
        if (ui.pill(jx, fy, 66, 30, "Join", if can_join { accent() } else { control() }) || submitted.is_some())
            && can_join
        {
            let addr = if ui.typing() { ui.typed_text().trim().to_string() } else { self.direct.clone() };
            if !addr.is_empty() {
                self.direct = addr.clone();
                act = self.join(base, &addr);
            } else {
                self.note = Some((false, "Type the host's address first.".into()));
            }
        }
        // Second row: save the address under a name.
        ui.canvas.row_text(x0 + 18, r + ROW, ROW, muted(), "Only watch, or keep it", false);
        let sx = x0 + colw - 18 - 66;
        let sy = r + ROW + (ROW - 30) / 2;
        if ui.pill(sx - 74, sy, 66, 30, "Watch", control()) && can_join {
            let addr = if ui.typing() { ui.typed_text() } else { &self.direct };
            let addr = addr.trim().to_string();
            if addr.is_empty() {
                self.note = Some((false, "Type the host's address first.".into()));
            } else {
                act = self.watch(base, &addr);
            }
        }
        if ui.pill(sx, sy, 66, 30, "Save", control()) {
            let addr = self.direct.trim().to_string();
            if proto::parse_address(&addr).is_some() && !self.saved.iter().any(|s| s.addr == addr) {
                let name = format!("Server {}", self.saved.len() + 1);
                self.saved.push(Saved { name, addr, fav: false });
                self.save(base);
                self.note = Some((true, "Saved. Click the name to rename it.".into()));
            } else if !addr.is_empty() {
                self.note = Some((false, "That address is already saved or not valid.".into()));
            }
        }

        // Server list: this network, saved, recent.
        let ly = y0 + 18 + 2 * ROW + 4 + 22;
        let list_h = h - (ly - y0) - 8;
        let mut rows: Vec<Row> = Vec::new();
        rows.push(Row::Head("On your network".into()));
        if self.found.is_empty() {
            rows.push(Row::Empty("Searching... games hosted on this network show up here.".into()));
        }
        for f in &self.found {
            rows.push(Row::Lan(f.addr.to_string()));
        }
        rows.push(Row::Head("Saved servers".into()));
        if self.saved.is_empty() {
            rows.push(Row::Empty("Type an address above and press Save.".into()));
        }
        let mut order: Vec<usize> = (0..self.saved.len()).collect();
        order.sort_by_key(|&i| !self.saved[i].fav);
        for i in order {
            rows.push(Row::Saved(i));
        }
        rows.push(Row::Head("Recent".into()));
        if self.recent.is_empty() {
            rows.push(Row::Empty("Games you join are listed here.".into()));
        }
        for (i, _) in self.recent.iter().enumerate() {
            rows.push(Row::Recent(i));
        }
        const LR: i32 = 40;
        let content: i32 = rows.iter().map(|r| if matches!(r, Row::Head(_)) { 30 } else { LR }).sum();
        let mut y = ly - ui.scroll_area(902, x0, ly, colw, list_h, content);
        let mut remove_saved = None;
        let mut toggle_fav = None;
        for row in rows {
            match row {
                Row::Head(t) => {
                    ui.section(x0, y + 8, &t);
                    y += 30;
                }
                Row::Empty(t) => {
                    ui.canvas.text(x0 + 14, y + 12, 12.0, dim(), &t, false);
                    y += LR;
                }
                Row::Lan(key) => {
                    let Some(f) = self.found.iter().find(|f| f.addr.to_string() == key) else { continue };
                    let sel = self.selected.as_deref() == Some(&key);
                    let hov = ui.highlight(x0, y, colw, LR - 4, 7, sel);
                    let ok = f.blocked.is_none();
                    let ping_col = if f.rtt < 80.0 { GOOD } else if f.rtt < 200.0 { 0xe7b93c } else { BAD };
                    ui.canvas.circle(x0 as f32 + 14.0, (y + 18) as f32, 4.0, if ok { ping_col } else { dim() });
                    let name_col = if ok { text_col() } else { dim() };
                    ui.canvas.text_raw(x0 + 28, y + 4, 13.0, name_col, &f.name, true);
                    let detail = match &f.blocked {
                        Some(why) => why.clone(),
                        None => format!(
                            "{} \u{00b7} {}/{} players \u{00b7} {}",
                            f.mode.as_deref().unwrap_or("Lobby not open yet"),
                            f.players,
                            f.max.max(f.players),
                            f.addr
                        ),
                    };
                    ui.canvas.text(x0 + 28, y + 20, 11.0, if ok { muted() } else { BAD }, &detail, false);
                    let mut tx = x0 + colw - 14;
                    let ms = format!("{:.0} ms", f.rtt);
                    tx -= ui.canvas.text_width(12.0, &ms, false);
                    ui.canvas.text(tx, y + 11, 12.0, muted(), &ms, false);
                    if f.legit_only {
                        let tw = ui.canvas.text_width(11.0, "LEGIT ONLY", true) + 14;
                        tx -= tw + 8;
                        ui.small_tag(tx, y + 9, "LEGIT ONLY", accent());
                    }
                    let watch = f.watch;
                    if (hov || sel) && ok && can_join {
                        tx -= 70;
                        if ui.pill(tx, y + 5, 60, 26, "Join", accent()) {
                            act = self.join(base, &key);
                        }
                    }
                    if (hov || sel) && watch && can_join {
                        tx -= 70;
                        if ui.pill(tx, y + 5, 62, 26, "Watch", control()) {
                            act = self.watch(base, &key);
                        }
                    }
                    if ui.clicked(x0, y, colw, LR - 4) {
                        self.selected = Some(key.clone());
                        if ui.double && ok && can_join {
                            act = self.join(base, &key);
                        }
                    }
                    y += LR;
                }
                Row::Saved(i) => {
                    let s = self.saved[i].clone();
                    let sel = self.selected.as_deref() == Some(s.addr.as_str());
                    let hov = ui.highlight(x0, y, colw, LR - 4, 7, sel);
                    // Favourite star (a filled or hollow dot).
                    let star_hit = ui.clicked(x0 + 4, y, 22, LR - 4);
                    if s.fav {
                        ui.canvas.circle(x0 as f32 + 14.0, (y + 18) as f32, 4.5, accent());
                    } else {
                        ui.canvas.ring(x0 as f32 + 14.0, (y + 18) as f32, 4.5, 1.4, muted());
                    }
                    if star_hit {
                        toggle_fav = Some(i);
                    }
                    ui.canvas.text(x0 + 28, y + 4, 13.0, text_col(), &s.name, true);
                    ui.canvas.text(x0 + 28, y + 20, 11.0, muted(), &s.addr, false);
                    let mut tx = x0 + colw - 14;
                    if hov || sel {
                        tx -= 26;
                        if ui.pill(tx, y + 5, 26, 26, "x", control()) {
                            remove_saved = Some(i);
                        }
                        if can_join {
                            tx -= 68;
                            if ui.pill(tx, y + 5, 60, 26, "Join", accent()) {
                                act = self.join(base, &s.addr);
                            }
                            tx -= 70;
                            if ui.pill(tx, y + 5, 62, 26, "Watch", control()) {
                                act = self.watch(base, &s.addr);
                            }
                        }
                    }
                    if !star_hit && ui.clicked(x0 + 26, y, colw - 26, LR - 4) {
                        self.selected = Some(s.addr.clone());
                        self.direct = s.addr.clone();
                        if ui.double && can_join {
                            act = self.join(base, &s.addr);
                        }
                    }
                    y += LR;
                }
                Row::Recent(i) => {
                    let a = self.recent[i].clone();
                    let sel = self.selected.as_deref() == Some(a.as_str());
                    let hov = ui.highlight(x0, y, colw, LR - 4, 7, sel);
                    ui.canvas.ring(x0 as f32 + 14.0, (y + 18) as f32, 3.0, 1.2, dim());
                    ui.canvas.text(x0 + 28, y + 11, 13.0, text_col(), &a, false);
                    if (hov || sel) && can_join && ui.pill(x0 + colw - 14 - 60, y + 5, 60, 26, "Join", accent()) {
                        act = self.join(base, &a);
                    }
                    if (hov || sel) && can_join && ui.pill(x0 + colw - 14 - 130, y + 5, 62, 26, "Watch", control()) {
                        act = self.watch(base, &a);
                    }
                    if ui.clicked(x0, y, colw - 150, LR - 4) {
                        self.selected = Some(a.clone());
                        self.direct = a.clone();
                        if ui.double && can_join {
                            act = self.join(base, &a);
                        }
                    }
                    y += LR;
                }
            }
        }
        ui.end_scroll_area();
        if let Some(i) = toggle_fav {
            self.saved[i].fav = !self.saved[i].fav;
            self.save(base);
        }
        if let Some(i) = remove_saved {
            self.saved.remove(i);
            self.save(base);
        }

        // ---- right: host, panel, status, troubleshooter ----
        if self.trouble {
            self.draw_trouble(ui, (xr, y0, colw, h), base);
            return act;
        }
        ui.section(xr, y0, "Host a game");
        let r = ui.card(xr, y0 + 18, colw, 4);
        ui.canvas.row_text(xr + 18, r, ROW, text_col(), "Port (TCP)", false);
        let px = xr + colw - 18 - 110;
        if ui.clicked(px, r + 8, 110, 30) && !ui.typing() {
            ui.focus_text(903, &self.port);
        }
        let port_label = self.port.clone();
        if let Some(t) = ui.text_field(903, px, r + 8, 110, &port_label) {
            if t.parse::<u16>().is_ok_and(|p| p > 0) {
                self.port = t;
                self.save(base);
            } else {
                self.note = Some((false, "A port is a number from 1 to 65535.".into()));
            }
        }
        ui.canvas.row_text(xr + 18, r + ROW, ROW, text_col(), "Who joins", false);
        let opts = ["Home network", "Internet"];
        let sw = ui.segmented_width(&opts);
        if let Some(v) = ui.segmented(904, xr + colw - 18 - sw, r + ROW + (ROW - SEG_H) / 2, &opts, self.internet as usize) {
            self.internet = v == 1;
            self.save(base);
        }
        ui.row(xr, r + 2 * ROW, colw, "Only legit players", true);
        if ui.toggle(xr, r + 2 * ROW, colw, self.legit_only) {
            self.legit_only = !self.legit_only;
            self.save(base);
        }
        let label = if running { "A game is already open" } else { "Start hosting" };
        ui.canvas.row_text(xr + 18, r + 3 * ROW, ROW, muted(), label, false);
        if !running && game.is_some() && ui.pill(xr + colw - 18 - 120, r + 3 * ROW + 8, 120, 30, "Host", accent()) {
            act = self.host(base);
        }
        if running && ui.pill(xr + colw - 18 - 120, r + 3 * ROW + 8, 120, 30, "Invite link", control()) {
            act = Some(Action::Links);
        }
        let port = self.port();
        let lan = self.lan_ip.clone().unwrap_or_else(|| "this PC's IP".into());
        let notes: Vec<(u32, String)> = if self.internet {
            vec![
                (muted(), format!("On your router, forward TCP port {port} to {lan} (this PC).")),
                (muted(), "Friends join with your public IP and the port, e.g. 203.0.113.7:".to_string() + &port.to_string()),
                (0xe7b93c, "Your public IP is visible to everyone you give it to. Only share it".into()),
                (0xe7b93c, "with people you trust. touchHLE never changes router or firewall settings.".into()),
            ]
        } else {
            vec![
                (muted(), format!("Friends on the same network join with {lan}:{port},")),
                (muted(), "or find your game under On your network.".into()),
            ]
        };
        let mut ny = y0 + 18 + 4 * ROW + 12;
        for (c, n) in &notes {
            ui.canvas.text(xr + 4, ny, 12.0, *c, n, false);
            ny += 17;
        }

        let sy0 = ny + 14;
        ui.section(xr, sy0, "Connection stats");
        let r = ui.card(xr, sy0 + 18, colw, 2);
        ui.canvas.row_text(xr + 18, r, ROW, text_col(), "In-game panel", false);
        let levels = ["Off", "Simple", "Detailed", "Full"];
        let lw = ui.segmented_width(&levels);
        if let Some(v) = ui.segmented(905, xr + colw - 18 - lw, r + (ROW - SEG_H) / 2, &levels, self.stats as usize) {
            self.stats = v as u8;
            self.save(base);
        }
        let what = match self.stats {
            0 => "Hidden until you press the hotkey (F2 by default)",
            1 => "Ping only",
            2 => "Ping, jitter, loss, traffic, sync and desyncs",
            _ => "Everything, with a ping graph and every player",
        };
        ui.canvas.row_text(xr + 18, r + ROW, ROW, muted(), what, false);

        let ty = sy0 + 18 + 2 * ROW + 4 + 22;
        ui.section(xr, ty, "Status");
        let (state, msg) = read_status(base);
        let r = ui.card(xr, ty + 18, colw, 2);
        let good = matches!(state.as_str(), "hosting" | "connected");
        let col = if state.is_empty() { dim() } else if good { GOOD } else { BAD };
        ui.canvas.circle(xr as f32 + 20.0, (r + ROW / 2) as f32, 4.0, col);
        let line = if msg.is_empty() { "No online game yet".to_string() } else { msg };
        ui.canvas.row_text(xr + 32, r, ROW, text_col(), &line, false);
        let legit_line = if my_legit {
            "Unedited save: Only legit players lobbies let you in"
        } else {
            "Save marked as modified: Only legit lobbies refuse it"
        };
        ui.canvas.row_text(xr + 18, r + ROW, ROW, muted(), legit_line, false);
        if ui.pill(xr + colw - 160, ty + 18 + 2 * ROW + 14, 160, 32, "It's not working", control()) {
            self.trouble = true;
            self.run_checks(base);
        }
        if let Some((ok, n)) = &self.note {
            let ny = ty + 18 + 2 * ROW + 22;
            ui.canvas.circle(xr as f32 + 6.0, (ny + 7) as f32, 3.5, if *ok { GOOD } else { BAD });
            ui.canvas.text(xr + 16, ny, 12.0, muted(), n, false);
        }
        act
    }

    /// Joins the game in a link, once the player said yes.
    pub fn join_link(&mut self, base: &Path, addr: &str) -> Option<Action> {
        // Joining saves this page's settings: read them first.
        if !self.loaded {
            self.load(base);
        }
        self.join(base, addr)
    }

    /// This PC's address at home and the port games are hosted on.
    pub fn host_at(&mut self, base: &Path) -> (Option<String>, u16) {
        if !self.loaded {
            self.load(base);
        }
        (self.lan_ip.clone(), self.port())
    }

    /// A friend's invite, on top of any page.
    pub fn draw_invite(
        &mut self,
        ui: &mut Ui,
        base: &Path,
        has_game: bool,
        sandbox: &Path,
        running: bool,
    ) -> Option<Action> {
        if !self.friends.has_invite() {
            return None;
        }
        let a = real_friends_page::Around {
            base,
            running,
            has_game,
            my_legit: !legit::is_marked(sandbox),
            lan_ip: None,
            game_port: self.port(),
        };
        let addr = self.friends.draw_invite(ui, &a)?;
        // Joining saves this page's settings: read them first.
        if !self.loaded {
            self.load(base);
        }
        self.join(base, &addr)
    }

    fn run_checks(&mut self, base: &Path) {
        self.findings.clear();
        let (tx, rx) = channel();
        let hosting_port = self.port();
        let internet = self.internet;
        let direct = self.direct.clone();
        let lan = self.lan_ip.clone();
        let (state, msg) = read_status(base);
        let code = read_status_code(base);
        std::thread::spawn(move || {
            let _ = tx.send(checks(hosting_port, internet, &direct, lan, &state, &msg, &code));
        });
        self.trouble_rx = Some(rx);
    }

    fn draw_trouble(&mut self, ui: &mut Ui, (x, y0, w, h): (i32, i32, i32, i32), base: &Path) {
        ui.section(x, y0, "It's not working");
        let running = self.trouble_rx.is_some();
        let bw = 110;
        if ui.pill(x + w - bw, y0 - 6, bw, 28, "Close", control()) {
            self.trouble = false;
        }
        if !running && ui.pill(x + w - bw - 10 - 130, y0 - 6, 130, 28, "Check again", control()) {
            self.run_checks(base);
        }
        let top = y0 + 30;
        if running {
            ui.canvas.text(x + 4, top + 6, 13.0, muted(), "Checking your connection...", false);
            return;
        }
        let content: i32 = self.findings.iter().map(|f| 30 + 17 * wrap(&f.fix, 64).len() as i32 + 12).sum();
        let mut y = top - ui.scroll_area(906, x, top, w, h - 30, content);
        for f in &self.findings {
            let lines = wrap(&f.fix, 64);
            let bh = 30 + 17 * lines.len() as i32 + 4;
            ui.canvas.glass_card(x, y, w, bh, CARD_R);
            ui.canvas.circle(x as f32 + 16.0, (y + 16) as f32, 4.0, if f.ok { GOOD } else { BAD });
            ui.canvas.text(x + 28, y + 8, 13.0, text_col(), &f.title, true);
            let mut ly = y + 28;
            for l in lines {
                ui.canvas.text(x + 28, ly, 12.0, muted(), &l, false);
                ly += 17;
            }
            y += bh + 8;
        }
        ui.end_scroll_area();
    }
}

enum Row {
    Head(String),
    Empty(String),
    Lan(String),
    Saved(usize),
    Recent(usize),
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.len() + 1 + word.len() > width {
            out.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line += word;
    }
    if !line.is_empty() {
        out.push(line);
    }
    out
}

/// The game's last multiplayer state and message (touchHLE_multiplayer_status.txt).
fn read_status(base: &Path) -> (String, String) {
    let text = fs::read_to_string(base.join("touchHLE_multiplayer_status.txt")).unwrap_or_default();
    let get = |k: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .unwrap_or("")
            .to_string()
    };
    (get("state"), get("msg"))
}

fn read_status_code(base: &Path) -> String {
    let text = fs::read_to_string(base.join("touchHLE_multiplayer_status.txt")).unwrap_or_default();
    text.lines().find_map(|l| l.strip_prefix("code=")).unwrap_or("").to_string()
}

/// The troubleshooter's checks. Each failed one says what to do.
fn checks(
    port: u16,
    internet: bool,
    direct: &str,
    lan: Option<String>,
    state: &str,
    msg: &str,
    code: &str,
) -> Vec<Finding> {
    let mut f = Vec::new();
    let t = Duration::from_millis(1500);
    // The last attempt, as the game saw it.
    let refusal = match code {
        "protocol" | "build" => Some((
            "The host runs a different version",
            "Both players need the same build. Update both copies (Library > update, or the same release) and try again.",
        )),
        "ipa" => Some((
            "The game files differ",
            "Both players need the stock Spice Bandits HD 1.14 IPA. Re-import the original IPA in the Library.",
        )),
        "legit" => Some((
            "The lobby is for legit players only",
            "Your save is marked as modified (save editor or cheats). Join a lobby without Only legit players, or ask the host to turn it off.",
        )),
        "full" => Some(("The lobby was full", "Wait for a free place or ask the host to open a bigger level.")),
        "started" => Some(("The match had already started", "Join before the host presses READY, or wait for the next match.")),
        _ => None,
    };
    if let Some((title, fix)) = refusal {
        f.push(Finding { ok: false, title: title.into(), fix: fix.into() });
    } else if state == "unreachable" {
        f.push(Finding {
            ok: false,
            title: "The last join could not reach the host".into(),
            fix: msg.to_string(),
        });
    }
    // Is this PC hosting, and is the port usable?
    let local = probe("127.0.0.1", port, t);
    match TcpListener::bind((touchHLE::p2p::net::listen_ip(), port)) {
        Ok(_) if !local => f.push(Finding {
            ok: true,
            title: format!("Port {port} is free on this PC"),
            fix: "Nothing is hosting here right now. Press Host to start; the game listens on this port.".into(),
        }),
        Ok(_) => {}
        Err(_) if local => f.push(Finding {
            ok: true,
            title: format!("Something is listening on port {port}"),
            fix: "If that is your game, hosting works locally. If not, another program has the port: pick another port, or close it and restart hosting.".into(),
        }),
        Err(_) => f.push(Finding {
            ok: false,
            title: format!("Port {port} is in use"),
            fix: "Another program holds this port. Choose another port (for example 8520), or restart the PC, then restart hosting.".into(),
        }),
    }
    // Hosting: can others on the network reach this PC?
    if local {
        if let Some(ip) = &lan {
            if probe(ip, port, t) {
                f.push(Finding {
                    ok: true,
                    title: format!("Reachable on your network at {ip}:{port}"),
                    fix: "Friends on the same Wi-Fi or LAN can join with that address.".into(),
                });
            } else {
                f.push(Finding {
                    ok: false,
                    title: "The firewall is probably blocking the game".into(),
                    fix: format!(
                        "The game answers on this PC but not at {ip}:{port}. Allow touchHLE through the firewall (Windows: Windows Security > Firewall > Allow an app; macOS: System Settings > Network > Firewall > Options), then restart hosting."
                    ),
                });
            }
        }
        if internet {
            f.push(Finding {
                ok: true,
                title: "Internet hosting needs a port forward".into(),
                fix: format!(
                    "On your router, forward TCP port {port} to {} (this PC). Friends then use your public IP and port {port}. Some providers block incoming connections (CGNAT); then use a VPN-style LAN tool both players trust.",
                    lan.clone().unwrap_or_else(|| "this PC's IP".into())
                ),
            });
        } else {
            f.push(Finding {
                ok: true,
                title: "Home network mode".into(),
                fix: "Only players on your network can join. For friends elsewhere switch Who joins to Internet and forward the port.".into(),
            });
        }
    }
    // Joining: can the host's address be reached?
    if let Some((host, hport)) = proto::parse_address(direct) {
        if probe(&host, hport, Duration::from_secs(3)) {
            f.push(Finding {
                ok: true,
                title: format!("{host}:{hport} answers"),
                fix: "The host is reachable. If joining still fails, check the version and game file messages above.".into(),
            });
        } else if is_private(&host) {
            f.push(Finding {
                ok: false,
                title: format!("{host}:{hport} does not answer"),
                fix: "Make sure the host has pressed Host and is in the menus, both PCs are on the same network, and the host allowed touchHLE through their firewall. Then try again.".into(),
            });
        } else {
            f.push(Finding {
                ok: false,
                title: format!("{host}:{hport} does not answer from the internet"),
                fix: "The host must forward the TCP port to their PC and allow touchHLE through their firewall. If you are on the same network as the host, use their LAN IP (like 192.168.x.x) instead of the public IP.".into(),
            });
        }
    } else if !direct.trim().is_empty() {
        f.push(Finding {
            ok: false,
            title: "The address is not valid".into(),
            fix: "Use IP or IP:port, for example 192.168.1.20 or 192.168.1.20:8518.".into(),
        });
    }
    if f.iter().all(|x| x.ok) {
        f.push(Finding {
            ok: true,
            title: "Still stuck?".into(),
            fix: "Both players: same build, stock 1.14 IPA, restart the game, host first and wait in the menus, then join. Help > Multiplayer and hosting has more.".into(),
        });
    }
    f
}
