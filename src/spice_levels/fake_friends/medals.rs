//! Medals for made-up friends that fit the rest of their profile. First the
//! career counts the game itself keeps (wins per mode, towers per type, magic
//! used) are made from the friend's level, wins and towers. Then a friend has
//! a medal exactly when those counts reach it, so whoever has the medal for
//! 30 wins also has the one for 10.

use super::Rng;

/// What the game's own list (`tower_medals`) says about a medal.
#[derive(Clone, Debug, PartialEq)]
pub struct Medal {
    /// What it counts, such as "won_games_coop". Medals that share it are
    /// steps of one series.
    pub key: String,
    /// The count it takes.
    pub need: u32,
    /// 3 bronze, 2 silver, 1 gold, 0 for a medal without steps.
    pub grade: i32,
    /// Counts over all games, not within one.
    pub career: bool,
}

/// (count, share of the total, level it starts at)
type Share = (&'static str, f64, i32);

const MODES: [Share; 6] = [
    ("won_games_normal", 0.45, 1),
    ("won_games_sd", 0.2, 3),
    ("won_games_air", 0.15, 4),
    ("won_games_camps", 0.08, 6),
    ("won_games_coop", 0.07, 5),
    ("won_games_mp", 0.05, 5),
];
/// The rest of the towers are of types no medal counts.
const TOWERS: [Share; 6] = [
    ("built_mg", 0.35, 1),
    ("built_missiles", 0.2, 3),
    ("built_aa", 0.1, 4),
    ("built_acid", 0.12, 6),
    ("built_electricity", 0.12, 8),
    ("built_support", 0.06, 10),
];
/// Uses per win.
const MAGIC: [Share; 5] = [
    ("use_freeze", 0.6, 3),
    ("use_mines", 0.8, 5),
    ("use_actdef", 0.4, 8),
    ("use_lsd", 0.3, 12),
    ("use_teleport", 0.3, 15),
];
const ALL_MAGIC: &str = "use_total_magic";

pub type Counts = Vec<(&'static str, u32)>;

fn count(c: &Counts, key: &str) -> u32 {
    c.iter().find(|x| x.0 == key).map_or(0, |x| x.1)
}

/// The career counts behind a profile with this level, wins and towers.
pub(super) fn counts(r: &mut Rng, level: i32, wins: u32, towers: u32) -> Counts {
    let mut out: Counts = vec![];
    // Many never play with others.
    let social = r.f() < 0.6;
    let mut left = wins;
    for (key, share, from) in MODES.iter().skip(1) {
        let with_others = matches!(*key, "won_games_camps" | "won_games_coop" | "won_games_mp");
        let taste = 0.4 + 1.2 * r.f();
        let n = (wins as f64 * share * taste) as u32;
        if level >= *from && n > 0 && (social || !with_others) {
            out.push((key, n.min(left)));
            left -= n.min(left);
        }
    }
    out.push((MODES[0].0, left));
    let mut left = towers;
    for (key, share, from) in TOWERS {
        let n = ((towers as f64 * share * (0.5 + 0.9 * r.f())) as u32).min(left);
        if level >= from && n > 0 {
            out.push((key, n));
            left -= n;
        }
    }
    let mut magic = 0;
    for (key, share, from) in MAGIC {
        let n = (wins as f64 * share * 1.6 * r.f()) as u32;
        if level >= from && n > 0 {
            out.push((key, n));
            magic += n;
        }
    }
    if magic > 0 {
        out.push((ALL_MAGIC, magic));
    }
    out
}

/// The medals, as (index in the game's list, times earned).
pub(super) fn earned(r: &mut Rng, level: i32, c: &Counts, all: &[Medal]) -> Vec<(usize, u32)> {
    let skill = (level as f64 / 50.0 * (0.7 + 0.6 * r.f())).min(1.0);
    // The best single game, for the medals that look at one game.
    let mut best = |most: f64| (most * skill * (0.6 + 0.4 * r.f())) as u32;
    let (chain, top, money, early) = (10 + best(70.0), best(14.0), best(3000.0), best(12.0));
    let every_type = level >= 15 && TOWERS.iter().all(|t| count(c, t.0) > 0);
    let mut out = vec![];
    let mut done: Vec<&str> = vec![];
    for m in all {
        if done.contains(&m.key.as_str()) {
            continue;
        }
        done.push(&m.key);
        let secret = |r: &mut Rng, mode: &str| (count(c, mode) >= 3 && r.f() < 0.35 * skill) as u32;
        let have = match m.key.as_str() {
            "kills_row" => chain,
            "upgrade_top" => top,
            "money_left" => money,
            "won_all_early" => early,
            "won_sd_all_early" if early < 10 => 0,
            "used_magic" => count(c, ALL_MAGIC).min(1),
            "built_all" => every_type as u32,
            k if k.starts_with("won_sd_") => secret(r, "won_games_sd"),
            k if k.starts_with("won_normal_") => secret(r, "won_games_normal"),
            k if k.starts_with("won_air_") => secret(r, "won_games_air"),
            k => count(c, k),
        };
        let mut series: Vec<(usize, &Medal)> = all
            .iter()
            .enumerate()
            .filter(|(_, x)| x.key == m.key)
            .collect();
        series.sort_by_key(|(_, x)| -x.grade);
        // A step takes at least what the ones before it take: the game's
        // numbers for the mines medals are out of order.
        let mut need = 1;
        series.retain(|(_, x)| {
            need = need.max(x.need);
            have >= need
        });
        // Best first: an easier one was earned at least as often.
        let mut times = 1;
        for (i, x) in series.iter().rev() {
            if !x.career && r.f() < 0.3 {
                times += r.range(1, 2);
            }
            out.push((*i, times));
        }
    }
    out.sort();
    out
}

/// The game's list, for tests: key, then what each of its medals takes.
#[cfg(test)]
pub(super) fn sample() -> Vec<Medal> {
    let mut out = vec![];
    let mut add = |key: &str, needs: &[u32], career: bool| {
        for (i, &need) in needs.iter().enumerate() {
            let grade = if needs.len() == 3 { 3 - i as i32 } else { 1 };
            let key = key.to_string();
            out.push(Medal {
                key,
                need,
                grade,
                career,
            });
        }
    };
    add("kills_row", &[20, 40, 60], false);
    add("upgrade_top", &[3, 5, 10], false);
    add("money_left", &[500, 1000, 2000], false);
    add("won_all_early", &[5, 7, 10], false);
    add("used_magic", &[1], false);
    add("built_all", &[1], false);
    for (key, ..) in MODES {
        add(key, &[10, 30, 60], true);
    }
    for (key, ..) in TOWERS {
        add(key, &[50, 150, 300], true);
    }
    for (key, ..) in MAGIC {
        let needs = if key == "use_mines" {
            [5, 100, 50]
        } else {
            [5, 25, 50]
        };
        add(key, &needs, true);
    }
    add(ALL_MAGIC, &[50, 150, 300], true);
    for key in [
        "won_sd_all_early",
        "won_sd_only_mg",
        "won_sd_only_one_tower",
        "won_sd_without_mg",
        "won_normal_lvl_1",
        "won_normal_with_star",
        "won_normal_duke_nuke",
        "won_normal_3_gsuperguns",
        "won_normal_5_freeze",
        "won_air_without_aa_tower",
    ] {
        add(key, &[1], true);
    }
    // The game's list isn't sorted either.
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spice_levels::fake_friends::{make, Style, Tables};

    #[test]
    fn medals_fit_the_profile() {
        let all = sample();
        let t = Tables {
            medals: all.clone(),
            ..Default::default()
        };
        let (mut few, mut many) = (vec![], vec![]);
        for f in (0..100).flat_map(|seed| make(seed, 20, Style::Mixed, &t)) {
            let times = |i: usize| f.medals.iter().find(|m| m.0 == i).map_or(0, |m| m.1);
            for (i, m) in all.iter().enumerate() {
                for (k, lower) in all.iter().enumerate() {
                    if lower.key == m.key && lower.grade > m.grade {
                        assert!(times(k) >= times(i), "{} without the one before", m.key);
                    }
                }
                let counted = f.counts_of(&m.key);
                if m.career && !m.key.contains("_sd_") && counted > 0 {
                    assert!(times(i) == 0 || counted >= m.need, "{}", m.key);
                }
            }
            let sum = |start: &str| -> u32 {
                let of = f.career.iter().filter(|c| c.0.starts_with(start));
                of.map(|c| c.1).sum()
            };
            assert_eq!(sum("won_games_"), f.wins);
            assert!(sum("built_") <= f.towers);
            if f.level < 8 {
                few.push(f.medals.len());
            } else if f.level > 45 {
                many.push(f.medals.len());
            }
        }
        let mean = |v: &[usize]| v.iter().sum::<usize>() / v.len();
        assert!(mean(&few) < 15, "{}", mean(&few));
        assert!(mean(&many) > 35, "{}", mean(&many));
        assert!(mean(&many) < all.len());
    }
}
