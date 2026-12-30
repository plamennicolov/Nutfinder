//! Background work: scan the folders, prepare the files, then teach the search model about them.
//!
//! Two threads run independently, so thumbnails appear while the model is still loading, or without a model at all.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use chrono::Local;
use serde_json::{json, Value};

use crate::bin::{self, Bin};
use crate::config::{Choice, Config};
use crate::convert::convert;
use crate::copies::{Form, Sizes};
use crate::engine::{loader, Engine, Load};
use crate::error::{Error, Result};
use crate::fetch::Fetch;
use crate::filters;
use crate::hardware;
use crate::icons::{Icons, Pictures};
use crate::kinds::{ending, is_named, is_scan, is_sheet, is_slow};
use crate::logbook;
use crate::library::{File, Files, Kind, Library, Status, STYLES};
use crate::models::{model, Store, MODELS};
use crate::notes::{Fields, Notes};
use crate::programs::{self, Chosen, Program};
use crate::reader::{Part, Programs, Reader, Wanted};
use crate::revo::each_source;
use crate::safety::{is_inside, is_online_only, keeper, resolved, Guard};
use crate::scan::{found, is_under, scan};
use crate::search::{rank, readable_name};
use crate::shapes;
use crate::updates::Updates;
use crate::words::{in_english, query_words};

/// Letters of a note that a search model reads
const NOTE_READ: usize = 600;
/// Names or shapes that are learned together
const TOGETHER: usize = 32;
/// Groups of files in a row that could not be learned, before something else must be wrong
const FAILURES: usize = 5;
/// Files after which the space for the 3D copies is looked at again
const TRIM_AFTER: usize = 50;
/// How often the icons for Explorer follow the gallery
const ICONS_EVERY: Duration = Duration::from_secs(4);
/// Bytes that a reader may use at least
const LEAST_MEMORY: u64 = 2 << 30;
/// Bytes. A larger file takes too long to read just to turn its thumbnail
const QUICK: i64 = 20 << 20;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Gives a vector for each file
type Encode<'a> = &'a dyn Fn(&[Arc<File>]) -> Result<Vec<Vec<f32>>>;

/// Something that threads wait for
#[derive(Default)]
struct Signal {
    given: Mutex<bool>,
    changed: Condvar,
}

impl Signal {
    fn give(&self) {
        *lock(&self.given) = true;
        self.changed.notify_all();
    }

    fn clear(&self) {
        *lock(&self.given) = false;
    }

    fn is_given(&self) -> bool {
        *lock(&self.given)
    }

    fn wait(&self) {
        drop(self.changed.wait_while(lock(&self.given), |given| !*given));
    }

    fn wait_at_most(&self, time: Duration) {
        drop(self.changed.wait_timeout_while(lock(&self.given), time, |given| !*given));
    }
}

/// What the service needs to begin
pub struct Options {
    /// The folder of the app, with its programs
    pub root: PathBuf,
    /// The settings. The notes are next to them
    pub config: PathBuf,
    /// Of the app
    pub version: String,
    /// Files that are prepared at the same time. None: as many as suit this computer
    pub workers: Option<usize>,
}

/// What the window shows about the work in the background
#[derive(Default)]
struct State {
    /// {"stage": "scan"} or {"stage": "convert", "done": 1, "total": 2}
    task: Value,
    /// {"done": 1, "total": 2}
    embedding: Value,
    offline: Vec<PathBuf>,
    scan_error: Value,
    last_scan: Option<String>,
    /// ask, off, loading, downloading, ready or error
    model_state: &'static str,
    /// The one that is loaded or being loaded
    model_name: Option<&'static str>,
    model_error: Value,
    engine: Option<Arc<dyn Engine>>,
}

pub struct Service {
    config: RwLock<Config>,
    guard: Arc<Guard>,
    pub library: Library,
    pub notes: Notes,
    pub updates: Arc<Updates>,
    store: Store,
    load: Load,
    bin: Bin,
    /// One file is deleted at a time
    deleting: Mutex<()>,
    programs: Programs,
    workers: usize,
    state: Mutex<State>,
    /// There is something to scan
    wake: Signal,
    /// There is something to learn, or another model was chosen
    learn: Signal,
    model_changed: AtomicBool,
    /// The icons for Explorer, and that others are wanted now
    icons: Mutex<Option<Icons>>,
    icons_changed: Signal,
    /// The settings changed, so the running work has to begin again
    restart: AtomicBool,
    closed: AtomicBool,
    retry_failed: AtomicBool,
    settings: Mutex<()>,
    /// For the file that is open in the window, so that it never waits for the other files
    viewer: Mutex<Reader>,
    /// The number of this file. Work for one that was open before is given up
    viewed: AtomicI64,
    turning: Mutex<()>,
    packing: Mutex<()>,
    fetches: Mutex<HashMap<i64, Arc<Fetch>>>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

fn error_info(e: &Error, code: &str) -> Value {
    json!({"code": e.code().unwrap_or(code), "detail": e.to_string()})
}

/// Bytes that one reader may use, so that all of them together leave room for the rest of the computer
pub fn memory_for(readers: usize) -> u64 {
    LEAST_MEMORY.max(hardware::memory().unwrap_or(0) / 10 * 7 / readers as u64)
}

/// Look at the properties of the file once more. OneDrive may have moved it to the cloud since the scan
pub fn check_readable(file: &File) -> Result<()> {
    each_source(Path::new(&file.path), |path| match is_online_only(&std::fs::metadata(path)?) {
        true => Err(Error::OnlineOnly),
        false => Ok(()),
    })
}

impl Service {
    pub fn new(options: Options) -> Result<Arc<Self>> {
        let load = loader(&options.root);
        let service = Self::with(options, load, Box::new(bin::recycle))?;
        logbook::start(service.library.folder(), &service.guard)?;
        Ok(service)
    }

    /// The tests bring their own search model and their own Recycle Bin
    pub(crate) fn with(options: Options, load: Load, bin: Bin) -> Result<Arc<Self>> {
        let config = Config::load(&options.config, &options.root)?;
        let guard = Arc::new(Guard::new(&config.source_dirs));
        let library = Library::open(&config.index_dir, guard.clone())?;
        let programs = Programs::find(&options.root);
        let processors = std::thread::available_parallelism().map_or(2, usize::from);
        Ok(Arc::new(Self {
            notes: Notes::open(config.beside("notes.json"), guard.clone())?,
            updates: Arc::new(Updates::new(options.root, &options.version)),
            store: Store::new(config.models_dir.clone(), library.folder().join("ai"), guard.clone()),
            load,
            bin,
            deleting: Mutex::default(),
            viewer: Mutex::new(Reader::new(programs.clone(), library.work(), memory_for(2))),
            workers: options.workers.unwrap_or((processors / 3).clamp(1, 6)),
            programs,
            config: RwLock::new(config),
            guard,
            library,
            state: Mutex::new(State { model_state: "loading", ..State::default() }),
            wake: Signal::default(),
            learn: Signal::default(),
            model_changed: AtomicBool::new(false),
            icons: Mutex::default(),
            icons_changed: Signal::default(),
            restart: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            retry_failed: AtomicBool::new(false),
            settings: Mutex::default(),
            viewed: AtomicI64::new(0),
            turning: Mutex::default(),
            packing: Mutex::default(),
            fetches: Mutex::default(),
            threads: Mutex::default(),
        }))
    }

    /// Begin with the work in the background
    pub fn start(self: &Arc<Self>) {
        self.wake.give();
        let (scanning, learning, drawing) = (self.clone(), self.clone(), self.clone());
        lock(&self.threads).extend([
            std::thread::spawn(move || scanning.scan_loop()),
            std::thread::spawn(move || learning.learn_loop()),
            std::thread::spawn(move || drawing.icon_loop()),
        ]);
    }

    /// End the work in the background, and wait for it
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.wake.give();
        self.learn.give();
        self.icons_changed.give();
        for thread in lock(&self.threads).drain(..) {
            let _ = thread.join();
        }
        lock(&self.state).engine = None;
        lock(&self.viewer).stop();
        drop(lock(&self.packing));
    }

    pub fn config(&self) -> Config {
        self.config.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Change the settings and write them down. If that fails, nothing has changed
    fn change(&self, act: impl FnOnce(&mut Config)) -> Result<()> {
        let mut next = self.config();
        act(&mut next);
        next.save()?;
        *self.config.write().unwrap_or_else(PoisonError::into_inner) = next;
        Ok(())
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Whether the scan and what follows should end now
    fn is_stopping(&self) -> bool {
        self.is_closed() || self.restart.load(Ordering::SeqCst)
    }

    fn begin_again(&self) {
        self.restart.store(true, Ordering::SeqCst);
        self.wake.give();
    }

    pub fn rescan(&self, retry_failed: bool) {
        self.retry_failed.fetch_or(retry_failed, Ordering::SeqCst);
        self.wake.give();
    }

    pub fn status(&self) -> Value {
        let files = self.shown_files();
        let mut count = json!({"total": files.len()});
        let mut ends = HashSet::new();
        for f in &files {
            count[f.status.name()] = json!(count[f.status.name()].as_u64().unwrap_or(0) + 1);
            ends.insert(f.ending());
        }
        let kinds = crate::kinds::KINDS.iter().filter(|(_, all)| all.iter().any(|e| ends.contains(*e)));
        let state = lock(&self.state);
        let title = state.model_name.and_then(model).map(|m| m.title);
        let coming = state.model_name.filter(|_| state.model_state == "downloading");
        json!({
            "count": count, "types": kinds.map(|(name, _)| name).collect::<Vec<_>>(), "change": self.library.change(),
            "task": state.task, "embedding": state.embedding, "busy": !state.task.is_null() || self.wake.is_given(),
            "model": state.model_state, "model_title": title, "model_error": state.model_error,
            // Downloaded so far, and all
            "model_bytes": coming.and_then(|name| Some([self.store.done(name), model(name)?.bytes()])),
            "offline": state.offline, "scan_error": state.scan_error,
            "has_dirs": !self.config().source_dirs.is_empty(),
        })
    }

    pub fn last_scan(&self) -> Option<String> {
        lock(&self.state).last_scan.clone()
    }

    /// The files in the gallery, without those that are left out for their length
    pub fn shown_files(&self) -> Files {
        let mut files = self.library.files();
        files.retain(|f| f.status != Status::Long);
        files
    }

    // ---- icons in Explorer ----

    /// Keep icons for these files from now on. None: for no files. The ones that are there stay until someone removes them
    pub fn set_icons(&self, icons: Option<Icons>) {
        *lock(&self.icons) = icons;
        self.icons_changed.give();
    }

    fn icon_loop(&self) {
        let (mut pictures, mut seen) = (None, None);
        loop {
            match pictures {
                None => self.icons_changed.wait(),
                Some(_) => self.icons_changed.wait_at_most(ICONS_EVERY),
            }
            if self.is_closed() {
                return;
            }
            if self.icons_changed.is_given() {
                self.icons_changed.clear();
                (pictures, seen) = (lock(&self.icons).clone().map(Pictures::new), None);
            }
            let now = self.library.change();
            if let Some(pictures) = pictures.as_mut().filter(|_| seen != Some(now)) {
                match pictures.update(&self.library, &self.guard, &|| self.icons_changed.is_given()) {
                    Ok(()) => seen = Some(now),
                    Err(e) => log::warn!("the icons for Explorer could not be kept: {e}"),
                }
            }
        }
    }

    // ---- folders ----

    /// Replace the list of CAD folders. New ones must exist; known ones stay even if their drive is away
    pub fn set_folders(&self, wanted: &[String]) -> Result<Vec<PathBuf>> {
        let _one = lock(&self.settings);
        let before = self.config().source_dirs;
        let refuse = |code, path: &Path| Error::Known(code, path.to_string_lossy().into_owned());
        let mut folders: Vec<PathBuf> = Vec::new();
        for wanted in wanted {
            let mut path = PathBuf::from(wanted.trim());
            if !before.contains(&path) {
                if !path.is_absolute() || !path.is_dir() {
                    return Err(refuse("folder_not_found", &path));
                }
                path = resolved(&path);
                let index = self.library.folder();
                if is_inside(index, &path) || is_inside(&path, index) {
                    return Err(refuse("folder_contains_index", &path));
                }
            }
            if !folders.contains(&path) {
                folders.push(path);
            }
        }
        if folders != before {
            // The settings and notes may be in one of the folders
            let saved = self.change(|c| c.source_dirs = folders.clone());
            saved.map_err(|e| match e {
                Error::Io(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                    refuse("folder_contains_index", folders.last().map_or(Path::new(""), |f| f))
                }
                e => e,
            })?;
            self.guard.change(&folders);
            log::info!("CAD folders: {folders:?}");
            self.begin_again();
        }
        Ok(folders)
    }

    /// Lock a folder, so that no file in it or below can be deleted, or take its lock away
    pub fn set_lock(&self, folder: &Path, locked: bool) -> Result<()> {
        let _one = lock(&self.settings);
        let config = self.config();
        if locked && !config.source_dirs.iter().any(|d| d == folder) {
            return Err(Error::Known("folder_not_found", folder.to_string_lossy().into_owned()));
        }
        let _none = lock(&self.deleting); // a lock counts from the moment that the window shows it
        self.change(|c| {
            c.locked.retain(|d| d != folder);
            if locked {
                c.locked.push(folder.to_path_buf());
            }
        })?;
        log::info!("{} is {}", folder.display(), if locked { "locked" } else { "no longer locked" });
        Ok(())
    }

    /// The folders as the settings show them. A folder that was taken out of the gallery is still there while it is locked
    /// and its files are shown as part of another one
    pub fn folders(&self) -> Vec<Value> {
        let (files, config) = (self.library.files(), self.config());
        let inner = |d: &&PathBuf| !config.source_dirs.contains(d) && config.source_dirs.iter().any(|s| is_under(&d.to_string_lossy(), &s.to_string_lossy()));
        config.source_dirs.iter().chain(config.locked.iter().filter(inner)).map(|folder| {
            let inside = |f: &&Arc<File>| f.status != Status::Long && is_under(&f.path, &folder.to_string_lossy());
            json!({
                "path": folder, "files": files.iter().filter(inside).count(), "reachable": folder.is_dir(),
                "locked": config.locked.contains(folder), "listed": config.source_dirs.contains(folder),
            })
        }).collect()
    }

    // ---- deleting ----

    /// Refuse if a file must not be deleted. This changes nothing, and makes OneDrive download nothing
    pub fn check_deletable(&self, file: &File) -> Result<()> {
        let refuse = |code, about: &Path| Err(Error::Known(code, about.to_string_lossy().into_owned()));
        let path = Path::new(&file.path);
        match keeper(path, &self.config().locked) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return refuse("file_missing", path),
            Err(e) => return Err(e.into()),
            Ok(Some(folder)) => return refuse("delete_locked", folder),
            Ok(None) => {}
        }
        if is_scan(&file.ending()) { // its project lists it, and would point to nothing
            return refuse("delete_scan", path);
        }
        // Not through a link: what it leads to may be missing or elsewhere
        let about = match std::fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return refuse("file_missing", path),
            about => about?,
        };
        if is_online_only(&about) {
            return refuse("delete_online", path);
        }
        // Someone may have saved another version since the picture in the window was made
        let now = if about.is_symlink() { std::fs::metadata(path)? } else { about };
        if !now.is_file() || found(path, &now, None).is_none_or(|f| (f.size, f.mtime_ns) != (file.size, file.mtime_ns)) {
            return refuse("delete_changed", path);
        }
        bin::check(path, now.len())
    }

    /// Assemblies next to a part. They may need it, and only their own program knows
    pub fn assemblies_beside(&self, file: &File) -> Vec<String> {
        let whole = match file.ending().as_str() {
            "sldprt" | "sldasm" => "sldasm",
            "ipt" | "iam" => "iam",
            "scprt" | "scasm" => "scasm",
            _ => return Vec::new(),
        };
        let beside = |f: &&Arc<File>| f.id != file.id && f.ending() == whole && f.folder() == file.folder();
        self.library.files().iter().filter(beside).map(|f| f.name()).collect()
    }

    /// Move a file into the Recycle Bin. Its notes stay, so that they are there again if the file comes back.
    /// False if Windows did not say that it arrived there
    pub fn delete(&self, file: &File) -> Result<bool> {
        let _one = lock(&self.deleting);
        let done = self.check_deletable(file).and_then(|()| {
            if self.viewed.compare_exchange(file.id, 0, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
                lock(&self.viewer).stop(); // it may still have the file open
            }
            (self.bin)(Path::new(&file.path))
        });
        let is_kept = done.inspect_err(|e| {
            if matches!(e.code(), Some("file_missing" | "delete_changed")) {
                self.rescan(false);
            }
        })?;
        log::info!("{} was deleted, in the Recycle Bin: {is_kept}", file.path);
        self.library.deleted(file.id)?;
        if !lock(&self.state).task.is_null() { // a scan that is under way may have seen the file before
            self.rescan(false);
        }
        Ok(is_kept)
    }

    // ---- notes ----

    pub fn set_notes(&self, file: &File, fields: Fields, text: &str) -> Result<()> {
        self.notes.write(file, fields, text)?;
        self.library.renamed(&[file.id])?; // the search model reads the notes together with the name
        self.learn.give();
        Ok(())
    }

    /// Give a file the notes of one that is gone. False if that is not possible
    pub fn take_notes(&self, file: &File, path: &str) -> Result<bool> {
        let files = self.library.files();
        let done = self.notes.take(file, path, &files.iter().map(|f| f.path.as_str()).collect())?;
        if done {
            self.library.renamed(&[file.id])?;
            self.match_turn(file.id)?;
            self.learn.give();
        }
        Ok(done)
    }

    pub fn set_turn(&self, file: &File, turn: u8) -> Result<()> {
        self.notes.set_turn(file, turn)?;
        self.match_turn(file.id)?;
        self.learn.give();
        Ok(())
    }

    /// Quarter turns of a drawing: what the owner chose, or else what puts the text upright
    fn wanted_turn(&self, path: &str, facts: &serde_json::Map<String, Value>) -> u8 {
        let upright = || facts.get("upright").and_then(Value::as_u64).unwrap_or(0) as u8;
        self.notes.turn(path).unwrap_or_else(upright)
    }

    /// The turn that a drawing should have, if its thumbnail has another one
    fn new_turn(&self, f: &File) -> Option<(u8, u8)> {
        if f.status != Status::Ready || !is_sheet(&f.ending()) {
            return None;
        }
        let (turn, now) = (self.wanted_turn(&f.path, &f.facts), f.number("turn").unwrap_or(0.0) as u8);
        (turn != now).then_some((turn, now))
    }

    /// Turn the thumbnail of a drawing the way its owner wants to see it
    fn match_turn(&self, id: i64) -> Result<()> {
        let _one = lock(&self.turning);
        let Some(f) = self.library.get(id) else { return Ok(()) };
        if let Some((turn, now)) = self.new_turn(&f) {
            let thumb = self.library.thumb(id);
            let picture = lock(&self.viewer).turn(&thumb, (turn + 4 - now) % 4)?;
            self.guard.keep(&thumb, &picture, None)?;
            self.library.turned(&f, turn)?;
        }
        Ok(())
    }

    /// What a search model reads about a file
    fn described(&self, file: &File) -> String {
        let note: String = self.notes.words(&file.path).chars().take(NOTE_READ).collect();
        let name = readable_name(file.shown());
        if note.is_empty() { name } else { format!("{name}. {note}") }
    }

    // ---- 3D copies ----

    pub fn set_copies(&self, form: Form, limit_gb: Option<f64>) -> Result<()> {
        let _one = lock(&self.settings);
        self.change(|c| (c.copies, c.copies_limit_gb) = (form, limit_gb))?;
        self.begin_again(); // existing ones are changed over in the background
        Ok(())
    }

    fn copies_wanted(&self) -> (Form, Option<u64>) {
        let config = self.config();
        (config.copies, config.copies_limit_gb.map(|gb| (gb * (1u64 << 30) as f64) as u64))
    }

    /// What each choice in the settings would take. Files that were not measured yet count as average ones
    pub fn copies_report(&self) -> Value {
        let (all, sizes, config) = (self.library.files(), self.library.sizes(), self.config());
        let ahead = |f: &&Arc<File>| is_slow(&f.ending()) && matches!(f.status, Status::Ready | Status::Pending) && !f.has("picture_only");
        let files = all.iter().filter(ahead).count();
        let known: Vec<Sizes> = all.iter().filter(ahead).filter_map(|f| sizes.get(&f.id).copied()).collect();
        // Other files get a copy only when they are opened
        let opened: Vec<Sizes> = all.iter().filter(|f| !is_slow(&f.ending())).filter_map(|f| sizes.get(&f.id).copied().filter(|_| self.library.copies.find(f.id).is_some())).collect();
        let sum = |sizes: &[Sizes], form| sizes.iter().map(|s| s.of(form)).sum::<u64>();
        let full = |form| match (files, known.len()) {
            (0, _) => json!(0),
            (_, 0) => Value::Null,
            (all, some) => json!((sum(&known, form) as f64 / some as f64 * all as f64).round() as u64),
        };
        json!({
            "kind": config.copies.name(), "limit_gb": config.copies_limit_gb, "files": files, "measured": known.len(),
            "full": {"plain": full(Form::Plain), "compact": full(Form::Compact), "none": 0},
            "others": {"plain": sum(&opened, Form::Plain), "compact": sum(&opened, Form::Compact), "none": 0},
            "stored": self.library.copies.bytes(),
        })
    }

    /// Until a copy is opened it counts as last used when the CAD file changed, so recent work is kept longest
    fn store_copy(&self, file: &File, model: &[u8], used: Option<SystemTime>) -> Result<()> {
        let changed = SystemTime::UNIX_EPOCH + Duration::from_nanos(file.mtime_ns.max(0) as u64);
        let sizes = self.library.copies.store(file.id, self.copies_wanted().0, model, used.unwrap_or(changed))?;
        self.library.measured(file, sizes)
    }

    /// Give every copy the chosen form and add the missing ones, as far as they fit. Most recently used first
    fn keep_copies(&self) -> Result<()> {
        let (copies, (form, limit), sizes) = (&self.library.copies, self.copies_wanted(), self.library.sizes());
        let mut wanted = Vec::new();
        for f in self.library.with_status(Status::Ready).into_iter().filter(|f| !f.has("picture_only")) {
            let found = copies.find(f.id);
            if form != Form::None && (found.is_some() || is_slow(&f.ending())) {
                let last = found.map_or(f.mtime_ns, |(_, used)| crate::scan::nanoseconds(used));
                wanted.push((last, f.id, found.map(|(form, _)| form), f));
            }
        }
        wanted.sort_by_key(|(last, id, ..)| std::cmp::Reverse((*last, *id)));
        let (mut todo, mut left_out, mut used) = (Vec::new(), Vec::new(), 0);
        for (_, _, stored, f) in wanted {
            let size = sizes.get(&f.id).map(|s| s.of(form)); // not known: pack it, then see
            if limit.is_some_and(|limit| used + size.unwrap_or(0) > limit) { // the same rule as in trim
                left_out.push(f);
                continue;
            }
            used += size.unwrap_or(0);
            if stored != Some(form) || size.is_none() {
                todo.push(f);
            }
        }
        self.in_parallel("copies", todo, |reader, file| {
            if let Err(e) = self.keep_one(reader, file, form) {
                if !self.is_stopping() {
                    log::warn!("no 3D copy of {}: {e}", file.path);
                }
            }
        })?;
        if !self.is_stopping() { // the setting may have changed: the next round decides what goes
            left_out.iter().for_each(|f| copies.drop_except(f.id, form));
            copies.trim(form, limit);
        }
        Ok(())
    }

    fn keep_one(&self, reader: &mut Reader, file: &File, form: Form) -> Result<()> {
        // Rounded numbers cannot be made exact again, so that takes the CAD file. Everything else is repacked
        let again = form == Form::Plain && self.library.copies.has(file.id, Form::Compact);
        let found = if again { None } else { self.library.copies.read(file.id, false).unwrap_or_default() };
        let model = match found {
            Some(model) => model,
            None => {
                check_readable(file)?;
                reader.convert(Path::new(&file.path), Wanted::Model, None, &|| self.is_stopping())?.model
            }
        };
        self.store_copy(file, &model, None)
    }

    // ---- long PDF files ----

    /// Leave out PDF files with more than this many pages. None: show all
    pub fn set_pdf_pages(&self, most: Option<usize>) -> Result<()> {
        let _one = lock(&self.settings);
        self.change(|c| c.pdf_pages = most)?;
        self.library.limit_pages(most)?;
        self.begin_again(); // files that were only counted so far need a thumbnail now
        self.learn.give();
        Ok(())
    }

    /// Open files of this kind with this program from now on. None: as Windows does
    pub fn set_program(&self, kind: String, program: Option<Program>) -> Result<()> {
        let _one = lock(&self.settings);
        self.change(|c| {
            match program {
                Some(program) => c.programs.insert(kind, program),
                None => c.programs.remove(&kind),
            };
        })
    }

    /// The chosen programs, after those that have moved were found again
    pub fn follow_programs(&self) -> Result<Chosen> {
        let _one = lock(&self.settings);
        let moved = programs::moved(&self.config().programs);
        if !moved.is_empty() {
            self.change(|c| c.programs.extend(moved))?;
        }
        Ok(self.config().programs)
    }

    // ---- scanning and preparing ----

    fn scan_loop(&self) {
        loop {
            self.wake.wait();
            if self.is_closed() {
                return;
            }
            lock(&self.state).task = json!({"stage": "scan"});
            self.wake.clear();
            self.restart.store(false, Ordering::SeqCst);
            if let Err(e) = self.scan_once() {
                log::error!("the scan failed: {e}");
                lock(&self.state).scan_error = error_info(&e, "scan_failed");
            }
            lock(&self.state).task = Value::Null;
        }
    }

    fn scan_once(&self) -> Result<()> {
        let retry = self.retry_failed.swap(false, Ordering::SeqCst);
        let config = self.config();
        let found = scan(&config.source_dirs);
        let kept: Vec<_> = found.offline.iter().chain(&found.unreadable).cloned().collect();
        lock(&self.state).offline = found.offline;
        let (counts, followed) = self.library.sync(&found.files, &kept, retry)?;
        log::info!("scan: {} files, {counts:?}", found.files.len());
        self.library.limit_pages(config.pdf_pages)?;
        self.follow_notes(&followed.moved, &followed.added)?;
        {
            let mut state = lock(&self.state);
            state.last_scan = Some(Local::now().format("%Y-%m-%d %H:%M").to_string());
            state.scan_error = Value::Null;
        }
        self.learn.give();
        self.prepare_pending()?;
        let mut unnamed = self.library.with_status(Status::Ready);
        unnamed.retain(|f| is_named(&f.ending()) && !f.has("names"));
        self.in_parallel("names", unnamed, |reader, file| {
            let named = check_readable(file).and_then(|()| reader.names(Path::new(&file.path)));
            if let Err(e) = named.and_then(|names| self.library.named(file, names)) {
                log::warn!("no part names from {}: {e}", file.path);
            }
        })?;
        self.keep_copies()?;
        self.find_outlines()?;
        self.library.tidy()
    }

    fn follow_notes(&self, moved: &[(String, String)], added: &HashSet<String>) -> Result<()> {
        let files = self.library.files();
        let words = || files.iter().map(|f| self.notes.words(&f.path)).collect::<Vec<_>>();
        let before = words();
        self.notes.follow(&files, moved, added)?;
        let changed: Vec<_> = files.iter().zip(before.iter().zip(&words())).filter(|(_, (a, b))| a != b).map(|(f, _)| f.id).collect();
        if !changed.is_empty() {
            self.library.renamed(&changed)?;
        }
        for f in files.iter().filter(|f| self.new_turn(f).is_some()) {
            if let Err(e) = self.match_turn(f.id) {
                log::warn!("cannot turn the picture of {}: {e}", f.path);
            }
        }
        Ok(())
    }

    fn prepare_pending(&self) -> Result<()> {
        let fetched: HashSet<i64> = lock(&self.fetches).iter().filter(|(_, f)| !f.is_over()).map(|(id, _)| *id).collect();
        let mut todo = self.library.with_status(Status::Pending);
        todo.retain(|f| !fetched.contains(&f.id));
        todo.sort_by_key(|f| std::cmp::Reverse(f.mtime_ns)); // recent work first
        self.in_parallel("convert", todo, |reader, file| {
            if let Err(e) = self.prepare(reader, file, false) {
                log::error!("cannot keep what was made of {}: {e}", file.path);
            }
        })
    }

    /// Do something with each file, with a reader for every thread
    fn in_parallel(&self, stage: &str, todo: Files, act: impl Fn(&mut Reader, &File) + Sync) -> Result<()> {
        if todo.is_empty() || self.is_stopping() {
            return Ok(());
        }
        let begin = Instant::now();
        let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let report = |done: usize| lock(&self.state).task = json!({"stage": stage, "done": done, "total": todo.len()});
        report(0);
        let count = self.workers.min(todo.len());
        let reader = || Reader::new(self.programs.clone(), self.library.work(), memory_for(self.workers));
        let mut readers: Vec<_> = std::iter::repeat_with(reader).take(count).collect();
        if stage == "convert" {
            readers[0].check_graphics()?; // otherwise every single file would be marked as broken
        }
        std::thread::scope(|scope| for reader in readers {
            scope.spawn(|| {
                let mut reader = reader;
                while let Some(file) = todo.get(next.fetch_add(1, Ordering::Relaxed)).filter(|_| !self.is_stopping()) {
                    act(&mut reader, file);
                    let done = done.fetch_add(1, Ordering::Relaxed) + 1;
                    report(done);
                    if stage == "convert" && done.is_multiple_of(TRIM_AFTER) {
                        let (form, limit) = self.copies_wanted();
                        self.library.copies.trim(form, limit);
                    }
                }
            });
        });
        log::info!("{stage}: {} of {} files in {:.0} s", done.into_inner(), todo.len(), begin.elapsed().as_secs_f64());
        Ok(())
    }

    /// Make the thumbnail and the 3D copy of a file. `opened`: its owner opened it and it just came from OneDrive, so it is
    /// shown whatever its length. An error means that the result could not be kept
    fn prepare(&self, reader: &mut Reader, file: &File, opened: bool) -> Result<()> {
        let (path, end) = (Path::new(&file.path), file.ending());
        let stopping = || if opened { self.is_closed() } else { self.is_stopping() };
        let most = self.config().pdf_pages;
        let wanted = if is_slow(&end) { Wanted::Both } else { Wanted::Picture };
        let readable = if opened { Ok(()) } else { check_readable(file) };
        let made = readable.and_then(|()| reader.convert(path, wanted, most.filter(|_| !opened), &stopping));
        let made = match made {
            Ok(made) => made,
            Err(_) if stopping() => return Ok(()),
            Err(Error::OnlineOnly) => return self.library.moved_to_cloud(file).map(drop),
            Err(e @ Error::Known(..)) => return Err(e), // the file is not to blame
            // The drive went away: try again after the next scan
            Err(_) if !file.folder().is_dir() => return Ok(()),
            Err(e) => {
                log::warn!("cannot show {}: {e}", file.path);
                let reason = if e.is_missing_file() { "The file is no longer there".to_string() } else { e.to_string() };
                return self.library.failed(file, &reason).map(drop);
            }
        };
        let mut facts = made.facts;
        let pages = facts.get("pages").and_then(Value::as_u64).unwrap_or(0);
        let status = match most {
            Some(most) if end == "pdf" && pages > most as u64 => Status::Long,
            _ => Status::Ready,
        };
        if status == Status::Long && !opened {
            return self.library.converted(file, facts, status).map(drop);
        }
        if is_named(&end) {
            let names = reader.names(path).unwrap_or_else(|e| {
                log::warn!("no part names from {}: {e}", file.path);
                json!([])
            });
            facts.insert("names".into(), names);
        }
        if let Some(reason) = facts.get("reason") {
            log::warn!("only the stored picture of {}: {reason}", file.path);
        }
        let has_shape = !facts.contains_key("picture_only");
        if made.styles.iter().any(|s| !s.is_empty()) {
            facts.insert("lines".into(), json!(true)); // its thumbnail comes in every style
        }
        {
            let _one = lock(&self.turning);
            let thumb = self.library.thumb(file.id);
            self.guard.keep(&thumb, &made.picture, None)?;
            for (name, picture) in STYLES.iter().zip(&made.styles) {
                let styled = self.library.styled_thumb(file.id, name);
                if picture.is_empty() {
                    let _ = self.guard.remove(&styled); // from an earlier state of the file
                } else {
                    self.guard.keep(&styled, picture, None)?;
                }
            }
            let turn = if is_sheet(&end) { self.wanted_turn(&file.path, &facts) } else { 0 };
            if turn != 0 {
                self.guard.keep(&thumb, &reader.turn(&thumb, turn)?, None)?;
                facts.insert("turn".into(), json!(turn));
            }
            if !self.library.converted(file, facts, status)? {
                return Ok(()); // it changed meanwhile
            }
        }
        self.library.outlined(file, &made.outline)?;
        self.learn.give();
        if wanted == Wanted::Both && has_shape {
            if let Err(e) = self.store_copy(file, &made.model, None) { // keep_copies tries again
                log::warn!("no 3D copy of {}: {e}", file.path);
            }
        }
        Ok(())
    }

    /// For files from before version 0.15: the outermost points, for the time until the 3D view is loaded. Where finding
    /// them would take long, they are kept when the file is opened, see model()
    fn find_outlines(&self) -> Result<()> {
        let known = self.library.with_outline()?;
        let mut todo = self.library.with_status(Status::Ready);
        todo.retain(|f| !known.contains(&f.id) && !is_sheet(&f.ending()) && !f.has("picture_only")
            && (self.library.copies.find(f.id).is_some() || !is_slow(&f.ending()) && f.size <= QUICK));
        todo.sort_by_key(|f| std::cmp::Reverse(f.mtime_ns));
        self.in_parallel("outlines", todo, |reader, file| {
            let found = match self.find_outline(reader, file) {
                Err(_) if self.is_stopping() => return,
                Err(e @ Error::File(_)) => { // it would fail again
                    log::warn!("no outline of {}: {e}", file.path);
                    Ok(Vec::new())
                }
                found => found,
            };
            if let Err(e) = found.and_then(|points| self.library.outlined(file, &points)) {
                log::warn!("no outline of {}: {e}", file.path);
            }
        })
    }

    fn find_outline(&self, reader: &mut Reader, file: &File) -> Result<Vec<i16>> {
        let Ok(Some(model)) = self.library.copies.read(file.id, false) else {
            check_readable(file)?;
            return Ok(reader.convert(Path::new(&file.path), Wanted::Facts, None, &|| self.is_stopping())?.outline);
        };
        let copy = self.library.work().join(format!("{}.outline.glb", file.id));
        self.guard.keep(&copy, &model, None)?;
        let found = reader.outline(&copy);
        let _ = self.guard.remove(&copy);
        found
    }

    // ---- the file that is open ----

    /// Do something for the file that is open in the window. Work for another one is given up
    fn view<T>(&self, file: &File, act: impl FnOnce(&mut Reader, &dyn Fn() -> bool) -> Result<T>) -> Result<T> {
        check_readable(file)?;
        self.viewed.store(file.id, Ordering::SeqCst);
        let is_left = || self.viewed.load(Ordering::SeqCst) != file.id || self.is_closed();
        let mut reader = lock(&self.viewer);
        if is_left() {
            return Err(Error::Cancelled);
        }
        act(&mut reader, &is_left)
    }

    /// The 3D copy of a file, made now if there is none
    pub fn model(self: &Arc<Self>, file: &Arc<File>) -> Result<Vec<u8>> {
        match self.library.copies.read(file.id, true) {
            Ok(Some(model)) => return Ok(model),
            Ok(None) => {}
            Err(e) => log::warn!("the 3D copy of {} cannot be used: {e}", file.path),
        }
        let made = self.view(file, |reader, is_left| reader.convert(Path::new(&file.path), Wanted::Model, None, is_left))?;
        let (model, outline) = (made.model, made.outline);
        let (mine, file, copy) = (self.clone(), file.clone(), model.clone());
        std::thread::spawn(move || { // nobody should wait for the packing
            if let Err(e) = mine.library.outlined(&file, &outline) {
                log::warn!("no outline of {}: {e}", file.path);
            }
            let _one = lock(&mine.packing);
            if let Err(e) = mine.store_opened(&file, &copy) {
                log::warn!("no 3D copy of {}: {e}", file.path);
            }
        });
        Ok(model)
    }

    /// The 3D copy, only if it is there or quickly made: for the thumbnail that turns under the pointer
    pub fn quick_model(&self, file: &File) -> Result<Option<Vec<u8>>> {
        if let Ok(Some(model)) = self.library.copies.read(file.id, false) {
            return Ok(Some(model));
        }
        if is_slow(&file.ending()) || file.size > QUICK {
            return Ok(None);
        }
        let model = self.view(file, |reader, is_left| reader.convert(Path::new(&file.path), Wanted::Model, None, is_left))?.model;
        Ok(Some(model).filter(|m| !m.is_empty()))
    }

    fn store_opened(&self, file: &File, model: &[u8]) -> Result<()> {
        if self.is_closed() {
            return Ok(());
        }
        if self.library.is_current(file) {
            self.store_copy(file, model, Some(SystemTime::now()))?;
        }
        if !self.library.is_current(file) { // a scan found out meanwhile that the file has changed or is gone
            self.library.copies.drop_except(file.id, Form::None);
        }
        let (form, limit) = self.copies_wanted();
        self.library.copies.trim(form, limit);
        Ok(())
    }

    /// Save the file as a new STEP file. With a reader of its own, so that the window can go on
    pub fn convert(&self, file: &File, to: &Path) -> Result<Value> {
        let reader = Reader::new(self.programs.clone(), self.library.work(), memory_for(2));
        convert(reader, file, to, &|| self.is_closed())
    }

    /// The sizes of the pages of a PDF file or a drawing
    pub fn pages(&self, file: &File) -> Result<Value> {
        self.view(file, |reader, _| reader.pages(Path::new(&file.path)))
    }

    /// A part of a page of a PDF file or a drawing, as a PNG file
    pub fn draw(&self, file: &File, part: &Part) -> Result<Vec<u8>> {
        self.view(file, |reader, _| reader.draw(Path::new(&file.path), part))
    }

    /// Let OneDrive download a file that its owner opened, then prepare it like any other. Returns the progress
    pub fn fetch(self: &Arc<Self>, file: Arc<File>) -> Value {
        let mut fetches = lock(&self.fetches);
        let running = fetches.get(&file.id).filter(|f| !f.is_over()).cloned();
        let fetch = running.unwrap_or_else(|| {
            let (mine, id) = (self.clone(), file.id);
            let fetch = Fetch::start(file, move |file| mine.prepare_fetched(file));
            fetches.insert(id, fetch.clone());
            fetch
        });
        fetch.go_on();
        fetch.report()
    }

    pub fn fetching(&self, id: i64) -> Option<Arc<Fetch>> {
        lock(&self.fetches).get(&id).cloned()
    }

    fn prepare_fetched(&self, file: &File) -> Result<()> {
        match self.library.get(file.id) {
            // It had a thumbnail from before OneDrive took it away
            Some(now) if now.status != Status::Ready => {
                let mut reader = Reader::new(self.programs.clone(), self.library.work(), memory_for(2));
                self.prepare(&mut reader, &now, true)
            }
            _ => Ok(()),
        }
    }

    // ---- search ----

    pub fn search(&self, text: &str, files: Files) -> Searched {
        let read = filters::read(text);
        let mut files = files;
        files.retain(|f| read.conditions.iter().all(|c| c.fits(f)));
        if !read.conditions.is_empty() && query_words(&read.rest).is_empty() {
            return Searched { files, is_ranked: false, understood: read.labels, taken: read.taken, words_only: false };
        }
        let engine = lock(&self.state).engine.clone();
        let vector = engine.and_then(|engine| match engine.query(&in_english(&read.rest)) {
            Ok(vector) => Some(vector),
            Err(e) => { // for example the graphics driver was updated meanwhile
                log::error!("the search model did not answer, comparing words only: {e}");
                None
            }
        });
        let files = rank(&self.library, &files, &read.rest, vector.as_deref(), |f| self.notes.words(&f.path));
        Searched { files, is_ranked: true, understood: read.labels, taken: read.taken, words_only: vector.is_none() }
    }

    // ---- the search model ----

    pub fn choose_model(&self, name: Option<&str>) -> Result<()> {
        let choice = match name {
            None => Choice::Off,
            Some(name) if model(name).is_some() => Choice::Model(name.into()),
            Some(name) => return Err(Error::Known("unknown_model", name.into())),
        };
        let _one = lock(&self.settings);
        self.change(|c| c.model = choice)?;
        self.model_changed.store(true, Ordering::SeqCst);
        self.learn.give();
        Ok(())
    }

    /// Delete a downloaded model for all copies of the app, and what it knows about the files
    pub fn remove_model(&self, name: &str) -> Result<()> {
        let about = model(name).ok_or_else(|| Error::Known("unknown_model", name.into()))?;
        if self.config().model == Choice::Model(name.into()) || lock(&self.state).model_name == Some(name) {
            return Err(Error::Known("model_in_use", name.into()));
        }
        self.store.remove(name)?;
        self.library.forget_model(about.signature)
    }

    pub fn models_report(&self) -> Value {
        let files = self.library.files().len();
        let models: Vec<_> = MODELS.iter().map(|(name, m)| {
            let here = self.store.done(name);
            let suits = hardware::suits(m, m.bytes().saturating_sub(here), &self.store.folder(), files);
            json!({"name": name, "title": m.title, "bytes": m.bytes(), "here": here, "suits": suits})
        }).collect();
        let state = lock(&self.state);
        json!({
            "chosen": self.config().model.json(), "state": state.model_state, "error": state.model_error,
            "device": state.engine.as_ref().map(|e| e.device()), "models": models,
        })
    }

    fn is_unwanted(&self) -> bool {
        self.is_closed() || self.model_changed.load(Ordering::SeqCst)
    }

    /// Download the model if it is missing, then load it
    fn get_model(&self, name: &str) -> Result<Arc<dyn Engine>> {
        if !self.store.has(name) {
            lock(&self.state).model_state = "downloading";
            self.store.fetch(name, &|| self.is_unwanted())?;
            lock(&self.state).model_state = "loading";
        }
        (self.load)(&self.store, name, &|| self.is_unwanted())
    }

    fn learn_loop(&self) {
        self.store.gather(&|| self.is_closed());
        while !self.is_closed() {
            self.model_changed.store(false, Ordering::SeqCst);
            let choice = self.config().model;
            let known = match &choice {
                Choice::Model(name) => MODELS.iter().find(|(n, _)| n == name),
                _ => None,
            };
            {
                let mut state = lock(&self.state);
                (state.engine, state.model_error) = (None, Value::Null);
                state.model_name = known.map(|(name, _)| *name);
                state.model_state = if known.is_some() { "loading" } else if choice == Choice::Ask { "ask" } else { "off" };
            }
            let mut engine = None;
            let result = self.library.use_model(None).and_then(|()| {
                if let Some((name, about)) = known {
                    let loaded = self.get_model(name)?;
                    self.library.use_model(Some(about.signature))?;
                    let mut state = lock(&self.state);
                    (state.engine, state.model_state) = (Some(loaded.clone()), "ready");
                    engine = Some(loaded);
                }
                Ok(())
            });
            match result {
                Err(Error::Cancelled) => continue,
                Err(e) => {
                    log::error!("the search model could not be loaded: {e}");
                    let mut state = lock(&self.state);
                    (state.model_error, state.model_state) = (error_info(&e, "model_failed"), "error");
                }
                Ok(()) => {}
            }
            self.learn_files(engine);
        }
    }

    /// Look at new files until another model is chosen. Without a model only their shapes are noted
    fn learn_files(&self, engine: Option<Arc<dyn Engine>>) {
        while !self.is_unwanted() {
            self.learn.clear();
            if self.is_unwanted() { // it was said just before the signal was cleared
                return;
            }
            let thumbs = |files: &[Arc<File>]| files.iter().map(|f| self.library.thumb(f.id)).collect::<Vec<_>>();
            let result = self.embed(Kind::Shape, TOGETHER, &|files| thumbs(files).iter().map(|p| shapes::vector(p)).collect()).and_then(|()| {
                let Some(engine) = &engine else { return Ok(()) };
                self.embed(Kind::Name, TOGETHER, &|files| engine.names(&files.iter().map(|f| self.described(f)).collect::<Vec<_>>()))?;
                self.embed(Kind::Picture, engine.batch(), &|files| engine.pictures(&thumbs(files)))
            });
            if let Err(e) = result {
                log::error!("learning for the search failed: {e}");
                lock(&self.state).scan_error = error_info(&e, "embed_failed");
            }
            lock(&self.state).embedding = Value::Null;
            if !self.is_unwanted() {
                self.learn.wait();
            }
        }
    }

    fn embed(&self, kind: Kind, together: usize, encode: Encode) -> Result<()> {
        let todo = self.library.without_vector(kind);
        let mut failed = 0; // groups in a row
        for (n, files) in todo.chunks(together).enumerate() {
            if self.is_unwanted() {
                return Ok(());
            }
            lock(&self.state).embedding = json!({"done": n * together, "total": todo.len()});
            let files: Files = files.iter().filter(|f| kind == Kind::Name || self.library.thumb(f.id).is_file()).cloned().collect();
            if files.is_empty() {
                continue;
            }
            let read: Vec<_> = files.iter().map(|f| self.described(f)).collect();
            let vectors: Vec<Option<Vec<f32>>> = match encode(&files) {
                Ok(vectors) => vectors.into_iter().map(Some).collect(),
                Err(e) => { // one file that cannot be read must not keep the others from being learned
                    log::warn!("cannot learn {:?}: {e}", files.iter().map(|f| &f.path).collect::<Vec<_>>());
                    let one = |f: &Arc<File>| encode(std::slice::from_ref(f)).ok()?.pop();
                    if files.len() > 1 { files.iter().map(one).collect() } else { vec![None] }
                }
            };
            failed = if vectors.iter().any(Option::is_some) { 0 } else { failed + 1 };
            if failed == FAILURES {
                return Err(Error::File("no file could be learned".into()));
            }
            let mut again = false;
            let mut learned = Vec::new();
            for ((file, vector), read) in files.iter().zip(vectors).zip(read) {
                if kind == Kind::Name && self.described(file) != read { // the notes changed meanwhile
                    again = true;
                } else if let Some(vector) = vector {
                    learned.push((file.clone(), vector));
                }
            }
            self.library.add_vectors(kind, &learned)?;
            if again {
                self.learn.give();
            }
        }
        Ok(())
    }
}

pub struct Searched {
    pub files: Files,
    /// False if the text held only conditions, so that the files are in no order
    pub is_ranked: bool,
    /// The conditions, as they are shown
    pub understood: Vec<String>,
    /// The same, each with its words in the search
    pub taken: Vec<(String, String)>,
    /// Whether no search model took part
    pub words_only: bool,
}

/// The file that holds the model. For a scan in a project that is not the one that the gallery knows it by
pub fn source(file: &File) -> PathBuf {
    match file.facts.get("file").and_then(Value::as_str) {
        Some(model) => file.folder().join(model),
        None => PathBuf::from(&file.path),
    }
}

/// A file as the window sees it
pub fn describe(file: &File, notes: &Notes) -> Value {
    about(file, notes.get(&file.path).map(|n| json!({"fields": n.fields, "text": n.text})))
}

pub fn about(file: &File, notes: Option<Value>) -> Value {
    let name = file.name();
    let facts: serde_json::Map<String, Value> = file.facts.iter().filter(|(k, _)| *k != "text" && *k != "names")
        .map(|(k, v)| (k.clone(), v.clone())).collect();
    json!({
        "id": file.id, "name": name.strip_suffix(crate::revo::PROJECT).filter(|_| file.label.is_some()).unwrap_or(&name),
        "path": source(file), "shown": file.shown(), "ext": ending(file.shown()), "bytes": file.size,
        "modified": file.mtime_ns as f64 / 1e9, "status": file.status.name(), "error": file.error, "facts": facts,
        "revision": file.revision, "notes": notes,
    })
}
