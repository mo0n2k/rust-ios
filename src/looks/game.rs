/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Spice Bandits HD 1.14 only: draws the player's look in the game.
//! `TOUCHHLE_LOOKS=0` turns it off, for other players' looks too.
//!
//! The game's AvatarDrawer makes every character picture. It gets a `dress`
//! dictionary ("s<slot>" to an item's number), loads each item's picture into
//! `avatarImages` (address to UIImage) and draws them over each other. The
//! finished picture is kept, in memory and on disk, under a key made from the
//! dictionary.
//!
//! The dictionary passed in is replaced by a copy with one more entry,
//! [MARK], holding the look's code. The game ignores a slot it doesn't know,
//! and the save's own dictionary is never touched. Just before a marked
//! character is drawn its pictures are changed, and it is never kept.
//!
//! In multiplayer the mark travels in the player's profile, so everyone sees
//! the colours. Pictures of the player's own are not sent: others see the
//! game's outfit in the look's colours.

use super::Look;
use crate::frameworks::core_graphics::cg_image;
use crate::frameworks::foundation::{ns_string, NSUInteger};
use crate::image::Image;
use crate::objc::{id, msg, msg_class, nil, SEL};
use crate::Environment;
use serde_json::Value;
use std::sync::OnceLock;

const MARK: &str = "s900";

struct Sels {
    display: u32,
    bitmap: u32,
    draw: u32,
    cache: u32,
    nothing: u32,
}
static SELS: OnceLock<Sels> = OnceLock::new();

/// Code that shows the player's own character, maybe in clothes being tried
/// on: -[TowerViewController showPlayer] and
/// -[CareerViewController updateAvatarWithInfo:andShopCart:].
const OWN: [std::ops::Range<u32>; 2] = [0x24c48..0x25168, 0x2de44..0x2dff8];
/// Code that shows friends: -[FriendView setFriendInfo:] and
/// -[TowerViewController updateFriends:].
const FRIENDS: [std::ops::Range<u32>; 2] = [0x4f974..0x4fa78, 0x1e1ec..0x1e80c];

struct Own {
    look: Look,
    code: String,
    /// There are pictures in the clothes folder.
    clothes: bool,
}

/// The look the player wears, read once.
fn own() -> Option<&'static Own> {
    static OWN: OnceLock<Option<Own>> = OnceLock::new();
    OWN.get_or_init(|| {
        let base = crate::paths::user_data_base_path();
        let look = super::active(&base).and_then(|f| {
            let look = super::load(&base, &f);
            if look.is_none() {
                log!("Spice Bandits: the chosen look can't be read, not using it");
            }
            look
        });
        let clothes = super::has_clothes(&base);
        let look = look.unwrap_or_default();
        if look.is_stock() && !clothes {
            return None;
        }
        log!(
            "Spice Bandits: wearing a look with {} colours and {} pictures",
            look.colours.len(),
            look.pictures.len()
        );
        Some(Own {
            code: look.code(),
            look,
            clothes,
        })
    })
    .as_ref()
}

pub fn install(objc: &crate::objc::ObjC) {
    if std::env::var("TOUCHHLE_LOOKS").is_ok_and(|v| v == "0") {
        return;
    }
    // On its own a stock player has nothing to change.
    if own().is_none() && !crate::p2p::active() {
        return;
    }
    let bits = |name: &str| {
        let mut r = [0u32; 1];
        crate::abi::GuestArg::to_regs(objc.lookup_selector(name)?, &mut r);
        Some(r[0])
    };
    let sels = || {
        Some(Sels {
            display: bits("displayAvatarWithInfo:")?,
            bitmap: bits("initBitmapDataWithInfo:andSize:")?,
            draw: bits("drawAvatarInContext:withSize:")?,
            cache: bits("cacheImage:forDress:size:")?,
            nothing: bits("self")?,
        })
    };
    if let Some(s) = sels() {
        let _ = SELS.set(s);
    }
}

fn arg(env: &Environment, i: usize) -> id {
    crate::abi::GuestArg::from_regs(&env.cpu.regs()[i..i + 1])
}

/// Called for every message send. Some(selector to send instead) when the
/// message is replaced.
pub fn on_message(env: &mut Environment, receiver: id, bits: u32) -> Option<SEL> {
    let s = SELS.get()?;
    if ![s.display, s.bitmap, s.draw, s.cache].contains(&bits) {
        return None;
    }
    // Sends from here clobber the registers of the one in progress.
    let mut regs = *env.cpu.regs();
    let mut instead = None;
    if bits == s.draw {
        change_pictures(env, receiver);
    } else if bits == s.cache {
        let dress = arg(env, 3);
        if mark_of(env, dress).is_some() {
            instead = Some(crate::abi::GuestArg::from_regs(&[s.nothing]));
        }
    } else {
        let dress = arg(env, 2);
        let from = env.cpu.regs()[crate::cpu::Cpu::LR] & !1;
        if let Some(dress) = marked(env, dress, bits == s.bitmap, from) {
            crate::abi::GuestArg::to_regs(dress, &mut regs[2..3]);
        }
    }
    *env.cpu.regs_mut() = regs;
    instead
}

fn is_dictionary(env: &mut Environment, dress: id) -> bool {
    let class: id = msg_class![env; NSDictionary class];
    dress != nil && msg![env; dress isKindOfClass:class]
}

/// The look code in a dress dictionary.
fn mark_of(env: &mut Environment, dress: id) -> Option<String> {
    if !is_dictionary(env, dress) {
        return None;
    }
    let key = ns_string::get_static_str(env, MARK);
    let mark: id = msg![env; dress objectForKey:key];
    let class: id = msg_class![env; NSString class];
    if mark == nil || !msg![env; mark isKindOfClass:class] {
        return None;
    }
    Some(ns_string::to_rust_string(env, mark).to_string())
}

/// The slots and items of a dress, without the mark.
fn items(env: &mut Environment, dress: id) -> Value {
    let mut v = crate::p2p::game::to_json(env, dress);
    if let Some(m) = v.as_object_mut() {
        m.remove(MARK);
        // Numbers may be kept as text.
        for v in m.values_mut() {
            if let Some(n) = v.as_str().and_then(|s| s.trim().parse::<i64>().ok()) {
                *v = n.into();
            }
        }
    }
    v
}

/// Whether `dress` is what the player's save says they wear.
fn is_own(env: &mut Environment, dress: id) -> bool {
    let mine = crate::p2p::game::user_data_value(env, "dress");
    let shown = items(env, dress);
    let n = |v: &Value| {
        v.as_str()
            .and_then(|s| s.trim().parse().ok())
            .or(v.as_i64())
    };
    match (mine.as_object(), shown.as_object()) {
        (Some(a), Some(b)) => {
            a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).map(n) == Some(n(v)))
        }
        _ => false,
    }
}

/// A copy of `dress` with the player's look in it, if it is the player's.
/// `level`: for the players of a level, not for a menu.
fn marked(env: &mut Environment, dress: id, level: bool, from: u32) -> Option<id> {
    if !is_dictionary(env, dress) {
        return None;
    }
    let own = own();
    let mark = mark_of(env, dress);
    let mine = match (&own, &mark) {
        (Some(own), Some(mark)) => own.code == *mark,
        (None, _) => false,
        // A level's players are only the player, or have marks of their own.
        _ if level => !crate::p2p::active(),
        _ if OWN.iter().any(|r| r.contains(&from)) => true,
        _ if FRIENDS.iter().any(|r| r.contains(&from)) => false,
        _ => is_own(env, dress),
    };
    let own = own.filter(|_| mine)?;
    let new: id = msg_class![env; NSMutableDictionary dictionaryWithDictionary:dress];
    let set = |env: &mut Environment, slot: u8, value: i32| {
        let key = ns_string::from_rust_string(env, format!("s{slot}"));
        let n: id = msg_class![env; NSNumber numberWithInt:value];
        () = msg![env; new setObject:n forKey:key];
        crate::objc::release(env, key);
    };
    if own.look.pictures.contains_key(&super::WHOLE) {
        // Only the body and eyes: one becomes the picture, one goes.
        () = msg![env; new removeAllObjects];
        set(env, 1, 0);
        set(env, 2, 0);
    } else {
        for part in own.look.pictures.keys() {
            // Something must be worn there for its picture to be replaced.
            let key = ns_string::from_rust_string(env, format!("s{part}"));
            let worn: id = msg![env; new objectForKey:key];
            let empty = worn == nil || {
                let n: i32 = msg![env; worn intValue];
                n < 0
            };
            crate::objc::release(env, key);
            if empty {
                set(env, *part, 0);
            }
        }
    }
    let key = ns_string::get_static_str(env, MARK);
    let code = ns_string::from_rust_string(env, own.code.clone());
    () = msg![env; new setObject:code forKey:key];
    crate::objc::release(env, code);
    Some(new)
}

/// Changes the loaded pictures of a marked character about to be drawn.
fn change_pictures(env: &mut Environment, drawer: id) {
    let dress: id = msg![env; drawer avatarInfo];
    let Some(mark) = mark_of(env, dress) else {
        return;
    };
    let own = own().filter(|o| o.code == mark);
    let theirs;
    let look = match own {
        Some(own) => &own.look,
        None => match Look::from_code(&mark) {
            Some(look) => {
                theirs = look;
                &theirs
            }
            None => return,
        },
    };
    let images: id = msg![env; drawer avatarImages];
    if !is_dictionary(env, images) {
        return;
    }
    let base = crate::paths::user_data_base_path();
    let keys: id = msg![env; images allKeys];
    let n: NSUInteger = msg![env; keys count];
    for i in 0..n {
        let key: id = msg![env; keys objectAtIndex:i];
        let url = ns_string::to_rust_string(env, key).to_string();
        if url.starts_with(MARK) {
            continue;
        }
        let file = url.rsplit('/').next().unwrap_or_default();
        let Some(part) = super::part_of(file) else {
            continue;
        };
        let image: id = msg![env; images objectForKey:key];
        if image == nil {
            continue;
        }
        // Changed when this drawer drew before: not again.
        let done = ns_string::from_rust_string(env, format!("{MARK} {url}"));
        crate::objc::autorelease(env, done);
        let before: id = msg![env; images objectForKey:done];
        if before == image {
            continue;
        }
        let cg: cg_image::CGImageRef = msg![env; image CGImage];
        if cg.is_null() {
            continue;
        }
        let old = cg_image::borrow_image(&env.objc, cg);
        let size = old.dimensions();
        if size != (super::SHEET, super::SHEET) {
            continue;
        }
        let mut px = old.pixels().to_vec();
        if own.is_some_and(|o| o.clothes) {
            px = super::clothes(&base, file, super::SHEET).unwrap_or(px);
        }
        look.dress(part, &mut px, super::SHEET);
        let cg = cg_image::from_image(env, Image::from_pixel_vec(px, size));
        let new: id = msg_class![env; UIImage imageWithCGImage:cg];
        cg_image::CGImageRelease(env, cg);
        () = msg![env; images setObject:new forKey:key];
        () = msg![env; images setObject:new forKey:done];
    }
}

/// Puts the look's colours in the profile other players get.
pub fn add_to_profile(profile: &mut serde_json::Map<String, Value>) {
    let Some(own) = own().filter(|_| SELS.get().is_some()) else {
        return;
    };
    if let Some(dress) = profile.get_mut("dress").and_then(Value::as_object_mut) {
        dress.insert(MARK.into(), own.code.clone().into());
    }
}
