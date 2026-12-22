//! Spice Bandits HD 1.14 only: its server used to turn XP into levels and
//! announce level-ups. The server is gone, so this stands in for it: after
//! the game adds XP (it then always calls -[TDPlayer
//! checkForOfflineModeTutorial]), work out the level from the XP and, on a
//! level-up, feed the game the same level-up event the server sent.
//! The curve matches claude-live/sync-save.py. SPICE_LOCAL_SERVER=0 turns
//! it off.

use crate::frameworks::foundation::ns_string::{self, get_static_str};
use crate::objc::{id, msg, msg_class, nil, SEL};
use crate::Environment;
use std::sync::atomic::{AtomicU32, Ordering};

static HOOK_SEL: AtomicU32 = AtomicU32::new(0);
// Share buttons: the old Twitter/Facebook logins are dead (the Twitter one
// spins on "Loading..." forever), so pressing them gives the post reward
// straight away, as a successful post did: [shop rewardForPost:@"twitter"].
static TWITTER_SEL: AtomicU32 = AtomicU32::new(0);
static FACEBOOK_SEL: AtomicU32 = AtomicU32::new(0);
static REWARD_SEL: AtomicU32 = AtomicU32::new(0);
/// The online social screens (leaderboards, friends, achievements) need
/// table views and a server that are gone; opening them crashed. Their
/// "activate" class methods are turned into a harmless query instead.
static CRYSTAL_SELS: std::sync::OnceLock<Vec<u32>> = std::sync::OnceLock::new();
static CRYSTAL_SAFE_SEL: AtomicU32 = AtomicU32::new(0);
/// Multiplayer lobby: the room server is gone, so the lobby waited on
/// "Loading room data." forever with no player slots. The level the lobby
/// joins is remembered from -[MatchMakingViewController
/// joinGameWithConfig:...]; its join request and -[TDPlayer modRoomAsync:]
/// are answered locally with a room holding just
/// this player, fed through the game's own response handler.
static JOIN_SEL: AtomicU32 = AtomicU32::new(0);
static ROOM_SEL: AtomicU32 = AtomicU32::new(0);
static NOOP_SEL: AtomicU32 = AtomicU32::new(0);
static ROOM_CONFIG: AtomicU32 = AtomicU32::new(0);
static OFFLINE_REQ_SEL: AtomicU32 = AtomicU32::new(0);
/// "Skip intro movies" (TOUCHHLE_SKIP_MOVIES=1): the Chillingo and On5
/// splashes are skipped by turning -[IntroSequenceView startIntroSequence]
/// into -finishedIntroSequence, as tapping through them would.
static INTRO_START_SEL: AtomicU32 = AtomicU32::new(0);
/// `-[TDServer modLevelWon:]`, the offline answer to a level win.
static LEVEL_WON_SEL: AtomicU32 = AtomicU32::new(0);
/// `-[TDServer modGiveMedal:]`, the offline answer to medals being earned.
static GIVE_MEDAL_SEL: AtomicU32 = AtomicU32::new(0);
/// `-[TDServer modSetStats:]`, the offline answer to saving the career counters.
static SET_STATS_SEL: AtomicU32 = AtomicU32::new(0);
static INTRO_DONE_SEL: AtomicU32 = AtomicU32::new(0);
static LOBBY_JOIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// "Reset progress" logs the player out and in again. Offline, the new
/// player waited for its ping's failsafe timer, and then for the Crystal
/// SDK's "player info is up to date" callback (which calls
/// -playerLoggedInOffline at startup) before the session counted as logged
/// in, so for a long while every screen said "Not logged in". After a
/// -[TDSession logOut], the next -[TDPlayer modPingInitial:] gets its
/// failsafe answer straight away, and the logInOffline that follows is
/// followed by -playerLoggedInOffline, as at startup. If the session is
/// asked whether it is logged in before that finishes, the player is marked
/// logged in on the spot.
static LOG_OUT_SEL: AtomicU32 = AtomicU32::new(0);
static PING_SEL: AtomicU32 = AtomicU32::new(0);
static FAILSAFE_SEL: AtomicU32 = AtomicU32::new(0);
static DISARM_SEL: AtomicU32 = AtomicU32::new(0);
static LOG_IN_OFFLINE_SEL: AtomicU32 = AtomicU32::new(0);
/// A new player's data (level, spice, rank, the shop tables) is in the app's
/// offline_data.dat. When the levels server looks reachable (it does once the
/// server files are here) the game asks the dead server for it instead and
/// starts with nothing: "(null)" everywhere. Always use the app's own copy.
static DOWNLOAD_NEW_PLAYER_SEL: AtomicU32 = AtomicU32::new(0);
static LOAD_NEW_PLAYER_SEL: AtomicU32 = AtomicU32::new(0);
static LOGGED_IN_OFFLINE_SEL: AtomicU32 = AtomicU32::new(0);
static SET_LOGGED_IN_SEL: AtomicU32 = AtomicU32::new(0);
static LOGGED_IN_CHECK_SEL: AtomicU32 = AtomicU32::new(0);
/// 0: nothing to do, 1: logged out, waiting for the ping, 2: waiting for
/// logInOffline, 3: waiting for -setPlayerLoggedIn.
static RELOGIN: AtomicU32 = AtomicU32::new(0);
/// The game's servers are gone, so the ping at startup never gets an answer,
/// and the loading screen used to wait 5 seconds for the ping's failsafe timer.
/// Set until that ping, which gets its failsafe answer straight away too.
static FIRST_PING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
const CRYSTAL_OPENERS: &[&str] = &[
    "activateCrystalUI",
    "activateCrystalUIAtProfile",
    "activateCrystalUIAtChallenges",
    "activateCrystalUIAtLeaderboards",
    "activateCrystalUIAtLeaderboardWithId:",
    "activateCrystalUIAtAchievements",
    "activateCrystalUIAtAddFriends",
    "activateCrystalUIAtSettings",
    "activateCrystalUIAtGifting",
    "activateCrystalUIAtGiftsAndMarket",
    "activateCrystalUIOnTabId:",
    "activateCrystalUIOnTabId:withUrlString:",
    "activateCrystalUIOnTabId:withUrlString:loginRequired:",
    "activateCrystalUIFromPendingUrl",
    "activateCrystalNewsFeedUI:closed:",
    "activateCrystalPullTabFromScreenEdge:closed:",
    "activateCrystalPullTabOn:fromScreenEdge:closed:",
    "activateCrystalPullTabOn:withLeaderboardId:fromScreenEdge:closed:",
    "activateCrystalPullTabOnAchievementsFromScreenEdge:closed:",
    "activateCrystalPullTabOnChallengesFromScreenEdge:closed:",
    "activateCrystalPullTabOnFindFriendsFromScreenEdge:closed:",
    "activateCrystalPullTabOnFriendsFromScreenEdge:closed:",
    "activateCrystalPullTabOnGiftsAndMarketFromScreenEdge:closed:",
    "activateCrystalPullTabOnGiftsFromScreenEdge:closed:",
    "activateCrystalPullTabOnLeaderboardWithId:fromScreenEdge:closed:",
    "activateCrystalPullTabOnLeaderboardsFromScreenEdge:closed:",
    "activateCrystalPullTabOnProfileFromScreenEdge:closed:",
    "activateCrystalPullTabOnSettingsFromScreenEdge:closed:",
    "activateCrystalPullTabOnSwitchUserFromScreenEdge:closed:",
    "activateCrystalPullTabOnTabs:withLeaderboardId:fromScreenEdge:closed:",
    "activateCrystalPullTabOnVirtualCurrenciesFromScreenEdge:closed:",
    "activateCrystalPullTabOnVirtualGoodsFromScreenEdge:closed:",
    "activateCrystalPullTabUIFromScreenEdge:closed:",
    "activateCrystalPullTabUIOn:fromScreenEdge:closed:",
    "activateCrystalPullTabUIOnAchievementsFromScreenEdge:closed:",
    "activateCrystalPullTabUIOnChallengesFromScreenEdge:closed:",
    "activateCrystalPullTabUIOnFindFriendsFromScreenEdge:",
    "activateCrystalPullTabUIOnFindFriendsFromScreenEdge:closed:",
    "activateCrystalPullTabUIOnGiftsFromScreenEdge:closed:",
    "activateCrystalPullTabUIOnLeaderboardWithId:fromScreenEdge:closed:",
    "activateCrystalPullTabUIOnLeaderboardsFromScreenEdge:closed:",
    "activateCrystalPullTabUIOnProfileFromScreenEdge:closed:",
];

fn sel_bits(sel: SEL) -> u32 {
    let mut r = [0u32; 1];
    crate::abi::GuestArg::to_regs(sel, &mut r);
    r[0]
}

/// Total XP needed to reach level `n`.
fn xp_for_level(n: i32) -> f32 {
    (1..n)
        .map(|k| (10.0 * (k as f64).powf(1.5)).round())
        .sum::<f64>() as f32
}

/// Rank for a level: (name, short name = badge image). The server's real
/// thresholds are lost; the badges are in the app (cdt.png ... adm.png), so
/// this stand-in gives a new rank every 5 levels. Matches sync-save.py.
pub fn rank_for_level(level: i32) -> (&'static str, &'static str) {
    const RANKS: [(&str, &str); 8] = [
        ("cadet", "cdt"),
        ("captain", "cpt"),
        ("major", "maj"),
        ("lieutenant colonel", "ltc"),
        ("colonel", "col"),
        ("lieutenant general", "ltg"),
        ("general", "gen"),
        ("admiral", "adm"),
    ];
    RANKS[((level.max(1) - 1) / 5).min(7) as usize]
}

pub fn install(objc: &crate::objc::ObjC) {
    if let Some(safe) = objc.lookup_selector("isCrystalUIActive") {
        CRYSTAL_SAFE_SEL.store(sel_bits(safe), Ordering::Relaxed);
        let _ = CRYSTAL_SELS.set(
            CRYSTAL_OPENERS
                .iter()
                .filter_map(|n| objc.lookup_selector(n))
                .map(sel_bits)
                .collect(),
        );
    }
    if let Some(sel) = objc.lookup_selector("self") {
        NOOP_SEL.store(sel_bits(sel), Ordering::Relaxed);
    }
    if std::env::var("TOUCHHLE_SKIP_MOVIES").is_ok_and(|v| v == "1") {
        if let (Some(a), Some(b)) = (
            objc.lookup_selector("startIntroSequence"),
            objc.lookup_selector("finishedIntroSequence"),
        ) {
            INTRO_START_SEL.store(sel_bits(a), Ordering::Relaxed);
            INTRO_DONE_SEL.store(sel_bits(b), Ordering::Relaxed);
        }
    }
    if let (Some(a), Some(b)) = (
        objc.lookup_selector("downloadOfflineDataFile"),
        objc.lookup_selector("loadOfflineDataFile"),
    ) {
        DOWNLOAD_NEW_PLAYER_SEL.store(sel_bits(a), Ordering::Relaxed);
        LOAD_NEW_PLAYER_SEL.store(sel_bits(b), Ordering::Relaxed);
    }
    change_name::install(objc);
    crate::custom_play::install(objc);
    online_counts::install(objc);
    fake_friends::install(objc);
    let relogin = [
        ("modPingInitial:", &PING_SEL),
        ("failsafeCallback:", &FAILSAFE_SEL),
        ("disarmFailsafeCallback:", &DISARM_SEL),
        ("logInOffline", &LOG_IN_OFFLINE_SEL),
        ("playerLoggedInOffline", &LOGGED_IN_OFFLINE_SEL),
        ("setPlayerLoggedIn", &SET_LOGGED_IN_SEL),
        ("loggedInCheck", &LOGGED_IN_CHECK_SEL),
        ("logOut", &LOG_OUT_SEL), // last: it switches the others on
    ];
    if relogin.iter().all(|(name, _)| objc.lookup_selector(name).is_some()) {
        for (name, slot) in relogin {
            slot.store(sel_bits(objc.lookup_selector(name).unwrap()), Ordering::Relaxed);
        }
    }
    if std::env::var("SPICE_LOCAL_SERVER").is_ok_and(|v| v == "0") {
        return;
    }
    if let Some(sel) = objc.lookup_selector("checkForOfflineModeTutorial") {
        HOOK_SEL.store(sel_bits(sel), Ordering::Relaxed);
    }
    for (name, slot) in [
        ("joinGameWithConfig:roomId:existingMapList:", &JOIN_SEL),
        ("modRoomAsync:", &ROOM_SEL),
        ("offlineRequestToModule:withParams:", &OFFLINE_REQ_SEL),
        ("self", &NOOP_SEL),
        ("twiterBittonPressed", &TWITTER_SEL),
        ("facebookButtonPressed", &FACEBOOK_SEL),
        ("rewardForPost:", &REWARD_SEL),
        ("modLevelWon:", &LEVEL_WON_SEL),
        ("modGiveMedal:", &GIVE_MEDAL_SEL),
        ("modSetStats:", &SET_STATS_SEL),
    ] {
        if let Some(sel) = objc.lookup_selector(name) {
            slot.store(sel_bits(sel), Ordering::Relaxed);
        }
    }
}

/// Called for every message send; cheap unless it's the hooked selector.
/// Returns the selector to actually send (the share buttons are redirected).
pub fn on_message(env: &mut Environment, receiver: id, selector: SEL) -> SEL {
    let bits = sel_bits(selector);
    if bits == 0 {
        return selector;
    }
    if let Some(sel) = crate::custom_play::on_message(env, receiver, bits) {
        return sel;
    }
    let load = LOAD_NEW_PLAYER_SEL.load(Ordering::Relaxed);
    if load != 0
        && bits == DOWNLOAD_NEW_PLAYER_SEL.load(Ordering::Relaxed)
        && is_td_player(env, receiver)
    {
        log!("Spice Bandits: starting a new player from the app's own data");
        return crate::abi::GuestArg::from_regs(&[load]);
    }
    if CRYSTAL_SELS.get().is_some_and(|v| v.contains(&bits)) {
        let class = crate::objc::ObjC::read_isa(receiver, &env.mem);
        if env.objc.try_get_class_name(class) == Some("CrystalSession") {
            log!("Spice Bandits: the online social screen is gone, not opening it");
            return crate::abi::GuestArg::from_regs(&[CRYSTAL_SAFE_SEL.load(Ordering::Relaxed)]);
        }
    }
    if let Some(sel) = crate::looks::game::on_message(env, receiver, bits) {
        return sel;
    }
    crate::season::on_message(env, receiver, bits);
    if online_counts::on_message(env, bits) {
        return selector;
    }
    if let Some(sel) = fake_friends::on_message(env, receiver, bits) {
        return sel;
    }
    if let Some(sel) = change_name::on_message(env, receiver, bits) {
        return sel;
    }
    if bits == LOG_OUT_SEL.load(Ordering::Relaxed) && class_is(env, receiver, "TDSession") {
        RELOGIN.store(1, Ordering::Relaxed);
        return selector;
    }
    let relogin = RELOGIN.load(Ordering::Relaxed);
    if bits == PING_SEL.load(Ordering::Relaxed)
        && is_td_player(env, receiver)
        && (FIRST_PING.swap(false, Ordering::Relaxed) || relogin == 1)
    {
        // On the next run-loop pass, once the ping has been sent and its
        // failsafe armed: answer it as if the timer had run out, then disarm
        // the timer.
        let regs = *env.cpu.regs();
        if relogin == 1 {
            log!("Spice Bandits: logging in offline again after a log-out");
            RELOGIN.store(2, Ordering::Relaxed);
            // "Reset progress": the old player is logged out now, so nothing
            // writes its data back. Without a cached save the failsafe below
            // starts a brand-new player from the app's offline data.
            reset::wipe_if_pending(env);
        } else {
            log!("Spice Bandits: logging in offline without waiting for the servers");
        }
        let tag = get_static_str(env, "ping");
        for slot in [&FAILSAFE_SEL, &DISARM_SEL] {
            let sel: SEL = crate::abi::GuestArg::from_regs(&[slot.load(Ordering::Relaxed)]);
            () = msg![env; receiver performSelector:sel withObject:tag afterDelay:(0.0f64)];
        }
        *env.cpu.regs_mut() = regs;
        return selector;
    }
    // A brand-new player (after a reset) logs in anonymously, which sends
    // -playerLoggedInOffline itself.
    if relogin == 2
        && bits == LOGGED_IN_OFFLINE_SEL.load(Ordering::Relaxed)
        && is_td_player(env, receiver)
    {
        RELOGIN.store(3, Ordering::Relaxed);
        return selector;
    }
    if relogin == 2
        && bits == LOG_IN_OFFLINE_SEL.load(Ordering::Relaxed)
        && is_td_player(env, receiver)
    {
        RELOGIN.store(3, Ordering::Relaxed);
        let regs = *env.cpu.regs();
        let sel: SEL = crate::abi::GuestArg::from_regs(&[LOGGED_IN_OFFLINE_SEL.load(Ordering::Relaxed)]);
        () = msg![env; receiver performSelector:sel withObject:nil afterDelay:(0.0f64)];
        *env.cpu.regs_mut() = regs;
        return selector;
    }
    if relogin == 3 {
        if bits == SET_LOGGED_IN_SEL.load(Ordering::Relaxed) && is_td_player(env, receiver) {
            RELOGIN.store(0, Ordering::Relaxed);
        } else if bits == LOGGED_IN_CHECK_SEL.load(Ordering::Relaxed)
            && class_is(env, receiver, "TDSession")
        {
            // The menu loading after the reset can hold the run loop for a
            // while, and a tap queued meanwhile is handled before the
            // delayed -setPlayerLoggedIn: do it now, the player is ready.
            RELOGIN.store(0, Ordering::Relaxed);
            let regs = *env.cpu.regs();
            let player: id = msg![env; receiver currentPlayer];
            if player != nil {
                () = msg![env; player setPlayerLoggedIn];
            }
            *env.cpu.regs_mut() = regs;
        }
        return selector;
    }
    if bits == INTRO_START_SEL.load(Ordering::Relaxed) {
        // Finish on the next run-loop pass: finishing inside the start call
        // frees the view while its caller still uses it.
        log!("Spice Bandits: skipping the intro splashes");
        let regs = *env.cpu.regs();
        let done: SEL = crate::abi::GuestArg::from_regs(&[INTRO_DONE_SEL.load(Ordering::Relaxed)]);
        () = msg![env; receiver performSelector:done withObject:nil afterDelay:(0.0f64)];
        *env.cpu.regs_mut() = regs;
        return crate::abi::GuestArg::from_regs(&[NOOP_SEL.load(Ordering::Relaxed)]);
    }
    // The join request itself goes out through the offline queue; answer
    // it as soon as it is sent.
    if bits == OFFLINE_REQ_SEL.load(Ordering::Relaxed) && is_td_player(env, receiver) {
        let module: id = crate::abi::GuestArg::from_regs(&env.cpu.regs()[2..3]);
        if module != nil
            && ns_string::to_rust_string(env, module) == "joinGame"
            && LOBBY_JOIN.swap(false, Ordering::Relaxed)
        {
            let regs = *env.cpu.regs();
            let tag = get_static_str(env, "modJoinGame");
            () = msg![env; receiver disarmFailsafeCallback:tag];
            local_room(env, receiver);
            *env.cpu.regs_mut() = regs;
        }
        return selector;
    }
    // Single-player games join through the same request, so only a join
    // started by the lobby screen is answered.
    if bits == JOIN_SEL.load(Ordering::Relaxed) && class_is(env, receiver, "MatchMakingViewController") {
        ROOM_CONFIG.store(env.cpu.regs()[2], Ordering::Relaxed);
        LOBBY_JOIN.store(true, Ordering::Relaxed);
        return selector;
    }
    if bits == ROOM_SEL.load(Ordering::Relaxed)
        && NOOP_SEL.load(Ordering::Relaxed) != 0
        && is_td_player(env, receiver)
    {
        let regs = *env.cpu.regs();
        if regs[2] == 0 {
            // Room 0 is leaving (the lobby's Done, or a level): answering
            // with the lobby's room again would put the player back in it.
            // The game forgets the room here; kept, its player list left the
            // next level without a tower bar.
            ROOM_CONFIG.store(0, Ordering::Relaxed);
            () = msg![env; receiver clearRoomData];
        } else {
            local_room(env, receiver);
        }
        *env.cpu.regs_mut() = regs;
        return crate::abi::GuestArg::from_regs(&[NOOP_SEL.load(Ordering::Relaxed)]);
    }
    if bits == LEVEL_WON_SEL.load(Ordering::Relaxed) && class_is(env, receiver, "TDServer") {
        let params: id = crate::abi::GuestArg::from_regs(&env.cpu.regs()[2..3]);
        let regs = *env.cpu.regs();
        if params != nil && crate::records::not_progress().is_none() {
            award_star(env, params);
            record_win(env, params);
            crate::quit_prompt::level_won();
        }
        *env.cpu.regs_mut() = regs;
        return selector;
    }
    if bits == SET_STATS_SEL.load(Ordering::Relaxed) && class_is(env, receiver, "TDServer") {
        let params: id = crate::abi::GuestArg::from_regs(&env.cpu.regs()[2..3]);
        let mut regs = *env.cpu.regs();
        if let Some(fixed) = stats_as_dictionary(env, params) {
            crate::abi::GuestArg::to_regs(fixed, &mut regs[2..3]);
        }
        *env.cpu.regs_mut() = regs;
        return selector;
    }
    if bits == GIVE_MEDAL_SEL.load(Ordering::Relaxed) && class_is(env, receiver, "TDServer") {
        let params: id = crate::abi::GuestArg::from_regs(&env.cpu.regs()[2..3]);
        let regs = *env.cpu.regs();
        if params != nil && crate::records::not_progress().is_none() {
            record_medals(env, params);
        }
        *env.cpu.regs_mut() = regs;
        return selector;
    }
    let reward = REWARD_SEL.load(Ordering::Relaxed);
    if reward != 0
        && (bits == TWITTER_SEL.load(Ordering::Relaxed)
            || bits == FACEBOOK_SEL.load(Ordering::Relaxed))
    {
        let which = if bits == TWITTER_SEL.load(Ordering::Relaxed) {
            "twitter"
        } else {
            "facebook"
        };
        let regs = *env.cpu.regs();
        let arg = get_static_str(env, which);
        *env.cpu.regs_mut() = regs;
        env.cpu.regs_mut()[1] = reward;
        env.cpu.regs_mut()[2] = {
            let mut r = [0u32; 1];
            crate::abi::GuestArg::to_regs(arg, &mut r);
            r[0]
        };
        log!(
            "Spice Bandits: {} share pressed, giving the post reward offline",
            which
        );
        return crate::abi::GuestArg::from_regs(&[reward]);
    }
    let hook = HOOK_SEL.load(Ordering::Relaxed);
    if hook == 0 || bits != hook {
        return selector;
    }
    // Nested sends clobber the registers of the send in progress.
    let regs = *env.cpu.regs();
    level_up(env, receiver);
    *env.cpu.regs_mut() = regs;
    selector
}

/// The server answered a perfect win (`star` = 1) by adding the level's
/// config id to `userData.earnedStars`, which the map reads to draw a star on
/// beaten levels. The offline handler ignores it, so record it here.
fn award_star(env: &mut Environment, params: id) {
    if number(env, params, "star") == 0.0 {
        return;
    }
    let key = get_static_str(env, "configid");
    let config: id = msg![env; params objectForKey:key];
    if config == nil {
        return;
    }
    let config: id = msg![env; config description];
    let player: id = msg_class![env; TDSession player];
    if player == nil {
        return;
    }
    let user_data: id = msg![env; player userData];
    if user_data == nil {
        return;
    }
    let key = get_static_str(env, "earnedStars");
    let old: id = msg![env; user_data objectForKey:key];
    let stars: id = if old == nil {
        msg_class![env; NSMutableDictionary dictionary]
    } else {
        let copy: id = msg_class![env; NSMutableDictionary alloc];
        let copy: id = msg![env; copy initWithDictionary:old];
        crate::objc::autorelease(env, copy)
    };
    let one: id = msg_class![env; NSNumber numberWithInt:1i32];
    () = msg![env; stars setObject:one forKey:config];
    () = msg![env; user_data setObject:stars forKey:key];
    () = msg![env; player saveUserData];
    log!(
        "Spice Bandits: perfect win on config {}, star earned",
        ns_string::to_rust_string(env, config)
    );
}

/// The career counters (games won per mode, towers built...) are sent as JSON
/// text. The server gave them back as a dictionary; the offline handler puts
/// the text itself in the save, which the game can't read, so every match
/// started counting from zero and the medals that add up over many games
/// could never be earned. Returns the request with a dictionary instead.
fn stats_as_dictionary(env: &mut Environment, params: id) -> Option<id> {
    if params == nil {
        return None;
    }
    let key = get_static_str(env, "stats");
    let text: id = msg![env; params objectForKey:key];
    let string_class: id = msg_class![env; NSString class];
    if text == nil || !msg![env; text isKindOfClass:string_class] {
        return None;
    }
    // The game's JSON writer leaves a NUL after every token.
    let text = ns_string::to_rust_string(env, text).replace('\0', "");
    let counts: serde_json::Value = serde_json::from_str(&text).ok()?;
    let dict: id = msg_class![env; NSMutableDictionary dictionary];
    for (name, n) in counts.as_object()? {
        let n = n.as_f64()?;
        let n: id = msg_class![env; NSNumber numberWithDouble:n];
        let name = ns_string::from_rust_string(env, name.clone());
        () = msg![env; dict setObject:n forKey:name];
        crate::objc::release(env, name);
    }
    let fixed: id = msg_class![env; NSMutableDictionary dictionaryWithDictionary:params];
    () = msg![env; fixed setObject:dict forKey:key];
    Some(fixed)
}

/// Keeps the best score per level for the launcher's Achievements page. The
/// score is the match's XP, which the game also sent to its leaderboards.
fn record_win(env: &mut Environment, params: id) {
    let config = number(env, params, "configid");
    let score = number(env, params, "xp");
    if config < 1.0 || score < 0.0 {
        return;
    }
    crate::perf_overlay::combat::endless::level_is(config as u32);
    crate::season::match_xp(score as u64);
    match crate::records::level_won(&crate::p2p::sandbox_dir(), config as u32, score as u64) {
        Ok(best) => {
            log!(
                "Spice Bandits: won config {} with a score of {}{}",
                config,
                score,
                if best { ", a new best" } else { "" }
            );
        }
        Err(e) => {
            log!("Spice Bandits: win on config {} not recorded: {}", config, e);
        }
    }
}

/// The game writes its save two seconds after it asks for one, so quitting
/// right after a win would lose the win. Called when quitting: writes it now.
pub fn save_now(env: &mut Environment) {
    if env.bundle.bundle_identifier() != "com.chillingo.spicepirateshd" {
        return;
    }
    let player: id = msg_class![env; TDSession player];
    if player == nil
        || !env
            .objc
            .object_has_method_named(&env.mem, player, "doSaveUserData")
    {
        return;
    }
    let user_data: id = msg![env; player userData];
    if user_data != nil {
        () = msg![env; player doSaveUserData];
        log!("Spice Bandits: saved the player's progress before quitting.");
    }
}

/// Notes when medals are earned for the first time. Runs before the game adds
/// them, so the save still says which ones the player had.
fn record_medals(env: &mut Environment, params: id) {
    let player: id = msg_class![env; TDSession player];
    let user_data: id = if player == nil { nil } else { msg![env; player userData] };
    let key = get_static_str(env, "medals");
    let list: id = msg![env; params objectForKey:key];
    if user_data == nil || list == nil {
        return;
    }
    let list: id = msg![env; list description];
    let list = ns_string::to_rust_string(env, list).into_owned();
    // An empty array until the first medal, then index -> times earned.
    let held: id = msg![env; user_data objectForKey:key];
    let dict_class: id = msg_class![env; NSDictionary class];
    let held = if held != nil && msg![env; held isKindOfClass:dict_class] { held } else { nil };
    let mut new = vec![];
    for medal in list.split('|').filter_map(|m| m.trim().parse::<u32>().ok()) {
        let key = ns_string::from_rust_string(env, medal.to_string());
        let times: id = if held == nil { nil } else { msg![env; held objectForKey:key] };
        let times: i32 = if times == nil { 0 } else { msg![env; times intValue] };
        crate::objc::release(env, key);
        if times == 0 && !new.contains(&medal) {
            new.push(medal);
        }
    }
    if new.is_empty() {
        return;
    }
    match crate::records::medals_earned(&crate::p2p::sandbox_dir(), &new) {
        Ok(()) => {
            log!("Spice Bandits: medals earned for the first time: {:?}", new);
        }
        Err(e) => {
            log!("Spice Bandits: could not note the medals' date: {}", e);
        }
    }
}

fn number(env: &mut Environment, dict: id, key: &'static str) -> f32 {
    let key = get_static_str(env, key);
    let value: id = msg![env; dict objectForKey:key];
    if value == nil {
        0.0
    } else {
        msg![env; value floatValue]
    }
}

fn set(env: &mut Environment, dict: id, key: &'static str, value: id) {
    let key = get_static_str(env, key);
    () = msg![env; dict setObject:value forKey:key];
}

fn level_up(env: &mut Environment, player: id) {
    let user_data: id = msg![env; player userData];
    if user_data == nil {
        return;
    }
    let xp = number(env, user_data, "xppoints");
    let old = (number(env, user_data, "level") as i32).max(1);
    let mut level = old;
    while xp >= xp_for_level(level + 1) {
        level += 1;
    }
    let (rank, rank_short) = rank_for_level(level);
    let rank = ns_string::from_rust_string(env, rank.to_string());
    set(env, user_data, "rank", rank);
    let rank_short = ns_string::from_rust_string(env, rank_short.to_string());
    set(env, user_data, "rank_short", rank_short);
    crate::objc::release(env, rank);
    crate::objc::release(env, rank_short);
    let into_level: id = msg_class![env; NSNumber numberWithFloat:(xp - xp_for_level(level))];
    set(env, user_data, "levelpoints", into_level);
    let to_next: id = msg_class![env; NSNumber numberWithFloat:(xp_for_level(level + 1) - xp)];
    set(env, user_data, "tonextlevel", to_next);
    if level <= old {
        return;
    }
    let gained = level - old;
    log!("Spice Bandits: level {} -> {} ({} XP)", old, level, xp);
    let level_n: id = msg_class![env; NSNumber numberWithInt:level];
    set(env, user_data, "level", level_n);
    let points = number(env, user_data, "specpoints") as i32 + gained;
    let points_n: id = msg_class![env; NSNumber numberWithInt:points];
    set(env, user_data, "specpoints", points_n);

    // The server's levelUp event: the game adds it to the level-up screen
    // shown back in the lobby.
    let data: id = msg_class![env; NSMutableDictionary dictionary];
    let zero: id = msg_class![env; NSNumber numberWithInt:0];
    set(env, data, "spice", zero);
    let gained_n: id = msg_class![env; NSNumber numberWithInt:gained];
    set(env, data, "up_points", gained_n);
    let items: id = msg_class![env; NSMutableArray array];
    set(env, data, "newItems", items);
    let proxy: id = msg_class![env; TDEventProxy sharedProxy];
    if proxy != nil {
        () = msg![env; proxy handleLevelUpWithData:data];
    }
}

pub(crate) fn class_is(env: &mut Environment, receiver: id, name: &str) -> bool {
    if receiver == nil {
        return false;
    }
    let class = crate::objc::ObjC::read_isa(receiver, &env.mem);
    env.objc.try_get_class_name(class) == Some(name)
}

fn is_td_player(env: &mut Environment, receiver: id) -> bool {
    class_is(env, receiver, "TDPlayer")
}

/// Answers the room request as the server did: a room for the level being
/// joined, with this player in the first slot.
fn local_room(env: &mut Environment, player: id) {
    let config = ROOM_CONFIG.load(Ordering::Relaxed) as i32;
    // Online, the host's room server answers instead.
    if config <= 0 || crate::p2p::active() {
        return;
    }
    let user_data: id = msg![env; player userData];
    let me: id = msg_class![env; NSMutableDictionary dictionary];
    for key in ["userid", "screenname", "dress", "level", "rank", "rank_short", "xppoints"] {
        if user_data == nil {
            break;
        }
        let k = get_static_str(env, key);
        let value: id = msg![env; user_data objectForKey:k];
        if value != nil {
            () = msg![env; me setObject:value forKey:k];
        }
    }
    // CRoom::UpdatePlayers reads these as C strings and crashes on nil.
    for (key, fallback) in [("screenname", "Player"), ("rank", "sailor"), ("rank_short", "sailor")] {
        let k = get_static_str(env, key);
        let value: id = msg![env; me objectForKey:k];
        if value == nil {
            let v = get_static_str(env, fallback);
            () = msg![env; me setObject:v forKey:k];
        }
    }
    let level_key = get_static_str(env, "level");
    let level_v: id = msg![env; me objectForKey:level_key];
    if level_v == nil {
        let one: id = msg_class![env; NSNumber numberWithInt:1];
        set(env, me, "level", one);
    }
    let yes: id = msg_class![env; NSNumber numberWithBool:true];
    set(env, me, "online", yes);
    set(env, me, "active", yes);
    let players: id = msg_class![env; NSMutableArray array];
    () = msg![env; players addObject:me];
    let room: id = msg_class![env; NSMutableDictionary dictionary];
    let config_n: id = msg_class![env; NSNumber numberWithInt:config];
    set(env, room, "configid", config_n);
    set(env, room, "players", players);
    // The game merges this into the last room it was in. After a single-player
    // level that one says 1 player, and the map enters any such room at once:
    // the lobby turned into a match behind the map.
    let two: id = msg_class![env; NSNumber numberWithInt:2];
    set(env, room, "numplayers", two);
    let response: id = msg_class![env; NSMutableDictionary dictionary];
    set(env, response, "roomData", room);
    log!("Spice Bandits: answering the lobby's room request locally (level {})", config);
    () = msg![env; player processResponse:response];
}

/// Career screen "Change name" button. It opened Chillingo's online profile
/// (gone) and was only shown for a Crystal alias like "Player123". Offline
/// it is always shown and asks for a new name in an alert with a text field;
/// OK stores it as userData.screenname, the name the game shows.
mod change_name {
    use super::{class_is, sel_bits, NOOP_SEL};
    use crate::frameworks::foundation::ns_string::{self, get_static_str};
    use crate::frameworks::foundation::NSInteger;
    use crate::objc::{id, msg, msg_class, nil, SEL};
    use crate::Environment;
    use std::sync::atomic::{AtomicU32, Ordering};

    static OPEN_SEL: AtomicU32 = AtomicU32::new(0);
    static RANK_LABEL_SEL: AtomicU32 = AtomicU32::new(0);
    static CLICKED_SEL: AtomicU32 = AtomicU32::new(0);
    static ALERT: AtomicU32 = AtomicU32::new(0);

    pub fn install(objc: &crate::objc::ObjC) {
        for (name, slot) in [
            ("onLoginCrystal:", &OPEN_SEL),
            ("rankLabel", &RANK_LABEL_SEL),
            ("alertView:clickedButtonAtIndex:", &CLICKED_SEL),
        ] {
            if let Some(sel) = objc.lookup_selector(name) {
                slot.store(sel_bits(sel), Ordering::Relaxed);
            }
        }
    }

    /// Some(selector to send instead) when handled.
    pub fn on_message(env: &mut Environment, receiver: id, bits: u32) -> Option<SEL> {
        let noop = NOOP_SEL.load(Ordering::Relaxed);
        if noop == 0 || OPEN_SEL.load(Ordering::Relaxed) == 0 {
            return None;
        }
        let which = [&OPEN_SEL, &RANK_LABEL_SEL, &CLICKED_SEL]
            .iter()
            .position(|s| s.load(Ordering::Relaxed) == bits)?;
        if !class_is(env, receiver, "CareerViewController") {
            return None;
        }
        let regs = *env.cpu.regs();
        let handled = match which {
            // -setInfoWithUserData: hides the button just before it asks
            // for rankLabel; show it again.
            1 => {
                let button: id = msg![env; receiver loginCrystalButton];
                if button != nil {
                    () = msg![env; button setHidden:false];
                }
                false
            }
            0 => {
                ask(env, receiver);
                true
            }
            _ => {
                let alert = regs[2];
                if alert == 0 || alert != ALERT.load(Ordering::Relaxed) {
                    // The career screen's other alert is "Reset progress?";
                    // button 1 is "Reset".
                    if regs[3] == 1 {
                        super::reset::confirmed(env);
                    }
                    false
                } else {
                    let alert: id = crate::abi::GuestArg::from_regs(&regs[2..3]);
                    let index = regs[3] as NSInteger;
                    answered(env, receiver, alert, index);
                    true
                }
            }
        };
        *env.cpu.regs_mut() = regs;
        handled.then(|| crate::abi::GuestArg::from_regs(&[noop]))
    }

    fn ask(env: &mut Environment, career: id) {
        let title = get_static_str(env, "Change name");
        let message = get_static_str(env, "Enter your new name");
        let cancel = get_static_str(env, "Cancel");
        let ok = get_static_str(env, "OK");
        // Host code can't call the var-args initializer.
        let alert: id = msg_class![env; UIAlertView new];
        () = msg![env; alert setTitle:title];
        () = msg![env; alert setMessage:message];
        () = msg![env; alert setDelegate:career];
        let cancel: NSInteger = msg![env; alert addButtonWithTitle:cancel];
        () = msg![env; alert setCancelButtonIndex:cancel];
        let _: NSInteger = msg![env; alert addButtonWithTitle:ok];
        () = msg![env; alert setAlertViewStyle:(2 as NSInteger)];
        ALERT.store(alert.to_bits(), Ordering::Relaxed);
        () = msg![env; alert show];
        crate::objc::release(env, alert);
        log!("Spice Bandits: asking for a new name");
    }

    fn answered(env: &mut Environment, career: id, alert: id, index: NSInteger) {
        ALERT.store(0, Ordering::Relaxed);
        let cancel: NSInteger = msg![env; alert cancelButtonIndex];
        if index == cancel {
            return;
        }
        let field: id = msg![env; alert textFieldAtIndex:(0 as NSInteger)];
        if field == nil {
            return;
        }
        let text: id = msg![env; field text];
        let name = if text == nil {
            String::new()
        } else {
            ns_string::to_rust_string(env, text).trim().chars().take(24).collect()
        };
        if name.is_empty() {
            return;
        }
        let player: id = msg_class![env; TDSession player];
        let user_data: id = if player == nil { nil } else { msg![env; player userData] };
        if user_data == nil {
            return;
        }
        log!("Spice Bandits: name changed to {:?}", name);
        crate::perf_overlay::set_player_name(&name);
        let name = ns_string::from_rust_string(env, name);
        let key = get_static_str(env, "screenname");
        () = msg![env; user_data setObject:name forKey:key];
        () = msg![env; player saveUserData];
        store_everywhere(env, name);
        let label: id = msg![env; career nameLabel];
        if label != nil {
            () = msg![env; label setText:name];
        }
        crate::objc::release(env, name);
    }

    /// saveUserData writes one "userData-backup-*" copy, but a new launch
    /// reads "AnonymousUserData" (or another copy): rename them all.
    fn store_everywhere(env: &mut Environment, name: id) {
        let defaults: id = msg_class![env; NSUserDefaults standardUserDefaults];
        let all: id = msg![env; defaults dictionaryRepresentation];
        let keys: id = msg![env; all allKeys];
        let count: crate::frameworks::foundation::NSUInteger = msg![env; keys count];
        let screenname = get_static_str(env, "screenname");
        for i in 0..count {
            let key: id = msg![env; keys objectAtIndex:i];
            let k = ns_string::to_rust_string(env, key);
            if k != "AnonymousUserData" && !k.starts_with("userData-backup-") {
                continue;
            }
            let old: id = msg![env; defaults objectForKey:key];
            let dict_class: id = msg_class![env; NSDictionary class];
            if old == nil || !msg![env; old isKindOfClass:dict_class] {
                continue;
            }
            let copy: id = msg![env; old mutableCopy];
            () = msg![env; copy setObject:name forKey:screenname];
            () = msg![env; defaults setObject:copy forKey:key];
            crate::objc::release(env, copy);
        }
        let _: bool = msg![env; defaults synchronize];
    }
}

/// Career screen "Reset progress": offline the game logged out and in again
/// and reloaded the cached save, so nothing was reset. Now the confirm first
/// copies the save into the launcher's backups folder
/// (save-backups/<stamp>-auto-before-reset@<profile>/Library/Preferences/),
/// and once the old player is logged out every saved copy of the player
/// (AnonymousUserData, userData-backup-*) gets the progress of a new player
/// (offline_data.dat: level 1, no XP, spice, skills, unlocks, medals or
/// stars, default outfit) and the map marks are removed. The login that
/// follows loads that copy, as the normal relogin does. (With no copy the
/// game tries an anonymous login that needs the dead server.) The level,
/// shop and tower tables, name, tutorial flags and app settings are kept.
mod reset {
    use super::LOG_OUT_SEL;
    use crate::frameworks::foundation::ns_string::{self, get_static_str};
    use crate::frameworks::foundation::NSUInteger;
    use crate::objc::{id, msg, msg_class, nil};
    use crate::Environment;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};

    const BUNDLE: &str = "com.chillingo.spicepirateshd";
    static PENDING: AtomicBool = AtomicBool::new(false);

    pub fn confirmed(env: &mut Environment) {
        let defaults: id = msg_class![env; NSUserDefaults standardUserDefaults];
        let _: bool = msg![env; defaults synchronize];
        match snapshot() {
            Ok(to) => {
                log!("Spice Bandits: reset progress, save backed up to {}", to.display());
            }
            Err(e) => {
                log!("Spice Bandits: reset progress, backup failed: {}", e);
            }
        }
        PENDING.store(true, Ordering::Relaxed);
        if LOG_OUT_SEL.load(Ordering::Relaxed) == 0 {
            wipe_if_pending(env);
        }
    }

    pub fn wipe_if_pending(env: &mut Environment) {
        if !PENDING.swap(false, Ordering::Relaxed) {
            return;
        }
        let defaults: id = msg_class![env; NSUserDefaults standardUserDefaults];
        let all: id = msg![env; defaults dictionaryRepresentation];
        let keys: id = msg![env; all allKeys];
        let count: NSUInteger = msg![env; keys count];
        let dict_class: id = msg_class![env; NSDictionary class];
        let (mut players, mut gone) = (0, 0);
        for i in 0..count {
            let key: id = msg![env; keys objectAtIndex:i];
            let k = ns_string::to_rust_string(env, key);
            if is_player_key(&k) {
                let old: id = msg![env; defaults objectForKey:key];
                if old == nil || !msg![env; old isKindOfClass:dict_class] {
                    continue;
                }
                let fresh: id = msg![env; old mutableCopy];
                make_fresh(env, fresh);
                () = msg![env; defaults setObject:fresh forKey:key];
                crate::objc::release(env, fresh);
                players += 1;
            } else if is_map_key(&k) {
                () = msg![env; defaults removeObjectForKey:key];
                gone += 1;
            }
        }
        let _: bool = msg![env; defaults synchronize];
        log!(
            "Spice Bandits: progress wiped ({} player copies reset, {} entries removed)",
            players,
            gone
        );
    }

    /// The saved player data and its copies.
    pub fn is_player_key(k: &str) -> bool {
        k == "AnonymousUserData" || k.starts_with("userData-backup-")
    }

    /// The map's unlock and "visited" marks, ability cooldowns and the queue
    /// of requests the old player had not sent yet.
    pub fn is_map_key(k: &str) -> bool {
        k == "OldUnlockedLocations"
            || k == "LastLocationVisited"
            || ["location_touched_", "reqQueue-", "MagicLastUseTime_"]
                .iter()
                .any(|p| k.starts_with(p))
    }

    /// Every upgrade skill in the save (the "up_*" keys of offline_data.dat).
    const SKILLS: &[&str] = &[
        "up_friends", "up_range", "up_damage", "up_build", "up_wizard", "up_gun_rof",
        "up_freeze", "up_upgrade", "up_pharm", "up_misile_rof", "up_miner", "up_chem",
        "up_actdef", "up_career", "up_bullet_damage", "up_destruct", "up_interest",
        "up_hitech", "up_radiation", "up_top",
    ];

    /// Sets the player's progress in `u` (a mutable userData copy) to what a
    /// new player gets from the app's offline_data.dat. The game's level,
    /// shop and tower tables, the name and the account ids are kept.
    fn make_fresh(env: &mut Environment, u: id) {
        let int = |env: &mut Environment, n: i32| -> id { msg_class![env; NSNumber numberWithInt:n] };
        let float = |env: &mut Environment, n: f32| -> id { msg_class![env; NSNumber numberWithFloat:n] };
        let put = |env: &mut Environment, key: &'static str, value: id| {
            let key = get_static_str(env, key);
            () = msg![env; u setObject:value forKey:key];
        };
        let v = int(env, 1);
        put(env, "level", v);
        let v = float(env, 0.0);
        put(env, "xppoints", v);
        let v = float(env, 0.0);
        put(env, "levelpoints", v);
        let v = float(env, super::xp_for_level(2));
        put(env, "tonextlevel", v);
        let v = int(env, 0);
        put(env, "spice", v);
        let v = int(env, 0);
        put(env, "specpoints", v);
        let v = float(env, 54.0);
        put(env, "lastlocation", v);
        let (rank, short) = super::rank_for_level(1);
        let v = get_static_str(env, rank);
        put(env, "rank", v);
        let v = get_static_str(env, short);
        put(env, "rank_short", v);
        for (key, text) in [
            ("money", "200"),
            ("room", "0"),
            ("active", "0"),
            ("lastgamescore", "0"),
            ("specialability", "0"),
            ("specialabilitysince", "1900-01-01 00:00:00"),
        ] {
            let v = get_static_str(env, text);
            put(env, key, v);
        }
        for &key in SKILLS {
            let v = float(env, 0.0);
            put(env, key, v);
        }
        for key in ["unlocks", "earnedXP", "earnedStars", "medals", "friends"] {
            let v: id = msg_class![env; NSArray array];
            put(env, key, v);
        }
        // Default outfit.
        let dress: id = msg_class![env; NSMutableDictionary dictionary];
        for slot in ["s1", "s2"] {
            let k = get_static_str(env, slot);
            let zero = int(env, 0);
            () = msg![env; dress setObject:zero forKey:k];
        }
        put(env, "dress", dress);
        let stats: id = msg_class![env; NSMutableDictionary dictionary];
        for (key, n) in [
            ("MoneySpent", 0),
            ("TotalTowersBuild", 0),
            ("GamesWon", 1),
            ("won_games_normal", 1),
            ("TotalCreepsKilled", 0),
        ] {
            let k = get_static_str(env, key);
            let v = int(env, n);
            () = msg![env; stats setObject:v forKey:k];
        }
        put(env, "stats", stats);
        let key = get_static_str(env, "lastLocation");
        () = msg![env; u removeObjectForKey:key];
    }

    /// Copies the prefs plist into a new backup folder laid out like the
    /// sandbox, as the launcher's backups are.
    fn snapshot() -> Result<PathBuf, String> {
        let base = crate::paths::user_data_base_path().to_path_buf();
        let file = format!("{BUNDLE}.plist");
        let from = base
            .join(crate::paths::SANDBOX_DIR)
            .join(BUNDLE)
            .join("Library")
            .join("Preferences")
            .join(&file);
        let profile = std::fs::read_to_string(base.join("profiles").join(BUNDLE).join("active.txt"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Main".into());
        let stem = format!("{}-auto-before-reset@{profile}", stamp());
        let backups = base.join("save-backups");
        let mut dir = backups.join(&stem);
        let mut n = 2;
        while dir.exists() {
            dir = backups.join(format!("{stem}-{n}"));
            n += 1;
        }
        let prefs = dir.join("Library").join("Preferences");
        std::fs::create_dir_all(&prefs).map_err(|e| e.to_string())?;
        std::fs::copy(&from, prefs.join(&file)).map_err(|e| e.to_string())?;
        Ok(dir)
    }

    /// Local time as YYYYMMDD-HHMMSS, as the launcher names backups.
    fn stamp() -> String {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()) as libc::time_t;
        // SAFETY: `tm` is plain data that the C library fills in. libc's own
        // definition is used because its size differs between systems.
        let tm = unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            #[cfg(windows)]
            libc::localtime_s(&mut tm, &now);
            #[cfg(not(windows))]
            libc::localtime_r(&now, &mut tm);
            tm
        };
        format!(
            "{:04}{:02}{:02}-{:02}{:02}{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        )
    }

    #[cfg(test)]
    mod tests {
        use super::{is_map_key, is_player_key};

        #[test]
        fn only_progress_is_wiped() {
            for k in ["AnonymousUserData", "userData-backup-::unknown", "userData-backup-"] {
                assert!(is_player_key(k) && !is_map_key(k), "{k}");
            }
            for k in [
                "OldUnlockedLocations",
                "location_touched_54",
                "reqQueue-",
                "MagicLastUseTime_m_lsd",
            ] {
                assert!(is_map_key(k) && !is_player_key(k), "{k}");
            }
            for k in [
                "TutorialType-3",
                "AnonymousUser",
                "lastUserId",
                "GameRatedAlertShown",
                "pendingTransactions",
            ] {
                assert!(!is_map_key(k) && !is_player_key(k), "{k}");
            }
        }
    }
}

/// "N online" on the level picker's mode buttons. `CLobby::
/// UpdateUserCountsInConfigs` copies `userData.userCount` (config id -> players,
/// a snapshot the gone server sent once, cached in the save and in the app's
/// offline_data.dat) into each level config, on entering the map and then
/// every 5 minutes. Offline those frozen numbers were fake, so by default the
/// game gets no counts and shows the real number: 0.
/// TOUCHHLE_FAKE_ONLINE=<n> (launcher: Debug > Fake online player counts)
/// shows <n> on every mode instead; with TOUCHHLE_FAKE_ONLINE_RANDOM=1 each
/// mode gets its cached snapshot value changed by up to about 30%, new every
/// refresh, with the total kept near the snapshot's.
/// The multiplayer protocol never sees any of this: only the dictionary the
/// lobby reads is swapped.
pub mod fake_friends;

pub mod online_counts {
    use super::sel_bits;
    use crate::frameworks::foundation::{ns_string, NSUInteger};
    use crate::objc::{id, msg, msg_class, nil};
    use crate::Environment;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    static CLASS_SEL: AtomicU32 = AtomicU32::new(0);
    /// Set while reading the cached counts: those sends must not re-enter.
    static BUSY: AtomicBool = AtomicBool::new(false);
    /// Return address of `[NSDictionary class]` in UpdateUserCountsInConfigs,
    /// sent right after r4 = [userData objectForKey:@"userCount"].
    const AFTER_CLASS: u32 = 0x8ff10 | 1;
    /// Code at 0x8feec: `add r2, pc` (the @"userCount" literal) and at
    /// 0x8ff0c the `blx` of that send, to check the build.
    const CHECK: [(u32, u16); 3] = [(0x8feec, 0x447a), (0x8ff0c, 0xf2db), (0x8ff0e, 0xefae)];
    /// Highest config id the fixed count is written for (the game skips ids
    /// that have no config).
    const MAX_CONFIG: i32 = 400;

    pub fn install(objc: &crate::objc::ObjC) {
        if let Some(sel) = objc.lookup_selector("class") {
            CLASS_SEL.store(sel_bits(sel), Ordering::Relaxed);
        }
    }

    #[derive(Clone, Copy, PartialEq, Debug)]
    pub enum Mode {
        Real,
        Fixed(i32),
        Random,
    }

    pub fn mode() -> Mode {
        let n = std::env::var("TOUCHHLE_FAKE_ONLINE").ok();
        let Some(n) = n.and_then(|v| v.trim().parse::<i64>().ok()) else {
            return Mode::Real;
        };
        if std::env::var("TOUCHHLE_FAKE_ONLINE_RANDOM").is_ok_and(|v| v == "1") {
            Mode::Random
        } else {
            Mode::Fixed(n.clamp(0, 99_999) as i32)
        }
    }

    /// Called for every send; true when it was the lobby's count update.
    pub fn on_message(env: &mut Environment, bits: u32) -> bool {
        if bits != CLASS_SEL.load(Ordering::Relaxed)
            || env.cpu.regs()[14] != AFTER_CLASS
            || BUSY.swap(true, Ordering::Relaxed)
        {
            return false;
        }
        let done = update(env);
        BUSY.store(false, Ordering::Relaxed);
        done
    }

    fn update(env: &mut Environment) -> bool {
        if !CHECK.iter().all(|&(a, h)| {
            env.mem.read(crate::mem::Ptr::<u16, false>::from_bits(a)) == h
        }) {
            return false;
        }
        let regs = *env.cpu.regs();
        let cached: id = crate::abi::GuestArg::from_regs(&regs[4..5]);
        let snapshot = read_counts(env, cached);
        let counts = counts_for(mode(), &snapshot, now_bucket());
        let dict = if counts.is_empty() { nil } else { make_dict(env, &counts) };
        *env.cpu.regs_mut() = regs;
        // r4 is the dictionary the rest of the function reads; nil makes it
        // skip the update, so every config keeps its count of 0.
        env.cpu.regs_mut()[4] = {
            let mut r = [0u32; 1];
            crate::abi::GuestArg::to_regs(dict, &mut r);
            r[0]
        };
        log!(
            "Spice Bandits: online player counts {:?}: {} modes, {} players in all",
            mode(),
            counts.len(),
            counts.iter().map(|c| c.1 as i64).sum::<i64>()
        );
        true
    }

    /// 5-minute periods, the same pace as the game's own refresh.
    fn now_bucket() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() / 300)
    }

    fn read_counts(env: &mut Environment, dict: id) -> Vec<(i32, i32)> {
        let mut out = Vec::new();
        if dict == nil {
            return out;
        }
        let dict_class: id = msg_class![env; NSDictionary class];
        if !msg![env; dict isKindOfClass:dict_class] {
            return out;
        }
        let keys: id = msg![env; dict allKeys];
        let count: NSUInteger = msg![env; keys count];
        for i in 0..count {
            let key: id = msg![env; keys objectAtIndex:i];
            let value: id = msg![env; dict objectForKey:key];
            let config: i32 = msg![env; key intValue];
            let players: i32 = if value == nil { 0 } else { msg![env; value intValue] };
            if config > 0 && players > 0 {
                out.push((config, players));
            }
        }
        out.sort_unstable();
        out
    }

    fn make_dict(env: &mut Environment, counts: &[(i32, i32)]) -> id {
        let dict: id = msg_class![env; NSMutableDictionary dictionary];
        for &(config, players) in counts {
            let key = ns_string::from_rust_string(env, config.to_string());
            let n: id = msg_class![env; NSNumber numberWithInt:players];
            () = msg![env; dict setObject:n forKey:key];
            crate::objc::release(env, key);
        }
        dict
    }

    /// A number in -1..1 from a seed (splitmix64).
    fn unit(seed: u64) -> f64 {
        let mut z = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        (z >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
    }

    /// The counts to hand the game: (config id, players). Empty = none.
    pub fn counts_for(mode: Mode, snapshot: &[(i32, i32)], bucket: u64) -> Vec<(i32, i32)> {
        match mode {
            Mode::Real => Vec::new(),
            Mode::Fixed(0) => Vec::new(),
            Mode::Fixed(n) => (1..=MAX_CONFIG).map(|c| (c, n)).collect(),
            Mode::Random => {
                // Each mode keeps its own lean (up to 20% either way) plus a
                // drift (up to 10%) that changes every period; then all are
                // scaled so the total stays within 5% of the snapshot's.
                let raw: Vec<(i32, f64)> = snapshot
                    .iter()
                    .map(|&(c, n)| {
                        let c64 = c as u64;
                        let lean = 0.2 * unit(c64.wrapping_mul(0x1000_0001));
                        let drift = 0.1 * unit(c64 ^ bucket.wrapping_mul(0x5851_f42d_4c95_7f2d));
                        (c, n as f64 * (1.0 + lean + drift))
                    })
                    .collect();
                let total: f64 = snapshot.iter().map(|&(_, n)| n as f64).sum();
                let got: f64 = raw.iter().map(|r| r.1).sum();
                let want = total * (1.0 + 0.05 * unit(bucket));
                let scale = if got > 0.0 { want / got } else { 1.0 };
                raw.into_iter()
                    .map(|(c, v)| {
                        let n = snapshot.iter().find(|s| s.0 == c).map_or(0, |s| s.1) as f64;
                        // Never more than 30% off the cached number.
                        let v = (v * scale).clamp(n * 0.7, n * 1.3).round();
                        (c, (v as i32).max(0))
                    })
                    .filter(|&(_, v)| v > 0)
                    .collect()
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn random_counts_stay_near_the_snapshot() {
            let snap: Vec<(i32, i32)> =
                vec![(1, 1035), (8, 1218), (9, 12), (50, 2142), (56, 1), (65, 1328), (99, 512)];
            let total: i32 = snap.iter().map(|s| s.1).sum();
            for bucket in 0..200 {
                let got = counts_for(Mode::Random, &snap, bucket);
                for &(c, v) in &got {
                    let n = snap.iter().find(|s| s.0 == c).unwrap().1 as f64;
                    assert!(v as f64 >= (n * 0.7).floor() && v as f64 <= (n * 1.3).ceil());
                }
                let sum: i32 = got.iter().map(|g| g.1).sum();
                assert!((sum - total).abs() as f64 <= total as f64 * 0.12, "{sum} vs {total}");
            }
            assert_ne!(counts_for(Mode::Random, &snap, 1), counts_for(Mode::Random, &snap, 2));
        }

        #[test]
        fn real_mode_gives_no_counts() {
            assert!(counts_for(Mode::Real, &[(1, 5)], 0).is_empty());
            assert!(counts_for(Mode::Fixed(0), &[(1, 5)], 0).is_empty());
            assert_eq!(counts_for(Mode::Fixed(42), &[], 0)[0], (1, 42));
        }
    }
}
