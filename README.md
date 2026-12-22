<p align="center"><img src="res/icons/hicolor/256x256/apps/spice-launcher.png" alt="Spice Launcher" width="128" height="128"></p>

# Spice Bandits on desktop

A fork of the [touchHLE](https://touchhle.org/) emulator by [mo0n2k](https://github.com/mo0n2k), made to run **Spice Bandits 1.14 (iPad)** on Windows, macOS and Linux: offline play with the old servers gone, HD rendering, a launcher with save profiles, a save editor, themes and more. Bring your own copy of the game.

<p><a href="https://discord.gg/gFwMgjD7fv"><img alt="Join the Discord" src="https://img.shields.io/badge/Discord-Join_the_server-5865F2?style=for-the-badge&logo=discord&logoColor=white"></a></p>

Get help, find people to play with and hear about new releases on the [Discord server](https://discord.gg/gFwMgjD7fv).

<table>
<tr>
<td width="33%" valign="top">📦&nbsp; <a href="#bring-your-own-ipa"><b>Bring your own IPA</b></a><br><sub>What you need and how to check it</sub></td>
<td width="33%" valign="top">🚀&nbsp; <a href="#getting-started"><b>Getting started</b></a><br><sub>First launch and the setup guide</sub></td>
<td width="33%" valign="top">⬇️&nbsp; <a href="#downloads"><b>Downloads</b></a><br><sub>Windows, macOS and Linux builds</sub></td>
</tr>
<tr>
<td width="33%" valign="top">✨&nbsp; <a href="#features-of-this-fork"><b>Features</b></a><br><sub>Everything this fork adds</sub></td>
<td width="33%" valign="top">🌐&nbsp; <a href="#multiplayer-and-hosting"><b>Multiplayer</b></a><br><sub>Host, join and fix connections</sub></td>
<td width="33%" valign="top">⌨️&nbsp; <a href="#keyboard-shortcuts"><b>Keyboard shortcuts</b></a><br><sub>Default keys, all rebindable</sub></td>
</tr>
<tr>
<td width="33%" valign="top">🖼️&nbsp; <a href="#screenshots"><b>Screenshots</b></a><br><sub>The game and the launcher</sub></td>
<td width="33%" valign="top">📖&nbsp; <a href="#help-and-how-tos"><b>Help and how-tos</b></a><br><sub>Spice, XP, medals, saves and more</sub></td>
<td width="33%" valign="top">🛠️&nbsp; <a href="#faq-and-troubleshooting"><b>FAQ and troubleshooting</b></a><br><sub>Common problems and fixes</sub></td>
</tr>
<tr>
<td width="33%" valign="top">🧩&nbsp; <a href="#about-touchhle"><b>About touchHLE</b></a><br><sub>The emulator this is built on</sub></td>
<td width="33%" valign="top">🔧&nbsp; <a href="#building-and-contributing"><b>Building</b></a><br><sub>Build it from source</sub></td>
<td width="33%" valign="top">🙏&nbsp; <a href="#credits-and-thanks"><b>Credits and thanks</b></a><br><sub>The people this stands on</sub></td>
</tr>
</table>

## Bring your own IPA

This fork adds fixes, offline play and a launcher for Spice Bandits 1.14 (iPad). **No game files are included here:** not the IPA, not the game's art, and not the recovered level or costume files. You need your own copy.

* **The IPA:** a stock, unmodified `Spice Bandits 1.14.ipa`. To check you have the same file, compare its SHA-1:

  ```
  d9cb9ec934ca04db541ccf8d35927f7ed7013611
  ```

  On Windows: `certutil -hashfile "Spice Bandits 1.14.ipa" SHA1`. On macOS or Linux: `shasum "Spice Bandits 1.14.ipa"`.
* **The IPA is never changed.** All fixes and hacks (offline play, no ads, skipping the intro, unlimited money and spells, the lobby and level fixes, and the rest) are applied to the game's code in memory each time touchHLE starts it. Your IPA file stays byte-for-byte identical, so anyone with a stock 1.14 gets the same result.
* **The levels and costumes the game used to download** load from a `touchHLE_server_assets/` folder next to touchHLE (with `tditems/` and `tdlevels/` inside) instead of the old servers. Without it, the game still runs, but those downloads fail.
  * **Getting them:** open the launcher's **Server files** page and click **Download game assets**. The launcher reads the list of files from your own IPA (its `offline_data.dat`), then fetches each one with the system's `curl`: first from where the game itself got them, then from any mirrors you add. Files already there and whole are kept, zips are checked entry by entry, and failed files are retried. It needs `curl`, which Windows 10 and later, macOS and most Linux systems include.
  * **Without internet, or if the servers go away:** under **Use local folder or zip**, give the path to a folder or `.zip` that holds `tditems/` and `tdlevels/` (for example a friend's `touchHLE_server_assets`) and click **Import**. You can also copy the two folders into `touchHLE_server_assets/` by hand.
  * **Sharing with friends:** **Host asset mirror** serves your `touchHLE_server_assets/` folder read-only over plain HTTP (port 8517 by default; only `tditems/`, `tdlevels/` and a file list, no other files). It is off until you switch it on. **Home network** only lets in devices on your local network and shows the address to give friends (`http://<your LAN IP>:8517`), who add it under **Download sources**. **Internet** listens on every network interface so friends elsewhere can use `http://<your public IP>:8517`, but only once you forward that port on your router yourself: the launcher never changes router (UPnP) or firewall settings. Hosting on the internet shows your IP address to anyone who connects and shares the game developer's files with them.
* **The optional 2017 menu art** loads from a `touchHLE_art_2017/` folder next to touchHLE, and only when that switch is on in the launcher.

### Where the game files come from

None of the game's files or art are in this repository or in the downloads. The launcher's **Server files** page downloads the level and costume files that the game itself used to download, or imports a copy you already have. The page lists its sources. The optional 2017 menu art has no download source: you supply those files yourself in `touchHLE_art_2017/`.

## Getting started

The launcher opens a short setup guide the first time it starts. It follows these steps, and you can skip it or run it again later from **Settings > Launcher > Run setup again**.

1. **Get the launcher.** Download the latest release of this fork for your system from the Releases page (or build it yourself, see below) and unpack it into its own folder. Keep `touchHLE` and `touchHLE-launcher` together: that folder is where your games, saves and server files live. Start `touchHLE-launcher`.
2. **Add your game.** You need your own copy of `Spice Bandits 1.14.ipa`. On the **Your game** step, click **Browse...** and pick it, or drop the `.ipa` on the launcher window. You can also paste its path (Ctrl+V, or Command+V on a Mac) and click **Add to library**. It is copied into the `touchHLE_apps` folder. You can also drop the `.ipa` in that folder yourself and click **Refresh library** on the Library page.
3. **Check it is the stock IPA.** The guide works out the file's SHA-1 and compares it with the stock 1.14 one (`d9cb9ec934ca04db541ccf8d35927f7ed7013611`). A match is shown in green. A different file gets a warning: it may still run, but the fixes are made for the stock 1.14. To check by hand, see the commands above.
4. **Get the server files.** On **Server files**, click the big **Download** button (about 120 MB, 241 files). Until they are there, a warning says what is missing; once every file is there and whole, a green check says **You have all the server files (241)**. If you have no internet or the servers are gone, paste the path to a folder or `.zip` with `tditems/` and `tdlevels/` and click **Import**. You can skip this step: the game runs without them, but the downloadable levels and costumes stay missing until you get them from the **Server files** page.
5. **Basic settings.** Pick the HD rendering level, full screen (stretched or letterboxed) or a window, the volume and the launcher colours. New installs start in full screen. Everything else is on the Settings and Customise pages.
6. **Name your save.** Each save is a separate game. Name the one you play on. **Add new save** makes another, empty save. **Pre-made saves** makes a new save from a ready-made player, for example **Tutorial skipped** to start past the tutorial level. More saves can be made, copied and switched from the game at the bottom left of the launcher.
7. **Play.** The last step shows where each page is. Click **Finish**, then **Play** at the top right.

## Features of this fork

Built for this fork by [mo0n2k](https://github.com/mo0n2k), on top of upstream touchHLE.

**Runs Spice Bandits 1.14 offline, start to finish**
* The many missing iOS pieces the game needs, from Objective-C blocks, exceptions and GCD to Core Animation keyframes, gestures and iPad nibs.
* Offline play without the dead servers. Online calls fail politely instead of crashing, and an offline stand-in handles login.
* The recovered levels and costumes download from local files, unzip and play like they did online.
* Offline levelling: XP, levels, ranks, upgrade points and level-up screens work without the server.
* Stars on perfectly won levels, as in later versions of the game.
* The Spicery and the Tech shop work offline, and purchases cost nothing.
* Multiplayer: host or join Coop, Competition and Camps online, peer to peer.
* Keyboard shortcuts for the whole game, all rebindable, including holding Shift to keep placing the same tower.
* Watch a friend's match, and invite people with a link.
* Real friends in the launcher: add people by friend code, see who is around and invite them to your game. Off until you turn it on.
* The career screen's Change name button opens a name box, and the name is kept.
* Fitting room fixes: items stay inside their panel, the mouse wheel scrolls the list, and dragging the list doesn't put on an item.
* Many crash fixes, including putting on full suits, the second level, the leaderboard, medals and the lobby.

**Optional patches** (switches in the launcher)
* No ads, Skip intro movies, Unlimited money, Unlimited spells, Infinite tower range, 2017 menu art, Offline fix, Offline levelling and Diagnostics logging.

**Original mode**
* One switch on the Library page plays the game without any extras, keeping only the offline fixes and no ads. Your other settings come back when you turn it off.

**Speed**
* No waiting for the dead servers at startup, faster level loading and fewer stutters.

**HD**
* Render scale for sharp 3D and text, a resizable letterboxed window, DPI awareness, and optional texture upscaling with bicubic or xBR filters.

**The launcher**
* A dark, frosted-glass menu with rounded panels, swappable colour themes, a Customise tab with a colour picker, a resolution picker, a DPI scaler, an FPS counter and volume controls.
* Several save profiles, with backups before any change.
* A Server files page that downloads or imports the level and costume files, and can share them with friends as a mirror.
* A crash window that says what went wrong and makes a report you can post, with private details taken out. Nothing is sent by itself.
* A first-time setup guide: add and check the IPA, get the server files, basic settings and the first save.
* A save editor: player name, level, XP and rank (kept in step), spice, every medal tier with typed counts, levels, upgrades, towers, outfits and stats, with search, quick actions, and Apply and Revert.
* An Achievements page: profiles for every save and friend's card (level, rank badge, play stats, medals, best scores, outfit), medals with their progress, best scores per level, and score cards to compare with friends. Only legit saves can record scores and export cards.
* A Debug page with typed level, max friend power and Upgrades yard, unlock-everything switches, and more.
* Fake friends for the game's empty friends lists, with an editor for their names, levels, outfits, medals and stats.
* A Help page with a searchable guide to every feature.
* A News card with the latest updates, read from a public file in this repo. It can be turned off.
* An Extras page where every optional feature has its own switch: a preview of the next waves, replays, damage numbers, tower stats, endless mode, and accessibility options for colours, text, cursor and motion.
* A level editor for your own levels on the game's maps, and shareable level files.
* Your own looks for your character, monthly seasons with friends and a free season pass.
* Save sync between computers through OneDrive, iCloud Drive or Dropbox.
* 14 languages, and a switch to translate the game's own menus.
* A Workshop page (under Extras) with launcher themes, and themes, looks, levels and saves shared by players. The catalogue is a [public folder in this repo](docs/workshop/README.md) and can be turned off.
* An updater: shows new versions with their release notes, and installs them when you say yes.
* An optional Discord status (off by default) that shows the level, mode, wave and time played on your profile.

## Help and how-tos

The full guide is in [docs/HELP.md](docs/HELP.md). It is the same text as the launcher's **Help** page: what this fork is and the bring-your-own-IPA rule, every launcher page and game patch, the towers, spells and game modes, and how-tos for giving yourself spice and upgrade points, changing your level, XP, rank and medals, buying spice in the Spicery (free offline), save profiles and backups, HD and resolution settings, themes, the 2017 art, recovered levels and troubleshooting. It also covers multiplayer hosting and its troubleshooting.

## Screenshots

| | |
| --- | --- |
| ![First-time setup guide](docs/images/launcher-setup.png) | ![Help page](docs/images/launcher-help.png) |
| ![Hotkeys page](docs/images/launcher-hotkeys.png) | ![Colour themes and profile pictures](docs/images/launcher-customise.png) |

Pictures of the game itself aren't included, because its art belongs to its developers.

## Downloads

**v1.0.0-beta.5**, a beta. You also need [your own copy of the game](#bring-your-own-ipa).

<p>
<a href="https://github.com/mo0n2k/rust-ios/releases/download/v1.0.0-beta.5/SpiceLauncher-v1.0.0-beta.5-Windows-x64.zip"><img alt="Windows 10 and 11" src="https://img.shields.io/badge/Windows-10_and_11-179DFF?style=for-the-badge&logo=windows11&logoColor=white"></a>
<a href="https://github.com/mo0n2k/rust-ios/releases/download/v1.0.0-beta.5/SpiceLauncher-v1.0.0-beta.5-macOS-arm64.zip"><img alt="Mac Apple Silicon" src="https://img.shields.io/badge/Mac-Apple_Silicon-179DFF?style=for-the-badge&logo=apple&logoColor=white"></a>
<a href="https://github.com/mo0n2k/rust-ios/releases/download/v1.0.0-beta.5/SpiceLauncher-v1.0.0-beta.5-macOS-x64.zip"><img alt="Mac Intel" src="https://img.shields.io/badge/Mac-Intel-179DFF?style=for-the-badge&logo=apple&logoColor=white"></a>
<a href="https://github.com/mo0n2k/rust-ios/releases/download/v1.0.0-beta.5/SpiceLauncher-v1.0.0-beta.5-Linux-x64.tar.gz"><img alt="Linux x64" src="https://img.shields.io/badge/Linux-x64-179DFF?style=for-the-badge&logo=linux&logoColor=white"></a>
</p>

All versions and `SHA256SUMS.txt` are on the [Releases page](https://github.com/mo0n2k/rust-ios/releases).

### Install

The apps aren't signed with paid certificates, so Windows and macOS ask you to confirm the first time.

**Windows**
1. Right-click the zip, choose **Extract All**, and pick a normal folder such as Documents. Don't run it from inside the zip.
2. Open `touchHLE-launcher.exe`. If Windows says it protected your PC, choose **More info > Run anyway**.

**Mac**
1. Unzip it and drag **Spice Launcher** to Applications. Use the Apple Silicon download for M1 and newer, Intel for older Macs.
2. Open it. When macOS says it can't check the app, close the message.
3. Open **System Settings > Privacy & Security**, scroll down and choose **Open Anyway**. You only do this once.

**Linux**
1. `tar xzf SpiceLauncher-v1.0.0-beta.5-Linux-x64.tar.gz`
2. Run `./touchHLE-launcher` in the new folder.

Then follow the setup guide that opens (see [Getting started](#getting-started)).

**Where your saves are:** next to the launcher on Windows and Linux, and in `~/Library/Application Support/Spice Launcher` on a Mac. **Updates:** the launcher tells you when there is a new version and installs it if you say yes. By hand: on Windows or Linux, copy the new files over the old folder; on a Mac, replace the app. Your saves stay either way.

### System requirements

| | Needs |
| --- | --- |
| Windows | 64-bit Windows 10 or 11 |
| Mac | macOS 11 or newer, Apple Silicon or Intel |
| Linux | 64-bit, glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36), `curl`, and PulseAudio, PipeWire or ALSA |
| Graphics | OpenGL 2.1 or newer |
| Memory | About 500 MB free for the game |
| Disk | About 500 MB with the game and server files |

The Windows version is the one that's played and tested most. The Mac and Linux versions have been played much less.

## Multiplayer and hosting

Coop, Competition and Camps work online, peer to peer: the host's game is the server. Open the launcher's **Multiplayer** page to see games on your network, join a friend by address (saved and recent servers are kept), or host on your home network or the Internet (forward the TCP port, 8518 by default; touchHLE never changes your router or firewall). Hosts can allow **Only legit players**. Towers, waves, bandits, base health and the end of the match stay in sync, with automatic desync checks and repair. Connection stats (Off, Simple, Detailed, Full; F2 in game) and an **It's not working** troubleshooter are on the same page. Full steps and fixes: [Multiplayer and hosting](docs/HELP.md#multiplayer-and-hosting).

## Keyboard shortcuts

Shortcuts work while a level of Spice Bandits is being played (F1 and F2 work in every game). To change a key, open the launcher and click **Hotkeys** (top bar or sidebar), click a key, then press the new one. Esc cancels, right-click clears a key, and **Reset to defaults** puts them all back. A key taken from another action leaves that action without one.

| Key | Action | What it does |
| --- | --- | --- |
| `1` to `9` | Tower 1 to 9 | Pick that tower in the build bar; another number switches straight to that tower, the same number again puts it back |
| Hold `Shift` | Keep placing | While held, a tower you place stays picked, so you can place more of the same one. Stops when you let go or can't afford the next one |
| `,` / `.` | Previous / next tower | Select the previous or next tower you built |
| `U` | Upgrade (first path) | Upgrade the selected tower; when it can branch, take the first path (lower button) |
| `I` | Upgrade (second path) | Upgrade the selected tower; when it can branch, take the second path (upper button). With one choice left, U and I both take it |
| `Delete` | Sell | Sell the selected tower (and confirm) |
| `T` | Targeting | Switch the selected tower's target: weakest, strongest, fastest |
| `Space` | Game speed | Switch between 1x, 2x and 4x |
| `N` | Next wave | Call the next wave early |
| `M` | Magic menu | Open or close the full magic menu |
| `Q` `W` `E` `R` | Magic 1 to 4 | Use that item in the magic bar (buys a pack with spice if you have none) |
| `P` | Pause menu | Open or close the pause menu |
| `Esc` | Cancel / back | Drop the tower being placed, close the tower panel, or pause |
| `F1` | Performance overlay | Cycle the overlay: off, simple, detailed, full |
| `F2` | Connection stats | Cycle the multiplayer connection stats |
| `Ctrl+Q` (`Cmd+Q` on a Mac) | Quit | Save and close the game; in a level it asks first. Not rebindable |

While the pause menu is open, only `P` and `Esc` act. Shortcuts are ignored while you type in a text box.

## Controller

Xbox, PlayStation and Switch controllers work in Spice Bandits and in the launcher. Button names are the Xbox ones. How to add the launcher to Steam or a Steam Deck: [Steam Deck and Steam](docs/HELP.md#steam-deck-and-steam).

| Control | In the game |
| --- | --- |
| Left stick | Move the cursor |
| `A` | Tap; hold to drag |
| `B` | Cancel, or put back the tower you are dragging |
| `X` / `Y` | Upgrade / sell the selected tower |
| `LB` / `RB` | Pick the previous / next tower to build |
| D-pad | Select a built tower in that direction |
| Right stick | Move a zoomed map, scroll lists |
| `LT` / `RT` | Zoom out / in |
| Press left stick / right stick | Second upgrade path / targeting |
| Start | Pause menu |
| Back | Game speed; hold for the next wave |

## FAQ and troubleshooting

**Windows or macOS won't open it.** The apps aren't signed. Follow the [install steps](#install) for your system.

**The launcher says the IPA is different.** It checks for the stock 1.14 file. A different one may run, but the fixes are made for 1.14.

**Levels or outfits are missing.** Open **Server files** and click **Download game assets**. If downloads fail, import a folder or zip from a friend.

**The game closes or crashes.** The launcher shows what happened, a likely fix, and a report you can copy or take to GitHub. Turn off overlays such as Steam, Discord or RivaTuner if it closes right away.

**A friend can't join.** Everyone needs the same version. Click **It's not working** on the **Multiplayer** page: it checks the port, the firewall and the address, and says what to do. For games over the Internet, the host must forward the port shown there.

**No sound on Linux.** Check that PulseAudio, PipeWire or ALSA works in other apps.

**I want to start over.** Use **Reset progress** in the game. The launcher backs up your save first.

**Still stuck?** Ask in #help on the [Discord server](https://discord.gg/gFwMgjD7fv).

More answers are in [docs/HELP.md](docs/HELP.md), which is also the launcher's **Help** page.

---

## About touchHLE

This project is built on touchHLE. The text below is from the upstream project.

**touchHLE** is a high-level emulator for early iOS apps. It runs on modern desktop operating systems and Android, and is written in Rust.

touchHLE's high-level emulation (HLE) approach differs from low-level emulation (LLE) in that it does not directly simulate the iPhone/iPod touch hardware. Instead of running iOS inside emulation, touchHLE _itself_ takes the place of iOS and provides its own implementations of the system frameworks (Foundation, UIKit, OpenGL ES, OpenAL, etc). The only code the [emulated CPU](https://github.com/merryhime/dynarmic) executes is the app binary and [a handful of libraries](touchHLE_dylibs/).

The goal of this project is to run games from the early days of iOS:

* Currently: iPhone, iPod touch and iPad apps for iPhone OS 2.x, iPhone OS 3.x, and iOS 4.0.x.
* Longer term: high-DPI (“Retina Display”) support, newer iOS 4 versions, iOS 5.x, iOS 6.x.
* [Never](https://github.com/touchHLE/touchHLE/issues/181#issuecomment-1777098259): 64-bit iOS.

**This does not mean that all apps for these OS versions work.** The vast majority of iOS 2.x, 3.x and 4.x apps do not currently work in touchHLE, and the ones that do work are generally games (support for other apps is not prioritized as it is more complex and less fun). Compatibility will improve gradually over time with contributions from various developers. The [touchHLE app compatibility database](https://appdb.touchhle.org/) tracks which apps work in touchHLE; it is a crowdsourced effort to which anyone can contribute. **We don't take requests, so please do not ask us to support your favourite game.**

If you're curious about the history and motivation behind the project, you might want to read [the original announcement](https://hikari.noyu.me/blog/2023-02-06-touchhle-anouncement-thread-tech-games-me-and-passion-projects.html). For an introduction to some of the technical details, check out [_touchHLE in depth_](https://hikari.noyu.me/blog/2023-04-13-touchhle-in-depth-1-function-calls.html).

**Check out the website for downloads, FAQ, social media, and more:**<br>👉 <https://touchhle.org/> 👈

### Important disclaimer

This project is not affiliated with or endorsed by Apple Inc in any way. iPhone, iOS, iPod, iPod touch and iPad are trademarks of Apple Inc in the United States and other countries.

Only use touchHLE to emulate software you have obtained legally.

### Platform support

* Officially supported: x64 Windows, x64 macOS and AArch64 Android.
  * These are the platforms with binary releases.
  * If you're an Apple Silicon Mac user, the x64 build reportedly works in Rosetta.
* Probably works, but you must build it yourself: AArch64 macOS, x64 Linux, AArch64 Linux.
* Never?: other architectures.

Input methods:

- For simulated touch input, there are four options:
  - Mouse/trackpad input (tap/hold/drag by pressing the left mouse button)
  - Virtual cursor using a game controller (move the cursor with the right analog stick, and tap/hold/drag by pressing the stick or the right shoulder button)
  - Mapping of game controller buttons or the left analog stick to specific on-screen locations (see the descriptions of `--button-to-touch=`, `--dpad-to-touch=` and `--stick-to-touch=` in `OPTIONS_HELP.txt`)
  - Real touch input, if you're on a device that has a touch screen
- For simulated accelerometer input, there are three options:
  - Tilt control simulation using the left analog stick of a game controller
  - Tilt control simulation using a mouse (hold down the right mouse button)
  - Real accelerometer input, if you are using a phone, tablet or some other device with a built-in accelerometer (TODO: support game controllers with accelerometers)

### Development status

This project has been in development since December 2022. This was originally [hikari\_no\_yume](https://hikari.noyu.me/)'s full-time passion project. Since its release in February 2023, a number of other volunteers have also [contributed in their free time](https://github.com/touchHLE/touchHLE/graphs/contributors), and this is no longer a single-person project. There's only been a handful of releases so far and no promises can be made about the future. Please be patient.

In general, the supported functionality is defined by the supported apps: most contributors are interested in getting a particular game working, and contribute support for whichever missing features are needed for that game. Consequently, the completeness varies a lot between APIs, e.g. UIKit is easily the most hacky and incomplete of the large frameworks that have been implemented, because most games don't use very much of its functionality, whereas the OpenGL ES and OpenAL implementations are probably complete enough to cover a large number of early apps, because games make heavy use of these.

## Usage

First obtain touchHLE, either a [binary release](https://github.com/touchHLE/touchHLE/releases) or by building it yourself (see the next section).

You'll then need an app that you can run. The [app compatibility database](https://appdb.touchhle.org/) is a good guide for which versions of which apps are known to work, but bear in mind that it may contain outdated or inaccurate information. Note that the app binary must be decrypted to be usable.

There's a few ways you can run an app in touchHLE.

### Special Android notes

Windows, Mac and Linux users can skip this section.

On Android, only the graphical user interface (app picker) is available. Therefore, you must put your “.ipa” files or “.app” bundles inside the “touchHLE\_apps” directory. Note that you can only do that once you have run touchHLE at least once.

File management can be tricky on Android due to [restrictions introduced by Google in newer Android versions](https://developer.android.com/about/versions/11/privacy/storage#scoped-storage). One of these methods may work:

* If you tap the “File manager” button in touchHLE, this should open some sort of file manager. You might also be able to find touchHLE in your device's file manager app (often called “Files”, or sometimes “Downloads”), alongside cloud storage services. There are some limitations on what kinds of operations are possible. The files in this location are stored on your device. Warning: on some devices, the “File manager” button _will_ open a file manager, but it will crash when actually doing file operations (this is probably a bug in Android, we have not been able to debug it). If this happens to you, clear that file manager from your recent apps list and try to navigate to your device's file manager app directly instead, rather than via the touchHLE UI.
* If you have an older version of Android, you may be able to directly access touchHLE's files by browsing to `/sdcard/Android/data/org.touchhle.android/files/touchHLE_apps`. Note that the `/sdcard` directory is usually not on the SD card.
* You may be able to use ADB. If you're unfamiliar with ADB, try using <https://yume-chan.github.io/ya-webadb/> (in Google Chrome or another browser with WebUSB) with your device connected over USB. touchHLE's files can be found in “sdcard” > “Android” > “data” > “org.touchhle.android” > “files” > “touchHLE\_apps”.

### Graphical user interface

touchHLE has a built-in app picker. If you put your `.ipa` files and `.app` bundles in the `touchHLE_apps` directory, they will show up in the app picker when you run touchHLE.

To configure the options, you can edit the `touchHLE_options.txt` file. To get a list of options, look in the `OPTIONS_HELP.txt` file.

### Command-line user interface

**This section does not apply on Android.**

You can see the command-line usage by passing the `--help` flag.

If you're a Windows user and unfamiliar with the command line, these instructions may help you get started:

1. Move the `.ipa` file or `.app` bundle to the same folder as `touchHLE.exe`.
2. Hold the Shift key and right-click on the empty space in the folder window.
3. Click “Open with PowerShell”.
4. Type `.\touchHLE.exe "YourAppNameHere.ipa"` (or `.app` as appropriate) and press Enter. If you want to specify options, add a space after the app name (outside the quotes) and then type the options, separated by spaces.

### Local multiplayer support

touchHLE provides limited support for local multiplayer via Wi-Fi in some games. At the moment of writing it is supported in Asphalt 4 and N.O.V.A.

Real iOS devices could also join/host games!

**Usage:**
1. Install touchHLE on 2+ devices connected to the same Wi-Fi network.
2. **Important:** Ensure touchHLE is whitelisted in your OS firewall/network settings.
3. Enable "Network access" in Quick options or via `--allow-network-access`.
4. Start/join multiplayer in the game.

**FAQs:**
* **Tunneling over Internet/VPN:** Not officially supported, but might work.
* **Bluetooth:** Not supported.

**Known issues:**
* On macOS you may need to launch touchHLE from terminal as otherwise OS will block network connections.

### Other stuff

Any data saved by the app (e.g. **saved games**) are stored in the `touchHLE_sandbox` folder.

If the emulator crashes almost immediately while running a **known-working** version of a game, please check whether you have any overlays turned on like the Steam overlay, Discord overlay, RivaTuner Statistics Server, etc. Sadly, as useful as these tools are, they work by injecting themselves into other apps or games and don't always clean up after themselves, so they can break touchHLE… it's not our fault. 😢 Currently only RivaTuner Statistics Server is known to be a problem. If you find another overlay that doesn't work, please tell us about it.

## Building and contributing

See the `CONTRIBUTING.md` file in the git repo if you want to contribute. If you just want build touchHLE, look at `dev-docs/building.md`.

## License

touchHLE © 2023–2026 touchHLE project contributors.

This is a modified version of touchHLE, based on upstream commit `ca1de89c`. The changes were made by mo0n2k from December 2026. Each release includes its full source (`SpiceLauncher-<version>-source.tar.gz`).

The source code of touchHLE itself (not its dependencies) is licensed under the Mozilla Public License, version 2.0.

Due to license compatibility concerns, binaries are under the GNU General Public License version 3 or later.

For a best effort listing of all licenses of dependencies, build touchHLE and pass the `--copyright` flag when running it, or click the “Copyright info” button in the app picker.

Please note that different licensing terms apply to the bundled dynamic libraries (in `touchHLE_dylibs/`) and fonts (in `touchHLE_fonts/`). Please consult the respective directories for more information.

## Credits and thanks

- This fork: [mo0n2k](https://github.com/mo0n2k).
- touchHLE: [hikari_no_yume](https://hikari.noyu.me/) and the upstream contributors (see [Upstream thanks](#upstream-thanks)).
- Spice Bandits is the work of its original developers and publisher. No game files are included here.

### Upstream thanks

We stand on the shoulders of giants. Thank you to:

* Everyone who has contributed to the project or supported any of its contributors financially.
* The authors of and contributors to the many libraries used by this project: [dynarmic](https://github.com/merryhime/dynarmic), [rust-macho](https://github.com/flier/rust-macho), [SDL](https://libsdl.org/), [rust-sdl2](https://github.com/Rust-SDL2/rust-sdl2), [stb\_image](https://github.com/nothings/stb), Imagination Technologies' [PVRTC decompressor](https://github.com/powervr-graphics/Native_SDK/blob/master/framework/PVRCore/texture/PVRTDecompress.cpp), [openal-soft](https://github.com/kcat/openal-soft), [hound](https://github.com/ruuda/hound), [Symphonia](https://github.com/pdeljanov/Symphonia), [RustType](https://gitlab.redox-os.org/redox-os/rusttype), [the Liberation fonts](https://github.com/liberationfonts/liberation-fonts), [the Noto CJK fonts](https://github.com/googlefonts/noto-cjk), [rust-plist](https://github.com/ebarnard/rust-plist), [nibarchive](https://github.com/michaelwright235/nibarchive), [quick-xml](https://github.com/tafia/quick-xml), [gl-rs](https://github.com/brendanzab/gl-rs), [cargo-license](https://github.com/onur/cargo-license), [cc-rs](https://github.com/rust-lang/cc-rs), [cmake-rs](https://github.com/rust-lang/cmake-rs), [cargo-ndk](https://github.com/bbqsrc/cargo-ndk), [cargo-ndk-android-gradle](https://github.com/willir/cargo-ndk-android-gradle), [md-5 and sha1](https://github.com/RustCrypto/hashes), [encoding_rs](https://github.com/hsivonen/encoding_rs), [corosensei](https://github.com/Amanieu/corosensei), [uuid](https://github.com/uuid-rs/uuid) and the Rust standard library.
* The Skyline emulator project (RIP), for [writing the tedious boilerplate needed to replace file management on newer Android versions](https://github.com/skyline-emu/skyline/blob/dc20a615275f66bee20a4fd851ef0231daca4f14/app/src/main/java/emu/skyline/provider/DocumentsProvider.kt).
* The [Rust project](https://www.rust-lang.org/) generally.
* The various people out there who've documented the iOS platform, officially or otherwise. Much of this documentation is linked to within this codebase!
* The iOS hacking/jailbreaking community.
* The Free Software Foundation, for making libgcc and libstdc++ copyleft and therefore saving this project from ABI hell.
* The National Security Agency of the United States of America, for [Ghidra](https://ghidra-sre.org/).
* [GerritForge](http://www.gerritforge.com/) for providing free Gerrit hosting to the general public, including us.
* The many contributors to [Gerrit](https://www.gerritcodereview.com/).
* Many friends who took an interest in the project and gave suggestions and encouragement.
* Developers of early iOS apps. What treasures you created!
* Apple, and NeXT before them, for creating such fantastic platforms.
