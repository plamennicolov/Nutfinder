//! The gallery behind the window: starts it, and hands it the requests of the page. They travel inside the program, through an
//! address that only this window knows, so no other program or website can use the gallery.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use nutfinder_service::{Error, Options, Service};
use serde::Serialize;
use tauri::http::{header, Request, Response};
use tauri::{AppHandle, Manager};

use crate::icons;
use crate::update;
use crate::viewers::{self, Viewers};

pub const SCHEME: &str = "gallery";
/// Windows shows an address of our own as one of the web
pub const ADDRESS: &str = if cfg!(windows) { "http://gallery.localhost" } else { "gallery://localhost" };
/// Where the page itself comes from
const PAGE: &str = if cfg!(windows) { "http://tauri.localhost" } else { "tauri://localhost" };
/// Work that does not end by then is cut off. The index can take that
const LONGEST_END: Duration = Duration::from_secs(5);

/// Why the gallery did not start. The page has a text for the code
#[derive(Clone, Debug, Serialize)]
pub struct Problem {
    code: &'static str,
    detail: String,
}

#[derive(Default)]
enum State {
    #[default]
    Starting,
    Running(Arc<Service>),
    Failed(Problem),
}

#[derive(Default)]
pub struct Gallery {
    state: Mutex<State>,
    /// Grows with each start and end, so that a start notices that it is no longer wanted
    changes: AtomicU64,
    /// Held while a service opens or closes, because two must not share an index
    changing: Mutex<()>,
}

/// The folder of the app: NUTFINDER_ROOT, or the nearest one above this program that has the reader in it. So the whole
/// folder can be moved, and a program that was just built finds the one of the source code
pub fn root() -> PathBuf {
    if let Some(folder) = std::env::var_os("NUTFINDER_ROOT") {
        return folder.into();
    }
    let program = std::env::current_exe().unwrap_or_default();
    let own = program.parent().unwrap_or(Path::new("."));
    own.ancestors().find(|folder| folder.join("reader").is_dir()).unwrap_or(own).into()
}

/// The settings: NUTFINDER_CONFIG, or the file in the folder of the app
pub fn config(root: &Path) -> PathBuf {
    std::env::var_os("NUTFINDER_CONFIG").map_or_else(|| root.join("config.json"), PathBuf::from)
}

fn open(root: PathBuf, version: &str) -> Result<Arc<Service>, Problem> {
    let config = config(&root);
    Service::new(Options { root, config, version: version.into(), workers: None }).map_err(|e| {
        let code = match &e {
            Error::Io(e) if e.kind() == std::io::ErrorKind::PermissionDenied => "root_not_writable",
            e => e.code().unwrap_or("startup_failed"),
        };
        Problem { code, detail: e.to_string() }
    })
}

/// Start in the background, so that the window appears at once
pub fn start(app: &AppHandle) {
    let app = app.clone();
    let gallery = app.state::<Gallery>();
    gallery.stop();
    let number = gallery.changes.load(Ordering::SeqCst);
    std::thread::spawn(move || {
        let gallery = app.state::<Gallery>();
        let _changing = lock(&gallery.changing);
        let is_wanted = || gallery.changes.load(Ordering::SeqCst) == number;
        if !is_wanted() {
            return;
        }
        let state = match open(root(), &app.package_info().version.to_string()) {
            Ok(service) if !is_wanted() => return service.close(), // its window was closed meanwhile
            Ok(service) => {
                service.start();
                update::tidy(&root());
                State::Running(service)
            }
            Err(problem) => State::Failed(problem),
        };
        *gallery.lock() = state;
        icons::follow(&app);
    });
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Gallery {
    fn lock(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// Whether it is ready
    pub fn state(&self) -> Result<bool, Problem> {
        match &*self.lock() {
            State::Starting => Ok(false),
            State::Running(_) => Ok(true),
            State::Failed(problem) => Err(problem.clone()),
        }
    }

    /// End the work and the programs that take part in it
    pub fn stop(&self) {
        self.changes.fetch_add(1, Ordering::SeqCst);
        let state = std::mem::take(&mut *self.lock());
        if let State::Running(service) = state {
            let _changing = lock(&self.changing);
            let (done, ended) = channel();
            std::thread::spawn(move || {
                service.close();
                let _ = done.send(());
            });
            let _ = ended.recv_timeout(LONGEST_END);
        }
    }

    pub fn service(&self) -> Option<Arc<Service>> {
        match &*self.lock() {
            State::Running(service) => Some(service.clone()),
            _ => None,
        }
    }
}

/// Answer the page of the gallery, or that of a file in a window of its own
pub fn answer(app: &AppHandle, request: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let path = request.uri().path_and_query().map_or("/", |p| p.as_str());
    let of_viewer = path.strip_prefix(viewers::PREFIX).filter(|rest| rest.starts_with('/'));
    let asked = nutfinder_service::Request { method: request.method().as_str(), path: of_viewer.unwrap_or(path), body: request.body() };
    let found = if of_viewer.is_some() { app.state::<Viewers>().answer(&asked) } else { app.state::<Gallery>().service().map(|s| s.answer(&asked)) };
    // The page has another address than the gallery, so its browser asks for this permission
    let answer = Response::builder().header(header::ACCESS_CONTROL_ALLOW_ORIGIN, PAGE);
    let (status, answer, body) = match found {
        None => (503, answer, Vec::new()),
        Some(found) => {
            let keep = if found.may_keep { "private, max-age=31536000, immutable" } else { "no-store" };
            (found.status, answer.header(header::CONTENT_TYPE, found.kind).header(header::CACHE_CONTROL, keep), found.body)
        }
    };
    answer.status(status).body(body).expect("the parts are fixed or were checked")
}
