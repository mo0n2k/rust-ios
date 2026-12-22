# Multiplayer compatibility

What has been checked, and how. "Live" means real matches between several copies of the game on one Windows PC. Nothing here covers games over the Internet, packet loss, or players on different operating systems.

Last updated 2026-12-21.

## By player count

| Players | Status |
| --- | --- |
| 2 | Tested live in Cooperative, Competition and Camps |
| 3 | Tested live in all three modes |
| 4 | Tested live in Camps (Buenos Aires Airport): 0 desyncs, 0 missed snapshots |
| 5 to 8 | Untested, but highly likely to work. The data check below covers them |

## What stays in sync

| | 2 players | 3 or 4 players |
| --- | --- | --- |
| Towers, upgrades, selling | Yes | Yes |
| Waves, base damage, end screens | Yes | Yes |
| Chat | Yes | Yes (3 players) |
| Spells | Yes (all four) | Not tested: the test saves had no charges |
| A player leaving mid-match | Yes | Yes, the others play on |
| Lobby with an empty slot (player 2 leaves, 1 and 3 start) | n/a | Yes |

## Live matches

| Config | Map | Mode | Players | Result |
| --- | --- | --- | --- | --- |
| 11 | 300 Desert Freighter | Cooperative | 2 | Pass |
| 12 | 300 Desert Freighter | Camps | 2 | Pass (1 HP bases in beta 1) |
| 9 | 300 Desert Freighter | Competition | 2 | Pass both ways: the better defended player wins, host or guest (the host always won before the fix) |
| 106 | 800 Highway | Competition | 2 | Pass both ways |
| 85 | 717 Aircraft Boneyard | Competition | 2 | Pass both ways |
| 89 | 609 Silver Mine | Competition | 2 | Pass both ways |
| 89 | 609 Silver Mine | Competition | 3 | Pass: the bandits moved on when the host fell, and the best defended guest won |
| 118 | 805 Parking | Cooperative | 2 | Pass (1 HP bases in beta 1) |
| 76 | 805 Parking | Competition | 2 | Pass (1 HP bases in beta 1). Not replayed since spare bases are left out |
| 87 | 717 Aircraft Boneyard | Cooperative | 2 | Pass |
| 56 | 500 Football (hard) | Competition | 3 | Pass. Not replayed since spare bases are left out |
| 91 | 609 | Cooperative | 3 | Pass, including a guest leaving |
| 107 | 800 | Camps | 3 | Pass, one guest without the map's files |
| 101 | 722 Buenos Aires Airport | Camps | 4 | Pass |
| 238 | 905 Pillar Garden | Camps | 2 | Pass (failed before the fixes) |
| 312 | 1007 The Arctic | Camps | 2 | Pass (end screens disagreed before the fixes) |
| 29 | 301 Containers | Camps | 2 | Pass |
| 176 | 804 Factory Backyard | Camps | 2 | Pass |
| 248 | 901 The Cave | Camps | 2 | Pass |
| 43 | 304 Athens | Camps | 2 | Pass |
| 111 | 802 Berlin Wall | Camps | 2 | Pass |
| 181 | 811 Concrete Jungle | Camps | 2 | Pass |
| 306 | 1004 Skate Track | Camps | 2 | Pass (the camps were one tile apart before the fixes) |
| 314 | 1008 Viking Surprise | Camps | 2 | Pass (the camps were side by side before the fixes) |
| 60 | 607 French Castle | Camps | 2 | Pass |
| 134 | 608 Castle Yard | Camps | 2 | Pass |
| 186 | 810 The Wall | Camps | 2 | Pass |
| 32 | 302 Sahara Desert | Camps | 2 | Pass |
| 296 | 903 Rocky Patches | Camps | 2 | Pass |
| 159 | 720 Barricade | Camps | 2 | Pass |
| 114 | 611 Chess | Camps | 2 | Pass |
| 37 | 303 The Head | Camps | 2 | Pass (the camps are close, so matches are short) |
| 83 | 606 Hello Mario | Camps | 2 | Pass |
| 155 | 719 Urban Portals | Camps | 2 | Pass |
| 317 | 1010 Fracture | Camps | 2 | Pass |
| 316 | 1009 Frozen Path | Camps | 2 | Pass |
| 304 | 1003 Ice Trap | Camps | 2 | Pass |
| 88 | 717 Aircraft Boneyard | Camps | 2 | Pass (the camps are close, so matches are short) |
| 302 | 907 Double Fence | Camps | 2 | Works, but both players are told they won if the bases fall at the same moment |

Any config not in this table has only had the data check.

## Data check of every level

Every multiplayer config in the game (146 on 56 maps) is built for each player count it allows, 276 setups in all, and checked against the map: every player has a base, every spawn is on a tile bandits can walk on, no spawn sits on a base, no two camps are side by side, every wave uses a spawn that exists, and no base starts almost dead.

For Competition it also checks that no two bases share a tile, that everyone has as many bases as the others with a way in and room for towers, and that nobody's route is much longer, on average or from the closest spawn. It prints the average and shortest walk to each player's bases.

- Before the fixes: 61 setups had problems.
- Before the Competition fix: 65 of the 95 Competition setups had several players on one tile.
- Now: 3, all the same thing. Map 802 (Berlin Wall) has its base on a blocked tile in the game's own data. It played fine live.

This finds broken setups. It does not prove a map plays well.

To run it, export the game's own data from a save and the level files to JSON (`configs`, `offlineConfigs`, and `grids` with `w`, `h` and `cells`, one `[walkable, buildable, p]` per tile, row by row, with an optional fourth number that is 0 for tiles outside the picture). Never commit that file. Then:

```
MP_LEVELS=target/mp-compat/levels.json cargo test --release --lib catalogue -- --ignored --nocapture
```

Set `MP_DUMP=<file>` to also write every room to a file, to compare two builds.

## How Competition works

From the game's code and its own help text:

- The bandits are shared. Each takes the cheapest way to any base, and tiles in reach of a tower cost more. So they go for the closest, least protected base, and towers send them to the other players.
- You lose when all your bases are gone, and win when you are the last one left (or when the waves run out).
- A tile holds one base. A second one there is ignored, so its player has nothing to defend.

The extra bases go on tiles about as far from the spawns as the first one, and apart from each other. When two bases are equally protected the bandits still pick one, so players take turns having each base from match to match.

## Bugs found and fixed

| Problem | Fix |
| --- | --- |
| A guest who joined from another location than the host's loaded forever | The host's level files are unpacked before the match |
| Camps spawns inside trees and walls; one side's bandits never moved | Spawns use the map's real hexes and walkable tiles |
| Camps with more players than bases used one shared spawn | Extra camps get a reachable tile, far from the others |
| With several bases each, one player saw "You failed!" while still having a base | One camp per player |
| Camps one tile apart, so matches ended at once | Close camps move to an entrance or a free tile |
| A guest kept a tower the host didn't have; 50 repairs didn't remove it | Repairs now remove extra towers and place missing ones |
| A third player was told the game was full before a level was picked | Up to 8 can connect first |
| Someone could end up without a base after a player left the lobby | Bases go to the slots that are filled |
| Desert Freighter and Parking used the Sudden Death level, with 1 HP bases (beta 1 only) | Always the normal level; only its missing spawns come from another one |
| Competition with fewer bases than players put them all on one tile, so the host always won | Everyone gets as many bases, on their own tiles, with a similar route |
| Two "missed snapshots" at every start | The game ignores requests while loading; counting starts when it is ready |

## Known issues

- Joining from the launcher walks through the menus by tapping, and doesn't always reach the lobby. Then open the same mode by hand.
- A player refused because the level is full shows on the host as "left the game".
- If both bases fall at the same moment, both players are told they won.
- The tower repair passed its unit test, but the original stray tower couldn't be reproduced live.
