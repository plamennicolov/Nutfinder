//! The window of Nutfinder. The gallery itself is in service/; this program shows its page in a window, answers the page's
//! requests, installs new versions and listens to the 3D mouse.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod background;
mod file_types;
mod gallery;
mod icons;
mod space_mouse;
mod update;
mod viewers;

use std::path::Path;
use std::process::Command;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, RunEvent, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_window_state::StateFlags;

use gallery::{Gallery, Problem};
use space_mouse::Input;
use viewers::Viewers;

/// The window of the gallery
const MAIN: &str = "main";
const MOVEMENT: &str = "space-mouse";

/// After an update or a crash the parts of the window that belong to Windows (WebView2) may need a while to end
const WINDOW_TRIES: usize = 20;
const PAUSE: Duration = Duration::from_millis(500);

/// None while the gallery starts, then the address for requests
#[tauri::command]
fn gallery_address(gallery: tauri::State<Gallery>) -> Result<Option<&'static str>, Problem> {
    gallery.state().map(|is_ready| is_ready.then_some(gallery::ADDRESS))
}

#[tauri::command]
fn start_gallery(app: AppHandle) {
    gallery::start(&app);
}

#[tauri::command]
fn space_mouse_connected() -> bool {
    space_mouse::connected()
}

/// Put the downloaded version in place and start it. If that fails, this one goes on
#[tauri::command(async)]
fn install_update(app: AppHandle, gallery: tauri::State<Gallery>) -> Result<(), String> {
    app.state::<Viewers>().close_all(&app); // their reader is one of the files to replace
    gallery.stop();
    let root = gallery::root();
    if let Err(e) = update::swap(&root) {
        gallery::start(&app);
        return Err(e.to_string());
    }
    start_new_version(&app, &root).map_err(|e| e.to_string())?;
    app.exit(0);
    Ok(())
}

fn start_new_version(app: &AppHandle, root: &Path) -> std::io::Result<()> {
    tauri_plugin_single_instance::destroy(app); // or the new one would only bring this window to the front
    Command::new(root.join(update::PROGRAM)).current_dir(root).spawn().map(drop)
}

fn retry<T>(make: impl Fn() -> tauri::Result<T>) -> tauri::Result<T> {
    let mut tries = 1;
    loop {
        match make() {
            Err(_) if tries < WINDOW_TRIES => std::thread::sleep(PAUSE),
            result => return result,
        }
        tries += 1;
    }
}

/// Held while a window is looked for and made, or two quick starts would both make the same one. The main thread must not
/// wait for it, because windows are made there.
fn alone() -> MutexGuard<'static, ()> {
    static OPENING: Mutex<()> = Mutex::new(());
    OPENING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Show the gallery, and start it if it does not run. Not on the main thread, see `alone`
fn open_gallery(app: &AppHandle) {
    let turn = alone();
    if let Some(window) = app.get_webview_window(MAIN) {
        return viewers::show(&window);
    }
    let made = retry(|| {
        background::build(app, WebviewWindowBuilder::from_config(app, &app.config().app.windows[0])?)
    });
    drop(turn); // a message below stays until somebody closes it
    match made {
        Ok(_) => gallery::start(app),
        Err(e) => {
            say(&format!("The window of Nutfinder could not be opened. Parts of it may still be running from before, so \
                restarting Windows helps. Your files and settings are not affected.\n\n{e}"));
            if !viewers::are_open(app) {
                std::process::exit(1);
            }
        }
    }
}

/// Which window has the keyboard, for the 3D mouse
#[derive(Default)]
struct Front(Mutex<String>);

fn on_window(window: &tauri::Window, event: &WindowEvent) {
    let app = window.app_handle();
    match event {
        WindowEvent::Focused(true) => app.state::<Front>().0.lock().unwrap_or_else(PoisonError::into_inner).replace_range(.., window.label()),
        WindowEvent::Destroyed if window.label() == MAIN => {
            if viewers::are_open(app) { // else the program ends, which stops the gallery too
                let app = app.clone();
                std::thread::spawn(move || app.state::<Gallery>().stop());
            }
        }
        WindowEvent::Destroyed => {
            let (app, label) = (app.clone(), window.label().to_string());
            std::thread::spawn(move || app.state::<Viewers>().closed(&label)); // it may have to wait for the reader
        }
        _ => {}
    }
}

/// Send the movements of the 3D mouse to the window in front, and those of the wheel and the touchpad to all: the pointer may be over any
fn send_movements(app: AppHandle) {
    let mut last = String::new();
    space_mouse::listen(move |movement| {
        if let Input::Wheel(_) | Input::Touchpad(_) = movement {
            return drop(app.emit(MOVEMENT, movement));
        }
        let front = app.state::<Front>().0.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if front != last {
            let _ = app.emit_to(&last, MOVEMENT, Input::Move([0.0; 6])); // or it would go on moving
            last = front;
        }
        let _ = app.emit_to(&last, MOVEMENT, movement);
    });
}

/// Say something when there is no window to say it in
#[cfg(windows)]
fn say(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_SETFOREGROUND};

    let [text, title] = [text, "Nutfinder"].map(|t| t.encode_utf16().chain([0]).collect::<Vec<u16>>());
    // SAFETY: both texts end with a zero and live through the call
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_ICONERROR | MB_SETFOREGROUND) };
}

#[cfg(not(windows))]
fn say(text: &str) {
    eprintln!("{text}");
}

fn main() {
    let context = tauri::generate_context!();
    let app = tauri::Builder::default()
        // The first plugin: a second start ends here and hands over to the first one. Two must not share an index
        .plugin(tauri_plugin_single_instance::init(|app, arguments, folder| {
            let files = viewers::files(arguments, Path::new(&folder));
            if files.is_empty() {
                let app = app.clone();
                std::thread::spawn(move || open_gallery(&app));
            } else {
                viewers::open(app, files);
            }
        }))
        // Before the next one, which restores the size
        .plugin(tauri::plugin::Builder::<_>::new("frame").on_window_ready(|window| background::measure_frame(&window)).build())
        // The frame that older versions had must not come back with the place of the window
        .plugin(tauri_plugin_window_state::Builder::default()
            .map_label(viewers::shared_label).with_state_flags(StateFlags::all() & !(StateFlags::DECORATIONS | StateFlags::VISIBLE)).build())
        .plugin(tauri_plugin_dialog::init())
        .manage(Gallery::default())
        .manage(Viewers::default())
        .manage(viewers::Wanted::default())
        .manage(Front::default())
        .on_window_event(on_window)
        .register_asynchronous_uri_scheme_protocol(gallery::SCHEME, |context, request, answer| {
            let app = context.app_handle().clone();
            tauri::async_runtime::spawn_blocking(move || answer.respond(gallery::answer(&app, &request)));
        })
        .setup(|app| {
            let (app, root) = (app.handle(), gallery::root());
            send_movements(app.clone());
            let files = viewers::files(std::env::args(), &std::env::current_dir().unwrap_or_default());
            if !files.is_empty() {
                viewers::open(app, files);
                return Ok(());
            }
            if update::waiting(&root) && update::swap(&root).is_ok() && start_new_version(app, &root).is_ok() {
                std::process::exit(0);
            }
            let gallery = app.clone();
            std::thread::spawn(move || open_gallery(&gallery));
            file_types::follow_move(&app.config().identifier);
            icons::renew(app);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![gallery_address, start_gallery, install_update, space_mouse_connected, viewers::viewer_address, background::keep_background, background::drawn,
            viewers::open_in_gallery, viewers::wanted_file, viewers::open_file,
            file_types::file_types, file_types::set_file_types, file_types::choose_usual_program, icons::set_icons])
        .build(context);
    match app {
        Ok(app) => app.run(|app, event| {
            if let RunEvent::Exit = event {
                app.state::<Viewers>().close_all(app);
                app.state::<Gallery>().stop();
            }
        }),
        Err(e) => say(&format!("Nutfinder could not start.\n\n{e}")),
    }
}
