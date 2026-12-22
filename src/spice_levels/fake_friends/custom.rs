//! Fake friends edited by the player (launcher: Debug > Fake friends > Edit
//! friends). They live in a small text file in the launcher's folder, which
//! the game reads through TOUCHHLE_FAKE_FRIENDS_FILE. Both sides use this
//! module, so they agree on the format and the limits.
//!
//! The file is meant to survive hand editing: a line that makes no sense is
//! skipped, every number is brought into range, and ids are never read from
//! it (a stand-in friend always gets a stand-in id).

pub use super::{make, medals, Friend, Style, Tables, SKILLS};
use std::path::Path;

/// The file's name, in the launcher's folder.
pub const FILE: &str = "fake_friends.txt";
pub const MAX_FRIENDS: usize = 50;
pub const MAX_NAME: usize = 24;
pub const MAX_LEVEL: i32 = 999;
pub const MAX_STAT: u32 = 999_999_999;
pub const MAX_MEDAL: u32 = 99;
pub const MAX_SKILL: u32 = 10;
/// The profile counts tower tiers out of 54, and the first two always.
pub const TOWERS: (u32, u32) = (2, 54);
/// The profile counts beaten places out of 52.
pub const MAX_PLACES: u32 = 52;
/// Medals in 1.14, for when the save's own list is not known yet.
pub const MEDALS: usize = 78;
const MAX_FILE: u64 = 1024 * 1024;
/// Upgrades yard points needed for each skill level.
const SKILL_POINTS: [u32; 11] = [0, 1, 2, 4, 6, 9, 12, 15, 19, 24, 30];

/// One edited friend: what the friends lists and the profile show.
#[derive(Clone, Debug, PartialEq)]
pub struct Custom {
    pub name: String,
    pub level: i32,
    /// Kept inside the level's range.
    pub xp: u32,
    pub online: bool,
    /// (slot, item id), one per slot.
    pub dress: Vec<(i32, i32)>,
    pub towers_owned: u32,
    pub places: u32,
    pub built: u32,
    pub killed: u32,
    pub spent: u32,
    /// (medal index, times earned)
    pub medals: Vec<(usize, u32)>,
    /// (skill, level)
    pub skills: Vec<(&'static str, u32)>,
}

impl Default for Custom {
    fn default() -> Self {
        Custom {
            name: "Friend".into(),
            level: 1,
            xp: 0,
            online: true,
            dress: vec![],
            towers_owned: TOWERS.0,
            places: 0,
            built: 0,
            killed: 0,
            spent: 0,
            medals: vec![],
            skills: vec![],
        }
    }
}

pub fn xp_for_level(level: i32) -> u32 {
    super::super::xp_for_level(level) as u32
}

pub fn level_for_xp(xp: u32) -> i32 {
    (1..MAX_LEVEL)
        .find(|&n| xp < xp_for_level(n + 1))
        .unwrap_or(MAX_LEVEL)
}

pub fn rank(level: i32) -> &'static str {
    super::super::rank_for_level(level).0
}

/// A name that is safe to show: no control or text-direction characters, at
/// most MAX_NAME characters. None if nothing is left.
pub fn clean_name(s: &str) -> Option<String> {
    let s: String = s
        .chars()
        .filter(|&c| {
            !c.is_control()
                && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                    | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fffd}')
        })
        .collect();
    let s: String = s.trim().chars().take(MAX_NAME).collect();
    let s = s.trim_end();
    (!s.is_empty()).then(|| s.to_string())
}

impl Custom {
    pub fn set_level(&mut self, level: i32) {
        self.level = level.clamp(1, MAX_LEVEL);
        self.xp = xp_for_level(self.level);
    }

    pub fn set_xp(&mut self, xp: u32) {
        self.xp = xp.min(xp_for_level(MAX_LEVEL + 1) - 1);
        self.level = level_for_xp(self.xp);
    }

    pub fn item(&self, slot: i32) -> Option<i32> {
        self.dress.iter().find(|d| d.0 == slot).map(|d| d.1)
    }

    pub fn set_item(&mut self, slot: i32, item: Option<i32>) {
        self.dress.retain(|d| d.0 != slot);
        if let Some(item) = item {
            self.dress.push((slot, item));
            self.dress.sort();
        }
    }

    pub fn medal(&self, i: usize) -> u32 {
        self.medals.iter().find(|m| m.0 == i).map_or(0, |m| m.1)
    }

    pub fn set_medal(&mut self, i: usize, times: u32) {
        self.medals.retain(|m| m.0 != i);
        if times > 0 {
            self.medals.push((i, times.min(MAX_MEDAL)));
            self.medals.sort();
        }
    }

    pub fn skill(&self, key: &str) -> u32 {
        self.skills.iter().find(|s| s.0 == key).map_or(0, |s| s.1)
    }

    /// Unknown skills are ignored.
    pub fn set_skill(&mut self, key: &str, level: u32) {
        let Some(key) = SKILLS.iter().find(|k| **k == key) else {
            return;
        };
        self.skills.retain(|s| s.0 != *key);
        if level > 0 {
            self.skills.push((key, level.min(MAX_SKILL)));
            self.skills.sort();
        }
    }

    /// Every stat at its highest. Name, outfit and online stay.
    pub fn max(&mut self, t: &Tables) {
        self.set_level(MAX_LEVEL);
        self.xp = xp_for_level(MAX_LEVEL + 1) - 1;
        self.towers_owned = TOWERS.1;
        self.places = MAX_PLACES;
        (self.built, self.killed, self.spent) = (MAX_STAT, MAX_STAT, MAX_STAT);
        let medals = if t.medals.is_empty() {
            MEDALS
        } else {
            t.medals.len()
        };
        self.medals = (0..medals).map(|i| (i, MAX_MEDAL)).collect();
        for k in SKILLS {
            self.set_skill(k, MAX_SKILL);
        }
    }

    /// Every stat at its lowest. Name, outfit and online stay.
    pub fn min(&mut self) {
        *self = Custom {
            name: std::mem::take(&mut self.name),
            online: self.online,
            dress: std::mem::take(&mut self.dress),
            ..Custom::default()
        };
    }

    /// New stats, outfit and online state, like a made-up friend's. The name
    /// stays.
    pub fn randomise(&mut self, seed: u64, t: &Tables) {
        let Some(f) = make(seed, 1, Style::Mixed, t).pop() else {
            return;
        };
        let mut new = Custom::from_friend(&f, t);
        new.name = std::mem::take(&mut self.name);
        // Made-up friends own no towers; give them a share like the levels.
        let share = f.progress * (0.8 + 0.4 * super::unit(f.star_seed) as f32);
        new.towers_owned = ((TOWERS.1 as f32 * share) as u32).clamp(TOWERS.0, TOWERS.1);
        if t.levels.is_empty() {
            new.places = ((MAX_PLACES as f32 * f.progress) as u32).min(MAX_PLACES);
        }
        if new.dress.is_empty() {
            // The outfit list is not known: keep what they wear.
            new.dress = std::mem::take(&mut self.dress);
        }
        *self = new;
    }

    /// A made-up friend as an edited one, showing the same things in game.
    pub fn from_friend(f: &Friend, t: &Tables) -> Custom {
        let beaten = (t.levels.len() as f32 * f.progress).round() as usize;
        let mut places: Vec<&str> = t.levels.iter().take(beaten).map(|l| l.2.as_str()).collect();
        places.sort();
        places.dedup();
        let mut c = Custom {
            name: clean_name(&f.name).unwrap_or_else(|| "Friend".into()),
            level: f.level,
            xp: f.xp,
            online: f.online,
            dress: f.dress.clone(),
            towers_owned: TOWERS.0,
            places: (places.len() as u32).min(MAX_PLACES),
            built: f.towers,
            killed: f.kills,
            spent: f.money,
            medals: f.medals.clone(),
            skills: vec![],
        };
        for &(k, points) in &f.upgrades {
            c.set_skill(
                k,
                SKILL_POINTS
                    .iter()
                    .filter(|&&p| p > 0 && p <= points)
                    .count() as u32,
            );
        }
        c
    }

    /// The friend the game shows. Outfit pieces and medals the game does not
    /// have are left out, and the pieces everyone wears are filled in.
    pub fn to_friend(&self, i: usize, t: &Tables) -> Friend {
        let mut dress = vec![];
        for (slot, ids) in &t.slots {
            match self.item(*slot).filter(|id| ids.contains(id)) {
                Some(id) => dress.push((*slot, id)),
                None if matches!(slot, 1 | 2) => dress.extend(ids.first().map(|&id| (*slot, id))),
                None => (),
            }
        }
        Friend {
            id: format!("{}edited-{i}", super::ID_PREFIX),
            name: self.name.clone(),
            level: self.level,
            xp: self.xp,
            online: self.online,
            dress,
            medals: self
                .medals
                .iter()
                .copied()
                .filter(|m| m.0 < t.medals.len())
                .collect(),
            progress: 0.0,
            star_rate: 0.0,
            star_seed: 0,
            wins: 0,
            career: vec![],
            towers: self.built,
            kills: self.killed,
            money: self.spent,
            upgrades: self
                .skills
                .iter()
                .map(|&(k, l)| (k, SKILL_POINTS[l.min(MAX_SKILL) as usize]))
                .collect(),
            counts: Some((self.towers_owned, self.places)),
        }
    }
}

/// A made-up name of a style that nobody in `taken` has.
pub fn random_name(seed: u64, style: Style, taken: &[String]) -> String {
    let mut name = String::new();
    for k in 0..50 {
        let f = make(seed.wrapping_add(k), 1, style, &Tables::default()).pop();
        name = f.map(|f| f.name).unwrap_or_default();
        if !taken.iter().any(|t| t.eq_ignore_ascii_case(&name)) {
            break;
        }
    }
    name
}

/// A whole number, brought into range. Out-of-range and fractional numbers
/// are fine; anything else is None.
fn number(v: &str, lo: u32, hi: u32) -> Option<u32> {
    let n: f64 = v.trim().parse().ok()?;
    (!n.is_nan()).then(|| n.clamp(lo as f64, hi as f64) as u32)
}

/// "a:1,b:2" as pairs.
fn pairs(v: &str) -> impl Iterator<Item = (&str, &str)> {
    v.split(',')
        .filter_map(|p| p.split_once(':'))
        .map(|(a, b)| (a.trim(), b.trim()))
}

pub fn parse(text: &str) -> Vec<Custom> {
    let mut out: Vec<Custom> = vec![];
    let mut xp = None;
    // XP only counts inside the friend's level.
    let settle = |f: Option<&mut Custom>, xp: &mut Option<u32>| {
        if let (Some(f), Some(xp)) = (f, xp.take()) {
            f.xp = xp.clamp(xp_for_level(f.level), xp_for_level(f.level + 1) - 1);
        }
    };
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.eq_ignore_ascii_case("[friend]") {
            settle(out.last_mut(), &mut xp);
            if out.len() == MAX_FRIENDS {
                return out;
            }
            out.push(Custom::default());
            continue;
        }
        let (Some(f), Some((k, v))) = (out.last_mut(), line.split_once('=')) else {
            continue;
        };
        let v = v.trim();
        match k.trim() {
            "name" => f.name = clean_name(v).unwrap_or_else(|| "Friend".into()),
            "level" => {
                if let Some(n) = number(v, 1, MAX_LEVEL as u32) {
                    f.set_level(n as i32);
                }
            }
            "xp" => xp = number(v, 0, u32::MAX),
            "online" => f.online = v == "1" || v.eq_ignore_ascii_case("true"),
            "towers_owned" => {
                f.towers_owned = number(v, TOWERS.0, TOWERS.1).unwrap_or(f.towers_owned)
            }
            "places" => f.places = number(v, 0, MAX_PLACES).unwrap_or(f.places),
            "built" => f.built = number(v, 0, MAX_STAT).unwrap_or(f.built),
            "killed" => f.killed = number(v, 0, MAX_STAT).unwrap_or(f.killed),
            "spent" => f.spent = number(v, 0, MAX_STAT).unwrap_or(f.spent),
            "outfit" => {
                for (slot, item) in pairs(v) {
                    if let (Ok(slot @ 0..=99), Ok(item @ 0..=9999)) = (slot.parse(), item.parse()) {
                        f.set_item(slot, Some(item));
                    }
                }
            }
            "medals" => {
                for (i, n) in pairs(v) {
                    if let (Ok(i @ 0..=999), Some(n)) = (i.parse(), number(n, 0, MAX_MEDAL)) {
                        f.set_medal(i, n);
                    }
                }
            }
            "skills" => {
                for (k, n) in pairs(v) {
                    if let Some(n) = number(n, 0, MAX_SKILL) {
                        f.set_skill(k, n);
                    }
                }
            }
            _ => (),
        }
    }
    settle(out.last_mut(), &mut xp);
    out
}

pub fn write(friends: &[Custom]) -> String {
    fn list<A: std::fmt::Display, B: std::fmt::Display>(v: &[(A, B)]) -> String {
        let v: Vec<String> = v.iter().map(|(a, b)| format!("{a}:{b}")).collect();
        v.join(",")
    }
    let mut s = "# Fake friends (edited by the launcher)\n".to_string();
    for f in friends {
        s += &format!(
            "\n[friend]\nname={}\nlevel={}\nxp={}\nonline={}\noutfit={}\ntowers_owned={}\nplaces={}\nbuilt={}\nkilled={}\nspent={}\nmedals={}\nskills={}\n",
            f.name,
            f.level,
            f.xp,
            f.online as u8,
            list(&f.dress),
            f.towers_owned,
            f.places,
            f.built,
            f.killed,
            f.spent,
            list(&f.medals),
            list(&f.skills),
        );
    }
    s
}

/// The friends in a file, or None if it can't be read (missing, not a file,
/// or far too big to be one of ours).
pub fn load(path: &Path) -> Option<Vec<Custom>> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    Some(parse(&String::from_utf8_lossy(&bytes)))
}

/// Writes the file through a temporary one, so a crash can't leave half.
pub fn save(path: &Path, friends: &[Custom]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, write(friends))?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tables() -> Tables {
        Tables {
            slots: vec![
                (1, (0..18).collect()),
                (2, (0..6).collect()),
                (10, (0..24).collect()),
            ],
            medals: super::super::medals::sample(),
            levels: (0..290)
                .map(|i| (i.to_string(), format!("t{i}"), (i / 5).to_string()))
                .collect(),
        }
    }

    #[test]
    fn file_round_trips() {
        let t = tables();
        let mut all: Vec<Custom> = make(3, 12, Style::Mixed, &t)
            .iter()
            .map(|f| Custom::from_friend(f, &t))
            .collect();
        all[0].max(&t);
        all[1].min();
        all[2].randomise(99, &t);
        all[3].name = "\u{416}\u{443}\u{43a} = \u{5bff}\u{53f8} #1".into();
        assert_eq!(parse(&write(&all)), all);
    }

    #[test]
    fn bad_files_are_tamed() {
        for junk in [
            "",
            "[friend",
            "name=x\nlevel=3",
            "\u{0}\u{1}\u{2}",
            "====\n:::,,,",
        ] {
            assert_eq!(parse(junk), vec![], "{junk:?}");
        }
        let f = &parse(
            "\u{feff}[FRIEND]\r\nname=\u{202e}evil\tname that goes on for ever and ever\r\n\
             level=-5\nlevel=1e99\nxp=-1\nbuilt=99999999999999999999\nkilled=NaN\nspent=abc\n\
             outfit=1:4,1:5,x:2,-3:1,2:99999999999,7\nmedals=0:500,5:0,99999:1,-1:2,3\n\
             skills=up_range:77,up_nothing:3,up_damage\ntowers_owned=0\nplaces=1000\nwhat=ever\n",
        )[0];
        assert_eq!(f.name, "evilname that goes on fo");
        assert_eq!((f.level, f.xp), (999, xp_for_level(999)));
        assert_eq!((f.built, f.killed, f.spent), (MAX_STAT, 0, 0));
        assert_eq!(f.dress, vec![(1, 5)]);
        assert_eq!(f.medals, vec![(0, MAX_MEDAL)]);
        assert_eq!(f.skills, vec![("up_range", MAX_SKILL)]);
        assert_eq!((f.towers_owned, f.places), (2, MAX_PLACES));
        assert_eq!(parse(&"[friend]\nname=\n".repeat(500)).len(), MAX_FRIENDS);
        assert_eq!(parse("[friend]\nname= \n")[0].name, "Friend");
        // XP belongs to the level, in either order.
        for s in ["[friend]\nxp=5\nlevel=20\n", "[friend]\nlevel=20\nxp=5\n"] {
            assert_eq!(parse(s)[0].xp, xp_for_level(20));
        }
        assert_eq!(load(Path::new("no/such/file")), None);
        assert_eq!(load(&std::env::temp_dir()), None);
    }

    #[test]
    fn level_and_xp_move_together() {
        let mut c = Custom::default();
        for level in [1, 2, 5, 36, 998, 999] {
            c.set_level(level);
            assert_eq!(level_for_xp(c.xp), level);
            c.set_xp(xp_for_level(level + 1) - 1);
            assert_eq!(c.level, level);
        }
        c.set_xp(u32::MAX);
        assert_eq!(c.level, MAX_LEVEL);
        assert_eq!(
            (rank(1), rank(6), rank(999)),
            ("cadet", "captain", "admiral")
        );
    }

    #[test]
    fn game_side_is_safe() {
        let t = tables();
        let mut c = Custom::default();
        c.max(&t);
        c.set_item(10, Some(500));
        c.set_item(77, Some(1));
        c.set_medal(900, 3);
        let f = c.to_friend(4, &t);
        assert!(f.id.starts_with(super::super::ID_PREFIX));
        // Body and eyes are always there; unknown pieces and medals are not.
        assert_eq!(f.dress, vec![(1, 0), (2, 0)]);
        assert_eq!(f.medals.len(), t.medals.len());
        assert!(f.upgrades.iter().all(|u| u.1 == 30));
        // No tables at all (a save that never loaded).
        let f = c.to_friend(0, &Tables::default());
        assert!(f.dress.is_empty() && f.medals.is_empty());
    }

    #[test]
    fn names_are_new() {
        let mut taken: Vec<String> = vec![];
        for i in 0..20 {
            let n = random_name(i * 1000, Style::First, &taken);
            assert!(!taken.contains(&n), "{n}");
            taken.push(n);
        }
    }
}
