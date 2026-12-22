/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! What each tower has done (`TOUCHHLE_TOWER_STATS=1`): damage per second,
//! damage and kills of the selected tower, and all towers while the level is
//! paused and once it is over.
//!
//! All damage goes through CCreep::DoDamage. Everything a tower does, with
//! its missiles, lightning and acid, happens inside its own CTower::Update,
//! so the tower being updated is the one that did it. Mines and magic are not
//! part of a tower; the place DoDamage was called from tells them apart. Two
//! small pieces of code in front of those functions write every hit to a list
//! in the game's memory, which [update] empties each frame.

use super::{on, panel, swap_code, text_size, thousands, Picture, ROOM_CLOCK, ROOM_END};
use crate::hotkeys::{self, read_u32};
use crate::mem::{ConstPtr, MutPtr};
use crate::Environment;
use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

/// CCreep::DoDamage(int player, float damage, bool, int) and
/// CTower::Update(float, bool). Both start with the same three instructions.
const DO_DAMAGE: u32 = 0x7a62c;
const TOWER_UPDATE: u32 = 0xe53b4;
const START: [u16; 4] = [0xb5f0, 0xaf03, 0xe92d, 0x0d00];
/// Where mines and magic call DoDamage from (the return addresses).
const FROM_OTHERS: [u32; 2] = [0x9b1a8, 0xe49f8];

/// CTower: its cell, player and CTowerRes, which has the name (std::string).
const TOWER_CELL: u32 = 0x44;
const TOWER_PLAYER: u32 = 0x58;
const TOWER_TYPE: u32 = 0xf0;
const TYPE_NAME: u32 = 0x74;
/// CRoom: the number of the player at this computer.
const ROOM_PLAYER: u32 = 0x2e0;

/// The list: how many hits, the tower being updated, then from [HITS] on
/// [HIT_SIZE] bytes each.
const HITS: u32 = 0x20;
const HIT_SIZE: u32 = 32;
const MOST_HITS: u32 = 2048;

/// Damage per second is over this many seconds of the level's clock.
const DPS_SECONDS: u32 = 10;
const ROWS: usize = 12;

#[derive(Clone, Copy, Debug)]
struct Hit {
    tower: u32,
    health: f32,
    damage: f32,
    from: u32,
    state: u32,
}

impl Hit {
    /// The health it took and whether it killed. A dying enemy takes nothing.
    fn effect(&self) -> (f32, bool) {
        if matches!(self.state, 2 | 3) || self.health.is_nan() || self.damage.is_nan() {
            return (0.0, false);
        }
        let took = self.damage.min(self.health).max(0.0);
        (took, self.damage >= self.health)
    }

    fn by_others(&self) -> bool {
        FROM_OTHERS.contains(&(self.from & !1))
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Built {
    tower: u32,
    cell: (u32, u32),
    mine: bool,
    name: String,
}

#[derive(Default)]
struct Score {
    damage: f64,
    kills: u32,
    /// (second of the level's clock, damage)
    recent: VecDeque<(u32, f32)>,
    /// When it first did something.
    since: Option<u32>,
}

impl Score {
    fn add(&mut self, took: f32, killed: bool, second: u32) {
        self.damage += f64::from(took);
        self.kills += u32::from(killed);
        if took > 0.0 {
            self.since.get_or_insert(second);
            match self.recent.back_mut() {
                Some(b) if b.0 == second => b.1 += took,
                _ => self.recent.push_back((second, took)),
            }
        }
        while self
            .recent
            .front()
            .is_some_and(|b| b.0 + DPS_SECONDS <= second)
        {
            self.recent.pop_front();
        }
    }

    fn dps(&self, second: u32) -> f32 {
        let Some(since) = self.since else {
            return 0.0;
        };
        let sum: f32 = self
            .recent
            .iter()
            .filter(|b| b.0 + DPS_SECONDS > second)
            .map(|b| b.1)
            .sum();
        sum / (second.saturating_sub(since) + 1).min(DPS_SECONDS) as f32
    }
}

struct Row {
    built: Built,
    sold: bool,
    score: Score,
}

/// One level.
#[derive(Default)]
struct Tally {
    rows: Vec<Row>,
    others: Score,
}

impl Tally {
    /// The towers there are now. One that stands where another was in the
    /// same moment is an upgrade of it.
    fn towers(&mut self, now: Vec<Built>) {
        let mut gone = vec![];
        for (i, row) in self.rows.iter_mut().enumerate().filter(|(_, r)| !r.sold) {
            let still = |b: &Built| b.tower == row.built.tower && b.cell == row.built.cell;
            if !now.iter().any(still) {
                row.sold = true;
                gone.push(i);
            }
        }
        for b in now {
            let same = |r: &Row| r.built.tower == b.tower && !r.sold;
            let at = self.rows.iter().position(same).or_else(|| {
                let was = |&&i: &&usize| self.rows[i].sold && self.rows[i].built.cell == b.cell;
                gone.iter().find(was).copied()
            });
            match at {
                Some(i) => {
                    self.rows[i].built = b;
                    self.rows[i].sold = false;
                }
                None => self.rows.push(Row {
                    built: b,
                    sold: false,
                    score: Score::default(),
                }),
            }
        }
    }

    fn hits(&mut self, hits: &[Hit], second: u32) {
        for h in hits {
            let (took, killed) = h.effect();
            if h.by_others() {
                self.others.add(took, killed, second);
            } else if let Some(r) = self
                .rows
                .iter_mut()
                .rev()
                .find(|r| r.built.tower == h.tower)
            {
                r.score.add(took, killed, second);
            }
        }
    }

    /// The player's own towers, best first.
    fn summary(&self) -> Vec<(String, String)> {
        let line = |s: &Score| {
            let d = thousands(s.damage);
            match s.kills {
                1 => format!("{d} damage   1 kill"),
                n => format!("{d} damage   {n} kills"),
            }
        };
        let mut rows: Vec<&Row> = self.rows.iter().filter(|r| r.built.mine).collect();
        rows.sort_by(|a, b| b.score.damage.total_cmp(&a.score.damage));
        let mut out: Vec<_> = rows
            .iter()
            .take(ROWS)
            .map(|r| {
                let sold = if r.sold { " (sold)" } else { "" };
                (format!("{}{sold}", r.built.name), line(&r.score))
            })
            .collect();
        if rows.len() > ROWS {
            let mut rest = Score::default();
            for r in &rows[ROWS..] {
                rest.damage += r.score.damage;
                rest.kills += r.score.kills;
            }
            out.push((format!("{} more", rows.len() - ROWS), line(&rest)));
        }
        if self.others.damage > 0.0 {
            out.push(("Mines and magic".to_string(), line(&self.others)));
        }
        out
    }
}

/// What to show: a title and its rows.
type Text = (String, Vec<(String, String)>);

#[derive(Default)]
struct State {
    level: (u32, u32),
    tally: Tally,
    text: Option<Text>,
    /// The picture, with the view height and text it was made for.
    drawn: Option<(u32, Text, Picture)>,
}

static NOW: Mutex<Option<State>> = Mutex::new(None);
/// The list's address, or None if the game's code is not what it should be.
static LIST: OnceLock<Option<u32>> = OnceLock::new();

/// Words of code as they are in memory. `list` and the function to go on in
/// follow the instructions, where the "ldr" ones expect them.
fn damage_code(list: u32) -> Vec<u16> {
    let mut code = vec![
        0xb470, // push {r4, r5, r6}
        0x4c0d, // ldr r4, list
        0x6825, // ldr r5, [r4]           how many
        0x0aee, // lsrs r6, r5, #11       full?
        0xd10f, // bne done
        0x016e, // lsls r6, r5, #5
        0x1936, // adds r6, r6, r4
        0x3501, // adds r5, #1
        0x6025, // str r5, [r4]
        0x6865, // ldr r5, [r4, #4]       the tower
        0x6235, // str r5, [r6, #0x20]
        0xf8d0, 0x5140, // ldr.w r5, [r0, #0x140]  health
        0x6275, // str r5, [r6, #0x24]
        0x62b2, // str r2, [r6, #0x28]    damage
        0x4675, // mov r5, lr
        0x62f5, // str r5, [r6, #0x2c]
        0xf890, 0x5170, // ldrb.w r5, [r0, #0x170]  state
        0x6335, // str r5, [r6, #0x30]
        0xbf00, // nop, so that the words are at a multiple of 4
        0xbc70, // done: pop {r4, r5, r6}
    ];
    code.extend(START);
    code.extend([0xf8df, 0xf004]); // ldr.w pc, go_on
    words(&mut code, &[list, (DO_DAMAGE + 8) | 1]);
    code
}

fn update_code(list: u32) -> Vec<u16> {
    let mut code = vec![
        0xf8df, 0xc010, // ldr.w r12, list
        0xf8cc, 0x0004, // str.w r0, [r12, #4]
    ];
    code.extend(START);
    code.extend([0xf8df, 0xf004]); // ldr.w pc, go_on
    words(&mut code, &[list, (TOWER_UPDATE + 8) | 1]);
    code
}

fn words(code: &mut Vec<u16>, words: &[u32]) {
    for w in words {
        code.extend([*w as u16, (w >> 16) as u16]);
    }
}

/// Puts the code in the game, once.
fn install(env: &mut Environment) -> Option<u32> {
    for at in [DO_DAMAGE, TOWER_UPDATE] {
        let found = [0, 2, 4, 6].map(|i| env.mem.read(ConstPtr::<u16>::from_bits(at + i)));
        if found != START {
            log!("Spice Bandits tower stats: unexpected code, not on");
            return None;
        }
    }
    let list = env.mem.alloc(HITS + MOST_HITS * HIT_SIZE).to_bits();
    env.mem.write(MutPtr::<u32>::from_bits(list), 0);
    env.mem.write(MutPtr::<u32>::from_bits(list + 4), 0);
    for (at, code) in [
        (DO_DAMAGE, damage_code(list)),
        (TOWER_UPDATE, update_code(list)),
    ] {
        let size = 2 * code.len() as u32;
        let to = (env.mem.alloc(size + 4).to_bits() + 3) & !3;
        for (i, half) in code.into_iter().enumerate() {
            env.mem
                .write(MutPtr::<u16>::from_bits(to + 2 * i as u32), half);
        }
        env.cpu.invalidate_cache_range(to, size);
        let mut jump = vec![0xf8df, 0xf000]; // ldr.w pc, [pc]
        words(&mut jump, &[to | 1]);
        swap_code(env, at, &START, &jump);
    }
    log!("Spice Bandits tower stats: on");
    Some(list)
}

/// Takes the hits out of the list.
fn take_hits(env: &mut Environment, list: u32) -> Vec<Hit> {
    let count = read_u32(env, list).min(MOST_HITS);
    let hits = (0..count)
        .map(|i| list + HITS + i * HIT_SIZE)
        .map(|at| Hit {
            tower: read_u32(env, at),
            health: f32::from_bits(read_u32(env, at + 4)),
            damage: f32::from_bits(read_u32(env, at + 8)),
            from: read_u32(env, at + 12),
            state: read_u32(env, at + 16),
        })
        .collect();
    env.mem.write(MutPtr::<u32>::from_bits(list), 0);
    hits
}

fn built(env: &Environment, me: u32, tower: u32) -> Built {
    let kind = read_u32(env, tower + TOWER_TYPE);
    let name = read_u32(env, kind + TYPE_NAME);
    let name = if kind == 0 || name < 0x1000 {
        None
    } else {
        env.mem.cstr_at_utf8(ConstPtr::from_bits(name)).ok()
    };
    Built {
        tower,
        cell: (
            read_u32(env, tower + TOWER_CELL),
            read_u32(env, tower + TOWER_CELL + 4),
        ),
        mine: read_u32(env, tower + TOWER_PLAYER) == me,
        name: name
            .filter(|n| !n.is_empty())
            .unwrap_or("Tower")
            .to_string(),
    }
}

pub fn update(env: &mut Environment) {
    static ON: OnceLock<bool> = OnceLock::new();
    if !hotkeys::enabled() || !*ON.get_or_init(|| on("TOUCHHLE_TOWER_STATS")) {
        return;
    }
    let list = match LIST.get() {
        Some(l) => *l,
        None => {
            let l = install(env);
            *LIST.get_or_init(|| l)
        }
    };
    let Some(list) = list else {
        return;
    };
    let hits = take_hits(env, list);
    let mut guard = NOW.lock().unwrap();
    let Some(room) = hotkeys::open_room(env) else {
        *guard = None;
        return;
    };
    let clock = read_u32(env, room + ROOM_CLOCK);
    let st = guard.get_or_insert_with(State::default);
    if st.level.0 != room || clock < st.level.1 {
        *st = State::default();
    }
    st.level = (room, clock);
    let me = read_u32(env, room + ROOM_PLAYER);
    let over = read_u32(env, room + ROOM_END) != 0;
    // The towers may be cleared away once the level is over; keep them.
    if !over {
        let now = hotkeys::towers(env)
            .into_iter()
            .map(|t| built(env, me, t))
            .collect();
        st.tally.towers(now);
    }
    let second = clock / 1000;
    st.tally.hits(&hits, second);
    st.text = if over || hotkeys::pause_open(env, room) {
        let rows = st.tally.summary();
        (!rows.is_empty()).then(|| ("Towers".to_string(), rows))
    } else {
        hotkeys::selected(env, room).and_then(|(_, tower)| {
            let row = st
                .tally
                .rows
                .iter()
                .find(|r| r.built.tower == tower && !r.sold)?;
            let s = &row.score;
            let rows = [
                ("Damage per second", format!("{:.1}", s.dps(second))),
                ("Total damage", thousands(s.damage)),
                ("Kills", s.kills.to_string()),
            ];
            let rows = rows.map(|(n, v)| (n.to_string(), v)).to_vec();
            Some((row.built.name.clone(), rows))
        })
    };
}

pub fn pictures(view: (f32, f32), draw: &mut impl FnMut(&Picture, (f32, f32))) {
    let mut guard = NOW.lock().unwrap();
    let Some(st) = guard.as_mut() else {
        return;
    };
    let Some(text) = &st.text else {
        return;
    };
    let h = view.1 as u32;
    if st.drawn.as_ref().is_none_or(|d| d.0 != h || d.1 != *text) {
        let pic = panel(text_size(view), &text.0, &text.1);
        st.drawn = Some((h, text.clone(), pic));
    }
    // On the left, below the preview of the next waves.
    let pic = &st.drawn.as_ref().unwrap().2;
    draw(pic, (view.1 * 0.01, (view.1 * 0.24).round()));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tower(tower: u32, x: u32, name: &str) -> Built {
        Built {
            tower,
            cell: (x, 0),
            mine: true,
            name: name.to_string(),
        }
    }

    fn hit(tower: u32, health: f32, damage: f32) -> Hit {
        Hit {
            tower,
            health,
            damage,
            from: 0xded55,
            state: 1,
        }
    }

    #[test]
    fn hits_count_for_the_right_tower() {
        let mut t = Tally::default();
        t.towers(vec![tower(8, 1, "Gun"), tower(9, 2, "Nuke")]);
        let magic = Hit {
            from: FROM_OTHERS[1] | 1,
            ..hit(9, 50.0, 20.0)
        };
        let dying = Hit {
            state: 3,
            ..hit(8, -5.0, 10.0)
        };
        t.hits(&[hit(8, 100.0, 30.0), hit(8, 70.0, 500.0), magic, dying], 0);
        let s = &t.rows[0].score;
        assert_eq!((s.damage, s.kills), (100.0, 1));
        assert_eq!((t.rows[1].score.damage, t.others.damage), (0.0, 20.0));
    }

    #[test]
    fn upgrades_keep_the_score_and_sold_towers_stay() {
        let mut t = Tally::default();
        t.towers(vec![tower(8, 1, "Gun")]);
        t.hits(&[hit(8, 100.0, 30.0)], 0);
        t.towers(vec![tower(9, 1, "Better gun")]);
        assert_eq!(t.rows.len(), 1);
        t.towers(vec![]);
        // Another one later, at the same address.
        t.towers(vec![tower(9, 1, "Gun")]);
        t.hits(&[hit(9, 100.0, 5.0)], 0);
        let names: Vec<_> = t.summary().into_iter().map(|r| r.0).collect();
        assert_eq!(names, ["Better gun (sold)", "Gun"]);
        assert_eq!(t.rows[1].score.damage, 5.0);
    }

    #[test]
    fn dps_is_over_the_last_seconds() {
        let mut s = Score::default();
        s.add(100.0, false, 20);
        assert_eq!(s.dps(20), 100.0);
        assert_eq!(s.dps(24), 20.0);
        assert_eq!(s.dps(29), 10.0);
        assert_eq!(s.dps(30), 0.0);
        s.add(50.0, false, 40);
        assert_eq!((s.recent.len(), s.dps(40)), (1, 5.0));
    }

    /// Where a "ldr" instruction of Thumb code at a multiple of 4 reads.
    fn loads(code: &[u16], i: usize, offset: usize) -> u32 {
        let at = ((2 * i + 4) & !3) + offset;
        assert_eq!(at % 4, 0);
        u32::from(code[at / 2]) | u32::from(code[at / 2 + 1]) << 16
    }

    #[test]
    fn the_code_finds_its_words() {
        let c = damage_code(0x12345678);
        assert_eq!(loads(&c, 1, (c[1] & 0xff) as usize * 4), 0x12345678);
        let jump = c.len() - 6;
        assert_eq!(c[jump], 0xf8df);
        assert_eq!(
            loads(&c, jump, (c[jump + 1] & 0xfff) as usize),
            (DO_DAMAGE + 8) | 1
        );
        // "bne" goes to the pop.
        assert_eq!(c[4 + 2 + (c[4] & 0xff) as usize], 0xbc70);
        let c = update_code(0x12345678);
        assert_eq!(loads(&c, 0, (c[1] & 0xfff) as usize), 0x12345678);
        let jump = c.len() - 6;
        assert_eq!(
            loads(&c, jump, (c[jump + 1] & 0xfff) as usize),
            (TOWER_UPDATE + 8) | 1
        );
    }
}
