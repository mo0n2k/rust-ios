//! The emulator side of multiplayer: catches the requests Spice Bandits
//! sends to its old server, hands them to the room server (on the host) or
//! the network (on a client), and feeds server events back into the game.
//!
//! Everything that touches the game runs on the emulator's main thread: a
//! repeating NSTimer (target: a plain NSObject, selector `self`) fires about
//! 20 times a second, and its send is caught here as the "pump". Events are
//! fed in as `-[O5Player processResponse:]` with `R: "RCPTID"`, like the
//! game's demo mode seeds its own events.

use super::net::{now_ms, Net, NetEvent};
use super::room::{self, Out, Phase, Room, To};
use super::{int, proto, record, stats, watch, write_status, NetStats, Role};
use crate::frameworks::foundation::ns_string::{self, get_static_str};
use crate::frameworks::foundation::NSInteger;
use crate::objc::{id, msg, msg_class, nil, SEL};
use crate::Environment;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

static SESSION: Mutex<Option<Session>> = Mutex::new(None);
/// Messages to show once the game can show them.
static LATER: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The pump timer's target object (0 until made).
static PUMP: AtomicU32 = AtomicU32::new(0);
static PUMP_MADE: AtomicBool = AtomicBool::new(false);
/// A lobby joined through the multiplayer screen is open.
static LOBBY_OPEN: AtomicBool = AtomicBool::new(false);
/// A multiplayer game was started (its room data went in).
static IN_GAME: AtomicBool = AtomicBool::new(false);

/// The address shown in the watermark: the host's, or "hosting :port".
pub fn address() -> Option<String> {
    with(|s| match &s.role {
        Role::Host { port } => format!("hosting :{port}"),
        Role::Client { host, port } => format!("{host}:{port}"),
        Role::Replay => "replay".into(),
    })
}

/// True from the start of an online game until it ends.
pub fn in_game() -> bool {
    IN_GAME.load(Ordering::Relaxed)
}

/// True while the lobby of an online game is open.
pub fn lobby_open() -> bool {
    super::active() && LOBBY_OPEN.load(Ordering::Relaxed)
}

/// How many players are connected, this one included.
pub fn player_count() -> usize {
    with(|s| {
        if s.is_host() {
            s.room.players.len()
        } else {
            s.peers.len()
        }
    })
    .unwrap_or(0)
}

#[derive(Default)]
struct Sels {
    noop: u32,
    offline_req: u32,
    get_post: u32,
    room_async: u32,
    join: u32,
    back: u32,
    enter_room: u32,
    draw: u32,
    sync_failed: u32,
    save: u32,
    do_save: u32,
    do_save_dict: u32,
}
static SELS: std::sync::OnceLock<Sels> = std::sync::OnceLock::new();

fn sel_bits(sel: SEL) -> u32 {
    let mut r = [0u32; 1];
    crate::abi::GuestArg::to_regs(sel, &mut r);
    r[0]
}
fn id_bits(o: id) -> u32 {
    let mut r = [0u32; 1];
    crate::abi::GuestArg::to_regs(o, &mut r);
    r[0]
}
fn sel_from(bits: u32) -> SEL {
    crate::abi::GuestArg::from_regs(&[bits])
}
fn id_from(bits: u32) -> id {
    crate::abi::GuestArg::from_regs(&[bits])
}

pub fn install(objc: &crate::objc::ObjC) {
    let get = |n: &str| objc.lookup_selector(n).map_or(0, sel_bits);
    let _ = SELS.set(Sels {
        noop: get("self"),
        offline_req: get("offlineRequestToModule:withParams:"),
        get_post: get("asyncRequestToModule:withGETParams:POSTParams:"),
        room_async: get("modRoomAsync:"),
        join: get("joinGameWithConfig:roomId:existingMapList:"),
        back: get("back:"),
        enter_room: get("enterRoom:"),
        draw: get("drawView:"),
        sync_failed: get("handleSyncFailed"),
        save: get("saveUserData"),
        do_save: get("doSaveUserData"),
        do_save_dict: get("doSaveUserDataDictionary:"),
    });
}

pub fn show_later(msg: &str) {
    LATER.lock().unwrap().push(msg.to_string());
    // Even without a session the pump runs to show it.
    super::ACTIVE.store(true, Ordering::Relaxed);
}

fn class_is(env: &mut Environment, receiver: id, name: &str) -> bool {
    if receiver == nil {
        return false;
    }
    let class = crate::objc::ObjC::read_isa(receiver, &env.mem);
    env.objc.try_get_class_name(class) == Some(name)
}

/// Called for every message send while multiplayer is on. Returns the
/// selector to send instead (`self` to drop a send).
pub fn on_message(env: &mut Environment, receiver: id, selector: SEL) -> SEL {
    let Some(s) = SELS.get() else {
        return selector;
    };
    let bits = sel_bits(selector);
    if bits == 0 {
        return selector;
    }
    if bits == s.noop {
        if id_bits(receiver) == PUMP.load(Ordering::Relaxed) && receiver != nil {
            let regs = *env.cpu.regs();
            pump(env);
            *env.cpu.regs_mut() = regs;
        }
        return selector;
    }
    if !PUMP_MADE.load(Ordering::Relaxed) && (bits == s.draw || bits == s.offline_req) {
        PUMP_MADE.store(true, Ordering::Relaxed);
        let regs = *env.cpu.regs();
        make_pump(env);
        *env.cpu.regs_mut() = regs;
    }
    if bits == s.offline_req && class_is(env, receiver, "TDPlayer") {
        let regs = *env.cpu.regs();
        let module: id = id_from(regs[2]);
        let params: id = id_from(regs[3]);
        let handled = request(env, module, params);
        *env.cpu.regs_mut() = regs;
        if handled {
            // The game's offline server must not answer it too (it would
            // launch waves on its own, or start a one-player room).
            env.cpu.regs_mut()[2] = id_bits(get_static_str(env, "p2pHandled"));
        }
        return selector;
    }
    if bits == s.get_post && class_is(env, receiver, "TDPlayer") {
        let regs = *env.cpu.regs();
        let module: id = id_from(regs[2]);
        if module != nil && ns_string::to_rust_string(env, module) == "snapshot" {
            // The POST parameters are the first stack argument.
            let post: id = env
                .mem
                .read(crate::mem::Ptr::<id, false>::from_bits(regs[13]));
            let get: id = id_from(regs[3]);
            snapshot_posted(env, get, post);
        }
        *env.cpu.regs_mut() = regs;
        return selector;
    }
    if (bits == s.save || bits == s.do_save || bits == s.do_save_dict) && watch::watching() {
        return sel_from(s.noop);
    }
    if bits == s.room_async && class_is(env, receiver, "TDPlayer") {
        let regs = *env.cpu.regs();
        let roomid = regs[2] as i32;
        if LOBBY_OPEN.load(Ordering::Relaxed) || IN_GAME.load(Ordering::Relaxed) {
            if roomid == 0 {
                LOBBY_OPEN.store(false, Ordering::Relaxed);
                with(|s| s.lobby_closed());
                // As the game's own code does when leaving a room: kept, the
                // room's players would leak into the next level.
                () = msg![env; receiver clearRoomData];
            } else {
                with(|s| s.request("room", json!({"roomid": roomid})));
            }
            *env.cpu.regs_mut() = regs;
            // Answered by the room server, not the offline stand-in.
            return sel_from(s.noop);
        }
        *env.cpu.regs_mut() = regs;
        return selector;
    }
    if bits == s.join && class_is(env, receiver, "MatchMakingViewController") {
        let regs = *env.cpu.regs();
        let config = regs[2] as i32;
        lobby_opened(env, config);
        *env.cpu.regs_mut() = regs;
        return selector;
    }
    if bits == s.back && class_is(env, receiver, "MatchMakingViewController") {
        LOBBY_OPEN.store(false, Ordering::Relaxed);
        with(|s| s.lobby_closed());
        if watch::watching() {
            watch::leave_in(0.0);
        }
        return selector;
    }
    if bits == s.enter_room && class_is(env, receiver, "EAGLView") {
        // A player joins the host's level, whichever level their own lobby
        // was opened on.
        if let Some(config) = with(|s| s.game_config).flatten() {
            if IN_GAME.load(Ordering::Relaxed) {
                env.cpu.regs_mut()[2] = config as u32;
            }
        }
        return selector;
    }
    if bits == s.sync_failed && class_is(env, receiver, "TDEventProxy") {
        with(|s| s.desyncs += 1);
        return selector;
    }
    selector
}

/// The same while a level played alone is recorded: only listens.
pub fn on_message_alone(env: &mut Environment, receiver: id, selector: SEL) -> SEL {
    let Some(s) = SELS.get() else {
        return selector;
    };
    let bits = sel_bits(selector);
    if bits == 0
        || (bits != s.offline_req && bits != s.get_post)
        || !class_is(env, receiver, "TDPlayer")
    {
        return selector;
    }
    let regs = *env.cpu.regs();
    let module: id = id_from(regs[2]);
    let mut send = selector;
    if module != nil {
        let module = ns_string::to_rust_string(env, module).to_string();
        if bits == s.offline_req && module == "broadcast" {
            let params = to_json(env, id_from(regs[3]));
            if let Some((kind, data)) = room::broadcast_event(&params) {
                record::event(&kind, &data);
            }
        } else if bits == s.get_post && module == "snapshot" {
            let post: id = env
                .mem
                .read(crate::mem::Ptr::<id, false>::from_bits(regs[13]));
            if let Some(snapshot) = read_snapshot(env, post) {
                record::event("gameSync", &room::sync_data(snapshot, 1));
            }
            // Only made for the recording: there is no server to send it to.
            send = sel_from(s.noop);
        }
    }
    *env.cpu.regs_mut() = regs;
    send
}

/// Alone: has the game make a snapshot, which [on_message_alone] picks up.
pub(super) fn ask_for_snapshot(env: &mut Environment) {
    inject(
        env,
        &json!({"type": "doSendSnapshot", "data": {"requestid": 1}, "R": "RCPTID"}),
    );
}

/// The game's data about the open room.
pub(super) fn room_data(env: &mut Environment) -> Option<Value> {
    let p = player(env);
    if p == nil || msg![env; p demo] {
        return None;
    }
    let room: id = msg![env; p roomData];
    (room != nil).then(|| to_json(env, room))
}

fn with<R>(f: impl FnOnce(&mut Session) -> R) -> Option<R> {
    SESSION.lock().unwrap().as_mut().map(f)
}

fn make_pump(env: &mut Environment) {
    let target: id = msg_class![env; NSObject new];
    PUMP.store(id_bits(target), Ordering::Relaxed);
    let sel = sel_from(SELS.get().unwrap().noop);
    let _: id = msg_class![env; NSTimer scheduledTimerWithTimeInterval:(0.05f64)
                                                              target:target
                                                            selector:sel
                                                            userInfo:nil
                                                             repeats:true];
    log!("Multiplayer: event pump running");
}

// ---------- game <-> JSON ----------

/// A game object (dictionaries, arrays, strings, numbers) as JSON, walked
/// on the host side (the game's own JSON writer is slow in the emulator).
pub(crate) fn to_json(env: &mut Environment, obj: id) -> Value {
    to_json_depth(env, obj, 0)
}

fn to_json_depth(env: &mut Environment, obj: id, depth: u32) -> Value {
    use crate::frameworks::foundation::NSUInteger;
    if obj == nil || depth > 32 {
        return Value::Null;
    }
    let string_class: id = msg_class![env; NSString class];
    if msg![env; obj isKindOfClass:string_class] {
        return json!(ns_string::to_rust_string(env, obj).to_string());
    }
    let number_class: id = msg_class![env; NSNumber class];
    if msg![env; obj isKindOfClass:number_class] {
        let f: f64 = msg![env; obj doubleValue];
        return if f.fract() == 0.0 && f.abs() < 1e15 {
            json!(f as i64)
        } else {
            json!(f)
        };
    }
    let dict_class: id = msg_class![env; NSDictionary class];
    if msg![env; obj isKindOfClass:dict_class] {
        let keys: id = msg![env; obj allKeys];
        let n: NSUInteger = msg![env; keys count];
        let mut m = serde_json::Map::new();
        for i in 0..n {
            let k: id = msg![env; keys objectAtIndex:i];
            let v: id = msg![env; obj objectForKey:k];
            let key = if msg![env; k isKindOfClass:string_class] {
                ns_string::to_rust_string(env, k).to_string()
            } else {
                let d: id = msg![env; k description];
                ns_string::to_rust_string(env, d).to_string()
            };
            m.insert(key, to_json_depth(env, v, depth + 1));
        }
        return Value::Object(m);
    }
    let array_class: id = msg_class![env; NSArray class];
    if msg![env; obj isKindOfClass:array_class] {
        let n: NSUInteger = msg![env; obj count];
        let mut a = Vec::with_capacity(n as usize);
        for i in 0..n {
            let v: id = msg![env; obj objectAtIndex:i];
            a.push(to_json_depth(env, v, depth + 1));
        }
        return Value::Array(a);
    }
    Value::Null
}

/// JSON as game objects (mutable dictionaries and arrays, autoreleased).
pub(crate) fn from_json(env: &mut Environment, v: &Value) -> id {
    match v {
        Value::Null => msg_class![env; NSNull null],
        Value::Bool(b) => msg_class![env; NSNumber numberWithBool:(*b)],
        Value::Number(n) => {
            if let Some(i) = n.as_i64().filter(|i| i32::try_from(*i).is_ok()) {
                msg_class![env; NSNumber numberWithInt:(i as i32)]
            } else {
                msg_class![env; NSNumber numberWithDouble:(n.as_f64().unwrap_or(0.0))]
            }
        }
        Value::String(s) => {
            let o = ns_string::from_rust_string(env, s.clone());
            crate::objc::autorelease(env, o)
        }
        Value::Array(a) => {
            let arr: id = msg_class![env; NSMutableArray array];
            for e in a {
                let o = from_json(env, e);
                () = msg![env; arr addObject:o];
            }
            arr
        }
        Value::Object(m) => {
            let dict: id = msg_class![env; NSMutableDictionary dictionary];
            for (k, e) in m {
                let o = from_json(env, e);
                let key = ns_string::from_rust_string(env, k.clone());
                () = msg![env; dict setObject:o forKey:key];
                crate::objc::release(env, key);
            }
            dict
        }
    }
}

fn player(env: &mut Environment) -> id {
    msg_class![env; TDSession player]
}

pub(crate) fn user_data_value(env: &mut Environment, key: &'static str) -> Value {
    let p = player(env);
    if p == nil {
        return Value::Null;
    }
    let ud: id = msg![env; p userData];
    if ud == nil {
        return Value::Null;
    }
    let k = get_static_str(env, key);
    let v: id = msg![env; ud objectForKey:k];
    to_json(env, v)
}

pub(super) fn inject(env: &mut Environment, body: &Value) {
    let p = player(env);
    if p == nil {
        return;
    }
    let dict = from_json(env, body);
    if dict == nil {
        log!("Multiplayer: could not build {}", body);
        return;
    }
    () = msg![env; p processResponse:dict];
}

fn alert(env: &mut Environment, text: &str) {
    let text = &if crate::lang::game_can_draw() {
        crate::lang::tr(text)
    } else {
        text.into()
    };
    let title = get_static_str(env, "Multiplayer");
    let message = ns_string::from_rust_string(env, text.to_string());
    let ok = get_static_str(env, "OK");
    let alert: id = msg_class![env; UIAlertView new];
    () = msg![env; alert setTitle:title];
    () = msg![env; alert setMessage:message];
    let i: NSInteger = msg![env; alert addButtonWithTitle:ok];
    () = msg![env; alert setCancelButtonIndex:i];
    () = msg![env; alert show];
    crate::objc::release(env, alert);
    crate::objc::release(env, message);
}

/// What the lobby shows for this player.
pub(super) fn my_profile(env: &mut Environment) -> Value {
    let p = player(env);
    let ud: id = if p == nil { nil } else { msg![env; p userData] };
    let mut m = serde_json::Map::new();
    if ud != nil {
        for key in [
            "userid",
            "screenname",
            "dress",
            "level",
            "rank",
            "rank_short",
            "xppoints",
            "specialability",
            "lastgamescore",
            "up_freeze",
            "up_wizard",
            "up_career",
            "up_miner",
            "up_pharm",
            "up_actdef",
            "up_interest",
        ] {
            let k = get_static_str(env, key);
            let v: id = msg![env; ud objectForKey:k];
            let j = to_json_value(env, v);
            if !j.is_null() {
                m.insert(key.into(), j);
            }
        }
    }
    // The lobby reads these as C strings and crashes on nil.
    for (k, d) in [
        ("screenname", "Player"),
        ("rank", "cadet"),
        ("rank_short", "cdt"),
    ] {
        if !m.get(k).is_some_and(|v| v.is_string()) {
            m.insert(k.into(), json!(d));
        }
    }
    m.entry("level").or_insert(json!(1));
    crate::looks::game::add_to_profile(&mut m);
    Value::Object(m)
}

fn to_json_value(env: &mut Environment, v: id) -> Value {
    to_json(env, v)
}

// ---------- hooks ----------

/// The game sent `module` to its server. True when multiplayer took it.
fn request(env: &mut Environment, module: id, params: id) -> bool {
    if module == nil {
        return false;
    }
    let module = ns_string::to_rust_string(env, module).to_string();
    let lobby = LOBBY_OPEN.load(Ordering::Relaxed);
    let game = IN_GAME.load(Ordering::Relaxed);
    let take = match module.as_str() {
        "joinGame" | "quickmatch" | "matchMaking" | "room" | "bgsyncroom" => lobby || game,
        "launchWave" | "placeBuilding" | "changeBuilding" | "removeTower" | "broadcast"
        | "chat" | "sendChatLine" | "sendLine" | "IgnoreChatUser" | "lagometer" => game,
        _ => false,
    };
    if !take {
        return watch::watching() && watch::changes_save(&module);
    }
    let params = to_json(env, params);
    if std::env::var_os("TOUCHHLE_MP_DEBUG").is_some() && module != "lagometer" {
        log!("Multiplayer: request {} {}", module, params);
    }
    // joinGame was already announced when the lobby opened.
    if module != "joinGame" {
        with(|s| s.request(&module, params));
    }
    // broadcast's local echo is how the sender's own game applies it.
    module != "broadcast"
}

/// Debug: the game's tower, tower-art and player tables (fixed addresses
/// in the 1.14 binary).
fn probe_tables(env: &mut Environment) {
    use crate::mem::ConstPtr;
    let rd = |env: &Environment, a: u32| -> u32 { env.mem.read(ConstPtr::<u32>::from_bits(a)) };
    let vec = |env: &Environment, a: u32| -> Vec<u32> {
        let (b, e) = (rd(env, a), rd(env, a + 4));
        if b == 0 || e < b || e - b > 4096 {
            return Vec::new();
        }
        (b..e).step_by(4).map(|p| rd(env, p)).collect()
    };
    let towers = vec(env, 0x47ed08);
    let res: Vec<(u32, u32, u32)> = vec(env, 0x47ecf8)
        .iter()
        .map(|&r| (rd(env, r), rd(env, r + 4), rd(env, r + 8)))
        .collect();
    let players: Vec<u32> = vec(env, 0x47ed88).iter().map(|&p| rd(env, p + 4)).collect();
    let owners: Vec<u32> = res
        .iter()
        .map(|r| r.0)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let t: Vec<Vec<u32>> = towers
        .iter()
        .map(|&t| (0x40..0x74).step_by(4).map(|o| rd(env, t + o)).collect())
        .collect();
    log!(
        "Multiplayer: probe towers(owner,res)={:?} res={} owners={:?} players={:?}",
        t,
        res.len(),
        owners,
        players
    );
}

fn snapshot_posted(env: &mut Environment, get: id, post: id) {
    if !IN_GAME.load(Ordering::Relaxed) {
        return;
    }
    let get = to_json(env, get);
    let Some(data) = read_snapshot(env, post) else {
        return;
    };
    if std::env::var_os("TOUCHHLE_MP_DEBUG").is_some() {
        log!("Multiplayer: snapshot body {}", data);
    }
    with(|s| {
        s.request(
            "snapshot",
            json!({"requestid": get["requestid"], "data": data}),
        )
    });
}

/// The snapshot the game made, with what the others need added to it.
fn read_snapshot(env: &mut Environment, post: id) -> Option<Value> {
    let post = to_json(env, post);
    let data = if post["data"].is_null() {
        post.clone()
    } else {
        post["data"].clone()
    };
    // The game writes its snapshot as a JSON string with NULs between
    // tokens; the original server stored it as an object.
    let mut data = match data {
        Value::String(text) => serde_json::from_str(&text.replace('\0', "")).unwrap_or(Value::Null),
        v => v,
    };
    if !data.is_object() {
        log!("Multiplayer: unreadable snapshot");
        return None;
    }
    // The game leaves towers out (the server kept its own list); without
    // them every gameSync would remove all towers, so read the host's.
    data["towers"] = Value::Array(host_towers(env));
    // The receiving side reads missiles under a shorter name.
    if let Some(n) = data.as_object_mut().and_then(|m| m.remove("tower_nukes")) {
        data["nukes"] = n;
    }
    // Not the game's: for those who watch, who earn nothing themselves.
    if let Some(level) = record::Level::open(env) {
        data["viewMoney"] = json!(level.money);
    }
    Some(data)
}

/// Off (TOUCHHLE_MP_SMOOTH=0) for the original game's enemy movement.
pub(super) fn smooth() -> bool {
    std::env::var("TOUCHHLE_MP_SMOOTH").map_or(true, |v| v != "0")
}

/// How old a snapshot is when the game gets it, in ms: half a round trip
/// plus the average wait for the 50 ms event pump.
fn snapshot_age() -> f64 {
    let ping = match stats::LAST_PING.load(Ordering::Relaxed) {
        u32::MAX => 0, // no reply yet
        ms => ms.min(1000),
    };
    f64::from(ping) / 2.0 + 25.0
}

/// This game's towers in a stable, comparable form for desync checks.
pub(super) fn tower_summary(env: &mut Environment) -> Vec<Value> {
    let mut t: Vec<Value> = host_towers(env).iter().map(tower_key).collect();
    t.sort_by_key(|v| v.to_string());
    t
}

/// A snapshot's tower as it is in a [tower_summary].
pub(super) fn tower_key(t: &Value) -> Value {
    json!([t["x"], t["y"], t["type"], t["player"], t["level"]])
}

/// Events that give a player whose towers are `theirs` the host's towers
/// (`mine`, both as [tower_summary] lists): towers the host doesn't have go,
/// ones it has come back. A tower that only differs in level is left to the
/// snapshot, which carries levels.
pub(super) fn tower_fixes(mine: &[Value], theirs: &[Value]) -> Vec<Value> {
    // Everything but the level: tile, type and owner.
    let same = |a: &Value, b: &Value| (0..4).all(|i| a[i] == b[i]);
    let remove = theirs
        .iter()
        .filter(|t| !mine.iter().any(|m| same(m, t)))
        .map(|t| json!({"type": "removeTower", "data": {"x": t[0], "y": t[1]}}));
    let place = mine
        .iter()
        .filter(|m| !theirs.iter().any(|t| same(m, t)))
        .map(|m| {
            json!({"type": "buildingPlaced", "data": {"building": {
                "x": m[0], "y": m[1], "type": m[2], "player": m[3], "level": 1}}})
        });
    remove.chain(place).collect()
}

/// The host game's towers as gameSync entries, read from its tower list
/// (fixed addresses and field offsets of the 1.14 binary).
fn host_towers(env: &mut Environment) -> Vec<Value> {
    use crate::mem::ConstPtr;
    const TOWERS: u32 = 0x47ed08; // std::vector<CTower*>
    let rd = |env: &Environment, a: u32| -> u32 { env.mem.read(ConstPtr::<u32>::from_bits(a)) };
    let rb = |env: &Environment, a: u32| -> u8 { env.mem.read(ConstPtr::<u8>::from_bits(a)) };
    let (begin, end) = (rd(env, TOWERS), rd(env, TOWERS + 4));
    if begin == 0 || end < begin || end - begin > 4 * 4096 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for slot in (begin..end).step_by(4) {
        let t = rd(env, slot);
        // 0x40: placed and active; 0x194: being removed.
        if t == 0 || rb(env, t + 0x40) & 1 == 0 || rb(env, t + 0x194) & 1 != 0 {
            continue;
        }
        let art = rd(env, t + 0xf0);
        if art == 0 {
            continue;
        }
        let setting_ptr = rd(env, t + 0x6c);
        let setting = if setting_ptr == 0 {
            String::new()
        } else {
            let p = ConstPtr::<u8>::from_bits(setting_ptr);
            let bytes = env.mem.cstr_at(p);
            String::from_utf8_lossy(&bytes[..bytes.len().min(32)]).into_owned()
        };
        out.push(json!({
            "x": rd(env, t + 0x44) as i32,
            "y": rd(env, t + 0x48) as i32,
            "type": rd(env, art + 4) as i32,
            "player": rd(env, t + 0x58) as i32,
            "level": rd(env, t + 0x68) as i32,
            "setting": setting,
        }));
    }
    out
}

/// Puts level `map` where the game's own downloader would, if it isn't there
/// yet. The game only downloads a level when its location is opened, so a
/// player who joined from another one would load forever without this.
pub(crate) fn ensure_map(env: &mut Environment, map: i64) {
    let xml = format!("maps/map_{map}.xml");
    let downloads = env.fs.home_directory().join("Library/Caches/downloads");
    let bundled = env.bundle.bundle_path().join(&xml);
    if map <= 0 || env.fs.is_file(&bundled) || env.fs.is_file(&downloads.join(&xml)) {
        return;
    }
    match unzip_map(env, map, &downloads) {
        Ok(n) => {
            log!("Multiplayer: got the host's level (map {}, {} files)", map, n);
        }
        Err(e) => {
            log!("Multiplayer: no files for the host's level (map {}): {}", map, e);
            alert(
                env,
                "You don't have the files for this level. Get them on the launcher's Server files page.",
            );
        }
    }
}

fn unzip_map(
    env: &mut Environment,
    map: i64,
    downloads: &crate::fs::GuestPathBuf,
) -> Result<usize, String> {
    use std::io::Read;
    let path = room::assets_root().join("tdlevels").join(format!("{map}.zip"));
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let mut files = 0;
    // The map's xml last: it marks the level as there.
    let mut order: Vec<usize> = (0..zip.len()).collect();
    let xml = format!("maps/map_{map}.xml");
    let last = (0..zip.len()).find(|&i| zip.by_index(i).is_ok_and(|f| f.name() == xml));
    let last = last.ok_or("the level file has no map")?;
    order.retain(|&i| i != last);
    order.push(last);
    for i in order {
        let mut f = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = f.name().to_string();
        let plain = name.split('/').all(|p| !p.is_empty() && p != "." && p != "..");
        if f.is_dir() || !name.starts_with("maps/") || !plain || name.contains('\\') {
            continue;
        }
        let mut data = Vec::new();
        f.read_to_end(&mut data).map_err(|e| e.to_string())?;
        let to = downloads.join(&name);
        if let Some(dir) = to.parent() {
            env.fs
                .create_dir_all(dir)
                .map_err(|_| "can't make a folder".to_string())?;
        }
        env.fs
            .write(&to, &data)
            .map_err(|_| format!("can't write {name}"))?;
        files += 1;
    }
    Ok(files)
}

fn lobby_opened(env: &mut Environment, config: i32) {
    watch::lobby_opened();
    LOBBY_OPEN.store(true, Ordering::Relaxed);
    let host = with(|s| matches!(s.role, Role::Host { .. })).unwrap_or(false);
    if host {
        // The level data for this lobby, made from the app's own levels.
        let configs = user_data_value(env, "configs");
        let entry = configs
            .as_array()
            .and_then(|a| {
                a.iter()
                    .find(|c| int(&c["configid"]) == config as i64)
                    .cloned()
            })
            .unwrap_or(Value::Null);
        let offline = user_data_value(env, "offlineConfigs");
        let mut template = room::template_for(&entry, &offline);
        // The map grid lets extra bases and Camps spawns go on walkable tiles.
        let map = int(&entry["map"]);
        let mut grid = room::Grid::load(&room::assets_root(), map);
        if grid.is_none() && int(&entry["gametype"]) == room::COMPETITION {
            // Without the server files, the game's own copy of the map.
            let xml = format!("maps/map_{map}.xml");
            let downloads = env.fs.home_directory().join("Library/Caches/downloads");
            grid = [downloads.join(&xml), env.bundle.bundle_path().join(&xml)]
                .iter()
                .filter_map(|path| env.fs.read(path).ok())
                .find_map(|bytes| room::Grid::parse(&String::from_utf8_lossy(&bytes)));
        }
        if let (Some(t), Some(grid)) = (template.as_mut(), grid) {
            t[room::GRID_KEY] = grid.to_value();
        }
        let max = room::max_players(&entry);
        log!(
            "Multiplayer: hosting a {} lobby on level {} (map {}), up to {} players{}",
            room::mode_name(int(&entry["gametype"])),
            config,
            entry["map"],
            max,
            if template.is_none() {
                ", no level data!"
            } else {
                ""
            }
        );
        with(|s| s.host_lobby(config, template, max));
    } else {
        with(|s| s.request("joinGame", json!({"config": config})));
    }
}

// ---------- the session ----------

#[derive(Clone, Debug, PartialEq)]
enum Link {
    Connecting,
    Connected,
    Hosting,
    Reconnecting(u32),
    Closed(String),
}

/// Someone watching this host's game. Not a player: the room knows nothing of
/// them.
struct Spectator {
    conn: u32,
    /// Their lobby is open, so they are told about it and taken into the game.
    lobby: bool,
    /// Their level is open: they get everything that happens.
    live: bool,
}

/// More than enough, and it keeps the host's upload small.
const MAX_SPECTATORS: usize = 8;

fn spectators_allowed() -> bool {
    std::env::var("TOUCHHLE_SPECTATORS").is_ok_and(|v| v == "1")
}

enum Action {
    Inject(Value),
    Alert(String),
}

pub struct Session {
    role: Role,
    net: Net,
    ipa: String,
    legit: bool,
    legit_only: bool,
    name: Option<String>,
    profile: Option<Value>,
    link: Link,
    my_slot: u8,
    /// Host: the room server and which connection is which player.
    room: Room,
    slots: HashMap<u32, u8>,
    names: HashMap<u8, (String, bool)>,
    /// Client: the host's players and their pings, for the panel.
    peers: Vec<(String, u8, Option<f32>, bool)>,
    hello_due: bool,
    inbox: VecDeque<Action>,
    /// Level the game being started is on.
    pub game_config: Option<i32>,
    /// 0 idle, 1 waiting for the room to be built, 2 playing.
    watch: u8,
    watch_since: f64,
    /// When this game broadcast its own playerIsReady this match. Its match
    /// clock starts then; before that it ignores doSendSnapshot.
    local_ready: Option<f64>,
    /// Launcher joins: walk the menus to the lobby. (next tap time, step,
    /// tries, mode row).
    auto_lobby: Option<(f64, usize, u32, f32)>,
    started: f64,
    ping_n: u64,
    last_ping: f64,
    last_snapshot_ask: f64,
    /// Host: bases that have fallen, to send that on at once.
    fallen_bases: usize,
    snapshot_n: u64,
    snapshots_unanswered: u32,
    last_sync: Option<f64>,
    syncs: u32,
    sync_failures: u32,
    pub desyncs: u32,
    /// Desyncs that a later check or snapshot put right.
    repaired: u32,
    last_resync: Option<f64>,
    /// Client: told it drifted, waiting for the corrective snapshot.
    repair_pending: bool,
    last_check: f64,
    /// Host: tower lists the others reported, checked against its own.
    checks: Vec<(u8, Value)>,
    /// Host: checks in a row that disagreed, per player.
    streak: HashMap<u8, u32>,
    rates: stats::Rates,
    last_rates: f64,
    last_peers: f64,
    spectators: Vec<Spectator>,
    /// Host: what opened the running match here, for those who come to watch.
    opened: Option<Value>,
    /// The replay being watched.
    feed: Option<watch::Feed>,
}

const SNAPSHOT_EVERY_MS: f64 = 5000.0;
/// Longest wait after the match starts for the game's own ready
/// broadcast. Past it, snapshots are polled and misses counted anyway.
const READY_GRACE_MS: f64 = 30_000.0;

/// When this game's match clock started: its own ready broadcast, or the
/// grace deadline if it never sent one. None while the level is loading.
fn clock_start(local_ready: Option<f64>, watch_since: f64, now: f64) -> Option<f64> {
    local_ready.or((now - watch_since >= READY_GRACE_MS).then_some(watch_since + READY_GRACE_MS))
}

/// Host: whether to ask the game for a snapshot now. Some(missed) when one
/// is due; `missed` is true when the previous request went unanswered.
fn snapshot_due(now: f64, clock: Option<f64>, last_ask: f64, unanswered: u32) -> Option<bool> {
    clock?;
    (now - last_ask >= SNAPSHOT_EVERY_MS).then_some(unanswered > 0)
}

impl Session {
    pub fn start(
        role: Role,
        ipa: String,
        legit: bool,
        legit_only: bool,
        name: Option<String>,
    ) -> Result<(), String> {
        let (net, link) = match &role {
            Role::Host { port } => match Net::host(*port) {
                Ok(n) => (n, Link::Hosting),
                Err(e) => {
                    let msg = if e.kind() == std::io::ErrorKind::AddrInUse {
                        format!("Can't host: port {port} is already in use. Close the other game or program using it, or pick another port in the launcher.")
                    } else {
                        format!("Can't host on port {port}: {e}")
                    };
                    write_status("error", "port", &msg);
                    return Err(msg);
                }
            },
            Role::Client { host, port } => (Net::join(host.clone(), *port), Link::Connecting),
            Role::Replay => (Net::empty(), Link::Connected),
        };
        let host = matches!(role, Role::Host { .. });
        let mut session = Session::new(role, net, link);
        session.ipa = ipa;
        session.legit = legit;
        session.legit_only = legit_only;
        session.name = name;
        if session.role != Role::Replay {
            write_status(if host { "hosting" } else { "connecting" }, "", "");
        }
        *SESSION.lock().unwrap() = Some(session);
        Ok(())
    }

    fn new(role: Role, net: Net, link: Link) -> Session {
        let host = matches!(role, Role::Host { .. });
        Session {
            role,
            net,
            ipa: String::new(),
            legit: false,
            legit_only: false,
            name: None,
            profile: None,
            link,
            my_slot: if host { 1 } else { 0 },
            room: Room::default(),
            slots: HashMap::new(),
            names: HashMap::new(),
            peers: Vec::new(),
            hello_due: false,
            inbox: VecDeque::new(),
            game_config: None,
            watch: 0,
            watch_since: 0.0,
            local_ready: None,
            auto_lobby: None,
            started: now_ms(),
            ping_n: 0,
            last_ping: 0.0,
            last_snapshot_ask: 0.0,
            fallen_bases: 0,
            snapshot_n: 0,
            snapshots_unanswered: 0,
            last_sync: None,
            syncs: 0,
            sync_failures: 0,
            desyncs: 0,
            repaired: 0,
            last_resync: None,
            repair_pending: false,
            last_check: 0.0,
            checks: Vec::new(),
            streak: HashMap::new(),
            rates: stats::Rates::new(),
            last_rates: 0.0,
            last_peers: 0.0,
            spectators: Vec::new(),
            opened: None,
            feed: None,
        }
    }

    fn is_host(&self) -> bool {
        matches!(self.role, Role::Host { .. })
    }

    fn my_name(&self) -> String {
        self.name.clone().unwrap_or_else(|| {
            self.profile
                .as_ref()
                .and_then(|p| p["screenname"].as_str().map(str::to_string))
                .unwrap_or_else(|| "Player".into())
        })
    }

    fn set_profile(&mut self, mut profile: Value) {
        if let Some(n) = &self.name {
            profile["screenname"] = json!(n);
        }
        let empty = profile["userid"].as_str().is_none_or(|s| s.is_empty());
        if empty {
            profile["userid"] = json!(format!("p2p-{}", self.my_name()));
        }
        self.profile = Some(profile.clone());
        if self.is_host() {
            let name = self.my_name();
            self.names.insert(1, (name.clone(), self.legit));
            let out = self.room.add_player(1, &name, profile, self.legit);
            self.deliver(out);
            self.update_beacon();
        }
    }

    fn update_beacon(&self) {
        if !self.is_host() {
            return;
        }
        let Role::Host { port } = self.role else {
            return;
        };
        let config = self.room.config;
        *self.net.beacon.lock().unwrap() = json!({
            "id": std::process::id(),
            "name": self.my_name(),
            "port": port,
            "proto": proto::PROTOCOL,
            "build": proto::build_id(),
            "players": self.room.players.len(),
            "max": self.room.max,
            "config": config,
            "mode": self.room.template.as_ref().map(|t| room::mode_name(int(&t["gametype"]))),
            "legit_only": self.legit_only,
            "ipa": self.ipa,
            "playing": self.room.phase != Phase::Lobby,
            "watch": spectators_allowed(),
        });
    }

    fn host_lobby(&mut self, config: i32, template: Option<Value>, max: usize) {
        let out = self.room.set_lobby(template.map(|t| (config, t, max)));
        self.deliver(out);
        // More people may have connected than this level takes.
        while self.room.players.len() > self.room.max {
            let Some(slot) = self.room.players.iter().map(|p| p.slot).max() else {
                break;
            };
            let conn = self.slots.iter().find(|(_, &s)| s == slot).map(|(&c, _)| c);
            let Some(conn) = conn else { break };
            log!("Multiplayer: no room for player {} on this level", slot);
            self.net.send_and_close(conn, &proto::Refusal::Full.to_msg());
            self.closed(conn, "this level takes fewer players".into());
        }
        self.update_beacon();
    }

    fn lobby_closed(&mut self) {
        if self.is_host() {
            let out = self.room.set_lobby(None);
            self.deliver(out);
            self.update_beacon();
        } else {
            self.request("leaveLobby", json!({}));
        }
    }

    /// A request from this player's own game.
    fn request(&mut self, module: &str, params: Value) {
        if self.feed.is_some() {
            return self.replay_request(module);
        }
        if watch::watching() && !watch::may_ask(module) {
            return;
        }
        if module == "broadcast" && params["type"] == "playerIsReady" && self.watch == 2 {
            self.local_ready.get_or_insert(now_ms());
        }
        if self.is_host() {
            if module == "snapshot" {
                self.snapshots_unanswered = 0;
                self.last_sync = Some(now_ms());
            }
            if module == "gameOver" {
                self.opened = None;
                for s in &mut self.spectators {
                    if std::mem::take(&mut s.live) {
                        self.net.send(s.conn, &json!({"t": "over"}));
                    }
                }
                self.room.game_over(1);
                self.update_beacon();
                return;
            }
            let out = self.room.handle(1, module, &params);
            self.deliver(out);
            self.update_beacon();
        } else if self.link == Link::Connected {
            if module == "broadcast" {
                if let Some((kind, data)) = room::broadcast_event(&params) {
                    record::event(&kind, &data);
                }
            }
            self.net
                .send(0, &json!({"t": "req", "module": module, "params": params}));
        }
    }

    fn deliver(&mut self, out: Vec<(To, Out)>) {
        for (to, o) in out {
            if let (Out::Evt(t, d), To::All | To::Others(_)) = (&o, to) {
                self.shown(t, d);
            }
            let slots: Vec<u8> = match to {
                To::Slot(s) => vec![s],
                To::All => self.room.players.iter().map(|p| p.slot).collect(),
                To::Others(x) => self
                    .room
                    .players
                    .iter()
                    .map(|p| p.slot)
                    .filter(|&s| s != x)
                    .collect(),
            };
            for slot in slots {
                if slot == self.my_slot {
                    self.local(o.clone());
                } else if let Some((&conn, _)) = self.slots.iter().find(|(_, &s)| s == slot) {
                    let msg = match &o {
                        Out::Evt(t, d) => json!({"t": "evt", "type": t, "data": d}),
                        Out::Resp(b) => json!({"t": "resp", "body": b}),
                        Out::Info(m) => json!({"t": "info", "msg": m}),
                    };
                    self.net.send(conn, &msg);
                }
            }
        }
    }

    /// Host: something happened in the match, whoever did it. Those who
    /// watch and the recording get all of it.
    fn shown(&self, kind: &str, data: &Value) {
        record::event(kind, data);
        for s in self.spectators.iter().filter(|s| s.live) {
            self.net
                .send(s.conn, &json!({"t": "evt", "type": kind, "data": data}));
        }
    }

    /// Host: what the host's own lobby and game were just told, for those who
    /// watch. They see the match from the host's side.
    fn show_room(&mut self, body: &Value) {
        let starts = body["roomData"]["numplayers"].as_i64().unwrap_or(0) >= 2;
        if starts {
            self.opened = Some(body.clone());
        }
        for s in self.spectators.iter().filter(|s| s.lobby) {
            self.net.send(s.conn, &json!({"t": "resp", "body": body}));
            if starts {
                self.net
                    .send(s.conn, &json!({"t": "evt", "type": "gameStarted", "data": {}}));
            }
        }
    }

    /// Host: a request of someone who watches. Nothing here reaches the room.
    fn spectator_msg(&mut self, conn: u32, msg: &Value) {
        let Some(i) = self.spectators.iter().position(|s| s.conn == conn) else {
            return;
        };
        match (msg["t"].as_str(), msg["module"].as_str()) {
            (Some("bye"), _) => self.closed(conn, "left".into()),
            (Some("req"), Some("joinGame" | "quickmatch" | "matchMaking" | "room")) => {
                if std::mem::replace(&mut self.spectators[i].lobby, true) {
                    return;
                }
                if let Some(room) = self.room.lobby_room_data() {
                    self.net
                        .send(conn, &json!({"t": "resp", "body": {"roomData": room}}));
                }
                // None once the others have left: then the next match is shown.
                let opened = self.opened.as_ref();
                if let Some(body) = opened.filter(|_| self.room.phase != Phase::Lobby) {
                    self.net.send(conn, &json!({"t": "resp", "body": body}));
                    self.net
                        .send(conn, &json!({"t": "evt", "type": "gameStarted", "data": {}}));
                }
            }
            (Some("req"), Some("roomReady")) => {
                self.spectators[i].live = true;
                if self.room.phase == Phase::Playing {
                    for (kind, data) in self.room.begin_events() {
                        self.net
                            .send(conn, &json!({"t": "evt", "type": kind, "data": data}));
                    }
                    // Everything so far is in the next snapshot.
                    self.last_snapshot_ask = 0.0;
                }
            }
            _ => {}
        }
    }

    /// Replay: answers the game in place of a host.
    fn replay_request(&mut self, module: &str) {
        let Some(feed) = &self.feed else { return };
        let out = match module {
            "joinGame" if self.watch == 0 => vec![
                Out::Resp(feed.start()),
                Out::Evt("gameStarted".into(), json!({})),
            ],
            "roomReady" => {
                let slots = 1..=room::MAX_PLAYERS as u8;
                room::begin_events(slots)
                    .into_iter()
                    .map(|(kind, data)| Out::Evt(kind, data))
                    .collect()
            }
            _ => return,
        };
        for o in out {
            self.local(o);
        }
    }

    /// Replay: plays what is due by the level's own clock.
    fn play(&mut self, level: record::Level) {
        let Some(feed) = &mut self.feed else { return };
        if !level.running || self.watch != 2 {
            return;
        }
        let due = feed.due(level.clock);
        if feed.over(level.clock) && level.result == 0 {
            watch::say("The replay is over.");
            watch::leave_in(5000.0);
        }
        for (kind, data) in due {
            self.local(Out::Evt(kind, data));
        }
    }

    /// Something for this player's own game.
    fn local(&mut self, o: Out) {
        if self.is_host() {
            if let Out::Resp(body) = &o {
                self.show_room(body);
            }
        } else if let Out::Evt(kind, data) = &o {
            record::event(kind, data);
        }
        match o {
            Out::Evt(t, d) => {
                if t == "gameSync" {
                    self.last_sync = Some(now_ms());
                    self.syncs += 1;
                }
                self.inbox
                    .push_back(Action::Inject(json!({"type": t, "data": d, "R": "RCPTID"})))
            }
            Out::Resp(b) => {
                if b["roomData"]["numplayers"].as_i64().unwrap_or(0) >= 2 {
                    // The game is starting.
                    self.game_config = b["roomData"]["configid"].as_i64().map(|c| c as i32);
                    IN_GAME.store(true, Ordering::Relaxed);
                    self.watch = 1;
                    self.watch_since = now_ms();
                    // Nothing from the last match counts toward this one.
                    self.local_ready = None;
                    self.last_sync = None;
                    self.snapshots_unanswered = 0;
                }
                self.inbox.push_back(Action::Inject(b))
            }
            Out::Info(m) => {
                // Joins show in the lobby itself.
                if !m.ends_with(" joined.") {
                    self.inbox.push_back(Action::Alert(m))
                }
            }
        }
    }

    /// Launcher joins: tap Play, the Map tab, the location in the middle, then the host's
    /// mode, until the game opens a lobby (its joinGame request). Tried up
    /// to three times, in case the menus were still loading.
    fn auto_lobby_step(&mut self, now: f64) {
        let Some((next, step, tries, row)) = self.auto_lobby else {
            return;
        };
        if LOBBY_OPEN.load(Ordering::Relaxed) || IN_GAME.load(Ordering::Relaxed) || tries >= 3 {
            self.auto_lobby = None;
            return;
        }
        if now < next {
            return;
        }
        // The mode is tapped a few times: the list may still be loading.
        const STEPS: [((f32, f32), f64); 7] = [
            ((0.84, 0.355), 8000.0),
            ((0.25, 0.05), 6000.0),
            ((0.5, 0.49), 5000.0),
            ((0.48, 0.0), 4000.0),
            ((0.48, 0.0), 4000.0),
            ((0.48, 0.0), 4000.0),
            ((0.48, 0.0), 10000.0),
        ];
        let ((x, y), wait) = STEPS[step];
        let tap = if step >= 3 { (x, row) } else { (x, y) };
        log!(
            "Multiplayer: going to the lobby, step {} (try {})",
            step + 1,
            tries + 1
        );
        if let Ok(mut q) = super::TAPS.lock() {
            q.push_back((tap.0, tap.1, true));
            q.push_back((tap.0, tap.1, false));
        }
        self.auto_lobby = Some(if step == STEPS.len() - 1 {
            (now + wait, 0, tries + 1, row)
        } else {
            (now + wait, step + 1, tries, row)
        });
    }

    fn tick(&mut self) {
        let now = now_ms();
        while let Ok(ev) = self.net.rx.try_recv() {
            match ev {
                NetEvent::Connected { id, peer } => {
                    log!("Multiplayer: connected {} ({})", id, peer);
                    if !self.is_host() {
                        self.link = Link::Connected;
                        self.hello_due = true;
                    }
                }
                NetEvent::Msg { id, msg } => {
                    if self.is_host() {
                        self.host_msg(id, msg);
                    } else {
                        self.client_msg(msg);
                    }
                }
                NetEvent::Closed { id, why } => self.closed(id, why),
            }
        }
        if self.hello_due && self.profile.is_some() {
            self.hello_due = false;
            let hello = json!({
                "t": "hello",
                "proto": proto::PROTOCOL,
                "build": proto::build_id(),
                "ipa": self.ipa,
                "name": self.my_name(),
                "legit": self.legit,
                "profile": self.profile,
                "watch": watch::watching(),
            });
            self.net.send(0, &hello);
        }
        if now - self.last_ping >= 1000.0 {
            self.last_ping = now;
            self.ping_n += 1;
            let ids: Vec<u32> = if self.is_host() {
                self.slots.keys().copied().collect()
            } else if self.link == Link::Connected && self.feed.is_none() {
                vec![0]
            } else {
                Vec::new()
            };
            for id in ids {
                stats::ping_sent(id, self.ping_n, now);
                self.net
                    .send(id, &json!({"t": "ping", "n": self.ping_n, "t0": now}));
            }
        }
        if now - self.last_rates >= 1000.0 {
            self.last_rates = now;
            self.rates.sample(now);
        }
        if self.is_host() && now - self.last_peers >= 2000.0 && !self.slots.is_empty() {
            self.last_peers = now;
            let list: Vec<Value> = self
                .player_list()
                .into_iter()
                .map(|(n, s, p, l)| json!([n, s, p, l]))
                .collect();
            let watchers = self.spectators.iter().map(|s| &s.conn);
            for &conn in self.slots.keys().chain(watchers) {
                self.net.send(conn, &json!({"t": "peers", "list": list}));
            }
        }
        self.auto_lobby_step(now);
        // Client: a snapshot overdue by more than two intervals counts as a
        // missed sync (once per gap), same as on the host.
        // Counted from this game's own start, not from the room being built.
        let clock = clock_start(self.local_ready, self.watch_since, now);
        let client_start = if !self.is_host() && self.watch == 2 && self.feed.is_none() {
            clock
        } else {
            None
        };
        if let Some(start) = client_start {
            let since = self.last_sync.unwrap_or(start);
            if now - since > 2.5 * SNAPSHOT_EVERY_MS
                && now - self.last_snapshot_ask > 2.5 * SNAPSHOT_EVERY_MS
            {
                self.last_snapshot_ask = now;
                self.sync_failures += 1;
                log!(
                    "Multiplayer: no snapshot from the host for {:.0} s",
                    (now - since) / 1000.0
                );
            }
        }
        // The host's game is the reference: ask it for a snapshot now and
        // then and send it to the others. The game ignores requests until its
        // match clock starts, so polling waits for that.
        let due = if self.is_host()
            && self.watch == 2
            && self.room.phase == Phase::Playing
            && self.room.players.len() > 1
        {
            snapshot_due(
                now,
                clock,
                self.last_snapshot_ask,
                self.snapshots_unanswered,
            )
        } else {
            None
        };
        if let Some(missed) = due {
            self.last_snapshot_ask = now;
            if missed {
                self.sync_failures += 1;
            }
            self.snapshots_unanswered += 1;
            self.snapshot_n += 1;
            let roomid = self.room.roomid;
            self.inbox.push_back(Action::Inject(json!({
                "type": "doSendSnapshot",
                "data": {"requestid": self.snapshot_n, "roomid": roomid},
                "R": "RCPTID",
            })));
        }
    }

    fn player_list(&self) -> Vec<(String, u8, Option<f32>, bool)> {
        let links = stats::LINKS.lock().unwrap();
        self.room
            .players
            .iter()
            .map(|p| {
                let ping = self
                    .slots
                    .iter()
                    .find(|(_, &s)| s == p.slot)
                    .and_then(|(id, _)| {
                        links
                            .as_ref()
                            .and_then(|l| l.get(id))
                            .and_then(|l| l.last())
                    });
                (p.name.clone(), p.slot, ping, p.legit)
            })
            .collect()
    }

    fn host_msg(&mut self, conn: u32, msg: Value) {
        let kind = msg["t"].as_str().unwrap_or("");
        if kind == "hello" {
            let name = msg["name"]
                .as_str()
                .unwrap_or("Player")
                .chars()
                .take(24)
                .collect::<String>();
            if msg["watch"] == json!(true) {
                return self.spectator_hello(conn, &name, &msg);
            }
            let check = proto::check_hello(&msg, &self.ipa, self.legit_only).and_then(|_| {
                if self.room.phase != Phase::Lobby {
                    Err(proto::Refusal::Started)
                } else {
                    self.room.free_slot().ok_or(proto::Refusal::Full)
                }
            });
            match check {
                Err(r) => {
                    log!("Multiplayer: refused {}: {}", name, r.code());
                    self.net.send_and_close(conn, &r.to_msg());
                    self.inbox.push_back(Action::Alert(format!(
                        "{name} could not join: {}",
                        match r {
                            proto::Refusal::Legit =>
                                "their save is edited and Only legit players is on.".to_string(),
                            other => other.message(),
                        }
                    )));
                }
                Ok(slot) => {
                    let legit = msg["legit"].as_bool().unwrap_or(false);
                    log!("Multiplayer: {} joined as player {}", name, slot);
                    self.slots.insert(conn, slot);
                    self.names.insert(slot, (name.clone(), legit));
                    self.net.send(
                        conn,
                        &json!({
                            "t": "welcome", "slot": slot, "host": self.my_name(), "build": proto::build_id(),
                            "mode": self.room.template.as_ref().map(|t| room::mode_name(int(&t["gametype"]))),
                        }),
                    );
                    let mut profile = msg["profile"].clone();
                    if !profile.is_object() {
                        profile = json!({});
                    }
                    if profile["userid"]
                        == self
                            .profile
                            .as_ref()
                            .map_or(Value::Null, |p| p["userid"].clone())
                    {
                        profile["userid"] = json!(format!("p2p-{slot}"));
                    }
                    let out = self.room.add_player(slot, &name, profile, legit);
                    self.deliver(out);
                    self.update_beacon();
                }
            }
            return;
        }
        let Some(&slot) = self.slots.get(&conn) else {
            return self.spectator_msg(conn, &msg);
        };
        match kind {
            "req" => {
                let module = msg["module"].as_str().unwrap_or("").to_string();
                if module == "gameOver" {
                    self.room.game_over(slot);
                } else {
                    let out = self.room.handle(slot, &module, &msg["params"]);
                    self.deliver(out);
                }
                self.update_beacon();
            }
            "check" => self.checks.push((slot, msg["towers"].clone())),
            "bye" => self.closed(conn, "left".into()),
            _ => {}
        }
    }

    /// Host: someone wants to watch. The players are not told, and an edited
    /// save doesn't matter.
    fn spectator_hello(&mut self, conn: u32, name: &str, msg: &Value) {
        let check = proto::check_hello(msg, &self.ipa, false).and_then(|_| {
            if !spectators_allowed() {
                Err(proto::Refusal::NoWatching)
            } else if self.spectators.len() >= MAX_SPECTATORS {
                Err(proto::Refusal::WatchersFull)
            } else {
                Ok(())
            }
        });
        if let Err(r) = check {
            log!("Multiplayer: {} may not watch: {}", name, r.code());
            self.net.send_and_close(conn, &r.to_msg());
            return;
        }
        log!("Multiplayer: {} is watching", name);
        self.spectators.retain(|s| s.conn != conn);
        self.spectators.push(Spectator {
            conn,
            lobby: false,
            live: false,
        });
        self.net.send(
            conn,
            &json!({
                "t": "welcome", "slot": 1, "host": self.my_name(), "build": proto::build_id(),
                "mode": self.room.template.as_ref().map(|t| room::mode_name(int(&t["gametype"]))),
            }),
        );
    }

    /// Host: compare each player's reported towers with the host game's
    /// own (the reference). A difference that survives one more check
    /// (so in-flight builds don't count) is a desync: the player is told,
    /// a corrective snapshot goes out at once, and repeats are logged as a
    /// full resync. The next matching check counts as the repair.
    fn verify_checks(&mut self, mine: &[Value]) {
        let checks = std::mem::take(&mut self.checks);
        for (slot, theirs) in checks {
            let theirs: Vec<Value> = theirs.as_array().cloned().unwrap_or_default();
            let missing: Vec<&Value> = mine.iter().filter(|t| !theirs.contains(t)).collect();
            let extra: Vec<&Value> = theirs.iter().filter(|t| !mine.contains(t)).collect();
            let streak = self.streak.entry(slot).or_insert(0);
            if missing.is_empty() && extra.is_empty() {
                if *streak >= 2 {
                    self.repaired += 1;
                    self.last_resync = Some(now_ms());
                    log!("Multiplayer: player {} back in sync", slot);
                }
                *streak = 0;
                continue;
            }
            *streak += 1;
            if *streak < 2 {
                continue;
            }
            let full = *streak >= 4;
            if *streak == 2 {
                self.desyncs += 1;
            }
            log!(
                "Multiplayer: desync with player {} ({}): missing towers {:?}, extra towers {:?}",
                slot,
                if full {
                    "full resync"
                } else {
                    "sending a correction"
                },
                missing,
                extra
            );
            if let Some((&conn, _)) = self.slots.iter().find(|(_, &s)| s == slot) {
                self.net.send(
                    conn,
                    &json!({"t": "desync", "missing": missing.len(), "extra": extra.len(), "full": full,
                        "fix": tower_fixes(mine, &theirs)}),
                );
            }
            // Snapshot right away rather than at the next interval.
            self.last_snapshot_ask = 0.0;
            self.snapshots_unanswered = 0;
        }
    }

    fn client_msg(&mut self, msg: Value) {
        match msg["t"].as_str().unwrap_or("") {
            "welcome" => {
                self.my_slot = msg["slot"].as_u64().unwrap_or(2) as u8;
                log!(
                    "Multiplayer: joined {} as player {}",
                    msg["host"],
                    self.my_slot
                );
                write_status(
                    "connected",
                    "",
                    &format!("Joined {}", msg["host"].as_str().unwrap_or("the host")),
                );
                watch::say("");
                if watch::watching() && IN_GAME.load(Ordering::Relaxed) {
                    // Back after losing the connection: catch up.
                    self.request("roomReady", json!({}));
                } else if LOBBY_OPEN.load(Ordering::Relaxed) {
                    // The lobby was opened before the connection was up.
                    self.request("joinGame", json!({}));
                } else if std::env::var("TOUCHHLE_MP_AUTO_LOBBY").is_ok_and(|v| v == "1") {
                    // Rows of the three modes on the multiplayer screen.
                    self.go_to_lobby(msg["mode"].as_str());
                }
            }
            "refuse" => {
                let text = msg["msg"]
                    .as_str()
                    .unwrap_or("The host refused the connection.")
                    .to_string();
                write_status("refused", msg["code"].as_str().unwrap_or(""), &text);
                self.link = Link::Closed(text.clone());
                self.inbox.push_back(Action::Alert(text));
            }
            "evt" => {
                let t = msg["type"].as_str().unwrap_or("").to_string();
                if t == "gameSync" {
                    if self.repair_pending {
                        self.repair_pending = false;
                        self.repaired += 1;
                        self.last_resync = Some(now_ms());
                        log!("Multiplayer: applied the host's correction");
                    }
                }
                let mut data = msg["data"].clone();
                if t == "gameSync" && smooth() {
                    // The snapshot is as old as its trip here. The game plays
                    // forward from the snapshot's own time to this one.
                    if let Some(time) = data["time"].as_f64() {
                        data["time"] = json!((time + snapshot_age()) as i64);
                    }
                }
                self.local(Out::Evt(t, data));
            }
            "desync" => {
                if !self.repair_pending {
                    self.desyncs += 1;
                }
                self.repair_pending = true;
                log!(
                    "Multiplayer: the host found this game out of step ({} towers missing, {} extra{}); resyncing",
                    msg["missing"],
                    msg["extra"],
                    if msg["full"].as_bool() == Some(true) { ", full resync" } else { "" }
                );
                // Snapshots never remove or add towers, so do that here.
                for fix in msg["fix"].as_array().into_iter().flatten() {
                    let kind = fix["type"].as_str().unwrap_or("").to_string();
                    if kind == "removeTower" || kind == "buildingPlaced" {
                        self.local(Out::Evt(kind, fix["data"].clone()));
                    }
                }
            }
            // Only sent to those who watch.
            "over" => watch::say("The game is over."),
            "resp" => self.local(Out::Resp(msg["body"].clone())),
            "info" => self.local(Out::Info(msg["msg"].as_str().unwrap_or("").to_string())),
            "peers" => {
                self.peers = msg["list"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|e| {
                                (
                                    e[0].as_str().unwrap_or("").to_string(),
                                    e[1].as_u64().unwrap_or(0) as u8,
                                    e[2].as_f64().map(|f| f as f32),
                                    e[3].as_bool().unwrap_or(false),
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "bye" => {
                let text = msg["msg"]
                    .as_str()
                    .unwrap_or("The host closed the game.")
                    .to_string();
                self.link = Link::Closed(text.clone());
                self.inbox.push_back(Action::Alert(text));
            }
            _ => {}
        }
    }

    /// Has the menus walked to the lobby of a mode.
    fn go_to_lobby(&mut self, mode: Option<&str>) {
        let row = match mode {
            Some("Competition") => 0.78,
            Some("Camps") => 0.59,
            _ => 0.68,
        };
        // The menus need time to load after a cold start.
        self.auto_lobby = Some((self.started + 25000.0, 0, 0, row));
    }

    fn closed(&mut self, conn: u32, why: String) {
        stats::forget(conn);
        if self.is_host() {
            // Nobody needs to know that a spectator left.
            self.spectators.retain(|s| s.conn != conn);
            if let Some(slot) = self.slots.remove(&conn) {
                log!("Multiplayer: player {} disconnected: {}", slot, why);
                let out = self.room.remove_player(slot);
                self.deliver(out);
                self.update_beacon();
            }
            return;
        }
        if let Link::Closed(_) = self.link {
            return;
        }
        let was = self.link.clone();
        log!("Multiplayer: connection to the host closed: {}", why);
        let Role::Client { host, port } = self.role.clone() else {
            return;
        };
        match was {
            Link::Connecting => {
                let text = format!(
                    "Could not reach the host at {host}:{port} ({why}). Check the address, that the host is hosting, and that their port is open. The launcher's \"It's not working\" button can help."
                );
                write_status("unreachable", "connect", &text);
                self.link = Link::Closed(text.clone());
                self.inbox.push_back(Action::Alert(text));
            }
            Link::Connected | Link::Reconnecting(_) => {
                let tries = if let Link::Reconnecting(n) = was {
                    n + 1
                } else {
                    1
                };
                if tries > 5 {
                    let text = "Lost the connection to the host.".to_string();
                    write_status("disconnected", "lost", &text);
                    self.link = Link::Closed(text.clone());
                    self.inbox.push_back(Action::Alert(text));
                    return;
                }
                if tries == 1 {
                    self.inbox.push_back(Action::Alert(
                        "Lost the connection to the host. Reconnecting...".into(),
                    ));
                }
                self.link = Link::Reconnecting(tries);
                let net = &self.net;
                std::thread::sleep(std::time::Duration::from_millis(300));
                net.connect(host, port);
            }
            _ => {}
        }
    }

    fn stats(&self) -> NetStats {
        let state = match &self.link {
            Link::Connecting => "Connecting".to_string(),
            Link::Connected => "Connected".to_string(),
            Link::Hosting => format!("Hosting ({} players)", self.room.players.len()),
            Link::Reconnecting(n) => format!("Reconnecting ({n})"),
            Link::Closed(_) => "Disconnected".to_string(),
        };
        let players = if self.is_host() {
            self.player_list()
        } else {
            self.peers.clone()
        };
        let links = stats::LINKS.lock().unwrap();
        // Client: the link to the host. Host: the slowest player.
        let link = links.as_ref().and_then(|l| {
            if self.is_host() {
                l.values()
                    .max_by(|a, b| a.last().unwrap_or(0.0).total_cmp(&b.last().unwrap_or(0.0)))
            } else {
                l.get(&0)
            }
        });
        NetStats {
            host: self.is_host(),
            state,
            protocol: proto::PROTOCOL,
            build: proto::build_id().to_string(),
            ping: link.and_then(|l| l.last()),
            ping_avg: link.and_then(|l| l.avg()),
            jitter: link.and_then(|l| l.jitter()),
            history: link
                .map(|l| l.rtts.iter().copied().collect())
                .unwrap_or_default(),
            loss: link.map_or(0.0, |l| l.loss_pct()),
            bytes_in: self.rates.now[0],
            bytes_out: self.rates.now[1],
            msgs_in: self.rates.now[2],
            msgs_out: self.rates.now[3],
            sync_age: self.last_sync.map(|t| ((now_ms() - t) / 1000.0) as f32),
            syncs: if self.is_host() {
                self.room.syncs
            } else {
                self.syncs
            },
            sync_failures: self.sync_failures,
            desyncs: self.desyncs,
            repaired: self.repaired,
            last_resync: self.last_resync.map(|t| ((now_ms() - t) / 1000.0) as f32),
            players,
        }
    }
}

/// Plays `replay` in the session just started.
pub(super) fn play_replay(replay: super::replay::Replay) {
    with(|s| {
        let feed = watch::Feed::new(replay);
        s.go_to_lobby(Some(room::mode_name(feed.gametype())));
        s.feed = Some(feed);
    });
}

pub fn stats_snapshot() -> Option<NetStats> {
    SESSION.lock().unwrap().as_ref().map(|s| s.stats())
}

/// Runs on the main thread about 20 times a second.
fn pump(env: &mut Environment) {
    let later: Vec<String> = std::mem::take(&mut *LATER.lock().unwrap());
    for m in later {
        alert(env, &m);
    }
    let need_profile = with(|s| s.profile.is_none()).unwrap_or(false);
    if need_profile && player(env) != nil {
        let profile = my_profile(env);
        with(|s| s.set_profile(profile));
    }
    // Watch the game's room: built after a start, gone after a game.
    let watch = with(|s| (s.watch, s.watch_since)).unwrap_or((0, 0.0));
    if watch.0 != 0 {
        let proxy: id = msg_class![env; TDEventProxy sharedProxy];
        let room: u32 = if proxy == nil {
            0
        } else {
            msg![env; proxy room]
        };
        if watch.0 == 1 && room != 0 && now_ms() - watch.1 > 1500.0 {
            log!("Multiplayer: room built, ready to start");
            with(|s| {
                s.watch = 2;
                s.request("roomReady", json!({}));
            });
        } else if watch.0 == 2 && room == 0 {
            log!("Multiplayer: game over, back in the menus");
            if watch::watching() {
                watch::leave_in(0.0);
            }
            IN_GAME.store(false, Ordering::Relaxed);
            with(|s| {
                s.watch = 0;
                s.request("gameOver", json!({}));
            });
        } else if watch.0 == 1 && now_ms() - watch.1 > 60_000.0 {
            log!("Multiplayer: the room was never built");
            if watch::watching() {
                watch::say("This level could not be opened.");
                watch::leave_in(5000.0);
            }
            IN_GAME.store(false, Ordering::Relaxed);
            with(|s| s.watch = 0);
        }
    }
    // Desync checks: every few seconds the others report their towers,
    // and the host compares them with its own.
    const CHECK_EVERY_MS: f64 = 2000.0;
    let (is_host, playing, last_check, pending) = with(|s| {
        (
            s.is_host(),
            s.watch == 2 && (s.is_host() || s.link == Link::Connected),
            s.last_check,
            !s.checks.is_empty(),
        )
    })
    .unwrap_or((false, false, 0.0, false));
    if smooth() {
        // A replay's recorded snapshots decide, as a host's do.
        super::enemies::host_decides_bases(env, playing && !is_host);
        if playing && is_host {
            // A base fell: tell the others now, not with the next snapshot.
            let fallen = super::enemies::fallen_bases(env);
            with(|s| {
                if fallen > s.fallen_bases {
                    s.last_snapshot_ask = 0.0;
                }
                s.fallen_bases = fallen;
            });
        }
    }
    if playing && is_host && pending {
        let mine = tower_summary(env);
        with(|s| s.verify_checks(&mine));
    } else if playing && !is_host && !watch::watching() && now_ms() - last_check >= CHECK_EVERY_MS {
        let mine = tower_summary(env);
        with(|s| {
            s.last_check = now_ms();
            if s.link == Link::Connected {
                s.net.send(0, &json!({"t": "check", "towers": mine}));
            }
        });
    }
    let level = watch::replaying()
        .then(|| record::Level::open(env))
        .flatten();
    let mut actions: Vec<Action> = with(|s| {
        s.tick();
        if let Some(level) = level {
            s.play(level);
        }
        s.inbox.drain(..).collect()
    })
    .unwrap_or_default();
    if watch::watching() {
        let held = watch::release(env).into_iter().map(Action::Inject);
        actions.splice(0..0, held);
    }
    for a in actions {
        match a {
            Action::Inject(body) if watch::watching() && watch::hold(env, &body) => {}
            Action::Inject(body) => {
                log_dbg!("Multiplayer: event {}", body);
                if std::env::var_os("TOUCHHLE_MP_DEBUG").is_some() && body["type"] != "gameSync" {
                    let text = body.to_string();
                    log!("Multiplayer: event {}", &text[..text.len().min(300)]);
                } else if body["type"].is_string() {
                    log!("Multiplayer: event {}", body["type"]);
                }
                if int(&body["roomData"]["numplayers"]) >= 2 {
                    ensure_map(env, int(&body["roomData"]["map"]));
                }
                if body["type"] == "gameSync" && smooth() {
                    let before = super::enemies::shown(env);
                    inject(env, &body);
                    super::enemies::glide_from(env, &before);
                } else {
                    inject(env, &body);
                }
                if body["type"] == "gameSync" && watch::watching() {
                    watch::after_sync(env, &body);
                }
                if (body["type"] == "buildingPlaced" || body["type"] == "gameSync")
                    && std::env::var_os("TOUCHHLE_MP_DEBUG").is_some()
                {
                    probe_tables(env);
                }
            }
            // Its button could not be pressed while watching a level.
            Action::Alert(m) if watch::watching() => watch::say(&m),
            Action::Alert(m) => alert(env, &m),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Host poll loop over a match. `answers(t)` says whether the game
    /// answers a request sent at t. Returns the misses counted.
    fn run(ready: Option<f64>, until: f64, answers: impl Fn(f64) -> bool) -> u32 {
        let (mut last_ask, mut unanswered, mut missed) = (0.0, 0u32, 0u32);
        let mut now = 0.0;
        while now <= until {
            let local_ready = ready.filter(|&r| now >= r);
            if let Some(m) = snapshot_due(
                now,
                clock_start(local_ready, 0.0, now),
                last_ask,
                unanswered,
            ) {
                last_ask = now;
                missed += m as u32;
                unanswered += 1;
                if answers(now) {
                    unanswered = 0;
                }
            }
            now += 50.0;
        }
        missed
    }

    #[test]
    fn no_snapshot_misses_while_the_level_loads() {
        // Seen live: the game ignores requests until its ready broadcast,
        // 2-4 s after gameStarted (more than 5 s once in Camps).
        for ready in [2400.0, 3900.0, 7500.0, 12_000.0] {
            assert_eq!(
                run(Some(ready), 60_000.0, |t| t >= ready),
                0,
                "ready at {ready}"
            );
        }
        assert_eq!(clock_start(None, 0.0, 10_000.0), None);
    }

    #[test]
    fn tower_fixes_match_the_host() {
        // [x, y, type, player, level]; seen live: a guest kept (8,9).
        let host = [json!([7, 7, 4, 1, 2]), json!([3, 3, 1, 1, 1])];
        let guest = [json!([7, 7, 4, 1, 1]), json!([8, 9, 1, 2, 1])];
        let fixes = tower_fixes(&host, &guest);
        assert_eq!(fixes.len(), 2);
        assert_eq!(fixes[0], json!({"type": "removeTower", "data": {"x": 8, "y": 9}}));
        assert_eq!(fixes[1]["type"], "buildingPlaced");
        assert_eq!(fixes[1]["data"]["building"]["x"], 3);
        assert!(tower_fixes(&host, &host).is_empty());
    }

    #[test]
    fn spectators_take_no_part() {
        let mut s = Session::new(Role::Host { port: 0 }, Net::empty(), Link::Hosting);
        s.legit_only = true;
        let hello = json!({"t": "hello", "proto": proto::PROTOCOL, "build": proto::build_id(),
            "ipa": "", "name": "Eve", "watch": true});
        std::env::set_var("TOUCHHLE_SPECTATORS", "0");
        s.host_msg(9, hello.clone());
        assert!(s.spectators.is_empty(), "switched off");
        std::env::set_var("TOUCHHLE_SPECTATORS", "1");
        for conn in 0..12 {
            s.host_msg(conn, hello.clone());
        }
        assert_eq!(s.spectators.len(), MAX_SPECTATORS);
        for module in ["joinGame", "roomReady", "gameOver", "placeBuilding", "broadcast", "chat"] {
            s.host_msg(3, json!({"t": "req", "module": module,
                "params": {"type": "waveLaunched", "data": {}}}));
        }
        assert!(s.spectators[3].lobby && s.spectators[3].live);
        s.host_msg(3, json!({"t": "bye"}));
        s.closed(4, "gone".into());
        assert_eq!(s.spectators.len(), MAX_SPECTATORS - 2);
        // Nobody joined, nobody left, and the host's game heard nothing.
        assert!(s.slots.is_empty() && s.inbox.is_empty());
        assert!(!s.room.players.iter().any(|p| p.slot != 1));
        assert!(s.room.phase == Phase::Lobby);
    }

    #[test]
    fn mid_match_gaps_still_count() {
        // The game stops answering between 20 s and 35 s: 3 misses.
        let gap = |t: f64| !(20_000.0..35_000.0).contains(&t);
        assert_eq!(run(Some(2000.0), 60_000.0, gap), 3);
        // A host that stops answering for good keeps counting.
        assert!(run(Some(2000.0), 60_000.0, |t| t < 10_000.0) >= 9);
    }

    #[test]
    fn a_game_that_never_says_ready_is_polled_after_the_grace() {
        assert_eq!(clock_start(None, 0.0, READY_GRACE_MS), Some(READY_GRACE_MS));
        // Never answers either: misses from the second poll after the grace.
        assert!(run(None, READY_GRACE_MS + 20_000.0, |_| false) >= 3);
    }
}
