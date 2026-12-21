/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `MPMoviePlayerController` etc.

use crate::dyld::{ConstantExports, HostConstant};
use crate::frameworks::foundation::{ns_string, ns_url, NSInteger, NSTimeInterval};
use crate::frameworks::uikit::ui_device::UIDeviceOrientation;
use crate::objc::{
    id, msg, msg_class, nil, objc_classes, release, retain, todo_objc_setter, ClassExports,
    HostObject, NSZonePtr,
};
use crate::Environment;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct State {
    active_player: Option<id>,
    /// Various apps (e.g. Crash Bandicoot Nitro Kart 3D and Spore Origins)
    /// create or start a player and await some kind of notification, but can't
    /// handle it if that notification happens immediately. This queue lets us
    /// delay such notifications until the app next returns to the run loop,
    /// which seems to be late enough.
    pending_notifications: VecDeque<(&'static str, id, Instant)>,
}
impl State {
    fn get(env: &mut Environment) -> &mut Self {
        &mut env.framework_state.media_player.movie_player
    }
}

type MPMovieScalingMode = NSInteger;
type MPMovieControlStyle = NSInteger;

type MPMoviePlaybackState = NSInteger;
const MPMoviePlaybackStateStopped: MPMoviePlaybackState = 0;

// Values might not be correct, but as these are linked symbol constants, it
// shouldn't matter.
pub const MPMoviePlayerPlaybackDidFinishNotification: &str =
    "MPMoviePlayerPlaybackDidFinishNotification";
/// Apparently an undocumented, private API. Spore Origins uses it.
pub const MPMoviePlayerContentPreloadDidFinishNotification: &str =
    "MPMoviePlayerContentPreloadDidFinishNotification";
pub const MPMoviePlayerScalingModeDidChangeNotification: &str =
    "MPMoviePlayerScalingModeDidChangeNotification";
// iOS 3.2+ notifications. touchHLE does not post these yet; they are exported
// so that apps observing them get a valid name instead of NULL.
const MPMoviePlayerPlaybackStateDidChangeNotification: &str =
    "MPMoviePlayerPlaybackStateDidChangeNotification";
const MPMoviePlayerDidExitFullscreenNotification: &str =
    "MPMoviePlayerDidExitFullscreenNotification";
const MPMovieDurationAvailableNotification: &str = "MPMovieDurationAvailableNotification";
// TODO: More notifications?
const MPMoviePlayerPlaybackDidFinishReasonUserInfoKey: &str =
    "MPMoviePlayerPlaybackDidFinishReasonUserInfoKey";

/// `NSNotificationName` values and other constants.
pub const CONSTANTS: ConstantExports = &[
    (
        "_MPMoviePlayerPlaybackDidFinishNotification",
        HostConstant::NSString(MPMoviePlayerPlaybackDidFinishNotification),
    ),
    (
        "_MPMoviePlayerContentPreloadDidFinishNotification",
        HostConstant::NSString(MPMoviePlayerContentPreloadDidFinishNotification),
    ),
    (
        "_MPMoviePlayerScalingModeDidChangeNotification",
        HostConstant::NSString(MPMoviePlayerScalingModeDidChangeNotification),
    ),
    (
        "_MPMoviePlayerPlaybackDidFinishReasonUserInfoKey",
        HostConstant::NSString(MPMoviePlayerPlaybackDidFinishReasonUserInfoKey),
    ),
    (
        "_MPMoviePlayerPlaybackStateDidChangeNotification",
        HostConstant::NSString(MPMoviePlayerPlaybackStateDidChangeNotification),
    ),
    (
        "_MPMoviePlayerDidExitFullscreenNotification",
        HostConstant::NSString(MPMoviePlayerDidExitFullscreenNotification),
    ),
    (
        "_MPMovieDurationAvailableNotification",
        HostConstant::NSString(MPMovieDurationAvailableNotification),
    ),
];

struct MPMoviePlayerControllerHostObject {
    // NSURL *
    content_url: id,
    /// UIView*, created on first use. Strong reference.
    view: id,
    /// UIView*, a subview of iew, created on first use. Strong reference.
    background_view: id,
    /// Length of the movie in seconds, read from the file's mvhd atom.
    duration: f64,
    /// When play was called. Playback is simulated: the movie is not
    /// shown, but its clock runs and it finishes on time.
    play_started: Option<Instant>,
}
impl HostObject for MPMoviePlayerControllerHostObject {}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation MPMoviePlayerController: NSObject

// TODO: actual playback

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::new(MPMoviePlayerControllerHostObject {
        content_url: nil,
        view: nil,
        background_view: nil,
        duration: DEFAULT_DURATION,
        play_started: None,
    });
    env.objc.alloc_object(this, host_object, &mut env.mem)
}

- (id)initWithContentURL:(id)url { // NSURL*
    log!(
        "TODO: [(MPMoviePlayerController*){:?} initWithContentURL:{:?} ({:?})]",
        this,
        url,
        ns_url::to_rust_path(env, url),
    );

    retain(env, url);
    env.objc.borrow_mut::<MPMoviePlayerControllerHostObject>(this).content_url = url;
    let path = ns_url::to_rust_path(env, url);
    let duration = env.fs.read(&*path).ok().and_then(|bytes| movie_duration(&bytes)).unwrap_or(DEFAULT_DURATION);
    log_dbg!("Movie {:?} lasts {}s", path, duration);
    env.objc.borrow_mut::<MPMoviePlayerControllerHostObject>(this).duration = duration;

    // Act as if loading immediately completed (Spore Origins waits for this).
    State::get(env).pending_notifications.push_back(
        (MPMoviePlayerContentPreloadDidFinishNotification, this, Instant::now())
    );

    this
}

- (())dealloc {
    let &MPMoviePlayerControllerHostObject { content_url, view, background_view, .. } = env.objc.borrow(this);
    release(env, content_url);
    release(env, view);
    release(env, background_view);

    env.objc.dealloc_object(this, &mut env.mem);
}

- (id)contentURL {
    env.objc.borrow::<MPMoviePlayerControllerHostObject>(this).content_url
}

- (id)backgroundColor {
    msg_class![env; UIColor blackColor] // TODO
}
- (())setBackgroundColor:(id)color { // UIColor*
    todo_objc_setter!(this, color);
}

- (())setScalingMode:(MPMovieScalingMode)mode {
    todo_objc_setter!(this, mode);
}
- (())setUseApplicationAudioSession:(bool)use_session {
    todo_objc_setter!(this, use_session);
}
- (())setControlStyle:(MPMovieControlStyle)style {
    todo_objc_setter!(this, style);
}
- (())setFullscreen:(bool)fullsreen {
    todo_objc_setter!(this, fullsreen);
}
- (())setInitialPlaybackTime:(NSTimeInterval)initial_time {
    todo_objc_setter!(this, initial_time);
}

- (())setRepeatMode:(NSInteger)mode { // MPMovieRepeatMode
    todo_objc_setter!(this, mode);
}
- (NSInteger)repeatMode {
    0 // MPMovieRepeatModeNone
}
- (())setShouldAutoplay:(bool)autoplay {
    todo_objc_setter!(this, autoplay);
}
- (bool)shouldAutoplay {
    true
}
- (())setAllowsAirPlay:(bool)allows {
    todo_objc_setter!(this, allows);
}

// MPMediaPlayback: playback is simulated. The movie is always ready, and its
// clock runs from play until its real length.
- (())prepareToPlay {}
- (NSTimeInterval)currentPlaybackTime {
    let host = env.objc.borrow::<MPMoviePlayerControllerHostObject>(this);
    match host.play_started {
        Some(start) => start.elapsed().as_secs_f64().min(host.duration),
        None => 0.0,
    }
}
- (NSTimeInterval)duration {
    env.objc.borrow::<MPMoviePlayerControllerHostObject>(this).duration
}
- (NSTimeInterval)playableDuration {
    env.objc.borrow::<MPMoviePlayerControllerHostObject>(this).duration
}
- (())setCurrentPlaybackTime:(NSTimeInterval)time {
    todo_objc_setter!(this, time);
}
- (NSInteger)loadState { // MPMovieLoadState
    // MPMovieLoadStatePlayable | MPMovieLoadStatePlaythroughOK
    3
}

// No video is drawn, but apps add these to their view hierarchy and style
// them, so they must be real (empty, black) views.
- (id)view {
    let view = env.objc.borrow::<MPMoviePlayerControllerHostObject>(this).view;
    if view != nil {
        return view;
    }
    let view: id = msg_class![env; UIView new];
    let black: id = msg_class![env; UIColor blackColor];
    () = msg![env; view setBackgroundColor:black];
    env.objc.borrow_mut::<MPMoviePlayerControllerHostObject>(this).view = view;
    view
}
- (id)backgroundView {
    let background_view = env.objc.borrow::<MPMoviePlayerControllerHostObject>(this).background_view;
    if background_view != nil {
        return background_view;
    }
    let view: id = msg![env; this view];
    let background_view: id = msg_class![env; UIView new];
    () = msg![env; view addSubview:background_view];
    env.objc.borrow_mut::<MPMoviePlayerControllerHostObject>(this).background_view = background_view;
    background_view
}

- (MPMoviePlaybackState)playbackState {
    MPMoviePlaybackStateStopped // TODO
}

// Apparently an undocumented, private API, but Spore Origins uses it.
- (())setMovieControlMode:(NSInteger)_mode {
    // As this is undocumented and we don't have real video playback yet, let's
    // ignore it.
}

// Another undocumented one! But some apps may still use it :/
// https://stackoverflow.com/a/1390079/2241008
- (())setOrientation:(UIDeviceOrientation)_orientation animated:(bool)_animated {

}

// MPMediaPlayback implementation
- (())play {
    log!("TODO: [(MPMoviePlayerController*){:?} play]", this);
    if let Some(old) = env.framework_state.media_player.movie_player.active_player {
        let _: () = msg![env; old stop];
    }
    assert!(env.framework_state.media_player.movie_player.active_player.is_none());
    // Movie player is retained by the runtime until it is stopped
    retain(env, this);
    env.framework_state.media_player.movie_player.active_player = Some(this);

    // Act as if the movie played to its end (various apps wait for this, such
    // as BIA and Hero of Sparta, and some poll currentPlaybackTime).
    let now = Instant::now();
    let host = env.objc.borrow_mut::<MPMoviePlayerControllerHostObject>(this);
    host.play_started = Some(now);
    // TOUCHHLE_SKIP_MOVIES=1 (the launcher's "Skip intro movies"): finish
    // straight away.
    let skip = std::env::var("TOUCHHLE_SKIP_MOVIES").is_ok_and(|v| v == "1");
    let length = if skip { Duration::ZERO } else { Duration::from_secs_f64(host.duration) };
    let notif = (MPMoviePlayerPlaybackDidFinishNotification, this, now.checked_add(length).unwrap());
    for (name, obj, _) in &mut State::get(env).pending_notifications {
        // De-duplicate similar notifications. This can happen if app is calling
        // `play` twice on the same player object (case of NOVA2).
        if *name == MPMoviePlayerPlaybackDidFinishNotification && *obj == this {
            return;
        }
    }
    State::get(env).pending_notifications.push_back(notif);
}

- (())pause {
    log!("TODO: [(MPMoviePlayerController*){:?} pause]", this);
}

- (())stop {
    log!("TODO: [(MPMoviePlayerController*){:?} stop]", this);
    if env.framework_state.media_player.movie_player.active_player.is_some() {
        // Some applications (like NOVA2) may send 2 `stop` messages for each
        // 1 `play` message for the player. In that case, we want to release
        // the active player only once.
        assert!(this == env.framework_state.media_player.movie_player.active_player.take().unwrap());
        env.objc.borrow_mut::<MPMoviePlayerControllerHostObject>(this).play_started = None;
        release(env, this);
    }
}

@end

@implementation MPMoviePlayerViewController: UIViewController

- (id)initWithContentURL:(id)url {
    log!(
        "TODO: [(MPMoviePlayerViewController*){:?} initWithContentURL:{:?} ({:?})] -> nil",
        this,
        url,
        ns_url::to_rust_path(env, url),
    );
    release(env, this);
    nil // TODO
}

@end

};

/// For use by `NSRunLoop` via [super::handle_players]: check movie players'
/// status, send notifications if necessary.
pub(super) fn handle_players(env: &mut Environment) {
    let mut notifs_to_run = Vec::new();
    let pending_notifs = &mut State::get(env).pending_notifications;
    let mut i = 0;
    while i < pending_notifs.len() {
        let (name_str, object, time) = pending_notifs[i];
        if Instant::now() >= time {
            notifs_to_run.push((name_str, object));
            pending_notifs.swap_remove_back(i);
        } else {
            i += 1;
        }
    }
    for (name_str, object) in notifs_to_run {
        let name = ns_string::get_static_str(env, name_str);
        let center: id = msg_class![env; NSNotificationCenter defaultCenter];
        // TODO: should there be some user info attached?
        let _: () = msg![env; center postNotificationName:name object:object];
    }
}

/// Used when a movie's length can't be read. Matches the old behaviour of
/// finishing one second after play.
const DEFAULT_DURATION: f64 = 1.0;

/// Reads a QuickTime/MP4 movie's length in seconds from its mvhd atom.
fn movie_duration(bytes: &[u8]) -> Option<f64> {
    let i = bytes.windows(4).position(|w| w == b"mvhd")?;
    let be32 = |o: usize| -> Option<u64> {
        Some(u32::from_be_bytes(bytes.get(o..o + 4)?.try_into().ok()?) as u64)
    };
    let (timescale, duration) = match *bytes.get(i + 4)? {
        0 => (be32(i + 16)?, be32(i + 20)?),
        1 => (be32(i + 24)?, (be32(i + 28)? << 32) | be32(i + 32)?),
        _ => return None,
    };
    if timescale == 0 || duration == 0 {
        return None;
    }
    Some(duration as f64 / timescale as f64)
}

#[cfg(test)]
mod tests {
    use super::movie_duration;

    #[test]
    fn reads_mvhd_duration() {
        let mut m = vec![0u8; 4];
        m.extend_from_slice(b"mvhd");
        m.extend_from_slice(&[0, 0, 0, 0]); // version 0, flags
        m.extend_from_slice(&[0; 8]); // creation, modification
        m.extend_from_slice(&600u32.to_be_bytes());
        m.extend_from_slice(&1500u32.to_be_bytes());
        assert_eq!(movie_duration(&m), Some(2.5));
        assert_eq!(movie_duration(b"nothing here"), None);
    }
}
