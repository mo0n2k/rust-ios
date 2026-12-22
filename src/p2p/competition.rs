//! Competition rooms: every player has bases of their own, the bandits are
//! shared, and the last player standing wins.
//!
//! How the game plays it (from its code, and its own help text: the bandits
//! "will come to the closest and least protected base"):
//! - a player loses when all their bases are gone, and wins when everyone
//!   else's are (or when the waves run out);
//! - a bandit takes the cheapest way to any base (spawns have `target` 0).
//!   Each tile costs a step, and more in reach of a tower, by the tower's
//!   damage. So towers send bandits to the other players, as long as the
//!   bases are about as far from the spawns;
//! - a tile holds one base: a second one there is ignored, and its player
//!   has nothing to defend.
//!
//! The levels are single-player ones, many with a single base. The extra
//! bases go on tiles with a similar walk from the spawns, far enough apart
//! that a tower protects one base and not all of them.

use super::room::{int, json_list, Grid, GRID_KEY};
use serde_json::{json, Map, Value};

type Tile = (i64, i64);

fn tile(v: &Value) -> Tile {
    (int(&v["x"]), int(&v["y"]))
}

/// Tiles between two hexes, ignoring walls.
fn hexes(a: Tile, b: Tile) -> i64 {
    let axial = |(x, y): Tile| (x, y - (x - (x & 1)) / 2);
    let ((q, r), (s, t)) = (axial(a), axial(b));
    (q - s).abs().max((r - t).abs()).max((q + r - s - t).abs())
}

/// How many bandits the waves send from each spawn tile.
fn spawn_use(room: &Map<String, Value>) -> Vec<(Tile, i64)> {
    let spawns: Vec<Tile> = json_list(room.get("sources")).iter().map(tile).collect();
    let mut used = vec![0; spawns.len()];
    for wave in json_list(room.get("waves")) {
        let creeps = wave["creeps"].as_str().unwrap_or("").split(',');
        let sources = wave["sources"].as_str().unwrap_or("").split(',');
        for (_, s) in creeps.zip(sources).filter(|(c, _)| c.trim() != "-") {
            if let Some(n) = s.trim().parse::<usize>().ok().and_then(|i| used.get_mut(i)) {
                *n += 1;
            }
        }
    }
    let used = spawns.into_iter().zip(used);
    used.filter(|&(_, n)| n > 0).collect()
}

/// The average and shortest walk from the spawns to the nearest of `own`,
/// with the `others` (other players' bases) in the way.
fn route(grid: &Grid, own: &[Tile], others: &[Tile], spawns: &[(Tile, i64)]) -> Option<(f64, i64)> {
    let walks: Vec<_> = own.iter().map(|&b| grid.distances(b, others)).collect();
    let (mut sum, mut count, mut shortest) = (0, 0, i64::MAX);
    for &(spawn, n) in spawns {
        let d = walks.iter().filter_map(|w| w.get(&spawn)).min()?;
        sum += d * n;
        count += n;
        shortest = shortest.min(*d);
    }
    (count > 0).then(|| (sum as f64 / count as f64, shortest))
}

/// The average and shortest walk to each player's bases (`bases[i]` belongs
/// to player i % players), or None if someone's can't be reached.
pub fn routes(
    grid: &Grid,
    bases: &[Tile],
    players: usize,
    spawns: &[(Tile, i64)],
) -> Option<Vec<(f64, i64)>> {
    (0..players)
        .map(|p| {
            let (own, others): (Vec<_>, Vec<_>) = (0..bases.len()).partition(|i| i % players == p);
            let at = |list: Vec<usize>| list.into_iter().map(|i| bases[i]).collect::<Vec<_>>();
            route(grid, &at(own), &at(others), spawns)
        })
        .collect()
}

/// Whether nobody's route is much longer than another's: on average by a
/// quarter, or two steps on the maps where the bases are close to the
/// spawns; and from the closest spawn by half, or four steps.
pub fn fair(routes: &[(f64, i64)]) -> bool {
    let similar = |walks: &dyn Fn(&(f64, i64)) -> f64, times: f64, steps: f64| {
        let long = routes.iter().map(walks).fold(0.0, f64::max);
        let short = routes.iter().map(walks).fold(f64::MAX, f64::min);
        long <= short * times || long - short <= steps
    };
    similar(&|r| r.0, 1.25, 2.0) && similar(&|r| r.1 as f64, 1.5, 4.0)
}

/// One base for each player: `first`, and free tiles the bandits walk about
/// as far to, with about as much room for towers, and not side by side.
/// `spread` is how much being less than four tiles apart counts against a
/// tile.
fn place(
    grid: &Grid,
    first: Tile,
    players: usize,
    room: &Map<String, Value>,
    spread: i64,
) -> Option<Vec<Tile>> {
    let spawns = spawn_use(room);
    let all_spawns: Vec<Tile> = json_list(room.get("sources")).iter().map(tile).collect();
    let (walk, near) = route(grid, &[first], &[], &spawns)?;
    let space = grid.space(first) as f64;
    let from_spawns: Vec<_> = spawns
        .iter()
        .map(|&(s, n)| (grid.distances(s, &[]), n))
        .collect();
    let bandits: i64 = spawns.iter().map(|s| s.1).sum();
    // What each tile gives up compared with the first base.
    let mut spots: Vec<(f64, Tile)> = grid
        .distances(first, &[])
        .into_keys()
        .filter(|&t| t != first && grid.shown(t))
        .filter(|&t| all_spawns.iter().all(|&s| hexes(s, t) >= 2))
        .filter_map(|t| {
            let room = grid.space(t) as f64;
            let walks: Option<Vec<(i64, i64)>> = from_spawns
                .iter()
                .map(|(d, n)| d.get(&t).map(|d| (*d, *n)))
                .collect();
            let walks = walks?;
            let average = walks.iter().map(|(d, n)| d * n).sum::<i64>() as f64 / bandits as f64;
            let shortest = walks.iter().map(|w| w.0).min()?;
            (room >= space * 0.6).then(|| {
                let longer = 8.0 * (average - walk).abs();
                let closer = 4.0 * (shortest - near).abs() as f64;
                let cramped = 20.0 * (1.0 - room / space.max(1.0)).max(0.0);
                (longer + closer + cramped, t)
            })
        })
        .collect();
    // The same order on every run.
    spots.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut picked = vec![first];
    while picked.len() < players {
        let mut ranked: Vec<(f64, Tile)> = spots
            .iter()
            .filter_map(|&(cost, t)| {
                let apart = picked.iter().map(|&p| hexes(p, t)).min()?;
                // Closer than four tiles, most towers reach both bases.
                let own_ground = 3 * apart.min(8) + spread * apart.min(4);
                (apart >= 2).then(|| (cost - own_ground as f64, t))
            })
            .collect();
        ranked.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        // Bases block the way, so check that this one leaves everybody a
        // route, and no big detour.
        let next = ranked.into_iter().find(|&(_, t)| {
            let mut tiles = picked.clone();
            tiles.push(t);
            routes(grid, &tiles, tiles.len(), &spawns)
                .is_some_and(|r| r[..picked.len()].iter().all(|l| l.0 <= walk * 1.1 + 1.0))
        })?;
        picked.push(next.1);
    }
    Some(picked)
}

/// Makes a single-player level fair for `players`: as many bases for each,
/// with a similar walk for the bandits. The bases are left in turns (player
/// 1, 2, .. 1, 2, ..).
pub fn set_up(room: &mut Map<String, Value>, players: usize) {
    let mut bases = json_list(room.get("bases"));
    if players < 2 || bases.is_empty() {
        return;
    }
    let grid = room.get(GRID_KEY).and_then(Grid::from_value);
    // Everyone needs as many bases as the others.
    let dealt = bases.len() / players * players;
    if let Some(grid) = &grid {
        let own: Vec<Tile> = bases[..dealt].iter().map(tile).collect();
        let good =
            dealt > 0 && routes(grid, &own, players, &spawn_use(room)).is_some_and(|r| fair(&r));
        if !good {
            let spawns = spawn_use(room);
            let place = |spread| place(grid, tile(&bases[0]), players, room, spread);
            // Well apart if the routes stay similar; small maps with short
            // routes don't have the space.
            let apart = place(6).filter(|tiles| {
                routes(grid, tiles, players, &spawns).is_some_and(|r| fair(&r))
            });
            if let Some(tiles) = apart.or_else(|| place(0)) {
                bases = tiles
                    .into_iter()
                    .map(|(x, y)| {
                        let mut base = bases[0].clone();
                        base["x"] = json!(x.to_string());
                        base["y"] = json!(y.to_string());
                        base
                    })
                    .collect();
            }
        }
    }
    if bases.len() >= players {
        bases.truncate(bases.len() / players * players);
    }
    room.insert("bases".into(), Value::Array(bases));
}

/// Checks a finished room for the level-data test: what's unfair in it, and
/// the average and shortest walk to each player's bases.
#[cfg(test)]
pub fn check(room: &Value, grid: &Grid, players: usize) -> (Vec<String>, Vec<(f64, i64)>) {
    let mut notes = Vec::new();
    let spawns = spawn_use(room.as_object().unwrap());
    let owned = |p: usize, own: bool| -> Vec<Tile> {
        let bases = room["bases"].as_array().unwrap().iter();
        let bases = bases.filter(|b| (int(&b["player"]) == p as i64) == own);
        bases.map(tile).collect()
    };
    let mut walks = Vec::new();
    for p in 1..=players {
        match route(grid, &owned(p, true), &owned(p, false), &spawns) {
            Some(walk) => walks.push(walk),
            None => notes.push(format!("no way to player {p}'s bases")),
        }
        if owned(p, true).len() != owned(1, true).len() {
            notes.push(format!("player {p} has a different number of bases"));
        }
        if owned(p, true).iter().map(|&b| grid.space(b)).max() < Some(3) {
            notes.push(format!("no room for towers at player {p}'s bases"));
        }
    }
    if walks.len() == players && !fair(&walks) {
        notes.push(format!("routes differ a lot: {walks:.1?}"));
    }
    if room["sources"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| int(&s["target"]) != 0)
    {
        notes.push("bandits don't choose their base".into());
    }
    (notes, walks)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An open field with one wall, a spawn on the left and a base right.
    fn level() -> Map<String, Value> {
        let (w, h) = (15, 11);
        let walk: String = (0..w * h)
            .map(|i| {
                if i % w == 7 && (2..9).contains(&(i / w)) {
                    '0'
                } else {
                    '1'
                }
            })
            .collect();
        let grid = json!({"w": w, "h": h, "walk": walk});
        json!({
            "gametype": "2", GRID_KEY: grid,
            "bases": [{"x": "12", "y": "5", "hp": "100", "player": "1"}],
            "sources": [{"x": "1", "y": "5", "neutrality": "0", "target": "0"}],
            "waves": [{"creeps": "1,2,-,3", "sources": "0,0,0,0", "delay": 3000}],
        })
        .as_object()
        .unwrap()
        .clone()
    }

    #[test]
    fn hexes_count_tiles() {
        assert_eq!(hexes((3, 1), (4, 2)), 1);
        assert_eq!(hexes((0, 7), (1, 8)), 2);
        assert_eq!(hexes((2, 2), (2, 9)), 7);
    }

    #[test]
    fn everyone_gets_a_base() {
        for players in 2..=4 {
            let mut room = level();
            let grid = Grid::from_value(&room[GRID_KEY]).unwrap();
            set_up(&mut room, players);
            let bases: Vec<Tile> = room["bases"].as_array().unwrap().iter().map(tile).collect();
            assert_eq!(bases.len(), players);
            assert_eq!(bases[0], (12, 5));
            for (i, &a) in bases.iter().enumerate() {
                assert!(bases[..i].iter().all(|&b| hexes(a, b) >= 2), "{bases:?}");
            }
            let walks = routes(&grid, &bases, players, &[((1, 5), 1)]).unwrap();
            assert!(fair(&walks), "{walks:?}");
            // The bandits stay shared.
            assert_eq!(room["sources"], level()["sources"]);
            assert_eq!(room["waves"], level()["waves"]);
        }
    }

    #[test]
    fn spare_bases_are_left_out() {
        let mut room = level();
        room["bases"] =
            json!([{"x": "12", "y": "3"}, {"x": "12", "y": "5"}, {"x": "12", "y": "7"}]);
        set_up(&mut room, 2);
        let ys: Vec<i64> = room["bases"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| int(&b["y"]))
            .collect();
        assert_eq!(ys, [3, 5]);
    }
}
