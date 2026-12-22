//! The system's own file window, for the Browse buttons next to path boxes.
//!
//! - Windows: the standard open-file window (comdlg32), and the folder
//!   window from shell32. Owned by the launcher, so it behaves as a modal
//!   window.
//! - macOS: `osascript` with `choose file` / `choose folder`.
//! - Linux: `zenity`, then `kdialog`. Without either, a short message says to
//!   type the path.
//!
//! The window runs on its own thread, so the launcher keeps drawing.

use std::sync::mpsc::{channel, Receiver};

/// What a Browse button picks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Ipa,
    Image,
    Zip,
    /// A custom level.
    Level,
    Folder,
    /// A theme, save or other file for the Workshop page.
    Workshop,
    SaveFolder,
    /// A shared look for the character.
    Look,
}

impl Kind {
    fn title(self) -> &'static str {
        match self {
            Kind::Ipa => "Choose the game (.ipa)",
            Kind::Image => "Choose a picture",
            Kind::Zip => "Choose the server files (.zip)",
            Kind::Level => "Choose a custom level",
            Kind::Workshop => "Choose a workshop file",
            Kind::SaveFolder => "Choose the folder for your saves",
            Kind::Folder => "Choose a folder",
            Kind::Look => "Choose a look (.spicelook)",
        }
    }
    /// (description, extensions) for the filter.
    fn filter(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Kind::Ipa => ("iOS game (*.ipa)", &["ipa"]),
            Kind::Image => ("Pictures (*.png, *.jpg)", &["png", "jpg", "jpeg"]),
            Kind::Zip => ("Zip files (*.zip)", &["zip"]),
            Kind::Workshop => ("Workshop files", crate::workshop::EXTS),
            Kind::Folder | Kind::SaveFolder => ("Folders", &[]),
            Kind::Level => ("Custom levels (*.spicelevel)", &["spicelevel"]),
            Kind::Look => ("Looks (*.spicelook)", &["spicelook"]),
        }
    }
    fn is_folder(self) -> bool {
        matches!(self, Kind::Folder | Kind::SaveFolder)
    }
}

/// How a file window ended.
#[derive(Debug, PartialEq)]
pub enum Picked {
    Path(String),
    Cancelled,
    /// No file window on this system; the text says what to do instead.
    Unavailable(String),
}

/// At most one file window at a time, tagged with the box it fills.
#[derive(Default)]
pub struct Picker {
    job: Option<(u32, Receiver<Picked>)>,
}

impl Picker {
    /// Opens the file window for box `id`. Does nothing while one is open.
    pub fn open(&mut self, id: u32, kind: Kind) {
        if self.job.is_some() {
            return;
        }
        let (tx, rx) = channel();
        // Tests pick without a window: the variable holds the answer.
        if let Some(p) = std::env::var_os("TOUCHHLE_LAUNCHER_PICK") {
            let p = p.to_string_lossy().to_string();
            let _ = tx.send(if p.is_empty() {
                Picked::Cancelled
            } else {
                Picked::Path(p)
            });
        } else {
            let owner = owner_window();
            std::thread::spawn(move || {
                let _ = tx.send(pick(kind, owner));
            });
        }
        self.job = Some((id, rx));
    }

    /// The result for box `id`, once its window has closed.
    pub fn poll(&mut self, id: u32) -> Option<Picked> {
        let (jid, rx) = self.job.as_ref()?;
        if *jid != id {
            return None;
        }
        let got = match rx.try_recv() {
            Ok(p) => p,
            Err(std::sync::mpsc::TryRecvError::Empty) => return None,
            Err(_) => Picked::Cancelled,
        };
        self.job = None;
        Some(got)
    }
}

#[allow(dead_code)]
fn unavailable() -> Picked {
    Picked::Unavailable("No file window is available here: type or paste the path.".into())
}

#[cfg(windows)]
fn owner_window() -> usize {
    // The launcher's own window: it has just been clicked, so it is active
    // on this (the drawing) thread.
    unsafe { win::GetActiveWindow() as usize }
}

#[cfg(not(windows))]
fn owner_window() -> usize {
    0
}

#[cfg(windows)]
mod win {
    use std::os::raw::c_void;

    #[repr(C)]
    pub struct OpenFileName {
        pub size: u32,
        pub owner: *mut c_void,
        pub instance: *mut c_void,
        pub filter: *const u16,
        pub custom_filter: *mut u16,
        pub max_cust_filter: u32,
        pub filter_index: u32,
        pub file: *mut u16,
        pub max_file: u32,
        pub file_title: *mut u16,
        pub max_file_title: u32,
        pub initial_dir: *const u16,
        pub title: *const u16,
        pub flags: u32,
        pub file_offset: u16,
        pub file_extension: u16,
        pub def_ext: *const u16,
        pub cust_data: isize,
        pub hook: *mut c_void,
        pub template_name: *const u16,
        pub reserved_ptr: *mut c_void,
        pub reserved: u32,
        pub flags_ex: u32,
    }

    #[repr(C)]
    pub struct BrowseInfo {
        pub owner: *mut c_void,
        pub root: *const c_void,
        pub display_name: *mut u16,
        pub title: *const u16,
        pub flags: u32,
        pub callback: *mut c_void,
        pub lparam: isize,
        pub image: i32,
    }

    #[link(name = "comdlg32")]
    unsafe extern "system" {
        pub fn GetOpenFileNameW(ofn: *mut OpenFileName) -> i32;
    }
    #[link(name = "shell32")]
    unsafe extern "system" {
        pub fn SHBrowseForFolderW(bi: *mut BrowseInfo) -> *mut c_void;
        pub fn SHGetPathFromIDListW(pidl: *const c_void, path: *mut u16) -> i32;
    }
    #[link(name = "ole32")]
    unsafe extern "system" {
        pub fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
        pub fn CoUninitialize();
        pub fn CoTaskMemFree(p: *mut c_void);
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        pub fn GetActiveWindow() -> *mut c_void;
    }

    pub fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    pub fn from_wide(buf: &[u16]) -> String {
        let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }
}

#[cfg(windows)]
fn pick(kind: Kind, owner: usize) -> Picked {
    use std::ptr::{null, null_mut};
    use win::*;
    let owner = owner as *mut std::os::raw::c_void;
    let title = wide(kind.title());
    unsafe {
        // Apartment threaded, as the shell's windows expect.
        let co = CoInitializeEx(null_mut(), 0x2);
        let got = if kind.is_folder() {
            let mut name = vec![0u16; 260];
            let mut bi = BrowseInfo {
                owner,
                root: null(),
                display_name: name.as_mut_ptr(),
                title: title.as_ptr(),
                // BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE
                flags: 0x1 | 0x40,
                callback: null_mut(),
                lparam: 0,
                image: 0,
            };
            let pidl = SHBrowseForFolderW(&mut bi);
            if pidl.is_null() {
                Picked::Cancelled
            } else {
                // Long paths need a bigger buffer than MAX_PATH.
                let mut path = vec![0u16; 1024];
                let ok = SHGetPathFromIDListW(pidl, path.as_mut_ptr()) != 0;
                CoTaskMemFree(pidl);
                if ok {
                    Picked::Path(from_wide(&path))
                } else {
                    Picked::Cancelled
                }
            }
        } else {
            let (desc, exts) = kind.filter();
            let pattern = exts
                .iter()
                .map(|e| format!("*.{e}"))
                .collect::<Vec<_>>()
                .join(";");
            // "Description\0pattern\0All files\0*.*\0\0"
            let filter: Vec<u16> = format!("{desc}\0{pattern}\0All files\0*.*\0\0")
                .encode_utf16()
                .collect();
            let mut file = vec![0u16; 4096];
            let mut ofn: OpenFileName = std::mem::zeroed();
            ofn.size = std::mem::size_of::<OpenFileName>() as u32;
            ofn.owner = owner;
            ofn.filter = filter.as_ptr();
            ofn.filter_index = 1;
            ofn.file = file.as_mut_ptr();
            ofn.max_file = file.len() as u32;
            ofn.title = title.as_ptr();
            // OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST |
            // OFN_NOCHANGEDIR (the launcher works relative to its folder).
            ofn.flags = 0x80000 | 0x1000 | 0x800 | 0x8;
            if GetOpenFileNameW(&mut ofn) != 0 {
                Picked::Path(from_wide(&file))
            } else {
                Picked::Cancelled
            }
        };
        if co >= 0 {
            CoUninitialize();
        }
        got
    }
}

#[cfg(target_os = "macos")]
fn pick(kind: Kind, _owner: usize) -> Picked {
    let quote = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let what = if kind.is_folder() {
        format!("choose folder with prompt {}", quote(kind.title()))
    } else {
        let types = kind
            .filter()
            .1
            .iter()
            .map(|e| quote(e))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "choose file with prompt {} of type {{{types}}}",
            quote(kind.title())
        )
    };
    match std::process::Command::new("osascript")
        .arg("-e")
        .arg(format!("POSIX path of ({what})"))
        .output()
    {
        Ok(o) if o.status.success() => {
            let p = String::from_utf8_lossy(&o.stdout)
                .trim_end_matches('\n')
                .to_string();
            if p.is_empty() {
                Picked::Cancelled
            } else {
                Picked::Path(p)
            }
        }
        // Cancel exits with error -128; anything else is a real failure.
        Ok(o) if String::from_utf8_lossy(&o.stderr).contains("-128") => Picked::Cancelled,
        _ => unavailable(),
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn pick(kind: Kind, _owner: usize) -> Picked {
    use std::process::Command;
    let (desc, exts) = kind.filter();
    let globs = exts
        .iter()
        .flat_map(|e| [format!("*.{e}"), format!("*.{}", e.to_uppercase())])
        .collect::<Vec<_>>()
        .join(" ");
    let mut zenity = Command::new("zenity");
    zenity
        .arg("--file-selection")
        .arg(format!("--title={}", kind.title()));
    if kind.is_folder() {
        zenity.arg("--directory");
    } else {
        zenity
            .arg(format!("--file-filter={desc} | {globs}"))
            .arg("--file-filter=All files | *");
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    let mut kdialog = Command::new("kdialog");
    kdialog.arg("--title").arg(kind.title());
    if kind.is_folder() {
        kdialog.arg("--getexistingdirectory").arg(&home);
    } else {
        kdialog
            .arg("--getopenfilename")
            .arg(&home)
            .arg(format!("{globs}|{desc}"));
    }
    for mut cmd in [zenity, kdialog] {
        match cmd.output() {
            Ok(o) if o.status.success() => {
                let p = String::from_utf8_lossy(&o.stdout)
                    .trim_end_matches('\n')
                    .to_string();
                return if p.is_empty() {
                    Picked::Cancelled
                } else {
                    Picked::Path(p)
                };
            }
            Ok(_) => return Picked::Cancelled,
            // Not installed: try the next one.
            Err(_) => continue,
        }
    }
    unavailable()
}

#[cfg(not(any(windows, unix)))]
fn pick(_kind: Kind, _owner: usize) -> Picked {
    unavailable()
}

/// The hint under a path box: how to copy a file's path on this system.
pub fn path_hint() -> &'static str {
    if cfg!(windows) {
        "Or right-click the file and choose Copy as path, then paste here (Windows 10: hold Shift while right-clicking)."
    } else if cfg!(target_os = "macos") {
        "Or select the file in Finder, press Option + Command + C, then paste here with Command + V."
    } else {
        "Or copy the file in your file manager and paste it here."
    }
}

/// Cleans a typed or pasted path: stray whitespace and newlines, the quotes
/// Windows' Copy as path adds, and `file://` addresses (percent-decoded)
/// that Linux file managers copy. Several lines keep the first path.
pub fn clean_path(s: &str) -> String {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_default();
    clean_path_for(s, cfg!(windows), &home)
}

/// [clean_path] for a given system: on macOS and Linux it also undoes
/// Terminal-style escapes (`Spice\ Bandits.ipa`) and expands `~/`.
pub fn clean_path_for(s: &str, windows: bool, home: &str) -> String {
    let line = s
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let quoted = ['"', '\'']
        .iter()
        .find_map(|q| line.strip_prefix(*q).and_then(|l| l.strip_suffix(*q)));
    let line = quoted.unwrap_or(line).trim();
    let path = match line.strip_prefix("file://") {
        Some(rest) => {
            // "file:///home/a" and "file://localhost/home/a" both mean /home/a.
            let rest = rest.strip_prefix("localhost").unwrap_or(rest);
            let path = percent_decode(rest);
            // "file:///C:/x" on Windows.
            match path.strip_prefix('/') {
                Some(p) if p.as_bytes().get(1) == Some(&b':') => p.to_string(),
                _ => path,
            }
        }
        None if !windows && quoted.is_none() && line.contains('\\') => {
            // A path dragged into Terminal: "\ " is a space, "\(" a bracket.
            let mut out = String::new();
            let mut chars = line.chars();
            while let Some(c) = chars.next() {
                match c {
                    '\\' => out.extend(chars.next()),
                    c => out.push(c),
                }
            }
            out
        }
        None => line.to_string(),
    };
    match path.strip_prefix("~/") {
        Some(rest) if !home.is_empty() => format!("{}/{rest}", home.trim_end_matches(['/', '\\'])),
        _ => path,
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut bytes = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                bytes.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        bytes.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&bytes).to_string()
}

/// Checks the file given for Add to library. On success returns the file to
/// copy; otherwise says exactly what is wrong, with the path it tried.
pub fn check_ipa(path: &str) -> Result<std::path::PathBuf, String> {
    use std::io::{ErrorKind, Read};
    if path.is_empty() {
        return Err("Choose the .ipa file first.".into());
    }
    let mut src = std::path::PathBuf::from(path);
    let denied = || {
        if cfg!(target_os = "macos") {
            format!(
                "macOS won't let the launcher read {path}. Allow it in System Settings > \
                 Privacy & Security > Files and Folders, or move the file to your home folder."
            )
        } else {
            format!("The launcher isn't allowed to read {path}. Check the file's permissions.")
        }
    };
    let meta = match std::fs::metadata(&src) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::PermissionDenied => return Err(denied()),
        Err(_) => match same_name_nearby(&src) {
            // The name may be spelled with other Unicode forms (é as e + ´).
            Some(found) => {
                src = found;
                std::fs::metadata(&src).map_err(|_| format!("No file at {path}."))?
            }
            None => return Err(format!("No file at {path}.")),
        },
    };
    if meta.is_dir() {
        return Err(format!("{path} is a folder. Choose the .ipa file itself."));
    }
    let name = src
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if name.ends_with(".ipa.zip") {
        return Err(format!(
            "{path} ends in .ipa.zip. Rename it to end in .ipa, then add it again."
        ));
    }
    if !name.ends_with(".ipa") {
        return Err(format!("{path} is not an .ipa file."));
    }
    let mut head = [0u8; 4];
    match std::fs::File::open(&src).and_then(|mut f| f.read_exact(&mut head)) {
        Err(e) if e.kind() == ErrorKind::PermissionDenied => Err(denied()),
        Ok(()) if head == *b"PK\x03\x04" => Ok(src),
        _ => Err(format!(
            "{path} is not a zip, so it is not a working .ipa. Download it again."
        )),
    }
}

/// A file in the same folder whose name matches when only its ASCII
/// letters are compared, if exactly one does.
fn same_name_nearby(p: &std::path::Path) -> Option<std::path::PathBuf> {
    let ascii = |s: &str| s.chars().filter(char::is_ascii).collect::<String>();
    let want = ascii(&p.file_name()?.to_string_lossy());
    if want.is_empty() {
        return None;
    }
    let mut hits = std::fs::read_dir(p.parent()?)
        .ok()?
        .flatten()
        .filter(|e| ascii(&e.file_name().to_string_lossy()) == want)
        .map(|e| e.path());
    let first = hits.next()?;
    hits.next().is_none().then_some(first)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_window_at_a_time_and_results_go_to_their_box() {
        std::env::set_var("TOUCHHLE_LAUNCHER_PICK", "C:/games/game.ipa");
        let mut p = Picker::default();
        p.open(7, Kind::Ipa);
        assert!(p.job.as_ref().is_some_and(|(j, _)| *j == 7));
        // A second Browse while one is open is ignored.
        p.open(8, Kind::Zip);
        assert_eq!(p.poll(8), None);
        assert_eq!(p.poll(7), Some(Picked::Path("C:/games/game.ipa".into())));
        assert!(p.job.is_none());
        std::env::remove_var("TOUCHHLE_LAUNCHER_PICK");
    }

    #[test]
    fn pasted_paths_are_cleaned() {
        assert_eq!(
            clean_path("  \"C:\\My Games\\Spice.ipa\"\r\n"),
            "C:\\My Games\\Spice.ipa"
        );
        assert_eq!(
            clean_path("file:///home/me/My%20Games/Spice.ipa\n"),
            "/home/me/My Games/Spice.ipa"
        );
        assert_eq!(clean_path("file://localhost/tmp/a%2Bb.ipa"), "/tmp/a+b.ipa");
        assert_eq!(clean_path("file:///C:/Games/x.ipa"), "C:/Games/x.ipa");
        assert_eq!(
            clean_path("\n/Users/me/Downloads/Spice Bandits.ipa\n/other"),
            "/Users/me/Downloads/Spice Bandits.ipa"
        );
        assert_eq!(clean_path("'/a b/c.ipa'"), "/a b/c.ipa");
        // A % that is not an escape stays.
        assert_eq!(clean_path("file:///a/100%"), "/a/100%");
        assert_eq!(clean_path("   "), "");
    }
}
