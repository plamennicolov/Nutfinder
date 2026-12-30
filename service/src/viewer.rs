//! CAD files opened alone, without the gallery: each in a window of its own. There is no index, no search and no folder
//! to watch. What is made of a file stays in memory until its window closes, and nothing is written except by the reader,
//! in its own work folder.
//!
//! The windows ask with the same paths as the gallery, so both use the same page.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::Deserialize;
use serde_json::{json, Map};

use crate::api::{body, check, fine, not_shown, open, part_of, say, show_in_folder, Answer, Query, Refusal, Request, Response, Target};
use crate::config::chosen_programs;
use crate::convert::{convert, not_converted};
use crate::error::{Error, Result};
use crate::fetch::Fetch;
use crate::kinds::{is_known, is_sheet};
use crate::library::{File, Status};
use crate::programs::{self, Chosen};
use crate::reader::{Converted, Programs, Reader, Wanted};
use crate::safety::Guard;
use crate::scan::found;
use crate::service::{about, check_readable, memory_for, source};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Deserialize)]
struct Turn {
    turn: u8,
}

/// A file in a window
struct Opened {
    file: Mutex<File>,
    made: Mutex<Converted>,
    /// Locked while it works, so that two requests never read the file twice
    reader: Mutex<Reader>,
    fetch: Mutex<Option<Arc<Fetch>>>,
    is_closed: AtomicBool,
}

impl Opened {
    fn file(&self) -> File {
        lock(&self.file).clone()
    }

    /// Read the file, if that was not done yet. The result is in `file`, also if it cannot be shown
    fn prepare(&self) {
        let mut reader = lock(&self.reader);
        let file = self.file();
        if file.status != Status::Pending {
            return;
        }
        let made = self.read(&mut reader, &file);
        if !is_sheet(&file.ending()) {
            reader.stop(); // everything is in memory now
        }
        let mut now = lock(&self.file);
        match made {
            Ok(mut made) => {
                if let Some(turn) = made.facts.get("upright").cloned() {
                    made.facts.insert("turn".into(), turn); // so that its text can be read
                    made.picture.clear(); // it lies on its side
                }
                now.status = Status::Ready;
                now.facts = made.facts.clone();
                *lock(&self.made) = made;
            }
            Err(Error::OnlineOnly) => now.status = Status::Online,
            Err(e) => {
                now.status = Status::Failed;
                now.error = Some(if e.is_missing_file() { "The file is no longer there".into() } else { e.to_string() });
            }
        }
    }

    fn read(&self, reader: &mut Reader, file: &File) -> Result<Converted> {
        check_readable(file)?;
        let (path, is_closed) = (Path::new(&file.path), || self.is_closed.load(Ordering::Relaxed));
        if is_sheet(&file.ending()) {
            return reader.convert(path, Wanted::Picture, None, &is_closed);
        }
        // Drawing a picture of the model as well would only take time
        reader.convert(path, Wanted::ModelOrPicture, None, &is_closed)
    }

    fn close(&self) {
        self.is_closed.store(true, Ordering::Relaxed);
        if let Some(fetch) = &*lock(&self.fetch) {
            fetch.stop();
        }
    }
}

pub struct Viewer {
    programs: Programs,
    config: PathBuf,
    work: PathBuf,
    next: AtomicI64,
    open: Mutex<BTreeMap<i64, Arc<Opened>>>,
}

impl Viewer {
    /// `root`: the folder of the app. `config`: the settings of the gallery, which are only read. `work`: a folder that belongs to the viewer alone. It is emptied now
    pub fn new(root: &Path, config: PathBuf, work: PathBuf) -> Self {
        let _ = Guard::new(&[]).remove_folder(&work); // what a crash left behind
        Self { programs: Programs::find(root), config, work, next: AtomicI64::new(1), open: Mutex::default() }
    }

    /// The number of the file for its requests, and whether it was open already
    pub fn open(&self, path: &Path) -> (i64, bool) {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let name = path.to_string_lossy().into_owned();
        let mut open = lock(&self.open);
        if let Some((id, _)) = open.iter().find(|(_, o)| lock(&o.file).path == name) {
            return (*id, true);
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut file = match std::fs::metadata(&path).map(|about| found(&path, &about, None)) {
            Ok(Some(found)) => File::new(id, &found),
            Ok(None) => File::missing(id, name, "The name of this file cannot be used"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => File::missing(id, name, "The file is no longer there"),
            Err(e) => File::missing(id, name, &e.to_string()),
        };
        if file.status != Status::Failed && !is_known(&file.ending()) {
            file.status = Status::Failed;
            file.error = Some("Nutfinder does not know this kind of file".into());
        }
        let reader = Reader::new(self.programs.clone(), self.work.clone(), memory_for(2));
        open.insert(id, Arc::new(Opened {
            file: Mutex::new(file), made: Mutex::default(), reader: Mutex::new(reader), fetch: Mutex::default(),
            is_closed: AtomicBool::new(false),
        }));
        (id, false)
    }

    pub fn path(&self, id: i64) -> Option<String> {
        lock(&self.open).get(&id).map(|opened| opened.file().path)
    }

    /// The window of this file was closed
    pub fn close(&self, id: i64) {
        if let Some(opened) = lock(&self.open).remove(&id) {
            opened.close();
            lock(&opened.reader).stop();
        }
    }

    /// End everything, and leave nothing in the work folder
    pub fn close_all(&self) {
        let all = std::mem::take(&mut *lock(&self.open));
        all.values().for_each(|opened| opened.close());
        for opened in all.into_values() {
            lock(&opened.reader).stop();
        }
        let _ = Guard::new(&[]).remove_folder(&self.work);
    }

    pub fn answer(&self, request: &Request) -> Response {
        Response::of(request, |parts, query| self.route(request, parts, query))
    }

    fn route(&self, request: &Request, parts: &[&str], query: &Query) -> Answer {
        let find = |id: &str| {
            let id: i64 = id.parse().ok()?;
            lock(&self.open).get(&id).cloned()
        };
        let find = |id: &str| find(id).ok_or(Refusal::new(404, "file_not_found"));
        let describe = |opened: &Opened| {
            let mut about = about(&opened.file(), None);
            if about["name"] == "" {
                about["name"] = json!(opened.file().path);
            }
            say(about)
        };
        match (request.method, parts) {
            ("GET", ["api", "files", id]) => describe(&*find(id)?),
            ("POST", ["api", "files", id, "prepare"]) => {
                let opened = find(id)?;
                opened.prepare();
                describe(&opened)
            }
            ("GET", ["thumb", id]) => {
                let picture = lock(&find(id)?.made).picture.clone();
                if picture.is_empty() {
                    return Err(Refusal::new(404, "no_thumbnail"));
                }
                Ok(Response::data("image/webp", false, picture))
            }
            ("GET", ["api", "model", id]) => {
                let opened = find(id)?;
                let take = || std::mem::take(&mut lock(&opened.made).model); // it can be large, and the window asks once
                let mut model = take();
                if model.is_empty() { // the page was loaded again
                    lock(&opened.file).status = Status::Pending;
                    opened.prepare();
                    model = take();
                }
                if model.is_empty() {
                    return Err(Refusal::new(404, "no_3d"));
                }
                Ok(Response::data("model/gltf-binary", false, model))
            }
            ("GET", ["api", "pages", id]) => {
                let (opened, file) = Self::sheet(find(id)?)?;
                let pages = lock(&opened.reader).pages(Path::new(&file.path)).map_err(|e| not_shown(&e, "no_pages"))?;
                say(json!({"pages": pages}))
            }
            ("GET", ["api", "pages", id, page]) => {
                let (opened, file) = Self::sheet(find(id)?)?;
                let part = part_of(page, query)?;
                let picture = lock(&opened.reader).draw(Path::new(&file.path), &part).map_err(|e| not_shown(&e, "no_pages"))?;
                Ok(Response::data("image/png", false, picture))
            }
            ("POST", ["api", "files", id, "turn"]) => {
                let (opened, _) = Self::sheet(find(id)?)?;
                let Turn { turn } = body(request)?;
                check(turn < 4)?;
                lock(&opened.file).facts.insert("turn".into(), json!(turn)); // only for this window
                describe(&opened)
            }
            ("POST", ["api", "files", id, "fetch"]) => say(Self::fetch(&find(id)?)),
            ("GET", ["api", "files", id, "fetch"]) => {
                let running = lock(&find(id)?.fetch).clone().ok_or(Refusal::new(404, "not_fetching"))?;
                say(running.report())
            }
            ("POST", ["api", "files", id, "fetch", "stop"]) => {
                if let Some(running) = &*lock(&find(id)?.fetch) {
                    running.stop();
                }
                fine()
            }
            ("POST", ["api", "files", id, "open"]) => {
                let path = source(&find(id)?.file());
                if query.text("how") == "app" { open(&path, &self.chosen()) } else { show_in_folder(&path) }
            }
            ("POST", ["api", "files", id, "convert"]) => {
                let (opened, to) = (find(id)?, body::<Target>(request)?.path);
                let reader = Reader::new(self.programs.clone(), self.work.clone(), memory_for(2));
                let done = convert(reader, &opened.file(), &to, &|| opened.is_closed.load(Ordering::Relaxed));
                say(done.map_err(not_converted)?)
            }
            ("GET", ["api", "programs"]) => say(programs::report(&self.chosen())),
            _ => Err(Refusal::new(404, "not_found")),
        }
    }

    /// The programs chosen in the gallery, which may have changed since
    fn chosen(&self) -> Chosen {
        let mut chosen = chosen_programs(&self.config);
        chosen.extend(programs::moved(&chosen));
        chosen
    }

    fn sheet(opened: Arc<Opened>) -> Result<(Arc<Opened>, File), Refusal> {
        let file = opened.file();
        if !is_sheet(&file.ending()) {
            return Err(Refusal::new(409, "not_a_sheet"));
        }
        check_readable(&file).map_err(|e| not_shown(&e, "no_pages"))?;
        Ok((opened, file))
    }

    /// Let OneDrive download the file, because its owner opened it, then read it
    fn fetch(opened: &Arc<Opened>) -> serde_json::Value {
        let mut fetch = lock(&opened.fetch);
        let running = fetch.take().filter(|f| !f.is_over()).unwrap_or_else(|| {
            let mine = opened.clone();
            Fetch::start(Arc::new(opened.file()), move |_| {
                lock(&mine.file).status = Status::Pending;
                mine.prepare();
                Ok(())
            })
        });
        running.go_on();
        let report = running.report();
        *fetch = Some(running);
        report
    }
}

impl File {
    fn missing(id: i64, path: String, reason: &str) -> Self {
        Self {
            id, path, size: 0, mtime_ns: 0, status: Status::Failed, error: Some(reason.into()), facts: Map::new(),
            revision: 0, label: None,
        }
    }
}
