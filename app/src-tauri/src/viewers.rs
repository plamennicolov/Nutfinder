//! Windows for single CAD files, opened with Nutfinder from Explorer. They need neither the gallery nor its index.
//! The files are read by the viewer in service/; the page is the same as the gallery's.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use nutfinder_service::Viewer;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use crate::{alone, background, gallery, open_gallery, retry, say, MAIN};

/// Begins the label of each window. The number of its file follows
const LABEL: &str = "view-";
/// Requests that begin with this are for a viewer, not for the gallery
pub const PREFIX: &str = "/view";
/// Another window lies so far to the right of and below the last one
const STEP: i32 = 32;

/// Made when the first file is opened
#[derive(Default)]
pub struct Viewers(OnceLock<Viewer>);

/// The files among the arguments of a start in this folder
pub fn files(arguments: impl IntoIterator<Item = String>, folder: &Path) -> Vec<PathBuf> {
    arguments.into_iter().skip(1).filter(|a| !a.is_empty() && !a.starts_with("--")).map(|a| folder.join(a)).collect()
}

fn id(label: &str) -> Option<i64> {
    label.strip_prefix(LABEL)?.parse().ok()
}

/// All of these windows share the size and place that are remembered
pub fn shared_label(label: &str) -> &str {
    if id(label).is_some() { "view" } else { label }
}

fn windows(app: &AppHandle) -> impl Iterator<Item = (i64, WebviewWindow)> {
    app.webview_windows().into_iter().filter_map(|(label, window)| Some((id(&label)?, window)))
}

pub fn are_open(app: &AppHandle) -> bool {
    windows(app).next().is_some()
}

pub fn show(window: &WebviewWindow) {
    let _ = window.unminimize().and_then(|()| window.set_focus());
}

/// Show each file in a window of its own. In the background, because Windows cannot make one while it waits for an answer
pub fn open(app: &AppHandle, files: Vec<PathBuf>) {
    let app = app.clone();
    std::thread::spawn(move || {
        for path in files {
            if let Err(e) = open_one(&app, &path) {
                say(&format!("The window for this file could not be opened. The file itself is not affected.\n\n{}\n\n{e}", path.display()));
                if app.webview_windows().is_empty() {
                    app.exit(1);
                }
            }
        }
    });
}

fn open_one(app: &AppHandle, path: &Path) -> tauri::Result<()> {
    let _turn = alone();
    let viewers = app.state::<Viewers>();
    let folder = app.path().app_local_data_dir()?.join("viewer");
    let viewer = viewers.0.get_or_init(|| Viewer::new(&gallery::root(), gallery::config(&gallery::root()), folder));
    let (id, _) = viewer.open(path);
    let label = format!("{LABEL}{id}");
    if let Some(window) = app.get_webview_window(&label) {
        show(&window);
        return Ok(());
    }
    let is_first = !are_open(app);
    let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
    let made = retry(|| {
        let window = WebviewWindowBuilder::new(app, &label, WebviewUrl::default())
            .title(&*name).inner_size(1100.0, 760.0).min_inner_size(520.0, 400.0);
        background::build(app, window)
    });
    match made {
        Ok(window) if !is_first => shift(&window),
        Ok(_) => Ok(()),
        Err(e) => {
            viewer.close(id);
            Err(e)
        }
    }
}

/// Do not cover the window before exactly
fn shift(window: &WebviewWindow) -> tauri::Result<()> {
    if window.is_maximized()? {
        return Ok(());
    }
    let (mut at, size) = (window.outer_position()?, window.outer_size()?);
    (at.x, at.y) = (at.x + STEP, at.y + STEP);
    if let Some(screen) = window.current_monitor()? {
        let (area, most) = (screen.position(), screen.size());
        // Begin again at the edge of the screen
        if at.x + size.width as i32 > area.x + most.width as i32 {
            at.x = area.x + STEP;
        }
        if at.y + size.height as i32 > area.y + most.height as i32 {
            at.y = area.y + STEP;
        }
    }
    window.set_position(PhysicalPosition::new(at.x, at.y))
}

impl Viewers {
    pub fn answer(&self, request: &nutfinder_service::Request) -> Option<nutfinder_service::Response> {
        self.0.get().map(|viewer| viewer.answer(request))
    }

    /// A window was closed
    pub fn closed(&self, label: &str) {
        if let (Some(viewer), Some(id)) = (self.0.get(), id(label)) {
            viewer.close(id);
        }
    }

    /// Close all windows and end the programs that read their files
    pub fn close_all(&self, app: &AppHandle) {
        for (_, window) in windows(app) {
            let _ = window.destroy();
        }
        if let Some(viewer) = self.0.get() {
            viewer.close_all();
        }
    }
}

/// Show a file that Nutfinder has just made
#[tauri::command]
pub fn open_file(app: AppHandle, path: PathBuf) {
    open(&app, vec![path]);
}

/// The file that the gallery is to show next
#[derive(Default)]
pub struct Wanted(Mutex<Option<String>>);

/// Show the file of this window in the gallery, which starts if it does not run
#[tauri::command(async)]
pub fn open_in_gallery(app: AppHandle, window: WebviewWindow, viewers: State<Viewers>, wanted: State<Wanted>) {
    let path = viewers.0.get().zip(id(window.label())).and_then(|(viewer, id)| viewer.path(id));
    *wanted.0.lock().unwrap_or_else(PoisonError::into_inner) = path;
    open_gallery(&app);
    let _ = app.emit_to(MAIN, "show-file", ()); // a gallery that is only starting asks by itself
}

/// Asked by the gallery. Each file is given out once
#[tauri::command]
pub fn wanted_file(wanted: State<Wanted>) -> Option<String> {
    wanted.0.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// Where the page of a viewer sends its requests
#[tauri::command]
pub fn viewer_address() -> String {
    format!("{}{PREFIX}", gallery::ADDRESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_files_of_a_start() {
        let found = |arguments: &[&str]| files(arguments.iter().map(ToString::to_string), Path::new("/parts"));
        assert!(found(&["Nutfinder"]).is_empty());
        assert!(found(&["Nutfinder", "--flag", ""]).is_empty());
        assert_eq!(found(&["Nutfinder", "a b.step", "/other/c.stl"]), [Path::new("/parts/a b.step"), Path::new("/other/c.stl")]);
    }

    #[test]
    fn windows_of_files_share_their_place() {
        assert_eq!(["main", "view-1", "view-22", "view-x"].map(shared_label), ["main", "view", "view", "view-x"]);
    }
}
