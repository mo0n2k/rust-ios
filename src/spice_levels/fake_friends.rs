//! Debug option "Fake friends" (launcher: Debug > Fake friends;
//! TOUCHHLE_FAKE_FRIENDS=<count>, TOUCHHLE_FAKE_FRIENDS_SEED=<n>). With
//! TOUCHHLE_FAKE_FRIENDS_FILE=<path> the friends are the player's own, from
//! the launcher's editor (see custom.rs), instead of made up.
//!
//! The friends server is gone, so the friends panels are always empty. This
//! adds stand-in friends with made-up names, random outfits from the game's
//! own costume list and plausible stats. It is display-only, like the fake
//! online counts: nothing is written to the save. The friends lists the
//! screens read are swapped at the moment they read them, and the profile of
//! a stand-in friend is answered locally. Adding, removing, inviting and the
//! server's friend sync never see a stand-in friend.
//!
//! Where the game reads `userData.friends` for display (checked return
//! addresses, 1.14 only):
//! - TowerViewController dissolveSplash / updateViewInfo / userLoggedIn
//! - CareerViewController loadAvatars: (the career screen's friends panel)
//!   and updateFriendStatus: (friend / unfriend button on a profile)
//! - MatchMakingViewController receivedFriendsList: (lobby invite list)
//!
//! -[TDPlayer modUpdateFriends:ofType:] also reads the list, to send it to
//! the server; it is left alone, so stand-in friends never reach the save's
//! request queue.

use super::{class_is, sel_bits, NOOP_SEL};
use crate::frameworks::foundation::{ns_string, NSInteger, NSUInteger};
use crate::objc::{id, msg, msg_class, nil, SEL};
use crate::Environment;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

pub mod custom;
pub mod medals;

/// Set while a hook runs: its own sends must not re-enter it.
static BUSY: AtomicBool = AtomicBool::new(false);

/// Prefix of every stand-in friend's user id.
pub const ID_PREFIX: &str = "touchhle-fake-";

static OBJECT_FOR_KEY: AtomicU32 = AtomicU32::new(0);
static AUTORELEASE: AtomicU32 = AtomicU32::new(0);
static VIEW_TOUCHED: AtomicU32 = AtomicU32::new(0);
static SHOW_CAREER: AtomicU32 = AtomicU32::new(0);
static GET_INFO: AtomicU32 = AtomicU32::new(0);
static ADD_FRIEND: AtomicU32 = AtomicU32::new(0);
static REMOVE_FRIEND: AtomicU32 = AtomicU32::new(0);
static PUSH: AtomicU32 = AtomicU32::new(0);
static FRIEND_CAREER: AtomicU32 = AtomicU32::new(0);
static PROCESS: AtomicU32 = AtomicU32::new(0);

/// Return addresses (Thumb bit set) of `[x objectForKey:@"friends"]` sends
/// that only display the list, with the two halfwords of each `blx`.
const SITES: [(u32, [u16; 2]); 6] = [
    (0x1d6e2, [0xf34e, 0xebc4]), // TowerViewController dissolveSplash
    (0x1e1ba, [0xf34d, 0xee58]), // TowerViewController updateViewInfo
    (0x24764, [0xf347, 0xeb82]), // TowerViewController userLoggedIn
    (0x2a6b6, [0xf341, 0xebda]), // CareerViewController loadAvatars:
    (0x2c1c6, [0xf33f, 0xee52]), // CareerViewController updateFriendStatus:
    (0x4d40e, [0xf31e, 0xed2e]), // MatchMakingViewController receivedFriendsList:
];

/// The lobby's invite list, in SITES.
const LOBBY_SITE: u32 = 0x4d40e;

/// The stand-in friends, made once the game's tables can be read.
static FRIENDS: Mutex<Option<Built>> = Mutex::new(None);

struct Built {
    friends: Vec<Friend>,
    /// Retained NSArray of the list entries (one dictionary per friend).
    list: u32,
}

/// The player's own friends, if the launcher passed a file. None (made-up
/// friends) without one, or if it can't be read.
fn edited() -> Option<&'static [custom::Custom]> {
    static EDITED: OnceLock<Option<Vec<custom::Custom>>> = OnceLock::new();
    EDITED
        .get_or_init(|| {
            let path = std::env::var_os("TOUCHHLE_FAKE_FRIENDS_FILE").filter(|p| !p.is_empty())?;
            let friends = custom::load(std::path::Path::new(&path));
            if friends.is_none() {
                log!("Spice Bandits: the edited fake friends can't be read, using made-up ones");
            }
            friends
        })
        .as_deref()
}

pub fn count() -> usize {
    if let Some(friends) = edited() {
        return friends.len();
    }
    std::env::var("TOUCHHLE_FAKE_FRIENDS")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(0)
        .min(50)
}

/// TOUCHHLE_FAKE_FRIENDS_STYLE: which kind of names.
pub fn style() -> Style {
    std::env::var("TOUCHHLE_FAKE_FRIENDS_STYLE")
        .map_or(Style::Mixed, |s| Style::from_id(&s))
}

fn seed() -> u64 {
    std::env::var("TOUCHHLE_FAKE_FRIENDS_SEED")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(0)
}

pub fn install(objc: &crate::objc::ObjC) {
    if count() == 0 {
        return;
    }
    let sels = [
        ("autorelease", &AUTORELEASE),
        ("friendViewTouched:", &VIEW_TOUCHED),
        ("displayFriendCareerView:", &SHOW_CAREER),
        ("modGetPlayerInfo:", &GET_INFO),
        ("modAddFriend:", &ADD_FRIEND),
        ("modRemoveFriend:", &REMOVE_FRIEND),
        ("modSendApplePushNotification:withData:toRecipient:", &PUSH),
        ("friendCareer:", &FRIEND_CAREER),
        ("processResponse:", &PROCESS),
        ("objectForKey:", &OBJECT_FOR_KEY), // last: it switches the rest on
    ];
    if sels.iter().all(|(n, _)| objc.lookup_selector(n).is_some()) {
        for (name, slot) in sels {
            slot.store(
                sel_bits(objc.lookup_selector(name).unwrap()),
                Ordering::Relaxed,
            );
        }
        log!(
            "Spice Bandits: {} fake friends on ({})",
            count(),
            if edited().is_some() {
                "edited in the launcher".to_string()
            } else {
                format!("seed {}", seed())
            }
        );
    }
}

fn sel(slot: &AtomicU32) -> SEL {
    crate::abi::GuestArg::from_regs(&[slot.load(Ordering::Relaxed)])
}

fn arg(env: &Environment, i: usize) -> id {
    crate::abi::GuestArg::from_regs(&env.cpu.regs()[i..i + 1])
}

fn bits_of(x: id) -> u32 {
    let mut r = [0u32; 1];
    crate::abi::GuestArg::to_regs(x, &mut r);
    r[0]
}

fn is_fake_id(env: &mut Environment, s: id) -> bool {
    if s == nil {
        return false;
    }
    let class: id = msg_class![env; NSString class];
    if !msg![env; s isKindOfClass:class] {
        return false;
    }
    ns_string::to_rust_string(env, s).starts_with(ID_PREFIX)
}

/// Called for every send. Some(selector to send instead) when handled.
pub fn on_message(env: &mut Environment, receiver: id, bits: u32) -> Option<SEL> {
    if OBJECT_FOR_KEY.load(Ordering::Relaxed) == 0 || BUSY.swap(true, Ordering::Relaxed) {
        return None;
    }
    let r = dispatch(env, receiver, bits);
    BUSY.store(false, Ordering::Relaxed);
    r
}

fn dispatch(env: &mut Environment, receiver: id, bits: u32) -> Option<SEL> {
    let ofk = OBJECT_FOR_KEY.load(Ordering::Relaxed);
    if bits == ofk {
        let lr = env.cpu.regs()[14];
        let site = SITES.iter().find(|s| s.0 + 4 == lr & !1)?;
        // A real multiplayer lobby only lists real friends.
        if site.0 == LOBBY_SITE && crate::p2p::active() {
            return None;
        }
        return swap_list(env, receiver, site);
    }
    if bits == VIEW_TOUCHED.load(Ordering::Relaxed) {
        return view_touched(env, receiver);
    }
    if bits == GET_INFO.load(Ordering::Relaxed) {
        return get_info(env, receiver);
    }
    if bits == ADD_FRIEND.load(Ordering::Relaxed)
        || bits == REMOVE_FRIEND.load(Ordering::Relaxed)
        || bits == PUSH.load(Ordering::Relaxed)
    {
        // modSendApplePushNotification: the recipient is the third arg.
        let i = if bits == PUSH.load(Ordering::Relaxed) {
            4
        } else {
            2
        };
        let regs = *env.cpu.regs();
        let who = if i < 4 {
            arg(env, i)
        } else {
            // Fourth argument: on the stack.
            let sp = regs[13];
            crate::abi::GuestArg::from_regs(&[env
                .mem
                .read(crate::mem::Ptr::<u32, false>::from_bits(sp))])
        };
        let fake = class_is(env, receiver, "TDPlayer") && is_fake_id(env, who);
        *env.cpu.regs_mut() = regs;
        if fake {
            log!("Spice Bandits: not sending a friend request or invite to a stand-in friend");
            return Some(sel(&NOOP_SEL));
        }
        return None;
    }
    if bits == FRIEND_CAREER.load(Ordering::Relaxed) {
        return main_menu_career(env, receiver);
    }
    None
}

/// Hands the screen the save's friends plus the stand-in ones: the send
/// becomes `[merged autorelease]`, which returns the merged list.
fn swap_list(env: &mut Environment, receiver: id, site: &(u32, [u16; 2])) -> Option<SEL> {
    let code = [
        env.mem
            .read(crate::mem::Ptr::<u16, false>::from_bits(site.0)),
        env.mem
            .read(crate::mem::Ptr::<u16, false>::from_bits(site.0 + 2)),
    ];
    if code != site.1 || receiver == nil {
        return None;
    }
    let regs = *env.cpu.regs();
    let key = arg(env, 2);
    let mut merged = nil;
    if key != nil && ns_string::to_rust_string(env, key) == "friends" {
        // Only the player's own data has the game's tables; a stand-in
        // friend's profile keeps its own list.
        let dress_key = ns_string::get_static_str(env, "tower_dress");
        let mine: id = msg![env; receiver objectForKey:dress_key];
        if mine != nil {
            let list = list(env, receiver);
            if list != nil {
                let real: id = msg![env; receiver objectForKey:key];
                let out: id = msg_class![env; NSMutableArray alloc];
                let out: id = msg![env; out init];
                let array_class: id = msg_class![env; NSArray class];
                if real != nil && msg![env; real isKindOfClass:array_class] {
                    () = msg![env; out addObjectsFromArray:real];
                }
                () = msg![env; out addObjectsFromArray:list];
                merged = out;
            }
        }
    }
    *env.cpu.regs_mut() = regs;
    if merged == nil {
        return None;
    }
    env.cpu.regs_mut()[0] = bits_of(merged);
    env.cpu.regs_mut()[1] = AUTORELEASE.load(Ordering::Relaxed);
    Some(sel(&AUTORELEASE))
}

/// Career screen: a stand-in friend's profile opens without the "Internet
/// connection required" check. Lobby: inviting one only explains why not.
fn view_touched(env: &mut Environment, receiver: id) -> Option<SEL> {
    let regs = *env.cpu.regs();
    let view = arg(env, 2);
    let user: id = if view == nil {
        nil
    } else {
        msg![env; view userId]
    };
    let fake = is_fake_id(env, user);
    let career = fake && class_is(env, receiver, "CareerViewController");
    let lobby = fake && class_is(env, receiver, "MatchMakingViewController");
    if lobby {
        let label: id = msg![env; view friendNameLabel];
        let name: id = if label == nil {
            nil
        } else {
            msg![env; label text]
        };
        let name = if name == nil {
            "This friend".to_string()
        } else {
            ns_string::to_rust_string(env, name).to_string()
        };
        alert(
            env,
            "Stand-in friend",
            format!("{name} is a stand-in friend from the launcher's debug options, so they can't be invited to a game."),
        );
    }
    *env.cpu.regs_mut() = regs;
    if career {
        env.cpu.regs_mut()[1] = SHOW_CAREER.load(Ordering::Relaxed);
        env.cpu.regs_mut()[2] = bits_of(user);
        return Some(sel(&SHOW_CAREER));
    }
    lobby.then(|| sel(&NOOP_SEL))
}

/// Main menu friends strip: TowerViewController friendCareer: finds the
/// friend by the button's tag in currentFriends and, when online, opens the
/// career screen and posts DisplayFriendCareer. Do that for a stand-in.
fn main_menu_career(env: &mut Environment, receiver: id) -> Option<SEL> {
    if !class_is(env, receiver, "TowerViewController") {
        return None;
    }
    let regs = *env.cpu.regs();
    let sender = arg(env, 2);
    let mut user = nil;
    if sender != nil {
        let friends: id = msg![env; receiver currentFriends];
        if friends != nil {
            let tag: NSInteger = msg![env; sender tag];
            let key = ns_string::from_rust_string(env, tag.to_string());
            let info: id = msg![env; friends objectForKey:key];
            crate::objc::release(env, key);
            let dict_class: id = msg_class![env; NSDictionary class];
            if info != nil && msg![env; info isKindOfClass:dict_class] {
                let k = ns_string::get_static_str(env, "userid");
                user = msg![env; info objectForKey:k];
            }
        }
    }
    let fake = is_fake_id(env, user);
    if fake {
        // Opening the career screen runs game code that may read the list.
        BUSY.store(false, Ordering::Relaxed);
        () = msg![env; receiver myCareer:sender];
        let center: id = msg_class![env; NSNotificationCenter defaultCenter];
        let k = ns_string::get_static_str(env, "userId");
        let info: id = msg_class![env; NSDictionary dictionaryWithObject:user forKey:k];
        let name = ns_string::get_static_str(env, "DisplayFriendCareer");
        () = msg![env; center postNotificationName:name object:nil userInfo:info];
    }
    *env.cpu.regs_mut() = regs;
    fake.then(|| sel(&NOOP_SEL))
}

/// -[TDPlayer modGetPlayerInfo:] for a stand-in friend: answered on the
/// next run-loop pass with their profile, through the game's own
/// processResponse:, instead of being queued for the server.
fn get_info(env: &mut Environment, receiver: id) -> Option<SEL> {
    if !class_is(env, receiver, "TDPlayer") {
        return None;
    }
    let regs = *env.cpu.regs();
    let uid = arg(env, 2);
    let handled = if is_fake_id(env, uid) {
        let uid = ns_string::to_rust_string(env, uid).to_string();
        let user_data: id = msg![env; receiver userData];
        list(env, user_data);
        let index = FRIENDS
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|b| b.friends.iter().position(|f| f.id == uid));
        if let Some(i) = index {
            let info = profile(env, user_data, i);
            let response: id = msg_class![env; NSMutableDictionary dictionary];
            let k = ns_string::get_static_str(env, "playerInfo");
            () = msg![env; response setObject:info forKey:k];
            let process = sel(&PROCESS);
            () =
                msg![env; receiver performSelector:process withObject:response afterDelay:(0.0f64)];
            log!("Spice Bandits: showing stand-in friend {}'s profile", uid);
        }
        true
    } else {
        false
    };
    *env.cpu.regs_mut() = regs;
    handled.then(|| sel(&NOOP_SEL))
}

fn alert(env: &mut Environment, title: &'static str, message: String) {
    let title = ns_string::get_static_str(env, title);
    let message = ns_string::from_rust_string(env, message);
    let ok = ns_string::get_static_str(env, "OK");
    let alert: id = msg_class![env; UIAlertView new];
    () = msg![env; alert setTitle:title];
    () = msg![env; alert setMessage:message];
    let ok: NSInteger = msg![env; alert addButtonWithTitle:ok];
    () = msg![env; alert setCancelButtonIndex:ok];
    () = msg![env; alert show];
    crate::objc::release(env, alert);
    crate::objc::release(env, message);
}

// ---------------------------------------------------------------- guest data

fn put(env: &mut Environment, dict: id, key: &str, value: id) {
    let k = ns_string::from_rust_string(env, key.to_string());
    () = msg![env; dict setObject:value forKey:k];
    crate::objc::release(env, k);
}

fn put_str(env: &mut Environment, dict: id, key: &str, value: &str) {
    let v = ns_string::from_rust_string(env, value.to_string());
    put(env, dict, key, v);
    crate::objc::release(env, v);
}

fn put_int(env: &mut Environment, dict: id, key: &str, value: i64) {
    let v: id = msg_class![env; NSNumber numberWithInt:(value.clamp(i32::MIN as i64, i32::MAX as i64) as i32)];
    put(env, dict, key, v);
}

fn put_float(env: &mut Environment, dict: id, key: &str, value: f32) {
    let v: id = msg_class![env; NSNumber numberWithFloat:value];
    put(env, dict, key, v);
}

fn get(env: &mut Environment, dict: id, key: &'static str) -> id {
    if dict == nil {
        return nil;
    }
    let k = ns_string::get_static_str(env, key);
    msg![env; dict objectForKey:k]
}

fn get_text(env: &mut Environment, dict: id, key: &'static str) -> String {
    let v = get(env, dict, key);
    if v == nil {
        return String::new();
    }
    let v: id = msg![env; v description];
    ns_string::to_rust_string(env, v).to_string()
}

/// Items of an array value (empty if it is something else).
fn items(env: &mut Environment, array: id) -> Vec<id> {
    if array == nil {
        return vec![];
    }
    let class: id = msg_class![env; NSArray class];
    if !msg![env; array isKindOfClass:class] {
        return vec![];
    }
    let n: NSUInteger = msg![env; array count];
    (0..n).map(|i| msg![env; array objectAtIndex:i]).collect()
}

/// What the save's tables offer: outfit items per slot, the medals and
/// the level configs (config id, tag granted when beaten) in order.
fn tables(env: &mut Environment, user_data: id) -> Tables {
    let mut t = Tables::default();
    let dress = get(env, user_data, "tower_dress");
    for item in items(env, dress) {
        let slot: i32 = get_text(env, item, "slot").parse().unwrap_or(-1);
        let id: i32 = get_text(env, item, "id").parse().unwrap_or(-1);
        if slot < 0 || id < 0 {
            continue;
        }
        match t.slots.iter_mut().find(|s| s.0 == slot) {
            Some(s) => s.1.push(id),
            None => t.slots.push((slot, vec![id])),
        }
    }
    t.slots.sort();
    let medals = get(env, user_data, "tower_medals");
    for m in items(env, medals) {
        let mut number = |k| get_text(env, m, k).parse::<f64>().unwrap_or(0.0);
        let (need, grade, career) = (number("param"), number("grade"), number("global"));
        t.medals.push(medals::Medal {
            key: get_text(env, m, "key"),
            need: need as u32,
            grade: grade as i32,
            career: career != 0.0,
        });
    }
    let configs = get(env, user_data, "configs");
    for c in items(env, configs) {
        let grants = get_text(env, c, "grantsunlock");
        let id = get_text(env, c, "configid");
        if !grants.is_empty() && !id.is_empty() {
            t.levels.push((id, grants, get_text(env, c, "location")));
        }
    }
    t
}

/// The list entries, made on first use. Returns the retained NSArray.
fn list(env: &mut Environment, user_data: id) -> id {
    let have = FRIENDS.lock().unwrap().as_ref().map(|b| b.list);
    if let Some(list) = have {
        return crate::abi::GuestArg::from_regs(&[list]);
    }
    if user_data == nil {
        return nil;
    }
    let t = tables(env, user_data);
    let friends = match edited() {
        Some(e) => e.iter().enumerate().map(|(i, c)| c.to_friend(i, &t)).collect(),
        None => make(seed(), count(), style(), &t),
    };
    let list: id = msg_class![env; NSMutableArray alloc];
    let list: id = msg![env; list init];
    for f in &friends {
        let d = entry(env, f);
        () = msg![env; list addObject:d];
    }
    log!(
        "Spice Bandits: made {} fake friends: {}",
        friends.len(),
        friends
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
    *FRIENDS.lock().unwrap() = Some(Built {
        friends,
        list: bits_of(list),
    });
    let _ = TABLES.lock().map(|mut x| *x = Some(t));
    list
}

static TABLES: Mutex<Option<Tables>> = Mutex::new(None);

/// A friends list entry, as the server sent them: what FriendView shows.
fn entry(env: &mut Environment, f: &Friend) -> id {
    let d: id = msg_class![env; NSMutableDictionary dictionary];
    put_str(env, d, "userid", &f.id);
    put_str(env, d, "screenname", &f.name);
    let dress = dress(env, f);
    put(env, d, "dress", dress);
    let flag: id = msg_class![env; NSNumber numberWithBool:(f.online)];
    put(env, d, "online", flag);
    put(env, d, "active", flag);
    let yes: id = msg_class![env; NSNumber numberWithBool:true];
    put(env, d, "mutual", yes);
    put_int(env, d, "level", f.level as i64);
    // The main menu's friends strip shows "xp: <xppoints>".
    put_int(env, d, "xppoints", f.xp as i64);
    let (rank, short) = super::rank_for_level(f.level);
    put_str(env, d, "rank", rank);
    put_str(env, d, "rank_short", short);
    d
}

fn dress(env: &mut Environment, f: &Friend) -> id {
    let d: id = msg_class![env; NSMutableDictionary dictionary];
    for &(slot, item) in &f.dress {
        put_int(env, d, &format!("s{slot}"), item as i64);
    }
    d
}

/// A stand-in friend's profile, as getPlayerInfo answered: what the career
/// screen shows for another player.
fn profile(env: &mut Environment, _user_data: id, i: usize) -> id {
    let (f, others) = {
        let b = FRIENDS.lock().unwrap();
        let b = b.as_ref().unwrap();
        let f = b.friends[i].clone();
        // A few of the other stand-in friends are their friends too.
        let n = b.friends.len();
        let others = others(i, n);
        (f, others)
    };
    let t = TABLES.lock().unwrap().clone().unwrap_or_default();
    let d: id = msg_class![env; NSMutableDictionary dictionary];
    put_str(env, d, "userid", &f.id);
    put_str(env, d, "screenname", &f.name);
    put_int(env, d, "level", f.level as i64);
    put_int(env, d, "xppoints", f.xp as i64);
    let (rank, short) = super::rank_for_level(f.level);
    put_str(env, d, "rank", rank);
    put_str(env, d, "rank_short", short);
    let dress = dress(env, &f);
    put(env, d, "dress", dress);
    let flag: id = msg_class![env; NSNumber numberWithBool:(f.online)];
    put(env, d, "online", flag);
    put(env, d, "active", flag);
    // Medals: index (into tower_medals) -> times earned.
    let medals: id = msg_class![env; NSMutableDictionary dictionary];
    for &(m, n) in &f.medals {
        put_int(env, medals, &m.to_string(), n as i64);
    }
    put(env, d, "medals", medals);
    // Beaten levels: their tags, and a star on some.
    let unlocks: id = msg_class![env; NSMutableArray array];
    let stars: id = msg_class![env; NSMutableDictionary dictionary];
    let beaten = (t.levels.len() as f32 * f.progress).round() as usize;
    for tag in f.counts.iter().flat_map(|&c| unlock_tags(c, &t)) {
        let s = ns_string::from_rust_string(env, tag);
        () = msg![env; unlocks addObject:s];
        crate::objc::release(env, s);
    }
    for (k, (config, tag, _)) in t.levels.iter().take(beaten).enumerate() {
        let s = ns_string::from_rust_string(env, tag.clone());
        () = msg![env; unlocks addObject:s];
        crate::objc::release(env, s);
        if unit(f.star_seed ^ k as u64) < f.star_rate {
            put_int(env, stars, config, 1);
        }
    }
    put(env, d, "unlocks", unlocks);
    put(env, d, "earnedStars", stars);
    let stats: id = msg_class![env; NSMutableDictionary dictionary];
    for (k, v) in [
        ("GamesWon", f.wins),
        ("won_games_normal", f.wins),
        ("TotalTowersBuild", f.towers),
        ("TotalCreepsKilled", f.kills),
        ("MoneySpent", f.money),
    ] {
        put_int(env, stats, k, v as i64);
    }
    // Wins per mode and so on, as the medals have it.
    for &(k, v) in &f.career {
        put_int(env, stats, k, v as i64);
    }
    put(env, d, "stats", stats);
    for &(k, v) in &f.upgrades {
        put_float(env, d, k, v as f32);
    }
    let friends: id = msg_class![env; NSMutableArray array];
    let list = FRIENDS
        .lock()
        .unwrap()
        .as_ref()
        .map(|b| b.list)
        .unwrap_or(0);
    let list: id = crate::abi::GuestArg::from_regs(&[list]);
    for k in others {
        let e: id = msg![env; list objectAtIndex:(k as NSUInteger)];
        () = msg![env; friends addObject:e];
    }
    put(env, d, "friends", friends);
    d
}

/// Up to four of the other friends (of `n`) for friend `i`'s profile.
fn others(i: usize, n: usize) -> Vec<usize> {
    // A step that shares no factor with n never lands on a friend twice.
    let step = [3, 2, 5, 7].into_iter().find(|s| n % s != 0).unwrap_or(1);
    (1..n).map(|k| (i + k * step) % n).take(4).collect()
}

/// Unlock tags that make the profile count this many tower tiers and beaten
/// places. It counts the tags that start with "T", plus the first two tiers
/// everyone has, and the different locations of the beaten levels.
fn unlock_tags((towers, places): (u32, u32), t: &Tables) -> Vec<String> {
    let mut out: Vec<String> = (1..=18)
        .flat_map(|tower| (1..=3).map(move |tier| format!("T{tower}L{tier}")))
        .skip(2)
        .take(towers.saturating_sub(2) as usize)
        .collect();
    let mut seen: Vec<&str> = vec![];
    for (_, tag, place) in &t.levels {
        if seen.len() < places as usize && !seen.contains(&place.as_str()) {
            seen.push(place);
            out.push(tag.clone());
        }
    }
    out
}

// ---------------------------------------------------------------- generation

#[derive(Clone, Default)]
pub struct Tables {
    /// (slot, item ids) from tower_dress.
    pub slots: Vec<(i32, Vec<i32>)>,
    /// In the game's order.
    pub medals: Vec<medals::Medal>,
    /// (config id, tag it grants, location), in the game's order.
    pub levels: Vec<(String, String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Friend {
    pub id: String,
    pub name: String,
    pub level: i32,
    pub xp: u32,
    pub online: bool,
    /// (slot, item id)
    pub dress: Vec<(i32, i32)>,
    /// (medal index, times earned)
    pub medals: Vec<(usize, u32)>,
    /// Share of the levels beaten.
    pub progress: f32,
    pub star_rate: f64,
    pub star_seed: u64,
    pub wins: u32,
    /// The game's career counts that go with the medals (empty for edited
    /// friends).
    pub career: medals::Counts,
    pub towers: u32,
    pub kills: u32,
    pub money: u32,
    /// Upgrades yard points per skill.
    pub upgrades: Vec<(&'static str, u32)>,
    /// Edited friends: tower tiers owned and places beaten, in place of
    /// `progress`.
    pub counts: Option<(u32, u32)>,
}

#[cfg(test)]
impl Friend {
    fn counts_of(&self, key: &str) -> u32 {
        self.career.iter().find(|c| c.0 == key).map_or(0, |c| c.1)
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// 0..1
    fn f(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn below(&mut self, n: usize) -> usize {
        (self.f() * n as f64) as usize % n.max(1)
    }
    fn range(&mut self, lo: u32, hi: u32) -> u32 {
        lo + self.below((hi - lo + 1) as usize) as u32
    }
    fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len())]
    }
}

fn unit(seed: u64) -> f64 {
    Rng(seed).f()
}

/// Kinds of made-up names (launcher: Fake friends > Name style). All word
/// lists are original; plain ASCII, as the game's font has no symbols.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Style {
    Mixed = 0,
    Normal = 1,
    First = 2,
    Gamer = 3,
    Hvh = 4,
    Gd = 5,
    Furry = 6,
    Pirate = 7,
}

impl Style {
    /// The style of an id, as in the launcher's settings.
    pub fn from_id(id: &str) -> Style {
        match id.trim() {
            "normal" => Style::Normal,
            "first" => Style::First,
            "gamer" => Style::Gamer,
            "hvh" => Style::Hvh,
            "gd" => Style::Gd,
            "furry" => Style::Furry,
            "pirate" => Style::Pirate,
            _ => Style::Mixed,
        }
    }
}

const FIRST_NAMES: &[&str] = &[
    "Emma", "Liam", "Olivia", "Noah", "Ava", "Ethan", "Mia", "Lucas", "Sofia", "Mason", "Chloe",
    "Logan", "Grace", "Owen", "Lily", "Caleb", "Hannah", "Ryan", "Zoe", "Nathan", "Ella", "Dylan",
    "Nora", "Isaac", "Ruby", "Leo", "Clara", "Adam", "Maya", "Jacob", "Anna", "Daniel", "Elena",
    "Marcus", "Ivy", "Felix", "Julia", "Theo", "Leah", "Simon", "Iris", "Jonas", "Freya", "Mateo",
    "Alice", "Hugo", "Lena", "Victor", "Sara", "Elias",
];
const LAST_NAMES: &[&str] = &[
    "Carter", "Hughes", "Bennett", "Foster", "Reyes", "Morgan", "Brooks", "Patel", "Kim", "Novak",
    "Silva", "Fischer", "Larsen", "Dubois", "Rossi", "Walsh", "Price", "Ellis", "Hayes", "Bishop",
    "Moreno", "Nguyen", "Sato", "Berg", "Lowe", "Grant", "Quinn", "Hart", "Shaw", "Webb",
];
const GAMER_A: &[&str] = &[
    "Shadow", "Pixel", "Turbo", "Neon", "Frost", "Blaze", "Nova", "Echo", "Rapid", "Hyper",
    "Cyber", "Lunar", "Storm", "Ghost", "Zero", "Atomic", "Static", "Mega", "Iron", "Dark",
];
const GAMER_B: &[&str] = &[
    "Gamer", "Ninja", "Wolf", "Hawk", "Byte", "Fury", "Rider", "Knight", "Sniper", "Ace", "Fox",
    "Dragon", "Bolt", "Strike", "Legend", "Titan", "Pilot", "Comet",
];
const HVH_WORDS: &[&str] = &[
    "void", "night", "flick", "ghost", "drift", "frost", "zero", "ace", "rift", "nova", "hex",
    "haze", "vex", "crisp", "tap", "snap", "swift", "ember", "onyx", "sly", "lux", "kai", "jinx",
    "fade",
];
const HVH_ENDS: &[&str] = &["._.", "~", ".", "'", "_", "x", "!", "..", "=)", "^^"];
const GD_A: &[&str] = &[
    "Void", "Wave", "Orb", "Spike", "Pulse", "Neon", "Glow", "Cube", "Dash", "Prism", "Echo",
    "Nebula", "Pixel", "Rhythm", "Beat", "Flux", "Star", "Sonic", "Gravity", "Portal",
];
const GD_B: &[&str] = &[
    "Stepper", "Dasher", "Jumper", "Runner", "Glider", "Hopper", "Maker", "Builder", "Weaver",
    "Flyer", "Shifter", "Drifter", "Climber", "Breaker", "Rider", "Tapper",
];
const FURRY_A: &[&str] = &[
    "Fluffy", "Fuzzy", "Sleepy", "Bouncy", "Tiny", "Snowy", "Cozy", "Sunny", "Velvet", "Maple",
    "Honey", "Misty", "Pebble", "Cocoa", "Mochi", "Berry",
];
const FURRY_B: &[&str] = &[
    "Fox", "Wolf", "Bun", "Kitty", "Pup", "Otter", "Fennec", "Lynx", "Panda", "Bear", "Deer",
    "Ferret", "Coon", "Bat", "Drake", "Mouse",
];
const PIRATE_A: &[&str] = &[
    "Salty", "Rusty", "Lucky", "Silent", "Crimson", "Brave", "Sly", "Grumpy", "Swift", "Golden",
    "Stormy", "Spicy", "Sneaky", "Misty", "Copper", "Jolly", "Sandy", "Dusty", "Bold", "Hasty",
];
const PIRATE_B: &[&str] = &[
    "Kraken", "Gull", "Anchor", "Barnacle", "Parrot", "Cannon", "Pepper", "Compass", "Lantern",
    "Squid", "Cutlass", "Harbor", "Marlin", "Biscuit", "Clove", "Saffron", "Nutmeg", "Keel",
    "Crab", "Ginger", "Tide", "Reef",
];
const STARTS: &[&str] = &[
    "Ka", "Mor", "Bel", "Tor", "Vin", "Sal", "Dru", "Fen", "Gar", "Hul", "Jas", "Kel", "Lom",
    "Nar", "Os", "Pel", "Quin", "Ras", "Sev", "Tam", "Ul", "Vor", "Wen", "Yar", "Zel", "Bra",
];
const MIDDLES: &[&str] = &["a", "e", "i", "o", "u", "ar", "en", "il", "or", "an"];
const ENDS: &[&str] = &[
    "n", "k", "s", "ra", "th", "x", "lo", "vo", "nd", "ro", "dan", "ric", "wyn",
];

fn syllables(r: &mut Rng) -> String {
    let mut s = r.pick(STARTS).to_string();
    if r.f() < 0.7 {
        s.push_str(r.pick(MIDDLES));
    }
    s.push_str(r.pick(ENDS));
    s
}

/// Swaps some letters for look-alike digits.
fn leet(r: &mut Rng, w: &str) -> String {
    w.chars()
        .map(|c| match c {
            'a' if r.f() < 0.5 => '4',
            'e' if r.f() < 0.5 => '3',
            'i' if r.f() < 0.5 => '1',
            'o' if r.f() < 0.5 => '0',
            c => c,
        })
        .collect()
}

/// A made-up player name of a style.
fn name(r: &mut Rng, style: Style) -> String {
    let style = if style == Style::Mixed {
        [
            Style::Normal,
            Style::First,
            Style::Gamer,
            Style::Hvh,
            Style::Gd,
            Style::Furry,
            Style::Pirate,
        ][r.below(7)]
    } else {
        style
    };
    match style {
        Style::Normal => format!("{} {}", r.pick(FIRST_NAMES), r.pick(LAST_NAMES)),
        Style::First => r.pick(FIRST_NAMES).to_string(),
        Style::Gamer => match r.below(4) {
            0 => format!("{}{}{}", r.pick(GAMER_A), r.pick(GAMER_B), r.range(1, 99)),
            1 => format!("xX_{}_Xx", r.pick(GAMER_B)),
            2 => format!("{}_{}", r.pick(GAMER_A), r.pick(GAMER_B)),
            _ => format!("{}{}", r.pick(GAMER_B), r.range(100, 999)),
        },
        Style::Hvh => {
            let w = r.pick(HVH_WORDS).to_string();
            let w = leet(r, &w);
            match r.below(4) {
                0 => format!("{w}{}", r.pick(HVH_ENDS)),
                1 => format!("x{w}x"),
                2 => {
                    let w2 = *r.pick(HVH_WORDS);
                    format!("{w}.{}", leet(r, w2))
                }
                _ => format!("{w}{}", r.range(1, 99)),
            }
        }
        Style::Gd => match r.below(3) {
            0 => format!("{}{}{}", r.pick(GD_A), r.pick(GD_B), r.range(1, 9)),
            _ => format!("{}{}", r.pick(GD_A), r.pick(GD_B)),
        },
        Style::Furry => match r.below(4) {
            0 | 1 => format!("{}{}", r.pick(FURRY_A), r.pick(FURRY_B)),
            2 => format!("Paw_{}ie", r.pick(FURRY_B)),
            _ => format!("{}paws", r.pick(FURRY_B)),
        },
        Style::Pirate | Style::Mixed => match r.below(3) {
            0 => syllables(r),
            1 => format!("{}{}", syllables(r), r.range(2, 99)),
            _ => format!("{}{}", r.pick(PIRATE_A), r.pick(PIRATE_B)),
        },
    }
}

/// How likely a friend wears something in each outfit slot (body and eyes
/// are always worn).
fn wear_chance(slot: i32) -> f64 {
    match slot {
        1 | 2 => 1.0,
        10 => 0.75,
        6 => 0.6,
        5 => 0.55,
        9 => 0.4,
        7 => 0.35,
        11 => 0.2,
        8 => 0.15,
        3 => 0.12,
        12 => 0.05,
        _ => 0.3,
    }
}

pub const SKILLS: &[&str] = &[
    "up_friends",
    "up_range",
    "up_damage",
    "up_build",
    "up_wizard",
    "up_gun_rof",
    "up_freeze",
    "up_upgrade",
    "up_pharm",
    "up_misile_rof",
    "up_miner",
    "up_chem",
    "up_actdef",
    "up_career",
    "up_bullet_damage",
    "up_destruct",
    "up_interest",
    "up_hitech",
    "up_radiation",
    "up_top",
];

/// The stand-in friends for a seed. The first n of a bigger count are the
/// same friends.
pub fn make(seed: u64, count: usize, style: Style, t: &Tables) -> Vec<Friend> {
    let mut out: Vec<Friend> = Vec::with_capacity(count);
    for i in 0..count {
        let mut r = Rng(seed ^ (i as u64 + 1).wrapping_mul(0xa076_1d64_78bd_642f));
        // Names come from their own stream: another style changes only
        // the names.
        let mut nr = Rng(r.next() ^ (style as u64).wrapping_mul(0x2545_f491_4f6c_dd1d));
        let mut nm = name(&mut nr, style);
        let mut tries = 0;
        while nm.len() > 14
            || out.iter().any(|f| f.name.eq_ignore_ascii_case(&nm))
            || nm.starts_with("Player")
        {
            tries += 1;
            nm = name(&mut nr, style);
            if tries > 200 {
                // A small name list ran out: number the name.
                nm = format!("{}{}", &nm[..nm.len().min(11)], tries % 100);
            }
        }
        // Most players are early on; a few are far along.
        let level = (1.0 + r.f().powf(1.7) * 64.0).round() as i32 + 1;
        let lo = super::xp_for_level(level);
        let hi = super::xp_for_level(level + 1);
        let xp = (lo + (hi - lo) * r.f() as f32).floor() as u32;
        let mut dress = vec![];
        for (slot, ids) in &t.slots {
            if !ids.is_empty() && r.f() < wear_chance(*slot) {
                dress.push((*slot, *r.pick(ids)));
            }
        }
        let progress = ((level as f32 / 50.0) * (0.8 + 0.4 * r.f() as f32)).clamp(0.02, 1.0);
        let wins = (level as u32 * r.range(2, 5)).max(1);
        let towers = wins * r.range(18, 40);
        let kills = towers * r.range(4, 9);
        let money = towers * r.range(60, 130);
        let mut mr = Rng(r.next());
        let career = medals::counts(&mut mr, level, wins, towers);
        let medals = medals::earned(&mut mr, level, &career, &t.medals);
        let mut upgrades: Vec<(&'static str, u32)> = vec![];
        let mut points = (level - 1).max(0) as u32;
        while points > 0 {
            let k = *r.pick(SKILLS);
            let add = r.range(1, 3).min(points);
            match upgrades.iter_mut().find(|u| u.0 == k) {
                Some(u) if u.1 + add <= 30 => u.1 += add,
                Some(_) => {}
                None => upgrades.push((k, add)),
            }
            points -= add;
        }
        out.push(Friend {
            id: format!("{ID_PREFIX}{:08x}-{i}", seed as u32),
            name: nm,
            level,
            xp,
            online: r.f() < 0.4,
            dress,
            medals,
            progress,
            star_rate: 0.3 + 0.6 * r.f(),
            star_seed: r.next(),
            wins,
            career,
            towers,
            kills,
            money,
            upgrades,
            counts: None,
        });
    }
    // Online friends first, as the old server listed them.
    out.sort_by_key(|f| !f.online);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tables() -> Tables {
        Tables {
            slots: vec![
                (1, (0..18).collect()),
                (2, (0..6).collect()),
                (10, (0..24).collect()),
            ],
            medals: medals::sample(),
            levels: (1..100)
                .map(|i| (i.to_string(), format!("t{i}"), i.to_string()))
                .collect(),
        }
    }

    #[test]
    fn same_seed_same_friends() {
        let t = tables();
        assert_eq!(make(7, 10, Style::Mixed, &t), make(7, 10, Style::Mixed, &t));
        assert_ne!(make(7, 10, Style::Mixed, &t), make(8, 10, Style::Mixed, &t));
        // A bigger count keeps the first friends.
        let small: Vec<String> = make(7, 5, Style::Mixed, &t)
            .into_iter()
            .map(|f| f.id)
            .collect();
        let big: Vec<String> = make(7, 12, Style::Mixed, &t)
            .into_iter()
            .map(|f| f.id)
            .collect();
        assert!(small.iter().all(|id| big.contains(id)));
    }

    #[test]
    fn friends_look_plausible() {
        let t = tables();
        let styles = [
            Style::Mixed,
            Style::Normal,
            Style::First,
            Style::Gamer,
            Style::Hvh,
            Style::Gd,
            Style::Furry,
            Style::Pirate,
        ];
        for seed in 0..80 {
            let style = styles[seed as usize % styles.len()];
            let fs = make(seed, 20, style, &t);
            assert_eq!(fs.len(), 20);
            for f in &fs {
                assert!(f.id.starts_with(ID_PREFIX));
                assert!(!f.name.is_empty() && f.name.len() <= 14, "{}", f.name);
                assert!(f.name.is_ascii(), "{}", f.name);
                assert!(!f.name.starts_with("Player"));
                assert!((2..=66).contains(&f.level), "{}", f.level);
                assert!(f.xp as f32 >= crate::spice_levels::xp_for_level(f.level));
                assert!((f.xp as f32) < crate::spice_levels::xp_for_level(f.level + 1));
                assert!(f.dress.iter().any(|d| d.0 == 1) && f.dress.iter().any(|d| d.0 == 2));
                assert!(f.medals.iter().all(|m| m.0 < t.medals.len()));
                let pts: u32 = f.upgrades.iter().map(|u| u.1).sum();
                assert!(pts as i32 <= f.level - 1);
            }
            let mut names: Vec<_> = fs.iter().map(|f| f.name.to_lowercase()).collect();
            names.sort();
            names.dedup();
            assert_eq!(names.len(), 20);
        }
    }

    #[test]
    fn other_friends_are_different() {
        for n in 1..=50 {
            for i in 0..n {
                let mut o = others(i, n);
                assert_eq!(o.len(), 4.min(n - 1));
                o.push(i);
                o.sort();
                o.dedup();
                assert_eq!(o.len(), 5.min(n), "{i} of {n}");
            }
        }
    }

    #[test]
    fn unlock_tags_count_right() {
        let mut t = tables();
        t.levels.push(("200".into(), "again".into(), "1".into()));
        let count = |c| {
            let tags = unlock_tags(c, &t);
            let towers = tags.iter().filter(|x| x.starts_with('T')).count();
            (towers + 2, tags.len() - towers)
        };
        assert_eq!(count((2, 0)), (2, 0));
        assert_eq!(count((30, 17)), (30, 17));
        assert_eq!(count((54, 52)), (54, 52));
        // Fewer places than asked for in the save: all there are.
        assert_eq!(count((54, 5000)).1, 99);
    }

    #[test]
    fn style_changes_only_names() {
        let t = tables();
        let a = make(5, 8, Style::Gamer, &t);
        let b = make(5, 8, Style::Furry, &t);
        let key = |v: &Vec<Friend>| {
            let mut k: Vec<(String, i32)> = v.iter().map(|f| (f.id.clone(), f.level)).collect();
            k.sort();
            k
        };
        assert_eq!(key(&a), key(&b));
        assert_ne!(
            a.iter().map(|f| &f.name).collect::<Vec<_>>(),
            b.iter().map(|f| &f.name).collect::<Vec<_>>()
        );
    }
}
