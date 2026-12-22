# Help and how-tos

This guide is built into the launcher (the **Help** page under Tools) and is also on GitHub as `docs/HELP.md`. Type in the search box on the Help page to show only the topics that mention every word you type. Click a topic to open or close it.

## What this is

This is a fork of **touchHLE**, a high-level emulator for early iOS apps, written in Rust. It runs iPhone and iPad games on a desktop computer by providing its own versions of the iOS system libraries instead of running iOS itself.

The fork is tuned for **Spice Bandits 1.14 (iPad)**. It adds the missing iOS pieces the game needs, offline play without the old servers, many crash fixes, HD rendering and a desktop launcher with a save editor.

* **touchHLE** (`touchHLE.exe` on Windows) runs a game. You can still use it on its own from the command line.
* **The launcher** (this window) picks the game, sets the options and patches, manages your saves and starts touchHLE for you.
* Nothing about you or your saves is sent online. The game's old servers are gone, so the fork answers the game locally instead. For the **News** card, the launcher downloads a public file from GitHub at most once an hour; you can turn that off (see **The launcher pages**). The **Discord status** shares what you play, but only if you turn it on.

## Bring your own IPA

**No game files come with this fork.** Not the IPA, not the game's art, and not the recovered level or costume files. You need your own copy of the game.

* Use a stock, unmodified `Spice Bandits 1.14.ipa`. Its SHA-1 must be `d9cb9ec934ca04db541ccf8d35927f7ed7013611`.
* To check it on Windows, run `certutil -hashfile "Spice Bandits 1.14.ipa" SHA1` in PowerShell. On macOS or Linux, run `shasum "Spice Bandits 1.14.ipa"`.
* Add it on the Library page with **Add a game**, in the setup guide with **Browse...**, or drop the `.ipa` file on the launcher window. Browse opens your system's own file window, and the game is copied into the `touchHLE_apps` folder.
* You can also type or paste its path. To copy a path: on Windows, right-click the file and choose **Copy as path** (on Windows 10, hold Shift while right-clicking). On macOS, select the file in Finder and press **Option + Command + C**. On Linux, copy the file in your file manager. Quotes, `file://` addresses and Terminal-style `\ ` spaces are cleaned up for you.
* If adding fails, the launcher says why: no file at that path, a folder, a file that isn't an `.ipa` (rename `Game.ipa.zip` to `Game.ipa`), or a file that isn't a zip. On macOS, files in Downloads, Desktop or Documents may need permission: allow the launcher in **System Settings > Privacy & Security > Files and Folders**, or move the IPA to your home folder.
* Or put the IPA in the `touchHLE_apps` folder yourself (**Settings > Open games folder** opens it) and press **Refresh library**.
* **Text boxes**: click to place the cursor, drag or Shift + arrows to select, double-click selects a word, and Ctrl + A, C, X and V select all, copy, cut and paste (Command on a Mac). Home and End jump to the start and end.
* **Your IPA is never changed.** Every fix and patch is applied to the game's code in memory each time it starts, so the file stays byte-for-byte identical.
* Only use touchHLE with software you obtained legally.

## Quick start

1. Keep `touchHLE` (`touchHLE.exe` on Windows) and the launcher in the same folder.
2. Add your `Spice Bandits 1.14.ipa`: drop it on the launcher, or use **Add a game** on the Library page.
3. Optional: put the recovered server files in `touchHLE_server_assets` (see **Recovered levels and costumes**) and the 2017 art in `touchHLE_art_2017`.
4. Pick the game on the **Library** page and press **Play** at the top right.
5. Press **Stop game** to close it from the launcher, or close the game window.

The defaults are a good start: HD rendering at 2x, texture upscaling at 2x, 60 fps, No ads, Offline fix and Offline levelling on.

## Features of this fork

**Runs Spice Bandits 1.14 offline, start to finish**

* The missing iOS pieces the game needs, from Objective-C blocks, exceptions and GCD to Core Animation keyframes, gestures and iPad nibs.
* Offline play without the dead servers. Online calls fail politely instead of crashing, and an offline stand-in handles login.
* The recovered levels and costumes download from local files, unzip and play as they did online.
* Offline levelling: XP, levels, ranks, upgrade points and level-up screens work without the server.
* Stars on perfectly won levels, as in later versions of the game.
* The Spicery and the Tech shop work offline, and purchases cost nothing.
* Multiplayer: host or join Coop, Competition and Camps online, peer to peer.
* Keyboard shortcuts for the whole game, all rebindable, including holding Shift to keep placing the same tower.
* Real friends in the launcher: add people by friend code, see who is around and invite them to your game. Off until you turn it on.
* The career screen's **Change name** button opens a name box, and the name is kept.
* The Twitter and Facebook share buttons give their post reward straight away, since those logins are gone.
* The online social screens (leaderboards, friends, achievements) no longer crash when opened.
* After **Reset progress** you stay logged in instead of seeing "Not logged in" for a long time.
* Fitting room fixes: items stay inside their panel, the mouse wheel scrolls the list, and dragging the list doesn't put on an item.
* Many crash fixes, including putting on full suits, the second level, the leaderboard, medals, the lobby and the main menu's Mute button.

**Optional patches**, switched on the Debug page: No ads, Skip intro movies, Unlimited money, Unlimited spells, Infinite tower range, 2017 menu art, Offline fix, Offline levelling, Diagnostics logging and Fake online player counts.

**Speed**: the menu opens without the 5-second wait for the old servers, levels load faster and busy levels need about a third less processor time.

**HD**: render scale for sharp 3D and text, a resizable letterboxed window, DPI awareness, texture upscaling and an on-screen FPS counter.

**The launcher**: frosted glass panels, colour themes with a colour picker, a resolution picker, a launcher size setting, game volume, save profiles with automatic backups, a full save editor and a Debug page with quick save changes.

## The launcher pages

The left side lists the pages. The box at the bottom left shows the selected game and the save being played; click it to switch saves.

* **Library**: your games, the selected game's version and settings, **Add a game** (or drop an `.ipa` on the window), **Refresh library** and **Open games folder**. For Spice Bandits 1.14 it also notes which levels the version includes. **News** shows the project's latest updates: a dot marks the ones you haven't opened, and the last ones stay readable offline. Turn it off with **Settings > News on the Library page**; then nothing is downloaded for it.
* **Achievements**: profiles, your medals, best scores and friends' score cards. See **Achievements and score cards**.
* **Settings**: how games run. Display, window, folders, launcher size, sound, the see-through glass and updates.
* **Extras**: optional features, each with its own switch, and the pages for the Workshop, invite links, replays, save sync, custom levels, cosmetics and seasons. See **Extras**.
* **Customise**: the launcher's colours.
* **Debug**: game patches, save backups and quick save changes (level, spice, upgrade points, unlocks).
* **Save editor**: every value in the save, with search, section tabs and quick actions.
* **Help**: this guide.

**Play** at the top right starts the selected game; while it runs the button becomes **Stop game**. The line at the bottom shows the last message, green when something worked and red when it didn't.

## Original mode

**Original mode**, on the Library page, plays Spice Bandits as it was. It keeps only what the game needs to work today: the offline fix, offline levelling (so you still earn XP and progress), no ads and the bug fixes. Every other patch, fake friends and counts, the 2017 art, sharper textures and the performance overlay are off while it is on.

Window, volume and HD render scale stay as you set them. Your switches on the Debug page aren't changed: turn Original mode off and everything is back.

## Game patches

The switches on the **Debug** page change the game in memory when it starts. They apply the next time you press Play. The IPA file is never changed.

* **No ads** (on by default): the ad networks are gone, so the game would only show "Returning after an ad...". This makes the game believe ads were bought off.
* **Skip intro movies**: skips the Chillingo and On5 splash movies at start, as tapping through them would.
* **Unlimited money**: each level's cash starts at 50000, and building towers or buying tower upgrades no longer costs anything.
* **Unlimited spells**: using a spell, mine or portal from the bottom bar no longer uses up a charge.
* **Play every wave on timed levels** (off by default): Madagascar's 15:00 clock normally ends the level, as a win, before the last waves arrive. With this on there is no clock, and the level ends when all waves are cleared, like other levels.
* **Infinite tower range**: every tower reaches bandits anywhere on the map. The green range circle keeps its normal size.
* **2017 menu art**: replaces the menu art with the newer 2017 art from the `touchHLE_art_2017` folder. Needs that folder; see **2017 menu art**.
* **Offline fix (shops, fitting room)** (on by default): the game would believe it is offline and refuse the shops and the fitting room. This lets them open.
* **Offline levelling** (on by default): stands in for the dead server that turned XP into levels. After you earn XP, the level, rank and upgrade points are worked out and the level-up screen shows. Before each launch the launcher also brings the save's copies of your player data into step.
* **Diagnostics logging**: writes much more detail to the log and saves the last frame as `last-screen.bmp` in the logs folder. Only turn it on to report a problem: it can slow the game down and makes much bigger logs.
* **Fake online player counts** and **Fake friends**: see the next sections.

## Extras

Every extra on the **Extras** page can be turned off. Original mode turns off all of them that change the game. A change applies the next time you press Play.

* **Show what is in the next waves** (on by default): a small list in the corner of a level with the enemies of the coming waves.
* **Record replays**: records each single player level so you can watch it again under **Extras > Replays**, at 1x, 2x or 4x speed. Your save isn't touched while you watch.
* **Show damage numbers over enemies** and **Show what each tower has done**: select a tower for its damage and kills, or pause to see all of them.
* **Endless mode**: single player only. Your win is saved first, then waves keep coming and get harder until you lose. Your best wave is kept for each level.
* **Accessibility**: colours for three kinds of colour blindness, larger overlay text and mouse cursor, a high contrast launcher, and less motion.
* **Translate the game**: the game's menus, towers and hints in the launcher's language. Text that is part of a picture and the names of the levels stay English.

The launcher's own language is under **Settings > Language**. This guide and the news are only in English.

## Save sync

**Extras > Sync saves between computers** keeps the same save on each of your computers, through a folder that OneDrive, iCloud Drive or Dropbox already syncs.

* Turn it on and choose the same folder on each computer. Give the save the same name on each.
* A newer save is taken from the folder before the game starts, and yours is put there after it closes. Let the folder finish syncing before you play on the other computer.
* If both saves were played on, the launcher shows them side by side and asks which one to keep. The other one goes to your backups.
* If the game is still open on another computer, it tells you before you start.

## Cosmetics and seasons

* **Extras > Cosmetics**: make looks for your character, with your own colours or pictures. Others in multiplayer see your colours, never your pictures. A look you change shows the next time the game starts.
* **Extras > Season**: a monthly ladder with your friends, and a pass with free rewards for playing. Nothing costs money.
* Levels played with cheats, custom levels and games you only watch don't count. Your friends' points come from their own computers, so only compare with people you trust.

## Fake online player counts

The level picker shows how many players are online in each mode. With the servers gone the real number is 0, and that is what you see with this switch off.

Turn on **Fake online player counts** on the Debug page to show made-up counts. Click the **...** button on that row (or right-click the row) for its options:

* **Randomize per stage** on: each mode shows the last real count the game remembers for it, varied by up to 30%. The numbers change every 5 minutes, at the pace of the game's own refresh.
* **Randomize per stage** off: every mode shows the number you type in **Players per mode**.

The counts are for show only. Nobody else is actually online.

## Fake friends

With the friends server gone, the friends lists are empty. Turn on **Fake friends** on the Debug page to fill them with made-up friends. They are for show only: they are never saved in your game, never sent anywhere, and never listed in a real multiplayer lobby.

Click the **...** button on that row (or right-click the row) for the options: how many, the style of their names, and **Reroll** for new ones.

**Edit friends** in the same panel opens the editor, where you make them your own:

* The list on the left shows every friend. **Add friend** makes a new one (up to 50). **Duplicate** and **Remove** are next to the picture.
* **Profile**: name, online or not, level, XP and the career totals. The rank follows the level, and level and XP move together.
* **Outfit**, **Medals** and **Skills**: every piece they wear, how often they earned each medal, and the level of each skill. The game shows their best skills.
* **Max**, **Min**, **Randomise** and **Random name** change one friend. The **Everyone** row does the same for all of them. Names come from the style picked at its right end.
* **Undo** takes back the last button.

Names can be up to 24 characters. The game can draw Latin, Cyrillic and Japanese letters. Arabic, Korean and emoji stay blank. The launcher shows a box for letters it can't draw.

Changes are saved right away and show the next time you press Play. Switch between your edited friends and made-up ones with **Use my edited friends**. Edited friends are kept in `fake_friends.txt`. Delete that file to start over.

## HD, resolution and DPI

All of these are on the **Settings** page and apply the next time a game starts.

**Display**

* **HD rendering** (1x to 4x): draws the game at a higher internal resolution, so 3D, text and menus are sharp on a big monitor. The game still sees its original iPad screen. 2x suits a 1440p or 4K monitor; higher values cost more GPU time.
* **Texture upscaling** (Off, 2x, 3x, 4x): upscales the game's textures as they load so they keep their detail at a higher render scale. Costs a little load time and some video memory.
* **Frame rate limit**: 30, 60 (the default), 120 fps or No limit.
* **Show FPS counter**: an on-screen frame rate counter. Its **...** button sets the corner, size, colour and background.

**Window**

* **Display**: how the game is shown. Full screen never changes your monitor's resolution, so switching to other windows stays quick.
  * **Full screen** (the default for new installs): borderless full screen on the chosen monitor, with the picture stretched to fill it.
  * **Letterboxed**: borderless full screen too, but the picture keeps the iPad's 4:3 shape, with black bars at the sides. Clicks in the black bars do nothing.
  * **Window**: a normal window, sized by **Window size** below.
* **Monitor**: which display the game opens on. **Same as the launcher** (the default for new installs) follows the launcher window.
* **Window position**: Centred, or the bottom half of the screen (Window only).
* **Window size** (Window only): **Automatic** uses the render scale (adjusted for your display's DPI scaling) and shrinks it to fit; **Fit the screen** makes the largest window that fits; or pick a size from 1024 x 768 up to 3840 x 2160. The window can be resized freely and the picture is letterboxed to keep its shape.

**Getting out of full screen**: Esc or P opens the game's pause menu. To close the game, press Ctrl+Q or Alt+F4 (Cmd+Q on a Mac), or close its window.

**Quitting safely.** Ctrl+Q, Alt+F4 (Cmd+Q on a Mac) and the window's close button all quit the same way: the game saves, then closes. In the middle of a level it asks first, **Quit now? Progress in this level will be lost.**, with **Keep playing** and **Quit**. Enter quits, Esc keeps playing, and pressing the quit key again quits. To play in a window instead of full screen, set **Display** to **Window** in the launcher's Settings, then press Play again.

**DPI**: the game window is DPI-aware, so Windows display scaling doesn't blur it. For the launcher itself, **Launcher size** (75% to 200%) scales the whole launcher; restart the launcher to apply it.

**Sound**: **Game volume** opens master, music and sound effects sliders.

## Playing with a controller

Plug in an Xbox, PlayStation or Switch controller, before or while you play. The left stick moves a cursor over the game. Move the mouse and the cursor goes away.

* **Left stick**: move the cursor. Push it all the way to go faster.
* **A**: tap. Hold it to drag.
* **B**: cancel. While you drag a tower, it puts the tower back.
* **X**: upgrade the selected tower.
* **Y**: sell the selected tower.
* **Left and right bumper**: pick a tower to build. Towers you can't afford are skipped.
* **D-pad**: select the next tower you built in that direction. In the menus it moves the cursor slowly.
* **Right stick**: move the map when it is zoomed in, and scroll lists.
* **Right and left trigger**: zoom in and out.
* **Press the left stick**: take the second upgrade path.
* **Press the right stick**: change what the tower targets.
* **Start**: open or close the pause menu.
* **Back**: change the game speed. Hold it to call the next wave.

Buttons are named as on an Xbox controller. On others, use the button in the same place. The first press of A only shows the cursor.

* **In the launcher**: move with the left stick, click with **A**, go back with **B** and scroll with the right stick.
* **Extras > Controls** sets the cursor speed and the vibration when your base is hit, or turns controllers off. In Original mode this layout is off in the game.
* **Two things happen at once**: Steam is also turning the controller into a mouse or keyboard. In Steam, pick the **Gamepad** layout for the launcher.

## Steam Deck and Steam

You can add the launcher to Steam on Linux and Windows. No special controller layout is needed.

### Steam Deck and Linux

1. Hold the power button and choose **Switch to Desktop**.
2. Download the Linux version, unpack it into a folder of its own and add your IPA (see **Bring your own IPA**).
3. Open Steam. Choose **Games > Add a Non-Steam Game to My Library**, then **Browse**, and pick the launcher (`touchHLE-launcher`).
4. Go back to Gaming Mode. The launcher is in your library under **Non-Steam**.
5. In its controller settings, choose the **Gamepad** layout.

The first start on a Steam Deck sets 1280 x 800 and full screen. When you pick a text box with the controller, the keyboard should open. If it doesn't, press **Steam + X**.

### Windows

1. In Steam, choose **Games > Add a Non-Steam Game to My Library**, then **Browse**, and pick `touchHLE-launcher.exe`.
2. Open its **Properties > Controller**. Leave Steam Input on with the **Gamepad** layout, or turn it off. Both work.

If the game crashes at once, turn off the Steam overlay in **Properties > General**.

## Discord status

**Settings > Discord > Show what I'm playing** shows on your Discord profile what you are doing: in the menus, or the level, its mode and the wave, how many play in multiplayer, and the time played.

* **It is off by default**, because other people on Discord can see it. Your in-game name and any addresses are never shown.
* It needs the Discord app open on the same computer. It doesn't matter which one you start first.
* It changes at most every 15 seconds, and goes away when you close the game.
* Nothing shows? Check that Discord's own **Activity Privacy** settings share your activity.
* If the switch is greyed out, this version has no Discord status yet.

## Themes and Customise

The **Customise** page sets the launcher's colours.

* Pick one of four colours to edit: **Accent**, **Panel**, **Sidebar** or **Cards**.
* Change it with the colour picker, or type a **HEX** value such as `179dff`.
* **Presets** set all four at once: Default, Ocean, Ember, Forest, Rose, Violet, Gold, Mono and Light.
* **See-through glass** on the Settings page shows your blurred desktop behind the launcher. Restart the launcher to switch it.

Colours are saved in `launcher_settings.txt` and kept across launches.

## Workshop

Open it with **Extras > Workshop**. It has themes for the launcher, and files made by other players.

**Themes**

* Click a theme to try it. **Use** keeps it, **Cancel** goes back. Leaving the page also goes back.
* **Back to last theme** returns to the colours you had before.
* Type a name and press **Save my colours** to keep your own colours as a theme. **Open folder** shows the `.spicetheme` files, which you can send to a friend.
* To add a file, press **Import file** or drop it on the launcher's window. This works for themes, looks, levels and saves. To remove one of your themes, click its **x**, then **Remove**.

**Community**

* A list of items that were looked at before they were added. Search it, or show one kind, and press **Add**.
* The launcher only downloads from this project's own folder on GitHub, and checks every file before using it.
* A **look** goes to the Cosmetics page and is put on, and a **level** goes to the Custom levels page. Change or delete them there.
* A **save** is someone else's progress. It becomes a new save, marked as modified, so it can't join legit-only multiplayer rooms. Your own saves are never changed.
* The list is checked at most once an hour, and only while you are on the page. **Extras > Online workshop catalogue** turns it off; then nothing is downloaded.

**Share**

* Share your colours, a look, a level or your progress. Type a name, a nickname and a short description, then press **Share**. The launcher makes a `.zip` and opens a page on GitHub with the form filled in. Drag the `.zip` into the **File** box and press **Create**. You need a GitHub account.
* Only share pictures you made yourself, never pictures from a game.
* Nothing is sent by itself, and the page is public. A shared save leaves out your player name and IDs.
* **Only make the file** makes it without opening GitHub.

## Save profiles and backups

**Save profiles** let you keep several saves side by side, for example a story save and a maxed-out save.

* Click the box at the bottom left (the game's icon and **Save: name**) to open **Save games**.
* Click a save to switch to it. The save you were on is stored first.
* **New save (fresh start)** makes an empty save. **Copy this save** copies the current one. **Rename this save** renames it.
* **Pre-made saves...** makes a new save from a ready-made player and switches to it. Name it, then press **Create**. It never changes an existing save.
  * **Tutorial skipped**: a new player with the tutorial level already beaten, so the game starts past it with Desert Freighter open. Nothing else changes, and the save stays legit.
  * **Maxed out**: level 50 admiral, every level beaten, every tower, outfit and item unlocked, every Upgrades yard skill maxed, 99,999 spice and plenty of upgrade points. It is marked as modified, so it can't join legit-only multiplayer rooms.
* The setup guide's **Your save** step has the same menu, and **Add new save** for an empty save.
* Hover a save that isn't being played and click its **x** to delete it. A copy goes to the save backups first.
* Close the game before switching or deleting saves.

**Backups**

* Every change made by the launcher (Debug page, Save editor) backs up the whole save first.
* **Debug > Back up save now** makes a backup by hand.
* **Debug > Restore newest backup** puts the most recent backup back. This is how to undo an unlock.

**Before your first game**: the Debug page already works on a save that has never been played. It shows the new player the game would start with. Your first change there makes that save, the same one the game makes on its first start. The tutorial still plays.
* **Settings > Open save backups** opens the folder. Each backup is a folder named by date and time.

## Save editor

The **Save editor** page shows every value in the Spice Bandits save. Close the game before using it: the game would write over your changes.

* **Section tabs**: Player, Medals, Levels, Upgrades, Towers, Outfits, Stats and Other.
* **Search every value** searches all sections at once.
* **Quick actions** depend on the section: for example Bronze for all, Silver and below for all, Every medal (max) or Clear all medals; Unlock all (unbeaten), Beat all or Lock all but the first for levels; Max all or Reset all for the Upgrades yard; Unlock all or Lock all for towers and outfits.
* Changes wait until you press **Apply**, which makes one backup and then writes them all. **Revert** drops them without touching the save.
* Private ids and login tokens are shown but can't be edited.

## Custom levels

Build your own levels on the game's maps: **Extras > Custom levels**.

* Press **New level** and pick a map. The level starts with that map's entrances and bases, and three simple waves.
* **Map** tab: pick a tool and click a hex, or drag to paint. **Block** puts an obstacle there. A right click takes things away.
* **Waves** tab: up to 50 waves of up to 100 enemies. Click an enemy to add it, then set how many come and from which entrance.
* **Level** tab: name, starting money, time between waves and enemy health.
* The line at the bottom says what is missing before you can play. Undo and redo with the buttons or Ctrl + Z and Ctrl + Y.
* **Play** starts the game and opens the level by itself after loading. When you leave the level you are on the normal map again.
* Custom levels never change your story progress, medals or XP. Items you use in one stay yours. Custom levels don't count for seasons or the season pass, have no endless mode and are not recorded as replays.
* To share a level, send its `.spicelevel` file. It holds no game files, only the map's number. To add one, use **Import** or drop it on the page.

## Give yourself spice

Spice is the game's premium currency, used in the Tech shop, the Spicery, the fitting room and for spells.

**Quickest**: on the **Debug** page, type a number in **Spice** under Player and press Enter.

**Save editor**: open **Player**, edit **Spice**, then press **Apply**.

**In the game**: buy spice in the Spicery, which is free offline. See **Buying spice in the Spicery**.

Close the game first when changing the save from the launcher.

## Upgrade points

Upgrade points are spent on skills in the **Upgrades yard**. Offline levelling gives one point for each level you gain, and the game also sells more upgrade points for spice.

* **Debug page**: type a number in **Upgrade points** and press Enter.
* **Save editor**: Player > **Upgrade points**, then **Apply**.
* To skip the points and max every skill, turn on **Upgrades yard skills maxed** on the Debug page, or use **Max all** in the Save editor's Upgrades tab. You can also set each skill's level there.

## Change level, XP and rank

Level, XP and rank always change together, so the game stays consistent.

* **Debug page**: type a level in **Level** and press Enter. The XP and rank are set to match and shown under **Rank and XP**.
* **Save editor**: Player > **Player level**, then **Apply**.
* **Player name**: type it in **Name** on the Debug page, or use the career screen's **Change name** button in the game.

**How it works offline**: the total XP needed for level n is the sum of `10 x k^1.5` (rounded) for k from 1 to n-1. You get a new rank every 5 levels: cadet, captain, major, lieutenant colonel, colonel, lieutenant general, general and admiral (level 36 and up). The real server's thresholds are lost, so this is the fork's stand-in.

## Medals

The game has 78 medal entries, most in bronze, silver and gold tiers, plus single Spice medals for special feats.

* **Save editor > Medals**: set each medal's tier, or type how many times it was earned.
* Quick actions: **Bronze for all**, **Silver and below for all**, **Every medal (max)** and **Clear all medals**.
* Press **Apply** to write them. A backup is made first.

## Buying spice in the Spicery

The **Spicery** is the game's spice shop. In the original game it sold spice for real money through the App Store. The App Store side is gone, so this fork answers it locally: **every purchase succeeds at once and costs nothing**, so spice is free offline.

1. Open the Spicery from the game's menu.
2. Pick a pack and buy it. No account or payment is involved.
3. The spice is added straight away.

The packs in 1.14 are the Spice can (50 spice), Spice tin (200), Spice box (600) and Spice canister (1800). In the original, the tin and bigger packs also turned ads off.

## Towers

There are 18 towers in six families, each with three levels. Build a tower in a level with the level's cash, then upgrade it twice. New towers and tower levels are bought in the **Tech shop** with spice and need a minimum player level.

* **Guns**: Minigun (the basic gun, mk2, mk3), Supergun (close range, extreme damage; G1000, G2000, Gatling Supergun) and Sniper (great range; mk1, mk2, Eagle Eye).
* **Missiles**: ML Missiles (ML1 to ML3, short to long range), Nuke (massive damage with radiation; Baby, Daddy and Duke Nuke) and Katyusha (double, then triple Babushka and quadruple Matryoshka launchers).
* **Chemical**: Acid sprinkler (poisons the ground), Goo cannon (slows enemies; mk2 and Googel) and F.A.R.T. (Funnel-Armed Rad-Toxin tower; F100, F200, XL).
* **Electric**: Tesla Coil (1MV, 1.5MV, 3MV), Gravity Gun (makes enemies levitate; mk1 to mk3) and Power Gateway (continuous electrical damage; Ultra Gateway, BBQ).
* **Anti-Aircraft**: AA turret (mk1 to mk3), AA Missiles (Candle Guided AAM, Ultimate AAM) and AA Sniper (mk1 to mk3).
* **Buff towers**: Phonograph (boosts nearby towers; Megaphone, Triple-phone), Radar (boosts range; mk1 to mk3) and Ammo Supply (boosts rate of fire; mk1 to mk3).

**Placing several of the same tower.** Hold **Shift** (either one) while you place a tower and it stays picked, so you can place the next one straight away. It works however you picked the tower: with its number key, a click or a drag. A spot where you can't build keeps the tower picked too. Let go of Shift to put the tower back. It also stops when you can't afford another one, and when you open the pause menu or the chat. The tutorial level is the exception: there the game decides which tower comes next. You can change the key on the **Hotkeys** page.

**Zooming the camera.** Point at the world map or a level, then:

* **Windows and Linux**: turn the mouse wheel up to zoom in and down to zoom out.
* **Mac**: use the mouse wheel, or slide two fingers up or down on the trackpad. The pinch gesture isn't supported.

Drag to look around while zoomed in. The game sets the limits: levels zoom in to about 1.3 times, and only levels bigger than the screen, such as Silver mine, zoom out.

Enemies include marines, tanks, mechs, spiders, planes and bombers. The Anti-Aircraft family is built to deal with air units.

## Spells (magic)

Spells are used from the bottom bar during a level. Each use takes one charge, and charges are sold for spice in the game's shops (5 or 15 at a time). The **Unlimited spells** patch keeps them from running out.

* **Freeze magic**: makes all enemies stop for a while (from player level 2).
* **Disco Magic**: disorients the enemy (from level 3).
* **Active Defense**: an emergency tower defence mechanism (from level 5).
* **Mines**: lay a minefield (from level 10).
* **Portals**: teleport the creeps anywhere you like (from level 15).

## Game modes

Each map location has setups in one or more modes. The game unlocks new modes as you progress through the campaign.

**Single player**

* **Normal**: the standard game: defend your bases from waves of enemies.
* **Sudden Death**: your bases are very vulnerable. Let any enemy reach one and you lose at once.
* **Air Attack**: most enemies are air units, with only a few ground units.

**Multiplayer** (two or more players)

* **Camps**: you and your opponent each have your own bases to defend. Yours are marked with your colour, the colour of the skull in the corner of the screen.
* **Cooperative**: all players protect the same set of common bases, together rather than against each other.
* **Competition**: everyone has their own base, and the enemies attack the weakest one.

Medals count wins in each mode, and several Spice medals are tied to a map and mode, such as finishing a Sudden Death level with only one tower.

Offline, the multiplayer modes' lobby opens with you in the first slot, but there is no one to play against yet. See **Multiplayer and hosting**.

## Career, ranks and levelling

* Winning levels and earning medals gives **XP**. Enough XP raises your **player level**, which opens new towers, spells and Upgrades yard skills.
* Every 5 levels you get a new **rank**, shown on the career screen.
* The **career screen** shows your profile and stats. Its **Change name** button renames you.
* Offline levelling (on by default) handles all of this without the server. See **Change level, XP and rank**.

## Tech shop, Upgrades yard and Fitting room

**Tech shop**: buy towers and tower levels with spice. Each needs a minimum player level, and higher tiers need the tier before them. Offline it works with the Offline fix patch on.

**Upgrades yard**: spend upgrade points on skills that boost every game. Each skill opens at a player level and goes up to level 10. The skills are Friend Power, Range, Damage, Mass builder, Wizard, Gunslinger, Freezeer, Frequent upgrader, Disco Star, Swift reloader, Miner, Chemical mastery, V=IR, Career builder, Better bullets, Destructor, Interest, Engineer, Nuke'em and First class.

**Friend Power** adds damage for each friend who was active in the past 3 days. Offline there are no friends, so use **Friend Power maxed** on the Debug page if you want it.

**Fitting room**: dress your character in coats, hats, pants, costumes, eyes, belts and hand items, bought with spice. The fork keeps items inside their panel and lets the mouse wheel scroll the list.

## Medals and stars

* **Medals** reward feats such as kill chains, building lots of one tower family, using spells, winning in each mode and finishing waves early. Many come in bronze, silver and gold, and they give XP.
* **Stars**: a perfect win puts a star on that level on the map. The fork records these offline, as later versions of the game did.
* **Debug > Stars on every beaten level** puts a star on every level you have beaten.

## Achievements and score cards

The **Achievements** page only reads your save, so you can open it while the game runs. The game saves when a level ends; click the page again to refresh it.

* **Profile**: one player at a time. Pick any of your saves, or a friend's card, from the list on the left. A save shows its name, level and rank with the game's own rank badge, the XP to the next level, spice, towers built, creeps killed, money spent, games won in each mode, medals, stars, best scores and the outfit as the game draws it, and whether the save is **Legit** or **Modified**. The numbers are the ones the game's Career screen shows the next time you play from the launcher. The badge and outfit pictures come from your own copy of the game and the server files. A friend's card shows only what the card holds and is labelled **Unverified**. Click a friend's name on the Friends tab to open their profile.
* **Medals**: all 78, with a count for the ones that add up over many games, such as "18 of 30". Medals for a single game (such as kill chains) have no count, because the game doesn't keep one. A medal shows its date only if you earned it with this version or later. Older versions lost these counts after every match, so they may start low.
* **Records**: the levels you have beaten, your stars, and your best score on each level and mode. The score is the XP you earned in that match, medals and the Career builder bonus included. It is the number the game sent to its old leaderboards. The game doesn't store it, so scores start with your first win on this version.
* **Friends**: compares your score card with your friends' cards, side by side.

**Swap cards with friends**

1. Press **Export my card**. The folder with your card opens. Send that file to a friend.
2. Press **Friends' cards folder** and put the cards you got in there.
3. Press **Refresh**. A file that can't be used is listed at the bottom with the reason.

A card holds your player name in the game, your medal, star and win totals, and your best scores. It holds nothing else about you. To remove a friend, delete their file from the folder.

**Only legit play counts.** A save that is marked as modified (save editor or progression cheats) still sees its own medals and records, but it can't record new scores or export a card. Nothing on this page removes the mark.

**Cards are unverified.** There is no server to check a score. A card that was damaged or casually edited is refused, but this program's source is public, so someone determined can make a fake card. Compare with people you trust.

## Recovered levels and costumes

Version 1.14 includes 8 of the 54 levels: Tutorial, Desert Freighter, Silver mine, Barricade, Buenos Aires Airport, Line, The Cave and Pillar Garden. The other maps, and some costumes, were downloads from the old servers, which are gone.

The fork loads those downloads from a local folder instead:

* Make a folder called `touchHLE_server_assets` next to touchHLE, with `tditems` and `tdlevels` folders inside.
* Put the recovered item files in `tditems` and the level files in `tdlevels`.
* In the game, download levels and items as normal. They unzip and play as they did online.

These files are not included in this fork; you need your own copies. Without the folder the game still runs, but those downloads fail.

The launcher's **Server files** page and the setup guide get them for you: press **Download**. The first row says how complete the folder is against the list in your copy of the game. A green check and **You have all the server files (241)** means every file is there and whole (zips are checked entry by entry); otherwise it says how many are missing or damaged, and **Download** fetches just those.

**Debug > All levels open (unbeaten)** opens every map location on the world map, and **All towers, items and outfits** unlocks everything at once. Undo them with **Restore newest backup**.

## 2017 menu art

Later versions of the game had newer menu art. The fork can show it instead of the 1.14 art:

1. Put the art files in a `touchHLE_art_2017` folder next to touchHLE. Each file replaces the game file with the same path.
2. Turn on **2017 menu art** on the Debug page.
3. Start the game.

The art isn't included in this fork, and the switch does nothing without the folder.

## Multiplayer and hosting

Coop, Competition and Camps work online, peer to peer: the host's own game is the server, and there is no central server. Everyone needs the same touchHLE build and the stock Spice Bandits HD 1.14 IPA.

**Join a game.** Open the launcher's **Multiplayer** page. Games hosted on your network show up by themselves under **On your network**, with the host's name, mode, players and ping. Click one and press **Join** (or double-click it). For a friend elsewhere, type or paste (Ctrl+V, or Command+V on a Mac) their address, like `203.0.113.7:8518`, in **Address** and press **Join**. **Save** keeps an address under **Saved servers** (click the dot to make it a favourite); games you joined are listed under **Recent**. The game starts connected to the host and walks through the menus into the host's lobby by itself (if it stops on the way, open the multiplayer screen and pick the host's mode). A greyed row says why you can't join it: a different version, a different game file, a full lobby, a match in progress, or a lobby for legit players only.

**Host a game.** On the same page pick a **Port** (8518 by default) and **Who joins**:

* **Home network**: friends on the same Wi-Fi or LAN find your game by themselves, or join with the address the page shows (like `192.168.1.20:8518`).
* **Internet**: on your router, forward that TCP port to this PC (the page shows its address). Friends then join with your public IP and the port. Your public IP is visible to everyone you give it to, so only share it with people you trust. touchHLE never changes your router or firewall; you do that yourself.

Press **Host**, then open a multiplayer mode in the game. Players who join appear in your lobby; the match starts when everyone presses READY.

**Only legit players.** With this switch on, players whose save was changed with the save editor or progression cheats (unlimited money or spells, XP, level, spice, upgrades, towers, medals, level completion) are turned away politely. Cosmetic changes don't count. The page's Status says whether your save is unedited.

**What stays in sync.** Towers (build, upgrade, sell, targeting), waves, bandits, base health and the end of the match. Each player has their own money. The host's game is the reference: every few seconds it sends a snapshot, and both sides compare their towers. A difference seen twice in a row counts as a desync; the host sends a correction at once, and keeps sending full snapshots until both sides match again.

**Connection stats.** **Connection stats** on the page picks the in-game panel: Off, Simple (ping), Detailed (ping, jitter, loss, traffic, sync, desyncs found and fixed) or Full (adds a ping graph, missed snapshots and every player). F2 cycles it in game (change the key on the Hotkeys page).

### Real friends

Add people you know, see who is around, and invite them to your game. Open the **Multiplayer** page and pick **Friends** at the top, then **Turn on**. These are real people and have nothing to do with the game's fake friends on the Debug page. There is no server and no account: your launcher talks straight to theirs, so both launchers must be open.

**Before you turn it on.** Friends can see your IP address, because your PCs connect to each other. A friend code can also contain your address if you choose so, and then everyone who gets the code can see it. The launcher listens on a port (TCP 8521 by default, and UDP 8521 to find friends at home), and your system's firewall may ask about it. The launcher never changes your firewall or router. The switch at the bottom of the page turns it all off again.

**Add a friend.**

1. Press **Copy** next to your friend code and send it to them yourself, in a way you trust.
2. Paste their code under **Add a friend**, type your name for them and press **Add**.
3. They add your code too. Until you have both added each other, neither side is told anything.

**Address in it** decides what your code holds. **None**: friends on your home network find you by themselves. **Home**: your address on the home network, for networks where that doesn't work. **Other**: an address you type, such as your public IP, for friends on the Internet.

**What the list shows.**

* **Launcher open** or **Hosting**, with the mode and players: they answer. **Join** starts your game and takes you to their lobby. If you can't join, the row says why.
* **Launcher open, but this PC can't reach theirs**: they get through to you, but not the other way round. Joining their game may not work.
* **Can't be reached right now**: no answer. The launcher can't know why: theirs may be closed, they may not have added you, or a router or firewall is in the way. It doesn't mean they are offline.

**Invite.** Host a game, then press **Invite** next to a friend whose launcher is open. They get a pop-up with **Join** and **Not now**. **Not now** also keeps that friend's invites away for five minutes. A friend can't do anything else on your PC: nothing starts unless you press Join.

**Over the Internet.** Two players who are both behind home routers can't reach each other unless one of them has forwarded a port, the same as for joining a game. That player should host. They forward two TCP ports to their PC, the friends port (8521) and the game's port (8518), and put their public IP in their code with **Other**.

**Safety.** Your launcher knows a friend by the key in their code, so someone who only uses a friend's name or address can't pass as them. Click a friend to rename, **Block** or **Remove** them. Blocked people and strangers get no answer and can't show you anything. What friends' launchers send each other is signed and encrypted: someone on the same network can see that two PCs connect, but not who you are, who you talk to or what you host. Two things are not covered. The game itself isn't encrypted once you play, and a hosted game answers the search for games on your home network. Both launchers need a version with encryption; older ones show up as **Can't be reached right now**, and nobody has to add friends again after updating. Your private key is in `launcher_friends_key.txt` in the launcher's folder. Never share that file or a copy of the launcher folder that has it: whoever has it can pose as you. If you lose it you get a new code, and your friends have to add you again.

### Watching a game

Type the host's address on the Multiplayer page and press **Watch**. You see the host's view and can't build or move the camera. You can come in after the match has started. Hosts can turn this off with **Extras > Let friends watch**.

### Invite links

A link invites people without friend codes. Open **Extras > Invite links**, or press **Invite link** on the Multiplayer page while your game is open.

* **Send one.** Host a game, press **Copy** and send the link, which looks like `rust-ios://join/203.0.113.7:8518`. With your home address in it, it works on your home network. For the Internet, type your public IP or name and forward the port, the same as for hosting without a link. Everyone who gets the link can see the address in it.
* **Join with one.** Paste it under **Join with a link**, or into the address box on the Multiplayer page.
* **Click to join.** Turn on **Open invite links with this launcher** and a click on a link opens the launcher, or uses the one that is open. It is set for your account only, and the same switch removes it. It is off until you turn it on. On a Mac the app always receives the links, but does nothing with them while the switch is off.

You are always asked before joining, and shown the address. Only join people you know: they will see your IP address.

### It's not working

Press **It's not working** on the Multiplayer page. It checks the port, whether your game answers on this PC and on your network, whether the address you typed answers, and the last refusal message, then says what to do. The common problems:

* **"The host runs a different version"**: both players need the same build. Update both copies to the same release.
* **"The game files differ"**: both players need the stock Spice Bandits HD 1.14 IPA. Re-import the original IPA.
* **"The lobby is for legit players only"**: your save is marked as modified. Join a lobby without that switch, or ask the host to turn it off.
* **"Port is in use"**: another program holds the port. Pick another one (like 8520) on both sides, or restart the PC.
* **The game answers on this PC but not on your network**: the firewall is blocking it. Allow touchHLE through the firewall (Windows: Windows Security > Firewall & network protection > Allow an app through firewall; macOS: System Settings > Network > Firewall > Options), then restart hosting.
* **A friend on the Internet can't connect**: forward the TCP port on your router to this PC's local address, and give them your public IP, not the `192.168.x.x` one. Some providers block incoming connections (CGNAT); then a VPN-style LAN tool both players trust is the way round it.
* **On the same network but it isn't listed**: type the host's local address by hand. Some routers block discovery between Wi-Fi and wired devices.
* **Stuck on "Waiting for other players..."**: everyone in the lobby must press READY. If one player's game froze, leave and host again.
* **The match started without me**: join before the host presses READY.

**Port forwarding, in general.** Open your router's page (often `192.168.0.1` or `192.168.1.1`, see the label on the router), find **Port forwarding** (sometimes **Virtual server** or **NAT**), add a rule for **TCP** with the port you host on (8518 by default) to this PC's local address, and save. Give this PC a fixed local address (a DHCP reservation) so the rule keeps working.

## Updates

The launcher looks for a new version when it starts, at most once a day. **Settings > Check for updates** looks right away. When there is one, you see its release notes and size, and choose **Update** or **Later**. Nothing is installed until you choose **Update**.

* **What it does**: downloads the version for your system from this project's GitHub page, compares it with the release's checksum, tries it out, replaces the program files and restarts. Settings, saves, profiles, backups, games, server files, logs and pictures are never touched.
* **If something goes wrong**, the version you have stays or is put back. If the power fails halfway, the next start puts it back.
* **Options**: the dots next to the button. Turn the daily check off there, or get betas while you use a full release. A beta always offers the next beta.
* **What is sent**: a plain request to GitHub, without anything about you, your computer or your version. Like any website, GitHub sees your internet address.
* **Going back**: until the second start of the new version, the replaced files are in `launcher-update/old` next to the launcher (on a Mac, in the hidden folder `.spice-launcher-update` next to the app). Close the launcher and copy them back.
* **"The launcher isn't allowed to change the files"**: it is in a folder you can't write to. Update by hand: download the new version from the release page and copy it over the old one. On a Mac, move the app to Applications first.
* Multiplayer needs the same version on every computer, so update together.

## Troubleshooting

* **"The emulator (touchHLE) was not found next to the launcher."**: keep the launcher and touchHLE (`touchHLE.exe` on Windows) in the same folder.
* **"No games yet"**: drop your IPA on the launcher, or use **Add a game** on the Library page.
* **"Close the game first"**: the launcher won't change the save while the game runs, because the game would write over it.
* **A level or costume download fails**: check the `touchHLE_server_assets` folder (see **Recovered levels and costumes**).
* **The game crashes at once**: turn off overlays such as RivaTuner Statistics Server, Steam or Discord overlays; they inject into the game and can break touchHLE.
* **The crash window**: when the game crashes, the launcher says what happened and suggests a fix if it knows one. It does the same at its next start if the launcher itself crashed.
  * **Report on GitHub** copies the report and opens a new issue in your browser with the start filled in. Paste the report there and submit it yourself. You need a GitHub account.
  * **Copy report** only copies it, for example to send to someone who is helping you.
  * **Nothing is sent by itself.** You see the whole report first. Your user name, folders, computer name, player and friend names, IP and server addresses, emails and keys are taken out of it.
  * The last 5 reports are kept in the `logs` folder, named `crash-` and the date and time. Share those rather than the `play-` logs, which still have the private details in them.
* **Logs**: every launch writes a log to the `logs` folder, named `play-` and the date and time. **Settings > Open logs folder** opens it. Turn on **Diagnostics logging** only when you need more detail.
  * For drawing problems, the lines starting with `GL` near the top of a `play-` log name your graphics driver, its depth and stencil bits, the texture and drawing formats the game uses and the first graphics error of each kind. They are written every time.
* **A change broke your save**: **Debug > Restore newest backup**, or pick an older backup from **Settings > Open save backups**.
* **The launcher is too big or small**: change **Launcher size** on the Settings page and restart the launcher.

## Where files are

All paths are next to the launcher.

* `workshop/themes`: your launcher themes. `workshop/shared`: files you made on the Workshop's Share page.
* `touchHLE_apps`: your games (IPA files).
* `touchHLE_sandbox/com.chillingo.spicepirateshd`: the save being played. The save file is in `Library/Preferences`. **Debug > Open save folder** opens it.
* `profiles/com.chillingo.spicepirateshd`: your other save profiles, one folder each.
* `save-backups`: backups made before every change.
* `logs`: one log per launch, and the last 5 crash reports.
* `touchHLE_server_assets`: recovered level and item downloads (you provide them).
* `touchHLE_art_2017`: the optional 2017 menu art (you provide it).
* `launcher_settings.txt`: the launcher's settings and colours.
* `launcher_news.json`: the last news and which posts you have opened.
* `launcher_workshop.json`: the last Workshop catalogue, what you added from it and your last theme.
* `custom_levels`: the levels you made or added, one `.spicelevel` file each.
* `fake_friends.txt`: the fake friends you edited.
* `launcher_update.txt`: the update options and when it last looked.
* `launcher-update`: only there during an update and until the second start after it.
