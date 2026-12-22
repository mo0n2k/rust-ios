# Agent instructions (Claude, ChatGPT/Codex, any AI)

Read this file, then `HANDOFF.md` (status and next steps). If there is a `PRIVATE_NOTES.md` in the
repo root, read it too: it holds the owner's local setup. It is ignored by git and must stay that way.

## Rules

- **Commits.** Author every commit as the repo owner:
  `mo0n2k <142441044+mo0n2k@users.noreply.github.com>`. Never rewrite pushed history or force-push.
- **Privacy.** Nothing personal goes into the repo: no names other than mo0n2k, no email addresses,
  local folder paths, Discord IDs, tokens, logs or saves. The pre-push hook in `.githooks` checks
  for some of this. Turn it on with `git config core.hooksPath .githooks`.
- **Game files.**
  - Never commit the IPA, or any game art, sounds, levels, server assets or saves.
  - No DRM decryption.
  - Fix things in the emulator: in-memory patches at launch, hooks, framework code. Never change
    game files on disk.
- **Upstream.** Never send changes to upstream touchHLE. Its CONTRIBUTING.md forbids AI-generated
  code.
- **Branches.** Work on a branch and merge into `main` when it is tested.
- **Launcher look.** Every colour comes from the theme, so themes stay swappable.
- **Releases.** The workflow only makes drafts. Publishing is always the owner's own step.
- **Multiplayer** needs identical builds on every side (`p2p::proto::build_id`).

## Build and test

See `dev-docs/building.md` for what to install. On Windows (Git Bash) with a new CMake:

```
export CMAKE_POLICY_VERSION_MINIMUM=3.5
cargo build --release
cargo test --release --bin touchHLE-launcher   # launcher tests
cargo test --release --lib                     # emulator unit tests
```

- This makes `touchHLE` (runs the game) and `touchHLE-launcher` in `target/release`.
- Format only the files you changed. `cargo fmt` on the whole repo makes hundreds of noise diffs.

## Test runs

Use a scratch folder with `touchHLE_dylibs`, `touchHLE_fonts`, `touchHLE_default_options.txt`, your
built exe, and a **copy** of a sandbox folder. Never test on a real save.

| Variable | What it does |
| --- | --- |
| `TOUCHHLE_MUTE=1`, `TOUCHHLE_NO_ACTIVATE=1` | No sound, and the window doesn't take focus |
| `TOUCHHLE_WINDOW_DISPLAY`, `_POS=bottom`, `_SLOT`, `_SLOTS` | Tile test windows side by side |
| `TOUCHHLE_QUIT_ON_STDIN=1` | A line `quit` on stdin saves and closes the game (the launcher's Stop game) |
| `TOUCHHLE_WAVE_PREVIEW=0` | No preview of the next waves in a level |
| `TOUCHHLE_CONTROLLER=0` | No on-screen cursor for controllers; touchHLE's own controller support instead. `_SPEED=0..3` and `_RUMBLE=0` set the cursor speed and vibration |
| `TOUCHHLE_COLORS`, `_TEXT_SIZE`, `_CURSOR`, `_LESS_MOTION` | Accessibility (`src/access.rs`), 0 = off |
| `TOUCHHLE_SAVE_LOCK` | A file the game keeps locked while it runs, so save sync knows (`src/launcher/sync.rs`) |
| `TOUCHHLE_DAMAGE_NUMBERS=1`, `TOUCHHLE_TOWER_STATS=1`, `TOUCHHLE_ENDLESS=1` | Damage numbers, tower stats and endless mode, off without them |
| `TOUCHHLE_CUSTOM_LEVEL=<file>` | Open a `.spicelevel` once the map screen has loaded. Nothing it does is saved as progress |
| `TOUCHHLE_LOOKS=0` | No custom looks (`src/looks.rs`; files in `mods/` in the data folder), other players' included |
| `TOUCHHLE_SEASON=0`, `TOUCHHLE_PASS=0` | Ranked seasons and the season pass count nothing (`src/season.rs`) |
| `TOUCHHLE_SAVE_NOTE=0` | No "Saved" note in the game; a failed save still shows |
| `TOUCHHLE_DATA_DIR` | Where the game keeps saves, server files and its log. The launcher sets it to its own folder |
| `TOUCHHLE_LOCAL_ONLY=1` | **Always set it in tests.** Hosting, discovery and the asset mirror stay on 127.0.0.1, so Windows Firewall never asks |
| `TOUCHHLE_TAP_FILE` | Read taps: `x,y,down`, then `x,y,up` about 300 ms later (fractions of the screen), `key:<name>`, `achievement:<id>,<text>` to earn a Crystal achievement (a new id each time: one already earned shows no popup), or `keydown:<name>` and `keyup:<name>` to hold the Keep placing key |
| `TOUCHHLE_FRIENDS_LAN` | With the line above: `127.0.0.1:port,...` of the other launchers the friends list should find, one port each |
| `TOUCHHLE_PROFILE=<file>` | One line per frame with where the time went, for loading and stutter (see `src/profile.rs`) |
| `TOUCHHLE_WINDOW_DUMP` | Write the current frame to a BMP |
| `TOUCHHLE_MP_HOST`, `_JOIN`, `_NAME`, `_DEBUG` | Host or join a multiplayer game, with detailed logs |
| `TOUCHHLE_LANG`, `TOUCHHLE_TRANSLATE_GAME=1` | Language code (`src/lang.rs`, tables in `res/lang`); the second also translates the game's own text |
| `TOUCHHLE_TEST_CRASH` | Crash on purpose after a few seconds: `panic`, `abort`, `segv` or `exit` in the game, `launcher-panic` or `launcher-segv` in the launcher |
| `TOUCHHLE_LAUNCHER_COPY_LOG` | Write what the launcher copies to this file, not the clipboard |
| `TOUCHHLE_LAUNCHER_DUMP`, `TOUCHHLE_LAUNCHER_OPEN_LOG` | Capture the launcher; log links instead of opening them |

## Where things are

- **Game patches:** the checked `patch` helper in `src/environment.rs`. It compares the expected
  bytes first, and skips and logs a patch that doesn't match.
- **Spice Bandits hooks:** `src/spice_levels.rs` and `src/spice_levels/`.
- **Multiplayer:** `src/p2p/`. What has been tested: `docs/MULTIPLAYER_COMPAT.md`.
- **Custom levels:** the file format and its checks in `src/custom_levels.rs` (`export_level`,
  `import_level`), playing one in `src/custom_play.rs`, the editor in `src/launcher/level_editor.rs`.
- **Launcher:** `src/launcher/`. Overlay and watermark: `src/perf_overlay/`.
- **Missing iOS APIs:** `src/frameworks/`.

## Making a release

1. Set `version` in `Cargo.toml` under `[workspace.package]`, run `cargo update --workspace`, and
   update the version in `README.md`.
2. Write `docs/releases/v<version>.md`.
3. Merge to `main`. Run **Actions > Release builds** by hand if you want test builds first.
4. Tag it: `git tag -a v<version> -m "v<version>"` and `git push origin v<version>`.
5. The workflow builds, tests and packs all four systems and makes a **draft** release. The owner
   checks it and presses Publish.

What goes in the downloads is listed file by file in `dev-scripts/package-release.sh`. The launcher's
updater depends on the file names, `SHA256SUMS.txt` and that list, so read its comment before changing them.
