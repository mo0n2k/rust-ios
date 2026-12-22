# Discord status (Rich Presence)

While someone plays, their Discord profile can show what they are doing: the menus, a level with its mode and wave, or a multiplayer game with its player count, and the time played. It is off by default, and the switch is **Settings > Discord** in the launcher.

It needs an **application ID** from Discord. The ID is public. Until one is set in the source, the switch is greyed out and nothing contacts Discord.

## Turning it on (the owner, once)

1. Open <https://discord.com/developers/applications> and sign in.
2. Press **New Application**. The name is what people see after "Playing", so use the game's or the launcher's name. Accept Discord's terms and press **Create**.
3. On **General Information**, set **App Icon** to `res/icons/spice-launcher.png` (1024 x 1024), and copy the **Application ID** (a long number).
4. Open **Rich Presence > Art Assets** and press **Add Image(s)**. Upload `res/icons/spice-launcher.png` again and name its key exactly `spice_launcher`. This is the only picture used. Don't upload game art. Press **Save Changes**. A new picture can take some minutes to appear.
5. In `src/presence.rs`, put the number between the quotes of `APP_ID`:

   ```rust
   pub const APP_ID: &str = "<the number>";
   ```

6. Build, turn the switch on in the launcher, and start a game with the Discord app open.

Nothing else is needed: no bot, no token, no client secret, no redirect address and no OAuth scopes. Never put the client secret or a bot token in the repo.

In Discord, **Settings > Activity Privacy** must allow sharing the current activity, or nobody sees it.

## Checks after setting the ID

- Discord shows "Spice Launcher" with the picture and the time played.
- The two text lines change in the menus, in a level, on a new wave and in a multiplayer lobby and game.
- It goes away after closing the game, after **Stop game** in the launcher, and after ending the process.
- It appears when Discord is started after the game, and comes back after restarting Discord.
- Another account sees it too. Your own profile can look different to you.
- The same on macOS and Linux, and with the Flatpak and Snap versions of Discord. A sandboxed Discord may need its socket shared with other programs.

## How it works

- `src/presence.rs` reads the level, mode, wave and player count once a second.
- `src/presence/ipc.rs` runs on its own thread and talks to the Discord app on the same computer, over the named pipe `\\.\pipe\discord-ipc-0` to `-9`, or a Unix socket of that name. The game never waits for it. Discord then shows the status to others.
- At most one update every 15 seconds, always the newest. The only exception is clearing the status when the game closes.
- No answer, a broken answer or a lost connection: it hangs up and looks for Discord again 15 seconds later.
- The status is cleared when the game closes, and when the game has been stuck for 30 seconds (for example behind an error message). After a crash the connection drops, and Discord clears it.
- Player names, IP addresses and lobby addresses are never sent. Discord's messages about the account are not read or logged.

## Testing without Discord

`cargo test --release --lib presence` runs against a stand-in for the Discord app.

For a live test, set `TOUCHHLE_DISCORD_TEST_PIPE` to a pipe or socket of your own, for the launcher or together with `TOUCHHLE_DISCORD=1` for the game. Only that path is used then, never the real Discord, and it works without an application ID.
