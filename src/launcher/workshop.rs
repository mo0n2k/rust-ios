/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! The Workshop page: launcher themes, and files made by players.
//!
//! The catalogue is `docs/workshop/index.json` on the repo's `main` branch,
//! fetched like the news (news.rs): with the system's curl, only while this
//! page is open and at most once an hour, and never when "Online workshop
//! catalogue" on the Extras page is off.
//!
//! ```json
//! { "version": 1, "items": [ {
//!     "id": "tide",                       // unique: a-z, 0-9, -; not "own-..."
//!     "kind": "theme",                    // see [KINDS]
//!     "name": "Tide", "author": "Pat",    // up to 32 characters each
//!     "about": "Calm sea colours.",       // up to 160
//!     "file": "files/tide.spicetheme",    // always files/<id>.<ending>
//!     "size": 210, "sha256": "..." } ] }
//! ```
//!
//! Everything in it is untrusted: items that break the rules are skipped, and
//! a file is used only if its size and SHA-256 match and its kind's `check`
//! accepts it. Sharing never uploads anything: it makes the file and opens a
//! filled-in GitHub page, and the owner adds it (docs/workshop/README.md).
//!
//! Looks (`.spicelook`, src/looks.rs) and levels (`.spicelevel`,
//! src/custom_levels.rs) have formats and checks of their own; adding one puts
//! it with the player's others.
//!
//! To add a kind of file, add a [Kind] to [KINDS], its ending to [EXTS] and
//! its check to dev-scripts/workshop-add.py.

use crate::news::{clean, download, drawable, fit, unix_now, wait_left};
use crate::shared_save::{self, Shared};
use crate::themes::{self, Saved, Theme};
use crate::{assets, crash, level_files, picker, premade, profiles, save, ui::*, updater};
use crate::{App, Tab, PRESETS, SPICE};
use serde_json::{json, Map, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::{Duration, Instant};
use touchHLE::{custom_levels, looks};
use touchHLE::lang::raw;

/// One kind of file the Workshop handles.
pub struct Kind {
    /// Its name in the catalogue. Never change it.
    id: &'static str,
    one: &'static str,
    many: &'static str,
    ext: &'static str,
    max: u64,
    /// Shown before one is added, or "".
    warning: &'static str,
    /// Validates a file and gives the name in it.
    check: fn(&[u8]) -> Result<String, String>,
    /// Takes in a checked file. The id is the catalogue's, or None for a file
    /// of the player's own. Returns what to tell the player.
    add: fn(&mut App, Option<&str>, &[u8]) -> Result<String, String>,
    /// Removes what `add` made for a catalogue id. None: it is not kept as an
    /// item of the Workshop (a save becomes one of the player's saves).
    remove: Option<fn(&mut App, &str) -> Result<(), String>>,
    /// The page a file of the player's own opens on, once it is added.
    page: Tab,
    share: Option<Share>,
}

/// How the Share page makes a file of the player's own.
#[derive(Clone, Copy)]
struct Share {
    label: &'static str,
    /// What there is to pick from, as (key, name), the likeliest first.
    /// None: there is only one, with the key "".
    choices: Option<fn(&App) -> Vec<(String, String)>>,
    /// The file for a (key, name, nickname).
    make: fn(&App, &str, &str, &str) -> Result<Vec<u8>, String>,
}

/// The kinds that work. Items of any other kind are not shown. Looks, levels
/// and saves become the player's own files, which they can change and delete
/// on those pages, so only themes are removed from here.
pub const KINDS: &[Kind] = &[
    Kind {
        id: "theme",
        one: "Theme",
        many: "Themes",
        ext: themes::EXT,
        max: themes::MAX_BYTES,
        warning: "",
        check: |b| Theme::parse(b).map(|t| t.name),
        add: add_theme,
        remove: Some(|app, id| themes::remove(&app.base, id)),
        page: Tab::Workshop,
        share: Some(Share {
            label: "Colours",
            choices: None,
            make: |app, _, name, author| share_theme(app, name, author),
        }),
    },
    Kind {
        id: "look",
        one: "Look",
        many: "Looks",
        ext: looks::EXTENSION,
        max: looks::MAX_LOOK as u64,
        warning: "",
        check: |b| looks::import_look(b).map(|l| l.name),
        add: add_look,
        remove: None,
        page: Tab::Cosmetics,
        share: Some(Share {
            label: "Look",
            choices: Some(look_choices),
            make: share_look,
        }),
    },
    Kind {
        id: "level",
        one: "Level",
        many: "Levels",
        ext: custom_levels::EXTENSION,
        max: custom_levels::MAX_BYTES as u64,
        warning: "",
        check: |b| custom_levels::import_level(b).map(|l| l.name),
        add: add_level,
        remove: None,
        page: Tab::Levels,
        share: Some(Share {
            label: "Level",
            choices: Some(|app| {
                let all = level_files::list(&app.base).into_iter();
                all.map(|(p, l)| (p.to_string_lossy().into_owned(), l.name))
                    .collect()
            }),
            make: share_level,
        }),
    },
    Kind {
        id: "save",
        one: "Save",
        many: "Saves",
        ext: shared_save::EXT,
        max: shared_save::MAX_BYTES,
        warning: "This is someone else's progress. It becomes a new save of its own, marked as \
                  modified, so it can't join legit-only multiplayer rooms. Your own saves are \
                  not changed, and you keep playing on the one you are on.",
        check: |b| Shared::parse(b).map(|s| s.name),
        add: add_save,
        remove: None,
        page: Tab::Workshop,
        share: Some(Share {
            label: "Save",
            choices: None,
            make: |app, _, name, author| {
                Shared::from_sandbox(&app.sandbox(SPICE), name, author).map(|s| s.to_bytes())
            },
        }),
    },
];

/// The endings of every kind, for the file window.
pub const EXTS: &[&str] = &[
    themes::EXT,
    looks::EXTENSION,
    custom_levels::EXTENSION,
    shared_save::EXT,
];

const STATE_FILE: &str = "launcher_workshop.json";
const NEW_ISSUE: &str = "https://github.com/mo0n2k/rust-ios/issues/new?template=workshop.yml";
const VERSION: u64 = 1;
const MAX_INDEX: u64 = 512 * 1024;
const MAX_ITEMS: usize = 500;
const MAX_ABOUT: usize = 160;
const EVERY: Duration = Duration::from_secs(3600);
/// Never follow a redirect: files come from the repo's own folder only.
const CURL: [&str; 4] = ["--max-redirs", "0", "--max-time", "60"];

const SCROLL_THEMES: u32 = 2301;
const SCROLL_ITEMS: u32 = 2302;
const ID_VIEW: u32 = 2303;
const ID_KIND: u32 = 2304;
const ID_SHARE_KIND: u32 = 2305;
const ID_IMPORT: u32 = 7511;
const ID_OWN_NAME: u32 = 7512;
const ID_SEARCH: u32 = 7513;
const ID_NAME: u32 = 7514;
const ID_AUTHOR: u32 = 7515;
const ID_ABOUT: u32 = 7516;

// ---------- the catalogue ----------

#[derive(Clone, Debug, PartialEq)]
struct Item {
    id: String,
    kind: usize,
    name: String,
    author: String,
    about: String,
    file: String,
    size: u64,
    sha256: String,
}

fn id_ok(id: &str) -> bool {
    (1..=48).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !id.starts_with('-')
        && !id.starts_with("own-")
}

fn item(v: &Value) -> Option<Item> {
    let text = |k: &str| v.get(k).and_then(Value::as_str);
    let id = text("id").filter(|id| id_ok(id))?;
    let kind = KINDS.iter().position(|k| Some(k.id) == text("kind"))?;
    let file = text("file")?;
    let size = v.get("size")?.as_u64()?;
    let sha256 = text("sha256")?;
    let name = clean(text("name")?, themes::MAX_NAME, false);
    let ok = file == format!("files/{id}.{}", KINDS[kind].ext)
        && (1..=KINDS[kind].max).contains(&size)
        && sha256.len() == 64
        && sha256
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && !name.is_empty();
    ok.then(|| Item {
        id: id.into(),
        kind,
        name,
        author: clean(text("author").unwrap_or(""), themes::MAX_NAME, false),
        about: clean(text("about").unwrap_or(""), MAX_ABOUT, false),
        file: file.into(),
        size,
        sha256: sha256.into(),
    })
}

/// The usable items, or None if this isn't a catalogue we understand.
fn items(v: &Value) -> Option<Vec<Item>> {
    if v.get("version")?.as_u64()? != VERSION {
        return None;
    }
    let mut out: Vec<Item> = Vec::new();
    for i in v.get("items")?.as_array()?.iter().filter_map(item) {
        if out.len() < MAX_ITEMS && out.iter().all(|o| o.id != i.id) {
            out.push(i);
        }
    }
    Some(out)
}

/// Whether these bytes are the file the catalogue promised.
fn verify(i: &Item, data: &[u8]) -> Result<(), String> {
    if data.len() as u64 != i.size || updater::sha256(data).ok().as_ref() != Some(&i.sha256) {
        return Err("The file is not the one in the catalogue, so it was not used.".into());
    }
    (KINDS[i.kind].check)(data).map(|_| ())
}

fn matches(i: &Item, kind: Option<usize>, search: &str) -> bool {
    let all = format!("{} {} {}", i.name, i.author, i.about).to_lowercase();
    kind.is_none_or(|k| k == i.kind)
        && search
            .to_lowercase()
            .split_whitespace()
            .all(|word| all.contains(word))
}

// ---------- kept between runs ----------

#[derive(Default)]
struct Stored {
    /// Unix time of the last check, whether or not it worked.
    checked: u64,
    /// The last good catalogue as it came, and the items in it.
    index: Value,
    items: Vec<Item>,
    /// Catalogue ids added, with the SHA-256 they had.
    installed: Vec<(String, String)>,
    /// The colours before the last theme was used.
    previous: Option<[u32; 4]>,
}

impl Stored {
    fn load(base: &Path) -> Stored {
        let v: Value = themes::read_limited(&base.join(STATE_FILE), 2 * MAX_INDEX)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let index = v.get("index").cloned().unwrap_or_default();
        let color = |v: &Value| Some(v.as_u64()? as u32 & 0xffffff);
        Stored {
            checked: v.get("checked").and_then(Value::as_u64).unwrap_or(0),
            items: items(&index).unwrap_or_default(),
            index,
            installed: v
                .get("installed")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter(|(id, _)| id_ok(id))
                .filter_map(|(id, sha)| Some((id.clone(), sha.as_str()?.to_string())))
                .collect(),
            previous: v
                .get("previous")
                .and_then(Value::as_array)
                .and_then(|a| a.iter().map(color).collect::<Option<Vec<_>>>())
                .and_then(|a| a.try_into().ok()),
        }
    }

    fn save(&self, base: &Path) {
        let installed: Map<String, Value> = self
            .installed
            .iter()
            .map(|(id, sha)| (id.clone(), json!(sha)))
            .collect();
        let v = json!({ "checked": self.checked, "index": self.index,
            "installed": installed, "previous": self.previous });
        // Through a temporary file, so a crash can't leave half of it.
        let tmp = base.join(format!("{STATE_FILE}.part"));
        if fs::write(&tmp, v.to_string()).is_ok() {
            let _ = fs::rename(&tmp, base.join(STATE_FILE));
        }
    }

    fn sha_of(&self, id: &str) -> Option<&str> {
        self.installed
            .iter()
            .find(|(i, _)| i == id)
            .map(|(_, sha)| sha.as_str())
    }

    fn forget(&mut self, id: &str) {
        self.installed.retain(|(i, _)| i != id);
    }
}

// ---------- the page ----------

/// Something with a warning, waiting for the player's yes.
struct Ask {
    kind: usize,
    name: String,
    what: Source,
}

enum Source {
    Catalogue(Item),
    File(Vec<u8>),
}

type Job = (Item, Receiver<Result<Vec<u8>, String>>);

#[derive(Default)]
pub struct Page {
    stored: Option<Stored>,
    /// 0 themes, 1 community, 2 share.
    view: usize,
    /// The collection, read again after every change.
    themes: Option<Vec<Saved>>,
    /// The theme being tried on.
    preview: Option<(String, [u32; 4])>,
    /// The theme whose remove button was clicked once.
    remove_ask: Option<String>,
    /// 0 all, else the kind + 1.
    kind: usize,
    share: usize,
    /// What can be shared of that kind (read when it is opened), and the
    /// picked one.
    mine: Option<Vec<(String, String)>>,
    mine_at: usize,
    /// When to check the catalogue next (this run).
    next: Option<Instant>,
    incoming: Option<Receiver<Option<Value>>>,
    failed: bool,
    job: Option<Job>,
    ask: Option<Ask>,
}

impl Page {
    /// What was kept, read on first use.
    fn stored(&mut self, base: &Path) -> &mut Stored {
        self.stored.get_or_insert_with(|| Stored::load(base))
    }

    /// Starts a check of the catalogue when one is due and takes its result.
    fn update(&mut self, base: &Path) {
        let now = unix_now();
        let stored = self.stored.get_or_insert_with(|| Stored::load(base));
        let next = *self
            .next
            .get_or_insert_with(|| Instant::now() + wait_left(stored.checked, now));
        if self.incoming.is_none() && Instant::now() >= next {
            self.next = Some(Instant::now() + EVERY);
            stored.checked = now;
            stored.save(base);
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let v = download("workshop/index.json", MAX_INDEX, &CURL)
                    .and_then(|b| serde_json::from_slice(&b).ok());
                tx.send(v)
            });
            self.incoming = Some(rx);
        }
        let Some(rx) = &self.incoming else { return };
        let result = match rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(v) => v,
            Err(TryRecvError::Disconnected) => None,
        };
        self.incoming = None;
        let good = result.and_then(|v| items(&v).map(|i| (v, i)));
        self.failed = good.is_none();
        if let Some((index, items)) = good {
            stored.index = index;
            stored.items = items;
            stored.save(base);
        }
    }
}

// ---------- what the kinds do ----------

fn add_theme(app: &mut App, id: Option<&str>, bytes: &[u8]) -> Result<String, String> {
    let t = Theme::parse(bytes)?;
    match id {
        Some(id) => themes::store(&app.base, id, &t)?,
        None => {
            themes::add_own(&app.base, &t)?;
        }
    }
    app.workshop.themes = None;
    app.preview_theme(&t.name, t.colors);
    let hard = if themes::readable(&t.colors) {
        ""
    } else {
        " Some text may be hard to read with it."
    };
    Ok(format!("Added \"{}\" to your themes.{hard}", t.name))
}

fn add_save(app: &mut App, _: Option<&str>, bytes: &[u8]) -> Result<String, String> {
    let shared = Shared::parse(bytes)?;
    let game = app
        .spice_game()
        .ok_or("Add Spice Bandits to the library first.")?;
    let p = profiles::Profiles::new(&app.base, SPICE, app.sandbox(SPICE));
    let made = premade::create_from(
        &game,
        &p,
        &free_name(&shared.name, &p.list()),
        true,
        |dir| {
            crate::first_save::create(dir, &game)?;
            shared.apply(dir)?;
            premade::locations_seen(dir)
        },
    )?;
    app.refresh_profiles();
    Ok(format!(
        "Made the save \"{made}\". Switch to it at the bottom left."
    ))
}

fn add_look(app: &mut App, _: Option<&str>, bytes: &[u8]) -> Result<String, String> {
    let look = looks::import_look(bytes)?;
    app.wear_new_look(&look)?;
    Ok(format!(
        "Added the look \"{}\". You wear it now; change it on the Cosmetics page.",
        look.name
    ))
}

fn add_level(app: &mut App, _: Option<&str>, bytes: &[u8]) -> Result<String, String> {
    let level = custom_levels::import_level(bytes)?;
    let name = level.name.clone();
    if level_files::list(&app.base).iter().any(|l| l.1 == level) {
        return Ok(format!("You already have the level \"{name}\"."));
    }
    let base = app.base.clone();
    app.levels.add(&base, level)?;
    Ok(format!(
        "Added the level \"{name}\". Play it on the Custom levels page."
    ))
}

/// The player's looks, the one they wear first.
fn look_choices(app: &App) -> Vec<(String, String)> {
    let worn = looks::active(&app.base);
    let mut all: Vec<_> = looks::list(&app.base)
        .into_iter()
        .map(|(file, l)| (file, l.name))
        .collect();
    all.sort_by_key(|(file, _)| Some(file) != worn.as_ref());
    all
}

fn share_look(app: &App, file: &str, name: &str, _: &str) -> Result<Vec<u8>, String> {
    let mut look = looks::load(&app.base, file).ok_or("That look can't be read any more.")?;
    if look.is_stock() {
        return Err("This look changes nothing yet.".into());
    }
    look.name = name.into();
    looks::export_look(&look)
}

fn share_level(_: &App, path: &str, name: &str, _: &str) -> Result<Vec<u8>, String> {
    let mut level = level_files::read(Path::new(path))?;
    let playable = !level.entrances.is_empty()
        && !level.bases.is_empty()
        && level.waves.iter().any(|w| !w.is_empty());
    if !playable {
        return Err("Finish the level first: it needs an entrance, a base and a wave.".into());
    }
    level.name = custom_levels::clean_name(name);
    Ok(custom_levels::export_level(&level))
}

/// A save name nothing has yet: "Story", then "Story 2"...
fn free_name(name: &str, taken: &[String]) -> String {
    let name = profiles::clean_name(name);
    let name = if name.is_empty() { "Shared" } else { &name };
    let short: String = name.chars().take(20).collect();
    std::iter::once(name.to_string())
        .chain((2..).map(|n| format!("{} {n}", short.trim_end())))
        .find(|n| !taken.iter().any(|t| t.to_lowercase() == n.to_lowercase()))
        .unwrap_or_default()
}

fn share_theme(app: &App, name: &str, author: &str) -> Result<Vec<u8>, String> {
    let t = Theme {
        name: name.into(),
        author: author.into(),
        colors: app.settings.theme,
    };
    if !themes::readable(&t.colors) {
        return Err("Text is hard to read with these colours. Change them a little first.".into());
    }
    Ok(t.to_bytes())
}

/// GitHub's page for a new workshop item, filled in.
fn issue_url(kind: &Kind, name: &str, author: &str, about: &str) -> String {
    let e = crash::encode;
    format!(
        "{NEW_ISSUE}&title={}&kind={}&name={}&author={}&about={}",
        e(&format!("Workshop: {name}")),
        e(kind.one),
        e(name),
        e(author),
        e(about)
    )
}

/// GitHub takes .zip attachments, but not our own endings.
fn zipped(name: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    z.start_file(name, zip::write::FileOptions::default())
        .ok()?;
    z.write_all(bytes).ok()?;
    Some(z.finish().ok()?.into_inner())
}

impl App {
    fn workshop_online(&self) -> bool {
        self.settings.extras.get("workshop_online") == 1
    }

    fn show_colors(&mut self, colors: [u32; 4]) {
        for (i, c) in colors.iter().enumerate() {
            set_theme_color(i, *c);
        }
        self.edit_hsv = rgb_to_hsv(colors[self.edit_color]);
    }

    /// Shows a theme without keeping it.
    fn preview_theme(&mut self, name: &str, colors: [u32; 4]) {
        self.show_colors(colors);
        self.workshop.preview = (colors != self.settings.theme).then(|| (name.to_string(), colors));
    }

    fn end_preview(&mut self) {
        if self.workshop.preview.take().is_some() {
            self.show_colors(self.settings.theme);
        }
    }

    /// Keeps a theme, and remembers the one before it.
    fn use_theme(&mut self, name: &str, colors: [u32; 4]) {
        self.workshop.preview = None;
        self.show_colors(colors);
        if colors != self.settings.theme {
            let base = self.base.clone();
            let stored = self.workshop.stored(&base);
            stored.previous = Some(self.settings.theme);
            stored.save(&base);
            self.settings.theme = colors;
            self.settings.save(&base);
        }
        self.set_status(true, format!("Using {name}."));
    }

    fn remove_theme(&mut self, id: &str) {
        self.end_preview();
        match themes::remove(&self.base, id) {
            Ok(()) => self.set_status(true, "Removed the theme."),
            Err(e) => return self.set_status(false, e),
        }
        let base = self.base.clone();
        let stored = self.workshop.stored(&base);
        stored.forget(id);
        stored.save(&base);
        self.workshop.themes = None;
    }

    /// Takes in a file the player picked or dropped.
    fn open_workshop_file(&mut self, path: &str) {
        let path = Path::new(path);
        let ext = path.extension().unwrap_or_default().to_string_lossy();
        let Some(kind) = KINDS.iter().position(|k| ext.eq_ignore_ascii_case(k.ext)) else {
            return self.set_status(false, "The Workshop can't use this kind of file.");
        };
        let k = &KINDS[kind];
        let read = themes::read_limited(path, k.max)
            .and_then(|bytes| (k.check)(&bytes).map(|name| (bytes, name)));
        match read {
            Err(e) => self.set_status(false, e),
            Ok((bytes, _)) if k.warning.is_empty() => {
                self.tab = k.page;
                self.add_file(kind, None, &bytes);
            }
            Ok((bytes, name)) => {
                self.workshop.ask = Some(Ask {
                    kind,
                    name,
                    what: Source::File(bytes),
                })
            }
        }
    }

    fn add_file(&mut self, kind: usize, from: Option<&Item>, bytes: &[u8]) {
        match (KINDS[kind].add)(self, from.map(|i| i.id.as_str()), bytes) {
            Ok(said) => {
                if let Some(i) = from.filter(|_| KINDS[kind].remove.is_some()) {
                    let base = self.base.clone();
                    let stored = self.workshop.stored(&base);
                    stored.forget(&i.id);
                    stored.installed.push((i.id.clone(), i.sha256.clone()));
                    stored.save(&base);
                }
                self.set_status(true, said);
            }
            Err(e) => self.set_status(false, e),
        }
    }

    fn start_item(&mut self, i: Item) {
        let (tx, rx) = channel();
        let want = i.clone();
        std::thread::spawn(move || {
            let r = download(&format!("workshop/{}", want.file), want.size, &CURL)
                .ok_or("Could not download it. Check your connection and try again.".to_string())
                .and_then(|data| verify(&want, &data).map(|_| data));
            tx.send(r)
        });
        self.workshop.job = Some((i, rx));
    }

    /// Call every frame, on every page: takes dropped files and finished
    /// downloads, and ends a preview when the page is left.
    pub(crate) fn workshop_frame(&mut self, ui: &mut Ui) {
        let ours = |f: &String| {
            let ext = Path::new(f).extension().unwrap_or_default();
            KINDS.iter().any(|k| ext.eq_ignore_ascii_case(k.ext))
        };
        if self.setup.is_none() && ui.dropped.as_ref().is_some_and(ours) {
            if let Some(f) = ui.dropped.take() {
                self.tab = Tab::Workshop;
                self.open_workshop_file(&f);
            }
        }
        if !self.workshop_online() {
            self.workshop.job = None;
            self.workshop.incoming = None;
        }
        let done = match &self.workshop.job {
            Some((_, rx)) => match rx.try_recv() {
                Err(TryRecvError::Empty) => None,
                Ok(r) => Some(r),
                Err(TryRecvError::Disconnected) => Some(Err("The download stopped.".into())),
            },
            None => None,
        };
        if let Some(result) = done {
            if let Some((i, _)) = self.workshop.job.take() {
                match result {
                    Ok(bytes) => self.add_file(i.kind, Some(&i), &bytes),
                    Err(e) => self.set_status(false, e),
                }
            }
        }
        if self.tab != Tab::Workshop || self.setup.is_some() {
            self.end_preview();
            self.workshop.ask = None;
            self.workshop.remove_ask = None;
        }
    }

    pub(crate) fn draw_workshop(&mut self, ui: &mut Ui, (x, y, w, h): (i32, i32, i32, i32)) {
        if let Some(ask) = self.workshop.ask.take() {
            return self.draw_workshop_ask(ui, (x, y, w), ask);
        }
        let views = ["Themes", "Community", "Share"];
        if let Some(v) = ui.segmented(ID_VIEW, x, y + 2, &views, self.workshop.view) {
            self.workshop.view = v;
            self.workshop.mine = None;
            self.workshop.remove_ask = None;
        }
        if ui.pill(x + w - 120, y, 120, 30, "Import file", control()) {
            ui.open_picker(ID_IMPORT, picker::Kind::Workshop);
        }
        if let Some(p) = ui.picked(ID_IMPORT) {
            self.open_workshop_file(&p);
        }
        let bar = if self.workshop.preview.is_some() {
            50
        } else {
            0
        };
        let area = (x, y + 44, w, h - 44 - bar);
        match self.workshop.view {
            0 => self.draw_theme_page(ui, area),
            1 => self.draw_community(ui, area),
            _ => self.draw_share(ui, area),
        }
        if let (Some((name, colors)), true) = (self.workshop.preview.clone(), bar > 0) {
            let by = y + h - 42;
            ui.canvas.glass_card(x, by, w, 42, CARD_R);
            let text = format!("Trying {name}. It is not saved until you press Use.");
            let text = fit(&ui.canvas, &text, 13.0, false, w - 230);
            ui.canvas
                .text(x + 16, by + 14, 13.0, text_col(), &text, false);
            if ui.pill(x + w - 198, by + 6, 90, 30, "Cancel", control()) {
                self.end_preview();
            }
            if ui.pill(x + w - 100, by + 6, 90, 30, "Use", accent()) {
                self.use_theme(&name, colors);
            }
        }
    }

    /// Asks before something with a warning is added.
    fn draw_workshop_ask(&mut self, ui: &mut Ui, (x, y, w): (i32, i32, i32), ask: Ask) {
        let k = &KINDS[ask.kind];
        let lines = ui.canvas.wrap_lines(13.0, k.warning, w - 48).len() as i32;
        ui.canvas.glass_card(x, y, w, 60 + lines * 20 + 62, CARD_R);
        let title = format!("Add the {} \"{}\"?", k.one.to_lowercase(), ask.name);
        let title = fit(
            &ui.canvas,
            &drawable(&ui.canvas, &title),
            16.0,
            true,
            w - 48,
        );
        ui.canvas
            .text(x + 24, y + 20, 16.0, text_col(), &title, true);
        ui.canvas
            .text_wrapped(x + 24, y + 52, w - 48, 13.0, muted(), k.warning, 20);
        let by = y + 60 + lines * 20 + 10;
        if ui.escape || ui.pill(x + 24, by, 100, 34, "Cancel", control()) {
            return;
        }
        if ui.pill(x + 136, by, 100, 34, "Add", accent()) {
            match ask.what {
                Source::Catalogue(i) => self.start_item(i),
                Source::File(bytes) => self.add_file(ask.kind, None, &bytes),
            }
            return;
        }
        self.workshop.ask = Some(ask);
    }

    // ---------- themes ----------

    fn draw_theme_page(&mut self, ui: &mut Ui, (x, y, w, h): (i32, i32, i32, i32)) {
        // Keep the current colours, and go back.
        let (name, entered) = ui.path_field(ID_OWN_NAME, x, y, 210, "Name for your colours");
        if ui.pill(x + 220, y, 150, 30, "Save my colours", control()) || entered {
            self.save_own_theme(ui, &name);
        }
        if ui.pill(x + 380, y, 110, 30, "Open folder", control()) {
            save::open(&themes::folder(&self.base));
            self.workshop.themes = None;
        }
        let base = self.base.clone();
        if let Some(prev) = self.workshop.stored(&base).previous {
            let bx = x + w - 200;
            if ui.pill(bx, y, 200, 30, "Back to last theme", control()) {
                self.use_theme("the theme from before", prev);
            }
        }
        let own = self
            .workshop
            .themes
            .get_or_insert_with(|| themes::collection(&base))
            .clone();
        self.draw_theme_grid(ui, (x, y + 44, w, h - 44), &own);
    }

    fn save_own_theme(&mut self, ui: &mut Ui, name: &str) {
        let name = clean(name, themes::MAX_NAME, false);
        if name.is_empty() {
            return self.set_status(false, "Type a name for your colours first.");
        }
        let t = Theme {
            name,
            author: String::new(),
            colors: self.settings.theme,
        };
        match themes::add_own(&self.base, &t) {
            Ok(_) => {
                self.workshop.themes = None;
                ui.set_search_text(ID_OWN_NAME, "");
                let said = format!("Saved \"{}\". Open folder shows its file.", t.name);
                self.set_status(true, said);
            }
            Err(e) => self.set_status(false, e),
        }
    }

    /// Tiles of the given themes, then the built-in ones. A click tries one.
    fn draw_theme_grid(&mut self, ui: &mut Ui, (x, y, w, h): (i32, i32, i32, i32), own: &[Saved]) {
        const COLS: i32 = 4;
        const TILE_H: i32 = 118;
        const GAP: i32 = 10;
        let tw = (w - 14 - (COLS - 1) * GAP) / COLS;
        let built: Vec<(&str, [u32; 4])> =
            PRESETS.iter().chain(themes::BUILT_IN).copied().collect();
        let rows = |n: usize| (n as i32 + COLS - 1) / COLS;
        let tall = |n: usize| {
            if n == 0 {
                0
            } else {
                20 + rows(n) * (TILE_H + GAP) + 8
            }
        };
        let off = ui.scroll_area(
            SCROLL_THEMES,
            x,
            y,
            w,
            h,
            tall(own.len()) + tall(built.len()),
        );
        let mut top = y - off;
        let (mut try_on, mut remove) = (None, None);
        let groups = [
            (
                "Your themes",
                own.iter()
                    .map(|s| (s.theme.name.as_str(), s.theme.colors, Some(s)))
                    .collect::<Vec<_>>(),
            ),
            (
                "Built in",
                built.iter().map(|(n, c)| (*n, *c, None)).collect(),
            ),
        ];
        for (title, tiles) in &groups {
            if tiles.is_empty() {
                continue;
            }
            ui.section(x, top, title);
            for (i, (name, colors, saved)) in tiles.iter().enumerate() {
                let tx = x + i as i32 % COLS * (tw + GAP);
                let ty = top + 20 + i as i32 / COLS * (TILE_H + GAP);
                if ty > y + h || ty + TILE_H < y {
                    continue;
                }
                let used = self.settings.theme == *colors;
                let trying =
                    (self.workshop.preview.as_ref()).is_some_and(|(n, c)| n == name && c == colors);
                let author = saved.map_or("", |s| s.theme.author.as_str());
                draw_tile(ui, (tx, ty, tw, TILE_H), name, author, colors, used, trying);
                let mut taken = false;
                if let Some(s) = saved {
                    let asked = self.workshop.remove_ask.as_ref() == Some(&s.id);
                    let (bw, label) = if asked { (86, "Remove") } else { (24, "x") };
                    let (bx, by) = (tx + tw - bw - 12, ty + 12);
                    if ui.pill(bx, by, bw, 24, label, if asked { BAD } else { control() }) {
                        remove = Some((s.id.clone(), asked));
                        taken = true;
                    }
                }
                if !taken && ui.clicked(tx, ty, tw, TILE_H) {
                    try_on = Some((name.to_string(), *colors));
                }
            }
            top += tall(tiles.len());
        }
        ui.end_scroll_area();
        if let Some((name, colors)) = try_on {
            self.workshop.remove_ask = None;
            self.preview_theme(&name, colors);
        }
        match remove {
            Some((id, true)) => {
                self.workshop.remove_ask = None;
                self.remove_theme(&id);
            }
            Some((id, false)) => self.workshop.remove_ask = Some(id),
            None => (),
        }
    }

    // ---------- community ----------

    fn draw_community(&mut self, ui: &mut Ui, (x, y, w, h): (i32, i32, i32, i32)) {
        if !self.workshop_online() {
            ui.canvas.glass_card(x, y, w, 92, CARD_R);
            let text = "The online catalogue is off, so nothing is downloaded.";
            ui.canvas.text(x + 18, y + 16, 13.0, muted(), text, false);
            if ui.pill(x + 18, y + 46, 130, 30, "Open Extras", control()) {
                self.tab = Tab::Extras;
            }
            return self.draw_theme_grid(ui, (x, y + 106, w, h - 106), &[]);
        }
        let base = self.base.clone();
        self.workshop.update(&base);
        let mut kinds = vec!["All"];
        kinds.extend(KINDS.iter().map(|k| k.many));
        if let Some(k) = ui.segmented(ID_KIND, x, y + 1, &kinds, self.workshop.kind) {
            self.workshop.kind = k;
        }
        let search = ui.search_field(ID_SEARCH, x + w - 240, y, 240, "Search");
        let (mut y, mut h) = (y + 40, h - 40);
        if self.workshop.failed {
            let text = "The catalogue could not be loaded. This is the last copy.";
            ui.canvas.text(x + 2, y + 8, 12.0, muted(), text, false);
            if ui.pill(x + w - 100, y, 100, 28, "Try again", control()) {
                self.workshop.next = Some(Instant::now());
                self.workshop.failed = false;
            }
            y += 38;
            h -= 38;
        }
        let checking = self.workshop.incoming.is_some();
        let kind = self.workshop.kind.checked_sub(1);
        let stored = self.workshop.stored(&base);
        let empty = stored.items.is_empty();
        let shown: Vec<(Item, Option<bool>)> = stored
            .items
            .iter()
            .filter(|i| matches(i, kind, &search))
            // Some(true): added and current. Some(false): there is a newer one.
            .map(|i| (i.clone(), stored.sha_of(&i.id).map(|s| s == i.sha256)))
            .collect();
        if shown.is_empty() {
            let note = if checking {
                "Loading the catalogue..."
            } else if empty {
                "Nothing to show yet. These themes are built in."
            } else {
                "Nothing found."
            };
            let r = ui.card(x, y, w, 1);
            ui.canvas.row_text(x + 18, r, ROW, muted(), note, false);
            if empty {
                self.draw_theme_grid(ui, (x, y + ROW + 18, w, h - ROW - 18), &[]);
            }
            return;
        }

        const ITEM_H: i32 = 64;
        let content = shown.len() as i32 * ITEM_H + 4;
        let card_h = content.min(h);
        ui.canvas.glass_card(x, y, w, card_h, CARD_R);
        let off = ui.scroll_area(SCROLL_ITEMS, x, y, w, card_h, content);
        let busy = self.workshop.job.as_ref().map(|(i, _)| i.id.clone());
        let mut pressed = None;
        for (n, (i, have)) in shown.iter().enumerate() {
            let ry = y + 2 + n as i32 * ITEM_H - off;
            if ry > y + card_h || ry + ITEM_H < y {
                continue;
            }
            if n > 0 {
                ui.canvas
                    .fill_rect_a(x + 14, ry, w - 28, 1, line_col(), 0.7);
            }
            let k = &KINDS[i.kind];
            let c = &mut ui.canvas;
            let name = fit(c, &raw(&drawable(c, &i.name)), 14.0, true, w - 330);
            c.text(x + 18, ry + 12, 14.0, text_col(), &name, true);
            let nw = c.text_width(14.0, &name, true);
            let by = if i.author.is_empty() {
                k.one.to_string()
            } else {
                format!("{} by {}", k.one, drawable(c, &i.author))
            };
            c.text(x + 18 + nw + 10, ry + 14, 12.0, section_col(), &by, false);
            let about = fit(c, &raw(&drawable(c, &i.about)), 12.0, false, w - 260);
            c.text(x + 18, ry + 36, 12.0, muted(), &about, false);

            let (bx, by) = (x + w - 118, ry + 17);
            if busy.as_ref() == Some(&i.id) {
                ui.canvas
                    .text(bx, by + 8, 13.0, muted(), "Downloading...", false);
                continue;
            }
            let label = match have {
                Some(true) => "Remove",
                Some(false) => "Update",
                None => "Add",
            };
            let col = if *have == Some(true) {
                control()
            } else {
                accent()
            };
            if ui.pill(bx, by, 96, 30, label, col) && busy.is_none() {
                pressed = Some((i.clone(), *have == Some(true)));
            }
        }
        ui.end_scroll_area();
        match pressed {
            Some((i, true)) => self.remove_item(&i),
            Some((i, false)) if KINDS[i.kind].warning.is_empty() => self.start_item(i),
            Some((i, false)) => {
                self.workshop.ask = Some(Ask {
                    kind: i.kind,
                    name: i.name.clone(),
                    what: Source::Catalogue(i),
                })
            }
            None => (),
        }
    }

    fn remove_item(&mut self, i: &Item) {
        let Some(remove) = KINDS[i.kind].remove else {
            return;
        };
        self.end_preview();
        if let Err(e) = remove(self, &i.id) {
            return self.set_status(false, e);
        }
        let base = self.base.clone();
        let stored = self.workshop.stored(&base);
        stored.forget(&i.id);
        stored.save(&base);
        self.workshop.themes = None;
        self.set_status(true, format!("Removed \"{}\".", i.name));
    }

    // ---------- share ----------

    fn draw_share(&mut self, ui: &mut Ui, (x, y, w, _h): (i32, i32, i32, i32)) {
        const CARD_H: i32 = 420;
        let kinds: Vec<(&Kind, Share)> = KINDS
            .iter()
            .filter_map(|k| k.share.map(|s| (k, s)))
            .collect();
        let gap = 12;
        let colw = (w - gap) / 2;
        ui.section(x, y, "What to share");
        ui.canvas.glass_card(x, y + 18, colw, CARD_H, CARD_R);
        let (fx, fw) = (x + 18, colw - 36);
        let labels: Vec<&str> = kinds.iter().map(|k| k.1.label).collect();
        let pick = self.workshop.share.min(kinds.len() - 1);
        if let Some(v) = ui.segmented(ID_SHARE_KIND, fx, y + 34, &labels, pick) {
            self.workshop.share = v;
            self.workshop.mine = None;
            return;
        }
        let (kind, share) = kinds[pick];
        // Which one of theirs, for the kinds they can have several of.
        let mut key = Some(String::new());
        if let Some(list) = share.choices {
            if self.workshop.mine.is_none() {
                self.workshop.mine = Some(list(self));
                self.workshop.mine_at = 0;
            }
            let mine = self.workshop.mine.as_deref().unwrap_or_default();
            let (n, at) = (mine.len(), self.workshop.mine_at);
            key = mine.get(at).map(|m| m.0.clone());
            let text = match mine.get(at) {
                Some((_, name)) => format!("{name} ({} of {n})", at + 1),
                None => format!("You have no {} yet.", kind.many.to_lowercase()),
            };
            let text = fit(
                &ui.canvas,
                &drawable(&ui.canvas, &text),
                14.0,
                true,
                fw - 84,
            );
            ui.canvas.text(fx, y + 80, 14.0, text_col(), &text, true);
            if n > 1 {
                if ui.pill(fx + fw - 72, y + 74, 32, 28, "<", control()) {
                    self.workshop.mine_at = (at + n - 1) % n;
                }
                if ui.pill(fx + fw - 32, y + 74, 32, 28, ">", control()) {
                    self.workshop.mine_at = (at + 1) % n;
                }
            }
        } else {
            let text = match kind.id {
                "save" => "The save you are playing on.",
                _ => "The launcher's colours now.",
            };
            ui.canvas.text(fx, y + 80, 13.0, muted(), text, false);
        }
        let mut fields = [String::new(), String::new(), String::new()];
        let asks = [
            (ID_NAME, "Name", "e.g. Deep sea"),
            (ID_AUTHOR, "Nickname to show", "Not your real name"),
            (ID_ABOUT, "Short description", "One line about it"),
        ];
        for (n, (id, label, hint)) in asks.iter().enumerate() {
            let ry = y + 122 + n as i32 * 62;
            ui.canvas.text(fx, ry, 12.0, section_col(), label, false);
            let max = if n == 2 { MAX_ABOUT } else { themes::MAX_NAME };
            fields[n] = clean(&ui.path_field(*id, fx, ry + 18, fw, hint).0, max, false);
        }
        let by = y + 18 + CARD_H - 48;
        let go = ui.pill(fx, by, 110, 32, "Share", accent());
        let only = ui.pill(fx + 122, by, 170, 32, "Only make the file", control());

        let sx = x + colw + gap;
        ui.section(sx, y, "How it works");
        ui.canvas.glass_card(sx, y + 18, colw, CARD_H, CARD_R);
        let steps = [
            "1. Share makes a .zip with your file, shows it in its folder and opens a page on \
             GitHub with the form filled in. You need a GitHub account.",
            "2. Drag the .zip into the File box on that page, then press Create.",
            "3. We look at it, and add it to the catalogue if it fits.",
            "Nothing is sent by itself. The page is public: everyone can see your GitHub name, \
             the nickname and the file.",
            "A shared save holds progress only. Your player name and IDs are left out.",
            "Looks: only share pictures you made yourself, never pictures from a game.",
        ];
        let mut sy = y + 34;
        for s in steps {
            sy += ui
                .canvas
                .text_wrapped(sx + 18, sy, colw - 36, 13.0, muted(), s, 19)
                + 10;
        }
        if go || only {
            let made = match key {
                Some(key) => self.share_file(kind, share, &key, &fields, go),
                None => Err("There is nothing to share yet.".into()),
            };
            match made {
                Ok(said) => self.set_status(true, said),
                Err(e) => self.set_status(false, e),
            }
        }
    }

    /// Makes the file; with `online` also its .zip and the GitHub page.
    fn share_file(
        &self,
        kind: &Kind,
        share: Share,
        key: &str,
        [name, author, about]: &[String; 3],
        online: bool,
    ) -> Result<String, String> {
        if name.is_empty() {
            return Err("Type a name first.".into());
        }
        if online && author.is_empty() {
            return Err("Type the nickname to show first.".into());
        }
        let bytes = (share.make)(self, key, name, author)?;
        (kind.check)(&bytes)?;
        let dir: PathBuf = self.base.join("workshop").join("shared");
        let id = themes::own_id(name);
        let stem = id.trim_start_matches("own-");
        let file = format!("{stem}.{}", kind.ext);
        let err = |e: std::io::Error| format!("Could not write the file: {e}");
        fs::create_dir_all(&dir).map_err(err)?;
        fs::write(dir.join(&file), &bytes).map_err(err)?;
        if !online {
            save::open(&dir);
            return Ok(format!("Made {file}. You can send it to a friend."));
        }
        let zip = format!("{stem}.zip");
        let packed = zipped(&file, &bytes).ok_or("Could not make the .zip.")?;
        fs::write(dir.join(&zip), packed).map_err(err)?;
        save::open(&dir);
        assets::open_url(&issue_url(kind, name, author, about));
        Ok(format!("Made {zip}. Drag it into the File box on GitHub."))
    }
}

/// A small picture of the launcher in these colours, with the name under it.
fn draw_tile(
    ui: &mut Ui,
    (x, y, w, h): (i32, i32, i32, i32),
    name: &str,
    author: &str,
    colors: &[u32; 4],
    used: bool,
    trying: bool,
) {
    let [acc, panel, side, card] = *colors;
    ui.canvas.glass_card(x, y, w, h, CARD_R);
    let hov = ui.hover_t(x, y, w, h);
    let c = &mut ui.canvas;
    let (px, py, pw, ph) = (x + 8, y + 8, w - 16, 70);
    let text = themes::faint(colors);
    c.round_rect(px, py, pw, ph, 6, side);
    c.round_rect(px + 36, py, pw - 36, ph, 6, panel);
    c.fill_rect(px + 36, py, 6, ph, panel);
    c.round_rect(px + 6, py + 10, 24, 5, 2, acc);
    for i in 1..4 {
        c.round_rect(px + 6, py + 10 + i * 12, 20, 4, 2, text);
    }
    c.round_rect(px + 44, py + 10, pw - 54, 22, 4, card);
    c.round_rect(px + 50, py + 19, 40, 4, 2, text);
    c.round_rect(px + 44, py + 38, pw - 54, 22, 4, card);
    c.round_rect(px + pw - 42, py + 43, 26, 12, 4, acc);
    if trying || used || hov > 0.0 {
        let a = if trying || used { 1.0 } else { 0.5 * hov };
        c.border_impl(x, y, w, h, CARD_R, a, |_| accent());
    }
    let name = drawable(c, name);
    // Only the built-in themes have names to translate.
    let name = if author.is_empty() { name } else { raw(&name) };
    let name = fit(c, &name, 13.0, true, w - 20);
    c.text(x + 10, y + 84, 13.0, text_col(), &name, true);
    let sub = if used {
        "In use".to_string()
    } else if trying {
        "Trying it".to_string()
    } else if author.is_empty() {
        String::new()
    } else {
        format!("by {}", drawable(c, author))
    };
    let sub = fit(c, &sub, 11.0, false, w - 20);
    c.text(x + 10, y + 100, 11.0, muted(), &sub, false);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn docs() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workshop")
    }

    /// The catalogue every launcher reads: each item must be used exactly as
    /// written and its file must be the promised one.
    #[test]
    fn committed_catalogue_is_valid() {
        let text = fs::read(docs().join("index.json")).unwrap();
        assert!(text.len() as u64 <= MAX_INDEX);
        let v: Value = serde_json::from_slice(&text).unwrap();
        let all = items(&v).unwrap();
        let raw = v["items"].as_array().unwrap();
        assert!(!all.is_empty() && all.len() == raw.len(), "an item is bad");
        for (i, raw) in all.iter().zip(raw) {
            assert_eq!(raw["name"], i.name, "{}", i.id);
            assert_eq!(raw["author"], i.author, "{}", i.id);
            assert_eq!(raw["about"], i.about, "{}", i.id);
            let data = fs::read(docs().join(&i.file)).unwrap();
            assert_eq!(verify(i, &data), Ok(()), "{}", i.id);
            if KINDS[i.kind].id == "theme" {
                let t = Theme::parse(&data).unwrap();
                assert!(themes::readable(&t.colors), "{}", i.id);
            }
        }
        assert_eq!(
            fs::read_dir(docs().join("files")).unwrap().count(),
            all.len()
        );
    }

    fn sample() -> Value {
        json!({ "id": "tide", "kind": "theme", "name": "Tide", "author": "Pat",
            "about": "Calm sea", "file": "files/tide.spicetheme", "size": 5,
            "sha256": "a".repeat(64) })
    }

    #[test]
    fn items_that_break_the_rules_are_skipped() {
        assert!(item(&sample()).is_some());
        for (k, bad) in [
            ("id", json!("../x")),
            ("id", json!("own-tide")),
            ("id", json!("other")),
            ("kind", json!("program")),
            ("file", json!("https://example.com/tide.spicetheme")),
            ("file", json!("files/../tide.spicetheme")),
            ("size", json!(0)),
            ("size", json!(themes::MAX_BYTES + 1)),
            ("sha256", json!("A".repeat(64))),
            ("name", json!("\u{200b}")),
        ] {
            let mut v = sample();
            v[k] = bad.clone();
            assert_eq!(item(&v), None, "{k} {bad}");
        }
        let two = json!({ "version": 1, "items": [sample(), sample(), 5] });
        assert_eq!(items(&two).unwrap().len(), 1);
        assert!(items(&json!({ "version": 2, "items": [] })).is_none());
    }

    #[test]
    fn only_the_promised_file_is_used() {
        let data = Theme {
            name: "Tide".into(),
            author: String::new(),
            colors: [1, 2, 3, 4],
        }
        .to_bytes();
        let mut i = item(&sample()).unwrap();
        i.size = data.len() as u64;
        i.sha256 = updater::sha256(&data[..]).unwrap();
        assert_eq!(verify(&i, &data), Ok(()));
        let mut other = data.clone();
        other[20] ^= 1;
        assert!(verify(&i, &other).is_err());
        // The right hash of something that isn't a theme.
        i.size = 5;
        i.sha256 = updater::sha256(&b"hello"[..]).unwrap();
        assert!(verify(&i, b"hello").is_err());
    }

    #[test]
    fn search_state_and_kinds() {
        let i = item(&sample()).unwrap();
        assert!(matches(&i, None, " SEA pat ") && matches(&i, Some(0), ""));
        assert!(!matches(&i, Some(1), "") && !matches(&i, None, "sea cat"));
        let exts: Vec<_> = KINDS.iter().map(|k| k.ext).collect();
        assert_eq!(exts, EXTS);
        assert_eq!(free_name("Story", &["story".into()]), "Story 2");
        assert_eq!(free_name("???", &[]), "Shared");

        let base = std::env::temp_dir().join(format!("rios-workshop-{}", std::process::id()));
        fs::create_dir_all(&base).unwrap();
        let index = json!({ "version": 1, "items": [sample()] });
        Stored {
            checked: 7,
            items: vec![],
            index,
            installed: vec![("tide".into(), "x".into())],
            previous: Some([1, 2, 3, 4]),
        }
        .save(&base);
        let s = Stored::load(&base);
        assert_eq!((s.checked, s.items.len()), (7, 1));
        assert_eq!(
            (s.sha_of("tide"), s.previous),
            (Some("x"), Some([1, 2, 3, 4]))
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn looks_and_levels_are_checked_by_kind() {
        let kind = |id| KINDS.iter().find(|k| k.id == id).unwrap();
        let mut look = looks::Look {
            name: "Night".into(),
            ..Default::default()
        };
        let blue = looks::Colour {
            hue: -120,
            ..Default::default()
        };
        look.colours.insert(looks::WHOLE, blue);
        let look = looks::export_look(&look).unwrap();
        let level = br#"{"format":"spicelevel","version":1,"name":"Maze","map":304,
            "money":200,"wave_delay":30000,"enemy_health":0,"hexes":[],"entrances":[[2,3]],
            "bases":[{"x":4,"y":11,"hp":100,"look":3}],
            "waves":[{"type":"chain","delay":1000,"enemies":[[1,5,0]]}]}"#;
        assert_eq!((kind("look").check)(&look), Ok("Night".into()));
        assert_eq!((kind("level").check)(level), Ok("Maze".into()));
        assert!((kind("look").check)(level).is_err());
        assert!((kind("level").check)(&look).is_err());
        assert!((kind("look").check)(&look[..look.len() - 1]).is_err());
    }

    #[test]
    fn shared_file_is_one_file_in_a_zip() {
        let z = zipped("a.spicetheme", b"hello").unwrap();
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(z)).unwrap();
        assert_eq!(
            (z.len(), z.by_index(0).unwrap().name()),
            (1, "a.spicetheme")
        );
        let url = issue_url(&KINDS[0], "A & b", "Pat", "x=1#");
        assert!(url.ends_with("&kind=Theme&name=A%20%26%20b&author=Pat&about=x%3D1%23"));
    }
}
