/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Tests of the updater, against a release server on this computer. The
//! install tests use this system's own kind of download, so each system's
//! build tests its own.

use super::*;
use std::collections::{BTreeMap, HashMap};
use std::net::TcpListener;
use std::sync::atomic::AtomicUsize;

type Files = Vec<(String, Vec<u8>)>;

fn v(s: &str) -> Version {
    Version::parse(s).unwrap()
}

// ---------- versions and releases ----------

#[test]
fn versions_are_ordered() {
    let order = [
        "0.9.12",
        "1.0.0-alpha",
        "1.0.0-alpha.1",
        "1.0.0-beta",
        "1.0.0-beta.1",
        "1.0.0-beta.2",
        "1.0.0-beta.10",
        "1.0.0-rc.1",
        "1.0.0",
        "1.0.1-beta.1",
        "1.0.1",
        "1.2.0",
        "1.10.0",
        "2.0.0",
    ];
    for (i, a) in order.iter().enumerate() {
        for (j, b) in order.iter().enumerate() {
            assert_eq!(v(a).cmp(&v(b)), i.cmp(&j), "{a} and {b}");
        }
    }
    for bad in [
        "",
        "1",
        "1.0",
        "1.0.0.0",
        "1.0.0-",
        "1.0.0-beta..1",
        "1.0.0-beta.01",
        "01.0.0",
        "+1.0.0",
        "1.0.0/..",
        "1.0.0-a/b",
        "1.0.0-a b",
        "v1.0.0",
        "1.0.0+5",
    ] {
        assert_eq!(Version::parse(bad), None, "{bad}");
    }
    assert!(Version::parse(VERSION).is_some());
}

fn release(version: &str, extra: serde_json::Value) -> serde_json::Value {
    let ver = v(version);
    let mut assets = vec![serde_json::json!({"name": SUMS, "size": 500})];
    for t in ["Windows-x64", "macOS-arm64", "macOS-x64", "Linux-x64"] {
        assets.push(serde_json::json!({"name": file_name(&ver, t), "size": 1000}));
    }
    let mut r = serde_json::json!({
        "tag_name": format!("v{version}"), "draft": false, "prerelease": ver.is_beta(),
        "body": format!("Notes of {version}"), "assets": assets,
    });
    for (k, x) in extra.as_object().unwrap() {
        r[k] = x.clone();
    }
    r
}

#[test]
fn the_right_release_is_offered() {
    let none = || serde_json::json!({});
    let offered = |list: &[serde_json::Value], installed: &str, betas: bool| {
        let json = serde_json::Value::from(list.to_vec()).to_string();
        pick(&json, &v(installed), betas, Some("Linux-x64"))
            .unwrap()
            .map(|o| o.version.to_string())
    };
    let some = |s: &str| Some(s.to_string());
    let list = [
        release("1.0.0-beta.1", none()),
        release("1.1.0-beta.1", none()),
        release("1.0.0-beta.10", none()),
        release("1.0.0", none()),
        release("1.0.0-beta.2", none()),
    ];
    assert_eq!(offered(&list, "1.0.0-beta.1", true), some("1.1.0-beta.1"));
    assert_eq!(offered(&list[..1], "1.0.0-beta.1", true), None);
    assert_eq!(offered(&list, "0.9.0", false), some("1.0.0"));
    assert_eq!(offered(&list, "1.0.0", false), None);
    assert_eq!(offered(&list, "1.0.0", true), some("1.1.0-beta.1"));
    assert_eq!(offered(&list, "1.1.0-beta.1", true), None);
    assert_eq!(offered(&list, "3.0.0", true), None);
    // Drafts, releases still uploading, and tags that aren't versions.
    let odd = [
        release("2.0.0", serde_json::json!({"draft": true})),
        release("2.1.0", serde_json::json!({"assets": []})),
        release("2.2.0", serde_json::json!({"tag_name": "v2.2.0/../../x"})),
        release("2.3.0", serde_json::json!({"prerelease": true})),
    ];
    assert_eq!(offered(&odd, "1.0.0", false), None);
    assert!(pick("{\"message\": \"no\"}", &v("1.0.0"), true, None).is_err());
    // A system without a download still hears about it.
    let json = serde_json::Value::from(list.to_vec()).to_string();
    let o = pick(&json, &v("0.1.0"), false, None).unwrap().unwrap();
    assert_eq!((o.target, o.size), (None, 0));
    assert_eq!(
        o.page(),
        "https://github.com/mo0n2k/rust-ios/releases/tag/v1.0.0"
    );
}

#[test]
fn file_names_match_the_release_script() {
    for (os, arch, end) in [
        ("windows", "x86_64", "Windows-x64.zip"),
        ("macos", "aarch64", "macOS-arm64.zip"),
        ("macos", "x86_64", "macOS-x64.zip"),
        ("linux", "x86_64", "Linux-x64.tar.gz"),
    ] {
        let t = target_for(os, arch).unwrap();
        let file = format!("SpiceLauncher-v1.0.0-beta.1-{end}");
        assert_eq!(file_name(&v("1.0.0-beta.1"), t), file);
        assert!(include_str!("../../dev-scripts/package-release.sh").contains(t));
    }
    assert_eq!(target_for("linux", "aarch64"), None);
    assert_eq!(target_for("windows", "aarch64"), None);
}

#[test]
fn only_https_from_this_repo() {
    let s = Source::new();
    assert_eq!(
        s.file(&v("1.0.0"), SUMS),
        "https://github.com/mo0n2k/rust-ios/releases/download/v1.0.0/SHA256SUMS.txt"
    );
    let curl = s.curl();
    let args: Vec<_> = curl.get_args().map(|a| a.to_str().unwrap()).collect();
    assert_eq!(args[0], "-q");
    for (flag, value) in [
        ("--proto", "=https"),
        ("--proto-redir", "=https"),
        ("-A", "SpiceLauncher"),
    ] {
        let i = args.iter().position(|a| *a == flag).unwrap();
        assert_eq!(args[i + 1], value);
    }
    for ok in [
        "https://github.com/x",
        "https://api.github.com/x",
        "https://release-assets.githubusercontent.com/x?y=1",
    ] {
        assert!(s.allowed(ok), "{ok}");
    }
    for bad in [
        "",
        "http://github.com/x",
        "https://example.com/github.com",
        "https://github.com.example.com/",
        "https://github.com@example.com/",
        "https://evilgithubusercontent.com/",
        "https://example.com?.githubusercontent.com",
    ] {
        assert!(!s.allowed(bad), "{bad}");
    }
}

// ---------- checksums ----------

#[test]
fn sha256_known_answers() {
    let of = |b: &[u8]| sha256(b).unwrap();
    assert_eq!(
        of(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        of(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        of(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    // Exactly one read, and several.
    assert_eq!(
        of(&[0; 65536]),
        "de2f256064a0af797747c2b97505dc0b9f3df0de4f489eac731c23ae9ca9cc31"
    );
    assert_eq!(
        of(&vec![b'a'; 1_000_000]),
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );
}

#[test]
fn the_checksum_list_is_read_strictly() {
    let h = "AB".repeat(32);
    let low = Some("ab".repeat(32));
    let find = |sums: String| listed_sum(&sums, "a.zip");
    assert_eq!(find(format!("{h}  a.zip\n{h}  b.zip\n")), low);
    assert_eq!(find(format!("{h} *a.zip\r\n")), low);
    assert_eq!(find(format!("{h}  aa.zip\n")), None);
    assert_eq!(find(format!("{h}  a.zip\n{h}  a.zip\n")), None);
    assert_eq!(find("abc  a.zip\n".into()), None);
    assert_eq!(find(format!("{}  a.zip\n", "zz".repeat(32))), None);
    assert_eq!(find(String::new()), None);
}

// ---------- unpacking ----------

#[test]
fn paths_stay_inside() {
    assert_eq!(inside("R/", "R"), Some(""));
    assert_eq!(inside("R/licenses/", "R"), Some("licenses"));
    assert_eq!(inside("R/licenses/a.txt", "R"), Some("licenses/a.txt"));
    for bad in [
        "x",
        "/R/x",
        "../x",
        "R2/x",
        "R/../x",
        "R/a/../../x",
        "R/./x",
        "R//x",
        "R//",
        "R/a\\..\\x",
        "R/C:/x",
        "R/C:x",
        "R/a.txt:s",
        "R/a.",
        "R/a ",
        "R/a\0b",
        "R/a\n",
    ] {
        assert_eq!(inside(bad, "R"), None, "{bad:?}");
    }
}

#[test]
fn player_files_are_never_expected() {
    for t in ["Windows-x64", "macOS-arm64", "Linux-x64"] {
        for f in [
            "",
            "launcher_settings.txt",
            "launcher_assets.txt",
            "launcher_update.txt",
            "touchHLE_options.txt",
            "touchHLE_sandbox/x",
            "touchHLE_apps/x.ipa",
            "touchHLE_server_assets/tditems/x",
            "touchHLE_art_2017/x",
            "profiles/x/y",
            "profile_pictures/x.png",
            "save-backups/x",
            "logs/x.log",
            "launcher-update/state.txt",
            "licenses/a/b",
            "extra.txt",
        ] {
            assert!(!expected(f, t), "{t}: {f}");
        }
        assert!(expected("INSTALL.txt", t) && expected("licenses/MPL-2.0.txt", t));
    }
    assert!(expected("touchHLE.exe", "Windows-x64") && !expected("touchHLE.exe", "Linux-x64"));
    assert!(expected("touchHLE", "Linux-x64") && !expected("touchHLE", "macOS-x64"));
    assert!(expected(
        "Spice Launcher.app/Contents/Info.plist",
        "macOS-x64"
    ));
}

/// The files of a small release for `target`, without the outer folder.
fn release_files(target: &str, tag: &str) -> Files {
    let (bin, res) = if target.starts_with("macOS") {
        (
            format!("{APP}/Contents/MacOS/"),
            format!("{APP}/Contents/Resources/"),
        )
    } else {
        Default::default()
    };
    let mut files = vec![
        // First in the archive, but installed last.
        format!("{bin}{}", exe("touchHLE-launcher", target)),
        format!("{bin}{}", exe("touchHLE", target)),
        format!("{res}touchHLE_default_options.txt"),
        format!("{res}touchHLE_fonts/Inter.ttf"),
        format!("{res}touchHLE_dylibs/libz.1.2.3.dylib"),
        "INSTALL.txt".into(),
        "licenses/MPL-2.0.txt".into(),
    ];
    if !bin.is_empty() {
        files.push(format!("{APP}/Contents/Info.plist"));
    }
    files
        .into_iter()
        .map(|f| {
            let data = format!("{tag} {f} ").repeat(50).into_bytes();
            (f, data)
        })
        .collect()
}

fn tar_entry(name: &str, data: &[u8], kind: u8, mode: u32) -> Vec<u8> {
    let mut h = [0u8; 512];
    h[..name.len()].copy_from_slice(name.as_bytes());
    h[100..107].copy_from_slice(format!("{mode:07o}").as_bytes());
    h[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
    h[148..156].fill(b' ');
    h[156] = kind;
    h[257..265].copy_from_slice(b"ustar  \0");
    let sum: u32 = h.iter().map(|b| u32::from(*b)).sum();
    h[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
    let mut out = h.to_vec();
    out.extend(data);
    out.resize(out.len().next_multiple_of(512), 0);
    out
}

/// Packs files the way package-release.sh does. The names are full paths.
fn pack(target: &str, files: &Files) -> Vec<u8> {
    let top = files[0].0.split('/').next().unwrap();
    if target.starts_with("Linux") {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&tar_entry(&format!("{top}/"), b"", b'5', 0o755))
            .unwrap();
        for (name, data) in files {
            gz.write_all(&tar_entry(name, data, b'0', 0o644)).unwrap();
        }
        gz.write_all(&[0; 1024]).unwrap();
        return gz.finish().unwrap();
    }
    let mut z = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
    let options = zip::write::FileOptions::default();
    z.add_directory(top, options).unwrap();
    for (name, data) in files {
        z.start_file(name, options).unwrap();
        z.write_all(data).unwrap();
    }
    z.finish().unwrap().into_inner()
}

fn in_folder(target: &str, version: &str, files: Files) -> Files {
    let folder = folder_name(&v(version), target);
    files
        .into_iter()
        .map(|(f, d)| (format!("{folder}/{f}"), d))
        .collect()
}

/// A folder of its own for one test, removed afterwards.
struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Scratch {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Relaxed);
        let dir = std::env::temp_dir().join(format!("updater-test-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn every_systems_archive_unpacks_on_every_system() {
    for t in ["Windows-x64", "macOS-arm64", "Linux-x64"] {
        let s = Scratch::new();
        let files = release_files(t, "new");
        let file = s.0.join("download");
        fs::write(&file, pack(t, &in_folder(t, "1.0.0", files.clone()))).unwrap();
        let got = unpack(&file, &v("1.0.0"), t, &s.0.join("new")).unwrap();
        assert_eq!(got.len(), files.len());
        for (f, d) in &files {
            assert_eq!(&fs::read(s.0.join("new").join(f)).unwrap(), d, "{f}");
        }
        #[cfg(unix)]
        for (f, _) in &files {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(s.0.join("new").join(f)).unwrap().permissions();
            let program = f.ends_with("touchHLE") || f.ends_with("touchHLE-launcher");
            let want = if program { 0o755 } else { 0o644 };
            assert_eq!(mode.mode() & 0o777, want, "{f}");
        }
        // The same files under another version's name are refused.
        assert!(unpack(&file, &v("1.0.1"), t, &s.0.join("other")).is_err());
    }
}

#[test]
fn broken_and_odd_archives_are_refused() {
    let refuse = |t: &str, data: &[u8], why: &str| {
        let s = Scratch::new();
        let file = s.0.join("download");
        fs::write(&file, data).unwrap();
        let e = unpack(&file, &v("1.0.0"), t, &s.0.join("a/b/new")).unwrap_err();
        assert!(e.contains(why), "{t}: {e} (expected {why})");
        assert!(!there(&s.0.join("evil.txt")) && !there(&s.0.join("a/evil.txt")));
        assert!(!there(&s.0.join("a/b/evil.txt")));
    };
    for t in ["Windows-x64", "macOS-arm64", "Linux-x64"] {
        let good = in_folder(t, "1.0.0", release_files(t, "new"));
        let folder = folder_name(&v("1.0.0"), t);
        for (name, why) in [
            ("../evil.txt", "bad path"),
            ("../../evil.txt", "bad path"),
            ("licenses/../../evil.txt", "bad path"),
            ("licenses\\..\\..\\evil.txt", "bad path"),
            ("launcher_settings.txt", "unexpected"),
            ("touchHLE_sandbox/save", "unexpected"),
            ("LICENSES/x", "unexpected"),
            ("licenses/mpl-2.0.TXT", "twice"),
        ] {
            let mut files = good.clone();
            files.push((format!("{folder}/{name}"), b"evil".to_vec()));
            refuse(t, &pack(t, &files), why);
        }
        for name in ["/evil.txt", "evil.txt", "C:/evil.txt"] {
            let mut files = good.clone();
            files.push((name.into(), b"evil".to_vec()));
            refuse(t, &pack(t, &files), "bad path");
        }
        refuse(t, &pack(t, &good[1..].to_vec()), "has no");
        let whole = pack(t, &good);
        refuse(t, &whole[..whole.len() / 2], "");
        refuse(t, b"<html>not an archive</html>", "broken");
    }
    // Links, which could point outside the folder.
    let link = "SpiceLauncher-v1.0.0-Linux-x64/licenses/x";
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(&tar_entry(link, b"", b'2', 0o777)).unwrap();
    refuse("Linux-x64", &gz.finish().unwrap(), "link");
    let mut z = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
    let options = zip::write::FileOptions::default();
    z.add_symlink("SpiceLauncher-v1.0.0-macOS-x64/licenses/x", "/etc", options)
        .unwrap();
    refuse("macOS-x64", &z.finish().unwrap().into_inner(), "link");
}

#[test]
fn an_archive_cant_fill_the_disk() {
    let s = Scratch::new();
    let mut u = Unpacker {
        folder: "R".into(),
        target: "Linux-x64",
        into: &s.0,
        left: 100,
        seen: HashSet::new(),
        files: Vec::new(),
    };
    u.entry("R/licenses/a", false, 0o644, &[0; 60][..]).unwrap();
    let endless = u.entry("R/licenses/b", false, 0o644, io::repeat(0));
    assert!(endless.unwrap_err().contains("too much"));
    assert_eq!(fs::metadata(s.0.join("licenses/b")).unwrap().len(), 41);
}

// ---------- the whole update ----------

/// One answer: status, body, and the length it claims (when it lies).
type Answer = (u16, Vec<u8>, Option<usize>);

/// A release server on this computer.
fn serve(answers: HashMap<String, Answer>) -> Source {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut req = Vec::new();
            let mut b = [0u8; 1];
            while !req.ends_with(b"\r\n\r\n") && s.read(&mut b).unwrap_or(0) > 0 {
                req.push(b[0]);
            }
            let req = String::from_utf8_lossy(&req).to_string();
            assert!(req.contains("User-Agent: SpiceLauncher\r\n"), "{req}");
            let path = req.split(' ').nth(1).unwrap_or("");
            let not_found = (404, b"no".to_vec(), None);
            let (code, body, claim) = answers.get(path).unwrap_or(&not_found);
            let n = claim.unwrap_or(body.len());
            let head =
                format!("HTTP/1.1 {code} X\r\nContent-Length: {n}\r\nConnection: close\r\n\r\n");
            let _ = s.write_all(head.as_bytes());
            let _ = s.write_all(body);
        }
    });
    Source::local(&base)
}

/// An installed old version with the player's files, and a server with a new
/// one.
struct Setup {
    _scratch: Scratch,
    root: PathBuf,
    install: Install,
    target: &'static str,
    answers: HashMap<String, Answer>,
    file: String,
    sums: String,
    before: BTreeMap<String, Vec<u8>>,
}

const OLD: &str = "1.0.0-beta.1";
const NEW: &str = "1.0.0-beta.2";
const API: &str = "/repos/mo0n2k/rust-ios/releases?per_page=30";

/// Every file under `root` except the work folder.
fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if e.file_name().to_string_lossy().ends_with("launcher-update") {
                continue;
            }
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                let rel = p.strip_prefix(root).unwrap().to_string_lossy();
                out.insert(rel.replace('\\', "/"), fs::read(&p).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

impl Setup {
    /// None: this system has no download, so there is nothing to test.
    fn new() -> Option<Setup> {
        let t = target()?;
        Some(Setup::with(t, release_files(t, "new")))
    }

    fn with(target: &'static str, files: Files) -> Setup {
        let scratch = Scratch::new();
        let root = scratch.0.join("Spice folder");
        let mac = target.starts_with("macOS");
        for (f, d) in release_files(target, "old") {
            // The app is all that is installed on a Mac. And the new version
            // brings a file this old one didn't have.
            if (mac && !f.starts_with(APP)) || f.starts_with("licenses/") {
                continue;
            }
            let p = root.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, d).unwrap();
        }
        for f in [
            "launcher_settings.txt",
            "touchHLE_options.txt",
            "touchHLE_sandbox/com.example/Library/save",
            "touchHLE_apps/game.ipa",
            "touchHLE_server_assets/tdlevels/x.zip",
            "profiles/com.example/Story/save",
            "save-backups/a",
            "logs/play.log",
            "profile_pictures/me.png",
            "touchHLE_fonts/own.ttf",
        ] {
            let p = root.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, format!("the player's {f}")).unwrap();
        }
        let bin = if mac {
            root.join(APP).join("Contents/MacOS")
        } else {
            root.clone()
        };
        let install = Install::at(&bin.join(exe("touchHLE-launcher", target)), target).unwrap();
        let data = pack(target, &in_folder(target, NEW, files));
        let name = file_name(&v(NEW), target);
        let folder = format!("/{REPO}/releases/download/v{NEW}");
        let (file, sums) = (format!("{folder}/{name}"), format!("{folder}/{SUMS}"));
        let mut r = release(NEW, serde_json::json!({}));
        for a in r["assets"].as_array_mut().unwrap() {
            if a["name"] == name.as_str() {
                a["size"] = data.len().into();
            }
        }
        let list = serde_json::json!([release(OLD, serde_json::json!({})), r]).to_string();
        let list_of_sums = format!("{}  {name}\n", sha256(&data[..]).unwrap());
        let answers = HashMap::from([
            (API.to_string(), (200, list.into_bytes(), None)),
            (sums.clone(), (200, list_of_sums.into_bytes(), None)),
            (file.clone(), (200, data, None)),
        ]);
        Setup {
            before: snapshot(&root),
            _scratch: scratch,
            root,
            install,
            target,
            answers,
            file,
            sums,
        }
    }

    fn prepare_until(&self, cancel: &AtomicBool) -> Result<Ready, Fail> {
        let source = serve(self.answers.clone());
        let offer = source.check(&v(OLD), true).unwrap().unwrap();
        assert_eq!(offer.version, v(NEW));
        let install = Some(self.install.clone());
        prepare(&source, install, &v(OLD), &offer, cancel, &|_, _| (), false)
    }

    fn prepare(&self) -> Result<Ready, Fail> {
        self.prepare_until(&AtomicBool::new(false))
    }

    fn assert_old(&self, what: &str) {
        assert!(snapshot(&self.root) == self.before, "{what}: files changed");
    }

    /// The update is refused for this reason and leaves nothing behind.
    fn refused(&self, why: &str) {
        match self.prepare() {
            Err(Fail::Other(e)) => assert!(e.contains(why), "{e} (expected {why})"),
            Err(e) => panic!("{e:?} (expected {why})"),
            Ok(_) => panic!("accepted (expected {why})"),
        }
        self.assert_old(why);
        assert!(!self.install.work.exists());
    }

    fn assert_new(&self) {
        let mut want = self.before.clone();
        for (f, d) in release_files(self.target, "new") {
            if !self.target.starts_with("macOS") || f.starts_with(APP) {
                want.insert(f, d);
            }
        }
        assert!(snapshot(&self.root) == want);
    }
}

#[test]
fn a_good_update_replaces_only_the_release_files() {
    let Some(s) = Setup::new() else { return };
    let ready = s.prepare().unwrap();
    s.assert_old("before installing");
    ready.install().unwrap();
    s.assert_new();
    drop(ready);
    // The old version is kept...
    let old = snapshot(&s.install.work.join("old"));
    assert!(!old.is_empty());
    assert!(old.iter().all(|(f, d)| s.before.get(f) == Some(d)));
    // ...for the first start of the new one, which says what changed...
    let notes = Last::Updated(format!("Notes of {NEW}"));
    assert_eq!(recover(&s.install, &v(NEW)), notes);
    assert!(s.install.work.join("old").exists());
    // ...and cleared away by the next.
    assert_eq!(recover(&s.install, &v(NEW)), Last::Nothing);
    assert!(!s.install.work.exists());
    s.assert_new();
    // A version that isn't newer isn't offered.
    let source = serve(s.answers.clone());
    assert_eq!(source.check(&v(NEW), true), Ok(None));
    assert_eq!(source.check(&v("1.0.0"), true), Ok(None));
}

#[test]
fn bad_downloads_change_nothing() {
    let Some(mut s) = Setup::new() else { return };
    let good = s.answers.clone();

    // One byte is different.
    s.answers.get_mut(&s.file).unwrap().1[100] ^= 1;
    s.refused("checksum");
    // The list has another file's checksum, no entry, or is missing.
    let name = file_name(&v(NEW), s.target);
    s.answers = good.clone();
    s.answers.get_mut(&s.sums).unwrap().1 = format!("{}  {name}\n", "0".repeat(64)).into();
    s.refused("checksum");
    s.answers.get_mut(&s.sums).unwrap().1 = b"nothing here".to_vec();
    s.refused("no checksum");
    s.answers.remove(&s.sums);
    s.refused("doesn't have that file");

    // The connection drops halfway.
    s.answers = good.clone();
    let a = s.answers.get_mut(&s.file).unwrap();
    a.2 = Some(a.1.len());
    a.1.truncate(a.1.len() / 2);
    s.refused("cut off");
    // The server sends less than the release says, without an error.
    s.answers.get_mut(&s.file).unwrap().2 = None;
    s.refused("cut off");
    // Or more.
    s.answers = good.clone();
    s.answers.get_mut(&s.file).unwrap().1.extend([0; 9999]);
    s.refused("bigger");
    s.answers
        .insert(s.file.clone(), (500, b"oops".to_vec(), None));
    s.refused("500");

    // And after all that a good one still works.
    s.answers = good;
    s.prepare().unwrap().install().unwrap();
    s.assert_new();
}

#[test]
fn a_release_with_a_bad_path_changes_nothing() {
    let Some(target) = target() else { return };
    // The checksum is right, but the file has no business there.
    for (bad, why) in [
        ("../evil.txt", "bad path"),
        ("launcher_settings.txt", "unexpected"),
    ] {
        let mut files = release_files(target, "new");
        files.push((bad.into(), b"evil".to_vec()));
        let s = Setup::with(target, files);
        s.refused(why);
        assert!(!there(&s.root.join("../evil.txt")));
    }
}

#[test]
fn offline_and_limited_say_so() {
    let Some(mut s) = Setup::new() else { return };
    // A port nobody listens on.
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    drop(l);
    let e = Source::local(&base).check(&v(OLD), true);
    assert!(e.unwrap_err().contains("internet connection"));
    s.answers.insert(API.into(), (403, b"limit".to_vec(), None));
    let e = serve(s.answers.clone()).check(&v(OLD), true);
    assert!(e.unwrap_err().contains("Try again in an hour"));
}

#[test]
fn cancelling_changes_nothing() {
    let Some(s) = Setup::new() else { return };
    assert!(s.prepare_until(&AtomicBool::new(true)).is_err());
    s.assert_old("cancelled");
    assert!(!s.install.work.exists());
}

#[test]
fn a_failure_at_any_file_puts_everything_back() {
    let Some(s) = Setup::new() else { return };
    let n = s.prepare().unwrap().files.len();
    for at in 0..n {
        let ready = s.prepare().unwrap();
        let r = ready.swap(&mut |i| {
            if i == at {
                return Err(io::Error::other("test"));
            }
            Ok(())
        });
        assert!(matches!(r, Err(Fail::ByHand(_))), "{r:?}");
        s.assert_old(&format!("failed at {at}"));
        drop(ready);
        assert_eq!(recover(&s.install, &v(OLD)), Last::Nothing);
        assert!(!s.install.work.exists());
    }
}

#[test]
fn a_crash_at_any_point_is_undone_at_the_next_start() {
    let Some(s) = Setup::new() else { return };
    let n = s.prepare().unwrap().files.len();
    // Stopped before file `at`, or (`half`) between the two steps of it that
    // disks without hard links need.
    for at in 0..n {
        for half in [false, true] {
            let ready = s.prepare().unwrap();
            let units = ready.write_state().unwrap();
            for u in &units[..at] {
                u.replace().unwrap();
            }
            if half && units[at].replaces {
                fs::create_dir_all(units[at].old.parent().unwrap()).unwrap();
                fs::rename(&units[at].dest, &units[at].old).unwrap();
            }
            drop(ready);
            // A new update can't throw away the files that are needed.
            assert!(matches!(s.prepare(), Err(Fail::Other(_))));
            assert_eq!(recover(&s.install, &v(OLD)), Last::Undone);
            s.assert_old(&format!("crashed at {at} {half}"));
            assert!(!s.install.work.exists());
        }
    }
    // Stopped while undoing: undoing again does no harm.
    let ready = s.prepare().unwrap();
    let units = ready.write_state().unwrap();
    for u in &units[..n - 1] {
        u.replace().unwrap();
    }
    undo_all(&units[n / 2..]).unwrap();
    undo_all(&units).unwrap();
    undo_all(&units).unwrap();
    s.assert_old("undone twice");
}

#[test]
fn a_half_written_state_means_nothing_was_moved() {
    let Some(s) = Setup::new() else { return };
    drop(s.prepare().unwrap());
    let half = "from=1.0.0-beta.1\nto=1.0.0-beta.2\nadd=touchHLE_fo";
    fs::write(s.install.state(), half).unwrap();
    assert_eq!(recover(&s.install, &v(OLD)), Last::Nothing);
    s.assert_old("half a state file");
}

#[test]
fn one_update_at_a_time() {
    let Some(s) = Setup::new() else { return };
    let first = s.prepare().unwrap();
    assert!(matches!(s.prepare(), Err(Fail::Other(e)) if e.contains("Another")));
    // A second window that starts now doesn't undo the first one's work.
    first.write_state().unwrap();
    assert_eq!(recover(&s.install, &v(OLD)), Last::Nothing);
    first.install().unwrap();
    s.assert_new();
}

#[test]
fn without_write_permission_it_explains() {
    let Some(s) = Setup::new() else { return };
    #[cfg(unix)]
    let allow = |ok: bool| {
        use std::os::unix::fs::PermissionsExt;
        let mode = if ok { 0o755 } else { 0o555 };
        fs::set_permissions(&s.root, fs::Permissions::from_mode(mode)).unwrap();
    };
    #[cfg(windows)]
    let allow = |ok: bool| {
        // "Everyone" may not make files or folders here.
        let mut c = Command::new("icacls");
        c.arg(&s.root);
        if ok {
            c.args(["/remove:d", "*S-1-1-0"]);
        } else {
            c.args(["/deny", "*S-1-1-0:(WD,AD)"]);
        }
        assert!(c.stdout(Stdio::null()).status().unwrap().success());
    };
    allow(false);
    if fs::write(s.root.join("probe"), "").is_ok() {
        return; // Running as root, which may write anywhere.
    }
    let r = s.prepare().map(|_| ());
    allow(true);
    assert!(matches!(r, Err(Fail::ByHand(_))), "{r:?}");
    s.assert_old("no permission");
    assert!(!s.install.work.exists());
}

#[test]
fn copies_that_cant_be_replaced_are_recognised() {
    let at = |p: &str, t: &str| Install::at(Path::new(p), t);
    let app = "/Applications/Spice Launcher.app";
    let i = at(
        &format!("{app}/Contents/MacOS/touchHLE-launcher"),
        "macOS-x64",
    )
    .unwrap();
    assert_eq!(i.root, Path::new("/Applications"));
    assert_eq!(i.work, Path::new("/Applications/.spice-launcher-update"));
    assert_eq!(i.app.as_deref(), Some(Path::new(app)));
    // Not in an app, and renamed.
    assert!(at("/tmp/touchHLE-launcher", "macOS-arm64").is_none());
    assert!(at("/tmp/my-launcher", "Linux-x64").is_none());
    let i = at("/tmp/s/touchHLE-launcher", "Linux-x64").unwrap();
    assert_eq!(i.work, Path::new("/tmp/s/launcher-update"));
}

/// The macOS path, with the app as one unit, on every system. (Swapping two
/// folders in one step only happens on a real Mac.)
#[test]
fn a_mac_app_is_replaced_whole() {
    let t = "macOS-arm64";
    let s = Setup::with(t, release_files(t, "new"));
    // A file of the old app that the new one doesn't have must go.
    let extra = "Contents/Resources/gone.txt";
    fs::write(s.root.join(APP).join(extra), "old").unwrap();
    let before = snapshot(&s.root);
    let ready = || {
        for (f, d) in release_files(t, "new") {
            let p = s.install.work.join("new").join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, d).unwrap();
        }
        Ready {
            install: s.install.clone(),
            from: v(OLD),
            to: v(NEW),
            files: vec![APP.into()],
            _lock: s.install.lock().unwrap(),
        }
    };
    // Cut short between the two renames, then complete.
    let r = ready();
    let units = r.write_state().unwrap();
    fs::create_dir_all(units[0].old.parent().unwrap()).unwrap();
    fs::rename(&units[0].dest, &units[0].old).unwrap();
    drop(r);
    assert_eq!(recover(&s.install, &v(OLD)), Last::Undone);
    assert!(snapshot(&s.root) == before);
    let r = ready();
    r.swap(&mut |_| Ok(())).unwrap();
    drop(r);
    s.assert_new();
    assert!(s.install.work.join("old").join(APP).join(extra).exists());
    recover(&s.install, &v(NEW));
    recover(&s.install, &v(NEW));
    assert!(!s.install.work.exists());
    s.assert_new();
}
