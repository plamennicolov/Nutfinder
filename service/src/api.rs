//! The answers to the window. Its page asks with paths such as /api/files?q=wheel, as it would ask a web server.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::convert::not_converted;
use crate::copies::Form;
use crate::error::{Error, Result};
use crate::kinds::{endings, is_sheet, KINDS};
use crate::library::{File, Files, Status, STYLES};
use crate::notes::Fields;
use crate::programs::{self, Refused};
use crate::reader::Part;
use crate::safety::is_same;
use crate::scan::is_under;
use crate::search::{by_likeness, similar};
use crate::service::{describe, source, Service};

/// Letters of a search
const LONGEST: usize = 300;
/// Notes of files that are gone, for one file
const LOST: usize = 50;

pub struct Request<'a> {
    pub method: &'a str,
    /// With what follows the question mark
    pub path: &'a str,
    pub body: &'a [u8],
}

pub struct Response {
    pub status: u16,
    /// Its type, as in Content-Type
    pub kind: &'static str,
    /// Whether the window may keep it. What it keeps, it must ask about again
    pub may_keep: bool,
    pub body: Vec<u8>,
}

impl Response {
    pub fn json(status: u16, body: &Value) -> Self {
        Self { status, kind: "application/json", may_keep: false, body: body.to_string().into_bytes() }
    }

    pub fn data(kind: &'static str, may_keep: bool, body: Vec<u8>) -> Self {
        Self { status: 200, kind, may_keep, body }
    }

    /// Take the address of a request apart, and make a response of a refusal too
    pub fn of(request: &Request, route: impl FnOnce(&[&str], &Query) -> Answer) -> Self {
        let (path, query) = request.path.split_once('?').unwrap_or((request.path, ""));
        let query = Query(form_urlencoded::parse(query.as_bytes()).into_owned().collect());
        let parts: Vec<_> = path.trim_matches('/').split('/').collect();
        route(&parts, &query).unwrap_or_else(|Refusal(status, detail)| Self::json(status, &json!({"detail": detail})))
    }
}

/// An answer that is not what was asked for
pub struct Refusal(u16, Value);

impl Refusal {
    pub fn new(status: u16, code: &str) -> Self {
        Self(status, json!({"code": code}))
    }

    pub fn with(status: u16, detail: Value) -> Self {
        Self(status, detail)
    }

    /// With the reason, which may be shown
    fn because(status: u16, code: &str, e: &Error) -> Self {
        Self(status, json!({"code": code, "detail": e.to_string()}))
    }
}

/// Something in the app itself went wrong
impl From<Error> for Refusal {
    fn from(e: Error) -> Self {
        log::error!("a request failed: {e}");
        Self::because(500, e.code().unwrap_or("failed"), &e)
    }
}

impl From<std::io::Error> for Refusal {
    fn from(e: std::io::Error) -> Self {
        Error::from(e).into()
    }
}

pub type Answer = std::result::Result<Response, Refusal>;

/// What follows the question mark
pub struct Query(HashMap<String, String>);

impl Query {
    pub fn text(&self, name: &str) -> &str {
        self.0.get(name).map_or("", String::as_str)
    }

    fn number<T: std::str::FromStr + PartialOrd>(&self, name: &str, usual: Option<T>, allowed: impl Fn(&T) -> bool) -> Result<T, Refusal> {
        let given = self.0.get(name).map(|v| v.parse().ok()).unwrap_or(usual);
        given.filter(allowed).ok_or_else(|| Refusal::new(422, "bad_request"))
    }
}

pub fn body<T: DeserializeOwned>(request: &Request) -> Result<T, Refusal> {
    serde_json::from_slice(request.body).map_err(|_| Refusal::new(422, "bad_request"))
}

pub fn check(is_fine: bool) -> Result<(), Refusal> {
    if is_fine { Ok(()) } else { Err(Refusal::new(422, "bad_request")) }
}

pub fn fine() -> Answer {
    Ok(Response::json(200, &json!({"ok": true})))
}

pub fn say(body: Value) -> Answer {
    Ok(Response::json(200, &body))
}

#[derive(Deserialize)]
struct Folders {
    source_dirs: Vec<String>,
}

#[derive(Deserialize)]
struct Lock {
    path: PathBuf,
    locked: bool,
}

#[derive(Deserialize)]
struct Copies {
    kind: String,
    limit_gb: Option<f64>,
}

#[derive(Deserialize)]
struct Pages {
    pages: Option<usize>,
}

#[derive(Deserialize)]
struct Paths {
    paths: Vec<PathBuf>,
}

#[derive(Deserialize)]
struct Written {
    fields: Fields,
    text: String,
}

#[derive(Deserialize)]
struct Turn {
    turn: u8,
}

#[derive(Deserialize)]
struct Chosen {
    model: Option<String>,
}

#[derive(Deserialize)]
struct Lost {
    path: String,
}

/// Where a new file goes
#[derive(Deserialize)]
pub struct Target {
    pub path: PathBuf,
}

#[derive(Deserialize)]
struct Opener {
    kind: String,
    /// None: as Windows does
    path: Option<String>,
}

impl Service {
    pub fn answer(self: &Arc<Self>, request: &Request) -> Response {
        Response::of(request, |parts, query| self.route(request, parts, query))
    }

    fn route(self: &Arc<Self>, request: &Request, parts: &[&str], query: &Query) -> Answer {
        match (request.method, parts) {
            ("GET", ["api", "status"]) => say(self.status()),
            ("GET", ["api", "files"]) => self.list(query),
            ("GET", ["api", "similar", id]) => {
                let file = self.file(id)?;
                let found = similar(&self.library, &self.chosen(query), &file).ok_or(Refusal::new(409, "not_searchable_yet"))?;
                say(self.page(&found, query)?)
            }
            ("GET", ["api", "files", id]) => say(describe(&*self.file(id)?, &self.notes)),
            ("GET", ["api", "file-at"]) => {
                let files = self.library.files();
                let file = files.iter().find(|f| is_same(&f.path, query.text("path"))).ok_or(Refusal::new(404, "not_in_gallery"))?;
                say(describe(file, &self.notes))
            }
            ("GET", ["thumb", id]) => {
                let id = id.parse().map_err(|_| Refusal::new(404, "no_thumbnail"))?;
                let style = STYLES.iter().find(|s| **s == query.text("style"));
                let styled = style.and_then(|s| std::fs::read(self.library.styled_thumb(id, s)).ok());
                let data = styled.map_or_else(|| std::fs::read(self.library.thumb(id)), Ok).map_err(|_| Refusal::new(404, "no_thumbnail"))?;
                Ok(Response::data("image/webp", true, data))
            }
            ("GET", ["api", "counts"]) => say(self.counts(query)),
            ("GET", ["api", "model", id]) if query.text("quick") == "true" => {
                let model = self.quick_model(&*self.file(id)?).map_err(|e| not_shown(&e, "no_3d"))?;
                Ok(Response::data("model/gltf-binary", true, model.ok_or(Refusal::new(404, "no_copy"))?))
            }
            ("GET", ["api", "model", id]) => {
                let model = self.model(&self.file(id)?).map_err(|e| not_shown(&e, "no_3d"))?;
                Ok(Response::data("model/gltf-binary", true, model))
            }
            ("GET", ["api", "outline", id]) => say(json!({"points": self.library.outline(self.file(id)?.id)?})),
            ("GET", ["api", "pages", id]) => {
                let pages = self.pages(&*self.sheet(id)?).map_err(|e| not_shown(&e, "no_pages"))?;
                say(json!({"pages": pages}))
            }
            ("GET", ["api", "pages", id, page]) => self.draw_part(id, page, query),
            ("POST", ["api", "files", id, "fetch"]) => say(self.fetch(self.file(id)?)),
            ("GET", ["api", "files", id, "fetch"]) => {
                let running = self.fetching(self.file(id)?.id).ok_or(Refusal::new(404, "not_fetching"))?;
                say(running.report())
            }
            ("POST", ["api", "files", id, "fetch", "stop"]) => {
                if let Some(running) = self.fetching(self.file(id)?.id) {
                    running.stop();
                }
                fine()
            }
            ("POST", ["api", "files", id, "notes"]) => {
                let file = self.file(id)?;
                let Written { fields, text } = body(request)?;
                let short = |text: &str, most| text.chars().count() <= most;
                check(fields.len() <= 40 && fields.iter().all(|(n, v)| short(n, 60) && short(v, 2000)) && short(&text, 20_000))?;
                self.set_notes(&file, fields, &text)?;
                say(describe(&file, &self.notes))
            }
            ("POST", ["api", "files", id, "turn"]) => {
                let file = self.sheet(id)?;
                let Turn { turn } = body(request)?;
                check(turn < 4)?;
                self.set_turn(&file, turn)?;
                say(describe(&*self.file(id)?, &self.notes))
            }
            ("GET", ["api", "files", id, "lost-notes"]) => {
                let (file, files) = (self.file(id)?, self.library.files());
                let mut lost = self.notes.lost(&files.iter().map(|f| f.path.as_str()).collect());
                by_likeness(&file, &mut lost);
                let lost: Vec<_> = lost.iter().take(LOST)
                    .map(|(path, n)| json!({"path": path, "fields": n.fields, "text": n.text, "changed": n.changed})).collect();
                say(json!({"notes": lost}))
            }
            ("POST", ["api", "files", id, "lost-notes"]) => {
                let file = self.file(id)?;
                if !self.take_notes(&file, &body::<Lost>(request)?.path)? {
                    return Err(Refusal::new(409, "notes_not_free"));
                }
                say(describe(&file, &self.notes))
            }
            // Whether a file can be deleted, and what is worth knowing before
            ("GET", ["api", "files", id, "delete"]) => {
                let file = self.file(id)?;
                self.check_deletable(&file).map_err(not_deleted)?;
                say(json!({"path": file.path, "assemblies": self.assemblies_beside(&file)}))
            }
            ("POST", ["api", "files", id, "delete"]) => {
                let file = self.file(id)?;
                check(body::<Lost>(request)?.path == file.path)?; // the one that was confirmed
                say(json!({"recycled": self.delete(&file).map_err(not_deleted)?}))
            }
            ("POST", ["api", "files", id, "convert"]) => {
                let (file, to) = (self.file(id)?, body::<Target>(request)?.path);
                say(self.convert(&file, &to).map_err(not_converted)?)
            }
            ("POST", ["api", "locks"]) => {
                let Lock { path, locked } = body(request)?;
                match self.set_lock(&path, locked) {
                    Err(Error::Known(code, path)) => Err(Refusal(400, json!({"code": code, "path": path}))),
                    done => done.map_err(Refusal::from).and_then(|()| fine()),
                }
            }
            ("POST", ["api", "files", id, "open"]) => {
                let path = source(&*self.file(id)?);
                if query.text("how") == "app" { open(&path, &self.follow_programs()?) } else { show_in_folder(&path) }
            }
            ("GET", ["api", "programs"]) => say(programs::report(&self.follow_programs()?)),
            ("GET", ["api", "programs", "offered"]) => say(json!(programs::offered())),
            ("POST", ["api", "programs"]) => {
                let Opener { kind, path } = body(request)?;
                check(programs::is_choosable(&kind))?;
                let program = path.map(|p| programs::find(&kind, &p).ok_or(Refusal::new(422, "not_a_program"))).transpose()?;
                self.set_program(kind, program)?;
                say(programs::report(&self.config().programs))
            }
            ("GET", ["api", "library"]) => say(self.about_library()),
            ("POST", ["api", "library"]) => {
                let Folders { source_dirs } = body(request)?;
                check(source_dirs.len() <= 200)?;
                match self.set_folders(&source_dirs) {
                    Ok(folders) => say(json!({"source_dirs": folders})),
                    Err(Error::Known(code, path)) => Err(Refusal(400, json!({"code": code, "path": path}))),
                    Err(e) => Err(e.into()),
                }
            }
            ("POST", ["api", "pdf-pages"]) => {
                let Pages { pages } = body(request)?;
                check(pages.is_none_or(|n| (1..=1_000_000).contains(&n)))?;
                self.set_pdf_pages(pages)?;
                fine()
            }
            ("POST", ["api", "copies"]) => {
                let Copies { kind, limit_gb } = body(request)?;
                check(limit_gb.is_none_or(|gb| gb > 0.0 && gb <= 100_000.0))?;
                self.set_copies(Form::chosen(&kind).ok_or(Refusal::new(422, "bad_request"))?, limit_gb)?;
                fine()
            }
            ("POST", ["api", "search-model"]) => {
                self.choose_model(body::<Chosen>(request)?.model.as_deref()).map_err(model_refused)?;
                say(self.models_report())
            }
            ("POST", ["api", "search-model", name, "remove"]) => {
                self.remove_model(name).map_err(model_refused)?;
                say(self.models_report())
            }
            ("POST", ["api", "folders"]) => { // which of the things dropped on the window are folders
                let Paths { paths } = body(request)?;
                check(paths.len() <= 200)?;
                say(json!({"folders": paths.iter().filter(|p| p.is_absolute() && p.is_dir()).collect::<Vec<_>>()}))
            }
            ("POST", ["api", "rescan"]) => {
                self.rescan(query.text("retry_failed") == "true");
                fine()
            }
            ("POST", ["api", "support"]) => opened(programs::open_support(), "The page for support"),
            ("GET", ["api", "updates"]) => say(self.updates.report()),
            (method, ["api", "updates", action @ ..]) => self.update(method, action),
            _ => Err(Refusal::new(404, "not_found")),
        }
    }

    fn update(&self, method: &str, action: &[&str]) -> Answer {
        let updates = &self.updates;
        let done = match (method, action) {
            ("POST", ["check"]) => updates.check().map(drop),
            ("POST", ["download"]) => updates.download(),
            ("POST", ["later"]) => {
                updates.not_by_itself();
                Ok(())
            }
            _ => return Err(Refusal::new(404, "not_found")),
        };
        done.inspect_err(|e| log::warn!("updates: {} ({e})", e.code().unwrap_or("failed")))
            .map_err(|e| Refusal::because(409, &format!("update_{}", e.code().unwrap_or("failed")), &e))?;
        say(updates.report())
    }

    fn file(&self, id: &str) -> Result<Arc<File>, Refusal> {
        id.parse().ok().and_then(|id| self.library.get(id)).ok_or(Refusal::new(404, "file_not_found"))
    }

    /// A PDF file or a drawing
    fn sheet(&self, id: &str) -> Result<Arc<File>, Refusal> {
        let file = self.file(id)?;
        if is_sheet(&file.ending()) { Ok(file) } else { Err(Refusal::new(409, "not_a_sheet")) }
    }

    /// The files of the kinds and the folder that are chosen in the window
    fn chosen(&self, query: &Query) -> Files {
        let (types, folder) = (query.text("types"), query.text("folder"));
        let ends: Vec<_> = types.split(',').flat_map(endings).copied().collect();
        let mut files = self.shown_files();
        files.retain(|f| (types.is_empty() || ends.contains(&f.ending().as_str())) && (folder.is_empty() || is_under(&f.path, folder)));
        files
    }

    /// How many files each kind has in the chosen folder, and each folder of the chosen kinds. A folder counts with
    /// everything below it
    fn counts(&self, query: &Query) -> Value {
        let (types, folder) = (query.text("types"), query.text("folder"));
        let ends: Vec<_> = types.split(',').flat_map(endings).copied().collect();
        let roots = self.config().source_dirs;
        let (mut kinds, mut folders) = (BTreeMap::<&str, usize>::new(), BTreeMap::<PathBuf, usize>::new());
        for root in &roots {
            folders.insert(root.clone(), 0);
        }
        for f in self.shown_files() {
            let end = f.ending();
            if folder.is_empty() || is_under(&f.path, folder) {
                if let Some((kind, _)) = KINDS.iter().find(|(_, all)| all.contains(&end.as_str())) {
                    *kinds.entry(kind).or_default() += 1;
                }
            }
            let one = usize::from(types.is_empty() || ends.contains(&end.as_str())); // 0 keeps the folder in sight
            let Some(root) = roots.iter().filter(|r| is_under(&f.path, &r.to_string_lossy())).max_by_key(|r| r.as_os_str().len())
                else { continue };
            for above in Path::new(&f.path).ancestors().skip(1).take_while(|p| is_under(&p.to_string_lossy(), &root.to_string_lossy())) {
                *folders.entry(above.to_path_buf()).or_default() += one;
            }
            *folders.entry(root.clone()).or_default() += one;
        }
        let folders: Vec<_> = folders.iter().map(|(path, n)| json!({"path": path, "files": n, "top": roots.contains(path)})).collect();
        json!({"types": kinds, "folders": folders})
    }

    fn page(&self, files: &[Arc<File>], query: &Query) -> Result<Value, Refusal> {
        let offset = query.number("offset", Some(0usize), |_| true)?;
        let limit = query.number("limit", Some(100usize), |n| (1..=500).contains(n))?;
        let shown: Vec<_> = files.iter().skip(offset).take(limit).map(|f| describe(f, &self.notes)).collect();
        Ok(json!({"results": shown, "total": files.len(), "has_more": offset.saturating_add(limit) < files.len()}))
    }

    fn list(&self, query: &Query) -> Answer {
        let begin = Instant::now();
        let text = query.text("q").trim();
        check(text.chars().count() <= LONGEST)?;
        let mut files = self.chosen(query);
        let (mut is_ranked, mut understood, mut taken, mut words_only) = (false, Vec::new(), Vec::new(), false);
        if !text.is_empty() {
            let found = self.search(text, files);
            (files, is_ranked, understood, taken, words_only) = (found.files, found.is_ranked, found.understood, found.taken, found.words_only);
        }
        if !is_ranked {
            match query.text("sort") {
                "" | "modified" => files.sort_by_key(|f| (std::cmp::Reverse(f.mtime_ns), f.id)),
                "size" => files.sort_by_key(|f| (std::cmp::Reverse(f.size), f.id)),
                "name" => files.sort_by_cached_key(|f| (f.name().to_lowercase(), f.id)),
                _ => check(false)?,
            }
        }
        let mut answer = self.page(&files, query)?;
        answer["names_only"] = json!(words_only);
        answer["understood"] = json!(understood);
        answer["conditions"] = taken.iter().map(|(label, words)| json!({"label": label, "words": words})).collect();
        answer["took_ms"] = json!(begin.elapsed().as_millis() as u64);
        say(answer)
    }

    fn draw_part(&self, id: &str, page: &str, query: &Query) -> Answer {
        let (file, part) = (self.sheet(id)?, part_of(page, query)?);
        Ok(Response::data("image/png", false, self.draw(&file, &part).map_err(|e| not_shown(&e, "no_pages"))?))
    }

    fn about_library(&self) -> Value {
        let (files, config) = (self.library.files(), self.config());
        let index = self.library.folder();
        let used: u64 = [index.to_path_buf(), index.join("thumbs"), index.join("models")].iter()
            .flat_map(|folder| std::fs::read_dir(folder).into_iter().flatten().flatten())
            .filter_map(|entry| entry.metadata().ok()).filter(|about| about.is_file()).map(|about| about.len()).sum();
        let with = |status| files.iter().filter(move |f| f.status == status);
        json!({
            "dirs": self.folders(), "index_dir": index, "index_bytes": used, "search": self.models_report(),
            "last_scan": self.last_scan(), "copies": self.copies_report(),
            "notes": {"files": self.notes.count(), "names": self.notes.names(), "path": self.notes.path()},
            "pdf_pages": config.pdf_pages,
            "long": with(Status::Long).map(|f| json!({"path": f.shown(), "pages": f.facts.get("pages")})).collect::<Vec<_>>(),
            "failed": with(Status::Failed).map(|f| json!({"id": f.id, "path": f.shown(), "error": f.error})).collect::<Vec<_>>(),
        })
    }
}

/// The part of a page that a request asks for
pub fn part_of(page: &str, query: &Query) -> std::result::Result<Part, Refusal> {
    let side = |name, usual| query.number(name, Some(usual), |v: &f64| (0.0..=1.0).contains(v));
    let part = Part {
        page: page.parse().map_err(|_| Refusal::new(422, "bad_request"))?,
        width: query.number("width", None, |w| (1..=8000).contains(w))?,
        area: [side("left", 0.0)?, side("top", 0.0)?, side("right", 1.0)?, side("bottom", 1.0)?],
        turn: query.number("turn", Some(0), |t| *t < 4)?,
    };
    if part.area[0] >= part.area[2] || part.area[1] >= part.area[3] {
        return Err(Refusal::new(400, "bad_area"));
    }
    Ok(part)
}

pub fn not_shown(e: &Error, code: &str) -> Refusal {
    match e {
        Error::OnlineOnly => Refusal::new(409, "online_only"),
        Error::Cancelled => Refusal::new(409, "no_longer_open"),
        e => Refusal::because(422, code, e),
    }
}

/// The file is still there. `path` is what keeps it: a folder, or the file itself
fn not_deleted(e: Error) -> Refusal {
    match e {
        Error::Known("delete_failed", reason) => Refusal(409, json!({"code": "delete_failed", "detail": reason})),
        Error::Known(code, path) => Refusal(409, json!({"code": code, "path": path})),
        e => {
            log::warn!("not deleted: {e}");
            Refusal::because(409, "delete_failed", &e)
        }
    }
}

fn model_refused(e: Error) -> Refusal {
    match e.code() {
        Some(code @ "unknown_model") => Refusal::new(404, code),
        Some(code @ "model_in_use") => Refusal::new(409, code),
        _ => e.into(),
    }
}

/// Show a file in Explorer
pub fn show_in_folder(path: &Path) -> Answer {
    if !path.is_file() {
        return Err(Refusal::new(404, "file_missing"));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;

        // The names of files cannot hold quotes on Windows
        std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn()?;
        fine()
    }
    #[cfg(not(windows))]
    Err(Refusal::new(501, "windows_only"))
}

/// Open a file with the program chosen for its kind, or else with the usual one
pub fn open(path: &Path, chosen: &programs::Chosen) -> Answer {
    if !path.is_file() {
        return Err(Refusal::new(404, "file_missing"));
    }
    opened(programs::open(path, chosen), &path.to_string_lossy())
}

fn opened(result: std::result::Result<(), Refused>, what: &str) -> Answer {
    match result {
        Ok(()) => fine(),
        Err(Refused::None) => Err(Refusal::new(409, "no_program")),
        Err(Refused::Missing) => Err(Refusal::new(409, "program_missing")),
        Err(Refused::WindowsOnly) => Err(Refusal::new(501, "windows_only")),
        Err(Refused::Failed(reason)) => {
            log::warn!("{what} could not be opened with its program: {reason}");
            Err(Refusal(422, json!({"code": "program_failed", "detail": reason})))
        }
    }
}
