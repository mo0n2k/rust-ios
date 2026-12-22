# Status and technical notes

Spice Launcher runs **Spice Bandits 1.14** (an iOS 4.3 game) on Windows, macOS and Linux. It is a
modified version of [touchHLE](https://github.com/touchHLE/touchHLE). Rules and workflow: `AGENTS.md`.

## Status

_Updated 2026-12-22. Update this after every merge._

The whole game is playable offline. Working: every level mode, the launcher (setup guide, save
profiles and backups, save editor, themes, server files, help), HD rendering, hotkeys, the
performance overlay and watermark, optional cheats, and peer-to-peer multiplayer.

**In progress**

| Work | State | Next |
| --- | --- | --- |
| v1.0.0-beta.4 | Draft built from branch `next`: Original mode, easier setup, ready-made saves, safe quit and the Saved note, display choices, achievement popup fix, Mac save folder, Mac tower safeguards | Owner tries the Mac build, then publishes; then fast-forward `main` to the tag |
| Mac towers | On an M4 only the bases showed in beta 3, so the big tower sheet is lost or not drawn. Beta 4 flushes between GL contexts, waits for big uploads, sends a lost one again and logs it (`GL big texture` lines) | Read the owner's log; if the driver holds the picture, look at the corners and colour in the same lines |
| Discord status | Built, unverified against real Discord | Owner creates the Discord application (dev-docs/discord-presence.md), then set `APP_ID` in `src/presence.rs` |
| Multiplayer | 2 to 4 players tested live, see `docs/MULTIPLAYER_COMPAT.md` | Internet play, mixed systems, the walk to the lobby when joining from the launcher, both players "won" on a same-moment finish |
| Mac and Linux | Automated tests pass and the launcher opens | A full play-through on real machines |
| Friends list | Signed and encrypted (`src/launcher/friends_crypto.rs`); beta 4 and older launchers can't talk to newer ones | The game's own connection is not encrypted |

Workflow notes: every test uses `TOUCHHLE_LOCAL_ONLY=1`, so Windows Firewall never asks. A new file in a
release must be added to `expected` in `src/launcher/updater.rs` one release earlier, or older
launchers refuse the update. `docs/news.json` on `main` is the launcher's news feed; add each release.

## The game (facts checked from the IPA)

- Bundle `com.chillingo.spicepirateshd`, executable `Tower`, **armv7 only**, PIE, **already decrypted** (cryptid 0).
- `MinimumOSVersion` 4.3, universal (iPhone + iPad), requires **OpenGL ES 2.0**. Landscape.
- Links GameKit, StoreKit, MapKit, MessageUI, AVFoundation, OpenAL, MediaPlayer, CoreLocation,
  AddressBook, Security, MobileCoreServices, sqlite3, libxml2. Bundles Facebook SDK, Tapjoy, Flurry ads
  (touchHLE already swaps those for fake classes that behave like nil).
- Disassemble with: `llvm-objdump -d --triple=thumbv7-apple-ios --start-address=0x... Payload/Tower.app/Tower`

## What was added to touchHLE for this game

| Crash / gap | Fix |
|---|---|
| `UIWindow setRootViewController:` missing | added `rootViewController`/`setRootViewController:` (`ui_window.rs`), later made re-entrancy safe + sized root view |
| `_touchHLE_NSMutableString initWithCoder:` | decode then `mutableCopy` (`ns_string.rs`) |
| `UIViewController interfaceOrientation` | returns status bar orientation (`ui_view_controller.rs`) |
| null read of `___stack_chk_guard` | new `src/libc/stack_chk.rs` (guard + `__stack_chk_fail`) |
| `UIFont pointSize` | added (`ui_font.rs`) |
| `UIFont fontName` | returns requested font name (system fallback reports Helvetica etc.) |
| Missing NSString/notification constants | keyboard keys, `UIWindowLevel*`, status-bar orientation keys, NSError domains/keys, `kCATransitionFrom*`, MPMoviePlayer notifications; background-task stubs |
| `CAKeyframeAnimation animationWithKeyPath:` unimplemented | CAKeyframeAnimation properties, calculation modes, keyframe sampling, layer animation lifecycle (`ca_animation.rs`, `animation.rs`, `ca_layer.rs`) |
| Keyframe path/curve support | new `src/frameworks/core_graphics/cg_path.rs` (mutable line/cubic CGPath) |
| Gestures | new `src/frameworks/uikit/ui_view/gestures.rs` (single-tap UITapGestureRecognizer, target/action delivery) |
| `UIView animateWithDuration:animations:completion:` and variants | block animations run, completion via CATransaction delegate; CATransaction timing-function ownership balanced (`ui_view.rs`, `ca_transaction.rs`, `ca_layer.rs`) |
| `NSArray initWithArray:copyItems:` / `NSString` comparison with unset theme preference | added (`ns_array.rs`, `ns_string.rs`); game starts Crystal session and reads 175-entry theme archive |
| `NSFileManager removeItemAtPath:error:` panics | recursive directory removal, NSError reporting with guest paths, file-transfer/directory/metadata error handling, NSFileModificationDate persistence, directory copy/move return ENOTSUP (`ns_file_manager.rs`, `ns_error.rs`) |
| Archive timestamp decoding | new Gregorian `ns_calendar.rs` (NSCalendar + NSDateComponents); fresh extraction preserves original 2013 mtime on `master.ctd` |
| `NSString initWithBytesNoCopy:length:encoding:freeWhenDone:` | byte-buffer decoding and ownership/freeWhenDone honoured (`ns_string.rs`) |
| Blocks / GCD missing | new `src/libdispatch/` (`blocks.rs`, `mod.rs`): ARM32 block copy/release/byref, main-queue dispatch via NSRunLoop, `dispatch_once` |
| ARC / libobjc gaps | new `src/objc/arc.rs`: `objc_retain`/`release`/`autorelease`, pool push/pop, `objc_retainBlock`; `objc_msgSendSuper2_stret`, `objc_lookUpClass`, `objc_getClassList`, `objc_enumerationMutation` |
| Objective-C exceptions | new `src/objc/exceptions.rs` on top of guest libstdc++ (`objc_exception_throw`, `__objc_personality_v0`, catch/rethrow, `_OBJC_EHTYPE_$_*`); plain trampolines in `dyld.rs` |
| `_kCFNull`, `___mb_cur_max` | exported (`NSNull` singleton, 1 for C locale) |
| OpenGL ES 2.0 | ES2 EAGL contexts, GLSL ES 1.00 translator, shader/program/uniform/attrib exports (`src/gles/`, `src/frameworks/opengles/`) |
| `NSDecimalNumber` missing | new `ns_decimal_number.rs`: base-ten decimalNumberWithString parse/compare in NSNumber class cluster; game passes it |
| Archive encoding / decoding gaps | NSDate `encodeWithCoder:` (`NS.time`), NSNumber keyed coding for all types, lenient NSNumber archive decode, NSDictionary `initWithDictionary:` accepts nil/non-host dicts |
| `CAAnimationGroup` | grouped animations evaluated on the group timeline (`ca_animation.rs`, `animation.rs`) |
| `-[NSNull description]` | added |
| `CFStreamCreatePairWithSocket(ToHost)` | new `src/frameworks/cf_network/cf_socket_stream.rs`, fail politely offline |
| Implicit CATransaction / unbalanced commits | start transaction on demand, tolerate unbalanced commit/delegate callbacks |
| `NSMutableData` range edits | `replaceBytesInRange:withBytes:(length:)`, `resetBytesInRange:`, `setData:` |
| `NSObject` helpers | `-description`/`-debugDescription` fallback (`<Class: 0xaddr>`), `performSelector:withObject:afterDelay:inModes:` |
| `NSAssertionHandler` | reports NSAssert failures like Apple's (`ns_assertion_handler.rs`) |
| `NSURLRequest` / `NSURLConnection` | always create requests, header/method/timeout/cache accessors; real connection objects that fail offline via `connection:didFailWithError:` (`ns_url_request.rs` and related) |
| `setxattr` and siblings | implemented in `src/libc` (theme cache) |
| Small API gaps hit in order | NSNull, CAMediaTimingFunction curve solver, NSURL path/parts, MPMoviePlayerController methods, CFStringAppendCharacters, CALayer contentsScale, cancelPreviousPerformRequestsWithTarget, NSIndexSet + removeObjectsAtIndexes, modal view controllers, AudioFileReadPackets clamp, UITextField getters, NSArray block sorting/enumeration, UIImage initWithData nil, NSString capitalizedString / stringByReplacingCharactersInRange |
| Batch 1 from the import scan | new `src/libc/compat.rs` (abort, assert, strnstr, timegm, inet_aton, dyld image queries, mach_wait_until...), `cf_compat.rs` (CFString/CFArray/CFURL/CGRect helpers), ObjC runtime name lookups, `dispatch_get_global_queue` |
| White screen after the logo | MPMoviePlayerController now runs a clock for the movie's real length (mvhd atom), so the intro's `currentPlaybackTime` polling ends and the splash dissolves |
| `UIImagePNGRepresentation` / `UIImageJPEGRepresentation` | small stored-deflate PNG encoder in `image.rs` (JPEG returns PNG data) |
| Black screen (frames dropped) | UIView `setNeedsLayout`/`layoutIfNeeded` and a layout pass each run-loop turn, so EAGLView's `layoutSubviews` creates its framebuffer |
| Crash on first click | ObjC `+alloc` now runs `.cxx_construct` (C++ ivars such as EAGLView's CScene were never constructed) |
| iPad screens in an iPhone window | NSBundle prefers `Name~iphone` / `Name~ipad` resources, so the iPhone nibs load and the GL view is 480x320 |
| iPad landscape drawn portrait | UIView autoresizing (`UIAutoresizingMask`), iPad is now the app default |
| Online code crashes | Offline stubs: CFNetwork streams/sockets/HTTP/proxies, reachability, keychain `SecItem*`, AddressBook (`cf_network/offline.rs`) |
| Static animations | UIImageView `animationImages` animate from the run loop |
| Squashed tutorial text | UIFont loads the app's own `UIAppFonts` (Kautiva Pro) |
| Tower bar ignores clicks | Nibs' `UIUserInteractionDisabled` and `UIAlpha` decoded; a click-through strip was swallowing taps |
| Crashes later in the tutorial | `UIRectFill(UsingBlendMode)`, Porter-Duff blend modes, `NSMutableString replaceOccurrencesOfString:...`, `CFNumberGetType`/`IsFloatType` |

## Debugging

Environment variables:
- `TOUCHHLE_TRACE_PC=1`: prints the guest PC/LR about once a second, idle threads, a hang watchdog
  (`touchHLE_watchdog.txt`), presentRenderbuffer/renderbufferStorage/EAGLContext/timer/layout traces.
- `TOUCHHLE_TRACE_CLASS=Foo,Bar`: logs every message sent to objects of those classes.
- `TOUCHHLE_TRACE_WORD=0x1234`: with TRACE_PC, prints the guest word at that address each second.
- `TOUCHHLE_FRAME_DUMP=path.bmp`: dumps the back buffer about once a second.

If the launcher's log ends in a panic or a "not implemented" line, that is usually the missing API.
`grep "unhandled non-lazy"` in a log lists data symbols that will read as NULL.

## HD and upscaling

Options (all settable per app in `touchHLE_options.txt`; documented in `OPTIONS_HELP.txt`):

- `--render-scale=N` (1-8, alias of the old `--scale-hack=N`): internal resolution. The app's GL
  renderbuffers, viewport and scissor are N times larger (existing scale-hack code in `eagl.rs`/
  `gles_guest.rs`), the compositor's framebuffer too, and CALayer bitmaps that UIKit draws into
  (`ca_layer.rs` `display`) are allocated N times larger with a scaled CTM, so UILabel text etc. is
  rasterized at full resolution (`ui_font.rs` rasterizes glyphs at `size * N` when the context is
  magnified). Layers over 24 MB at that scale stay at 1x.
- `--window-scale=F|fit`: window size independent of render scale. Default: render scale times the
  native size, times the display's DPI scaling, shrunk to fit the screen. The window is resizable and
  the output is always letterboxed (`Window::viewport`); touch mapping uses that viewport. The process
  is per-monitor DPI aware on Windows, so Windows no longer bitmap-stretches (blurs) the window.
- `--texture-upscale=off|2x|3x|4x` and `--texture-upscale-filter=bicubic|xbr`: app textures are
  decoded to RGBA8 on upload (all ES1 formats, PVRTC, paletted), upscaled by `src/image/upscale.rs`
  (pure, unit-tested) and stored larger (`src/frameworks/opengles/texture_upscale.rs`). Sub-image
  updates are upscaled to match; app-supplied mip levels are replaced by generated ones; textures
  without data (render targets) and very large results (> 4096x4096) are left alone. A 2048x2048
  texture takes about 0.03 s to upscale 2x (AVX2, 8 threads), so there is no disk cache: reading the
  64 MB result back would not be faster.

Presentation: app contexts now share objects with the compositor's context, so when the game draws a
CAEAGLLayer that isn't the single fullscreen layer (Spice Bandits always does, because of its UIKit
views), `presentRenderbuffer:` copies the frame into a texture on the GPU instead of glReadPixels +
CPU copy + re-upload (`TOUCHHLE_PRESENT_READBACK=1` restores the old path). This took the game from
~35-45 FPS to a steady 60 FPS at render scale 2.

Debug aids: `TOUCHHLE_FRAME_DUMP` (app GL frame), `TOUCHHLE_COMPOSITION_DUMP` (composited screen
incl. UIKit, render size, portrait, bottom-up), `TOUCHHLE_TRACE_EVENTS` (SDL events).

Known gaps: `glReadPixels`, `glCopyTex(Sub)Image2D` and render-to-texture FBOs are not adjusted for
render scale (a warning is logged once if the app uses them; Spice Bandits doesn't seem to).
