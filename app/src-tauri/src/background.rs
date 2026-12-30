//! What a window shows before its page is drawn. Without this, each start would flash white. The page tells its own
//! background, which is kept for the next start.
//!
//! On Windows 11 a window has Mica: Windows paints it in the colours of the wallpaper, behind the page. A solid
//! background simply lies over it, so both can be changed over at any time.

use std::path::PathBuf;
use std::time::Duration;

use tauri::window::{Color, Effect, EffectsBuilder};
use tauri::{AppHandle, Manager, Theme, Webview, WebviewWindow, WebviewWindowBuilder, Wry};

/// As --bg in app/src/style.css
const DARK: Color = Color(17, 19, 23, 255);
const LIGHT: Color = Color(255, 255, 255, 255);
const CLEAR: Color = Color(0, 0, 0, 0);
/// After the colour, if Mica shows instead of it
const MICA: &str = " mica";
/// After this a window comes into sight even if its page has not told that it is drawn
const LONGEST_CLOAKED: Duration = Duration::from_millis(1500);
/// The first build of Windows with a documented way to have it
#[cfg(windows)]
const FIRST_WITH_MICA: u32 = 22621;

fn place(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_local_data_dir().ok().map(|folder| folder.join("background"))
}

/// The colour, and whether Mica shows instead of it
fn read(text: &str) -> Option<(Color, bool)> {
    let color = text.strip_suffix(MICA);
    let parts: Vec<u8> = color.unwrap_or(text).split(' ').map(str::parse).collect::<Result<_, _>>().ok()?;
    <[u8; 3]>::try_from(parts).ok().map(|parts| (parts.into(), color.is_some()))
}

/// Whether Windows shows apps dark, for the very first start
#[cfg(windows)]
fn is_dark() -> bool {
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|key| key.get_value::<u32, _>("AppsUseLightTheme")).is_ok_and(|light| light == 0)
}

#[cfg(not(windows))]
fn is_dark() -> bool {
    false
}

#[cfg(windows)]
fn can_have_mica() -> bool {
    winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        .and_then(|key| key.get_value::<String, _>("CurrentBuildNumber")).is_ok_and(|build| build.parse().is_ok_and(|b: u32| b >= FIRST_WITH_MICA))
}

#[cfg(not(windows))]
fn can_have_mica() -> bool {
    false
}

fn last(app: &AppHandle) -> Option<(Color, bool)> {
    place(app).and_then(|file| std::fs::read_to_string(file).ok()).and_then(|text| read(&text))
}

/// Opens the window with its background, see above
pub fn build(app: &AppHandle, window: WebviewWindowBuilder<'_, Wry, AppHandle>) -> tauri::Result<WebviewWindow> {
    // Else WebView2 keeps the spreading of two fingers on a touchpad to itself. The page sees to it that it never becomes
    // larger as a whole, see app/src/fingers.js. Only for Windows: elsewhere it adds a script for just that
    let window = window.zoom_hotkeys_enabled(cfg!(windows));
    if !can_have_mica() {
        return appear(match last(app).map(|(color, _)| color).or(is_dark().then_some(DARK)) {
            Some(color) => window.background_color(color),
            None => window,
        }.visible(false).build()?);
    }
    let (color, mica) = last(app).unwrap_or((if is_dark() { DARK } else { LIGHT }, true));
    let window = window.visible(false).transparent(true)
        .theme(Some(if color.0 < 128 { Theme::Dark } else { Theme::Light })) // for the first moment, the page sets its own
        .effects(EffectsBuilder::new().effect(Effect::Mica).build());
    if mica {
        return appear(window.initialization_script("window.MICA = true").build()?); // see app/src/boot.js
    }
    let window = window.build()?;
    let _ = page(&window).set_background_color(Some(color));
    appear(window)
}

/// Shows a new window, which has its remembered place by now. It stays cloaked until its page is drawn: Windows and the
/// page work as if it were in sight, but nobody sees it white or empty.
fn appear(window: WebviewWindow) -> tauri::Result<WebviewWindow> {
    cloak(&window, true);
    if let Err(e) = window.show() {
        cloak(&window, false);
        return Err(e);
    }
    let late = window.clone();
    std::thread::spawn(move || {
        std::thread::sleep(LONGEST_CLOAKED);
        cloak(&late, false);
    });
    Ok(window)
}

#[cfg(windows)]
fn cloak(window: &WebviewWindow, on: bool) {
    use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CLOAK};
    let Ok(handle) = window.hwnd() else { return };
    let value = i32::from(on);
    // SAFETY: the attribute takes a BOOL, which is read during the call. A handle of a closed window only gives an error.
    unsafe { DwmSetWindowAttribute(handle.0, DWMWA_CLOAK as u32, (&raw const value).cast(), size_of::<i32>() as u32) };
}

#[cfg(not(windows))]
fn cloak(_: &WebviewWindow, _: bool) {}

/// Lets Windows measure the frame of a new window again. One that is still hidden keeps the measures of a title bar that
/// the gallery's window does not have, and would come back higher by that at each start. So this comes before the size is
/// restored.
#[cfg(windows)]
pub fn measure_frame(window: &tauri::Window) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowPos, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER};
    let Ok(handle) = window.hwnd() else { return };
    let only = SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER;
    // SAFETY: takes no pointers. A handle of a closed window only gives an error.
    unsafe { SetWindowPos(handle.0, std::ptr::null_mut(), 0, 0, 0, 0, only) };
}

#[cfg(not(windows))]
pub fn measure_frame(_: &tauri::Window) {}

/// Told by the page once it is drawn, see app/src/prefs.js
#[tauri::command]
pub fn drawn(window: WebviewWindow) {
    cloak(&window, false);
}

/// The page without its window, which stays see-through for Mica
fn page(window: &WebviewWindow) -> &Webview {
    window.as_ref()
}

/// Told by the page when it has another background. Answers whether its window can have Mica.
#[tauri::command(async)]
pub fn keep_background(app: AppHandle, color: [u8; 3], mica: bool) -> bool {
    let can = can_have_mica();
    let Some(file) = place(&app) else { return can };
    let text = color.map(|c| c.to_string()).join(" ") + if mica { MICA } else { "" };
    if std::fs::read_to_string(&file).is_ok_and(|old| old == text) {
        return can;
    }
    let kept = file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&file, text));
    if kept.is_ok() {
        for window in app.webview_windows().values() {
            let _ = if can {
                page(window).set_background_color(Some(if mica { CLEAR } else { color.into() }))
            } else {
                window.set_background_color(Some(color.into()))
            };
        }
    }
    can
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_whole_colors() {
        assert_eq!(read("17 19 23"), Some((DARK, false)));
        assert_eq!(read("255 255 255 mica"), Some((LIGHT, true)));
        assert!(["", " mica", "17 19", "17 19 mica", "1 2 3 4", "1 2 300", "a b c"].into_iter().all(|text| read(text).is_none()));
    }
}
