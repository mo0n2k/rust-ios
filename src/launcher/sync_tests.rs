/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Save sync between made-up computers that share a temporary folder.

use super::*;

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let d = std::env::temp_dir().join(format!("rios-sync-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("cloud")).unwrap();
        Scratch(d)
    }
    fn cloud(&self) -> PathBuf {
        self.0.join("cloud")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Pc {
    base: PathBuf,
    cloud: PathBuf,
    state: State,
}

impl Pc {
    fn new(s: &Scratch, name: &str) -> Pc {
        let base = s.0.join(name);
        Pc {
            state: State::load(&base.join("save-sync"), name.into()),
            cloud: s.cloud(),
            base,
        }
    }
    fn sandbox(&self) -> PathBuf {
        self.base
            .join("touchHLE_sandbox/com.chillingo.spicepirateshd")
    }
    fn play(&self, xp: i64) {
        let (mut user, mut d) = (plist::Dictionary::new(), plist::Dictionary::new());
        user.insert("xppoints".into(), xp.into());
        user.insert("level".into(), (1 + xp / 10).into());
        d.insert("AnonymousUserData".into(), user.into());
        let p = crate::save::plist_path(&self.sandbox());
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        plist::Value::Dictionary(d).to_file_binary(p).unwrap();
        fs::write(self.sandbox().join("records.json"), format!("{xp}")).unwrap();
    }
    fn xp(&self) -> f64 {
        read_local(&self.sandbox()).unwrap().unwrap().summary.xp
    }
    fn look(&self) -> (Step, Versions, Scan, Option<Local>) {
        let scan = scan(&self.cloud, "Main", &self.state.device, 0);
        let local = read_local(&self.sandbox()).unwrap();
        let (step, v) = decide(local.as_ref(), &self.state.known("Main"), &scan.found);
        (step, v, scan, local)
    }
    fn step(&self) -> Step {
        self.look().0
    }
    /// One sync. `keep` answers a question: true keeps this computer's save.
    fn sync(&mut self, keep: Option<bool>) {
        for _ in 0..8 {
            let (step, versions, scan, local) = self.look();
            let backups = self.base.join("save-backups");
            let known = match step {
                Step::Nothing | Step::Same => return,
                Step::Send => {
                    self.state.check_device("Main", &versions, &scan.found);
                    let me = (self.state.device.as_str(), self.state.computer.as_str());
                    send(&self.cloud, "Main", me, local.unwrap(), versions).unwrap()
                }
                Step::Ask(i) if keep.expect("no question expected") => {
                    keep_other(&scan.found[i], &backups, "Main").unwrap();
                    settled(versions, &scan.found[i])
                }
                Step::Take(i) | Step::Ask(i) => {
                    let work = self.base.join("save-sync");
                    take(&scan.found[i], &self.sandbox(), &backups, &work).unwrap();
                    settled(versions, &scan.found[i])
                }
            };
            self.state.saves.insert("Main".into(), known);
        }
        panic!("the sync did not settle");
    }
    fn backed_up(&self) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(self.base.join("save-backups"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| fs::read_to_string(e.path().join("records.json")).ok())
            .collect();
        v.sort();
        v
    }
}

#[test]
fn a_save_goes_back_and_forth() {
    let s = Scratch::new("forth");
    let (mut a, mut b) = (Pc::new(&s, "PC"), Pc::new(&s, "Mac"));
    assert_eq!(a.step(), Step::Nothing);
    a.play(10);
    a.sync(None);
    assert_eq!(a.step(), Step::Same);
    b.sync(None);
    assert_eq!((b.xp(), b.step()), (10.0, Step::Same));
    for round in 2..5 {
        b.play(round * 10);
        b.sync(None);
        a.sync(None);
        assert_eq!(a.xp(), (round * 10) as f64);
        a.play(round * 10 + 5);
        a.sync(None);
        b.sync(None);
        assert_eq!(b.xp(), (round * 10 + 5) as f64);
    }
    // What was replaced is in the backups.
    assert_eq!(a.backed_up(), ["10", "25", "35"]);
    assert_eq!(b.backed_up(), ["20", "30", "40"]);
}

#[test]
fn both_played_asks_once_and_keeps_the_other() {
    for keep in [true, false] {
        let s = Scratch::new(if keep { "keep" } else { "take" });
        let (mut a, mut b) = (Pc::new(&s, "PC"), Pc::new(&s, "Mac"));
        a.play(10);
        a.sync(None);
        b.sync(None);
        a.play(20);
        b.play(30);
        a.sync(None);
        assert!(matches!(b.step(), Step::Ask(_)));
        b.sync(Some(keep));
        assert_eq!(b.xp(), if keep { 30.0 } else { 20.0 });
        assert!(b
            .backed_up()
            .contains(&if keep { "20" } else { "30" }.to_string()));
        // The answer counts on the other computer too.
        a.sync(None);
        assert_eq!((a.xp(), a.step()), (b.xp(), Step::Same));
        assert_eq!(b.step(), Step::Same);
    }
}

#[test]
fn the_first_sync_of_two_saves_asks() {
    let s = Scratch::new("first");
    let (mut a, mut b) = (Pc::new(&s, "PC"), Pc::new(&s, "Mac"));
    a.play(100);
    b.play(1);
    a.sync(None);
    assert!(matches!(b.step(), Step::Ask(_)));
    // Two copies of one save are no question.
    b.play(100);
    b.sync(None);
    assert_eq!((a.step(), b.step()), (Step::Same, Step::Same));
}

#[test]
fn less_progress_is_never_taken_silently() {
    let s = Scratch::new("less");
    let (mut a, mut b) = (Pc::new(&s, "PC"), Pc::new(&s, "Mac"));
    a.play(50);
    a.sync(None);
    b.sync(None);
    b.play(1); // An in-game reset, say.
    b.sync(None);
    assert!(matches!(a.step(), Step::Ask(_)));
    a.sync(Some(true));
    // And back again: the Mac is asked nothing, as 50 is more.
    b.sync(None);
    assert_eq!((a.xp(), b.xp()), (50.0, 50.0));
}

#[test]
fn an_old_folder_is_not_taken_for_new() {
    let s = Scratch::new("old");
    let (mut a, mut b) = (Pc::new(&s, "PC"), Pc::new(&s, "Mac"));
    a.play(10);
    a.sync(None);
    b.sync(None);
    let own = place(&s.cloud(), "Main").join(format!("{}.save", a.state.device));
    let old = fs::read(&own).unwrap();
    a.play(20);
    a.sync(None);
    b.sync(None);
    // The sync app brings back the file from before.
    fs::write(&own, old).unwrap();
    assert_eq!((a.step(), b.step()), (Step::Send, Step::Send));
    a.sync(None);
    assert_eq!((a.xp(), b.step()), (20.0, Step::Same));
    // The same when a backup is put back on purpose: it goes to the folder.
    a.play(10);
    assert_eq!(a.step(), Step::Send);
}

#[test]
fn a_new_folder_and_a_deleted_file_are_filled_again() {
    let s = Scratch::new("refill");
    let mut a = Pc::new(&s, "PC");
    a.play(10);
    a.sync(None);
    fs::remove_dir_all(s.cloud().join(FOLDER)).unwrap();
    assert_eq!(a.step(), Step::Send);
    a.sync(None);
    assert_eq!(a.step(), Step::Same);
    fs::remove_dir_all(s.cloud()).unwrap();
    assert!(a.look().2.problem.is_some(), "no folder");
    let local = read_local(&a.sandbox()).unwrap().unwrap();
    assert!(send(&s.cloud(), "Main", ("x", "x"), local, Versions::new()).is_err());
    assert!(!s.cloud().exists(), "a missing folder is not made up");
}

#[test]
fn half_synced_files_wait() {
    let s = Scratch::new("half");
    let (mut a, mut b) = (Pc::new(&s, "PC"), Pc::new(&s, "Mac"));
    a.play(10);
    a.sync(None);
    let own = place(&s.cloud(), "Main").join(format!("{}.save", a.state.device));
    let whole = fs::read(&own).unwrap();
    for n in [0, 20, whole.len() / 2, whole.len() - 1] {
        fs::write(&own, &whole[..n]).unwrap();
        let (_, _, scan, _) = b.look();
        assert!(scan.found.is_empty() && scan.problem.is_some(), "{n}");
        // The computer it belongs to writes it again.
        assert_eq!((a.step(), a.look().2.problem), (Step::Send, None));
    }
    let mut bad = whole.clone();
    *bad.last_mut().unwrap() ^= 1;
    fs::write(&own, bad).unwrap();
    assert!(b.look().2.problem.is_some());
    // One that is still being written, or waits in iCloud.
    fs::write(&own, &whole).unwrap();
    fs::write(own.with_extension("tmp"), "half").unwrap();
    assert!(b.look().2.problem.is_none());
    b.sync(None);
    assert_eq!(b.xp(), 10.0);
    let waiting = own.with_file_name(".abc.save.icloud");
    fs::write(waiting, "").unwrap();
    assert!(b.look().2.problem.is_some());
}

#[test]
fn a_copied_launcher_folder_is_another_computer() {
    let s = Scratch::new("copied");
    let mut a = Pc::new(&s, "PC");
    a.play(10);
    a.sync(None);
    let work = a.base.join("save-sync");
    a.state.save(&work).unwrap();
    assert_eq!(State::load(&work, "PC".into()), a.state);
    let moved = State::load(&work, "Laptop".into());
    assert_ne!(moved.device, a.state.device);
    assert_eq!(moved.saves, a.state.saves);

    // Should two have one id all the same, neither save is lost.
    let mut b = Pc::new(&s, "Mac");
    b.state.device = a.state.device.clone();
    b.state.saves = a.state.saves.clone();
    b.play(30);
    b.sync(None);
    a.play(20);
    assert!(matches!(a.step(), Step::Ask(_)));
    let (_, versions, scan, local) = a.look();
    a.state.check_device("Main", &versions, &scan.found);
    let me = (a.state.device.as_str(), "PC");
    send(&s.cloud(), "Main", me, local.unwrap(), versions).unwrap();
    assert_eq!(a.look().2.found.len(), 2);
}

#[test]
fn three_computers_settle() {
    let s = Scratch::new("three");
    let mut pcs = ["A", "B", "C"].map(|n| Pc::new(&s, n));
    pcs[0].play(10);
    for p in &mut pcs {
        p.sync(None);
    }
    for (i, p) in pcs.iter_mut().enumerate() {
        p.play(20 + i as i64);
    }
    // All send without having looked, as after a game.
    for p in &mut pcs {
        let (_, versions, _, local) = p.look();
        let me = (p.state.device.as_str(), "x");
        let known = send(
            &s.cloud(),
            "Main",
            me,
            local.unwrap(),
            p.state.known("Main").versions,
        );
        assert!(versions.len() == 1);
        p.state.saves.insert("Main".into(), known.unwrap());
    }
    pcs[1].sync(Some(true));
    pcs[0].sync(None);
    pcs[2].sync(Some(false));
    for p in &pcs {
        assert_eq!((p.xp(), p.step()), (21.0, Step::Same));
    }
}

#[test]
fn caches_stay_and_bad_paths_are_refused() {
    let s = Scratch::new("paths");
    let (mut a, mut b) = (Pc::new(&s, "PC"), Pc::new(&s, "Mac"));
    for (p, text) in [(&a, "pc"), (&b, "mac")] {
        fs::create_dir_all(p.sandbox().join("Library/Caches")).unwrap();
        fs::write(p.sandbox().join("Library/Caches/x"), text).unwrap();
    }
    a.play(10);
    a.sync(None);
    b.sync(None);
    let cache = fs::read_to_string(b.sandbox().join("Library/Caches/x"));
    assert_eq!((cache.unwrap().as_str(), b.step()), ("mac", Step::Same));
    for p in ["", "../x", "/x", "a/../../x", "C:/x", "a\\b", "C:x"] {
        assert!(safe(p).is_none(), "{p}");
    }
    assert!(safe("Library/Preferences/a.plist").is_some());
}

#[test]
fn the_game_open_elsewhere() {
    let s = Scratch::new("open");
    let now = unix(SystemTime::now());
    let playing = |me: &str, now| scan(&s.cloud(), "Main", me, now).playing;
    mark_playing(&s.cloud(), "Main", ("mac", "MacBook"), true);
    assert_eq!(playing("pc", now).as_deref(), Some("MacBook"));
    assert_eq!(playing("mac", now), None);
    assert_eq!(playing("pc", now + BEAT_LIFE + 60), None);
    mark_playing(&s.cloud(), "Main", ("mac", "MacBook"), false);
    assert_eq!(playing("pc", now), None);

    let work = s.0.join("work");
    fs::create_dir_all(&work).unwrap();
    assert!(!game_is_open(&work));
    let f = fs::File::create(lock_file(&work)).unwrap();
    assert!(!game_is_open(&work));
    f.lock().unwrap();
    assert!(game_is_open(&work));
    drop(f);
    assert!(!game_is_open(&work));
}
