//! Offers Nutfinder to Windows as a program that opens CAD files, for the kinds chosen in the settings. Which program is
//! the usual one stays a choice of its owner: Windows lets no program make itself that, so the settings open its page.
//!
//! Everything is written for the current user only, under names of our own. Taking a kind back removes just these.
//!
//! The models as icons (see icons.rs) are written under the same names. So they show only for files that open with
//! Nutfinder, and the icons of other programs are never replaced.

#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

use nutfinder_service::KINDS;
use serde::Serialize;

/// Where our own description of a file type lies, below the user's part of the registry
const CLASSES: &str = r"Software\Classes";
const PROGRAMS: &str = r"Software\RegisteredApplications";

/// Scans of Revo Metro and Revo Scan are folders of a project, which cannot be opened one by one
const NOT_OFFERED: &str = "revo";

/// What the settings show
#[derive(Debug, Serialize)]
pub struct Types {
    kinds: Vec<Kind>,
    /// Whether Explorer shows the models as icons
    icons: bool,
}

/// A kind of file as the settings show it
#[derive(Debug, Serialize)]
pub struct Kind {
    kind: &'static str,
    endings: &'static [&'static str],
    is_on: bool,
    /// The program that opens such files now
    program: Option<String>,
    /// Whether that is this one, for all endings
    is_usual: bool,
}

/// Our name in the registry. A test copy has another one, so that it does not disturb the installed one
fn name(identifier: &str) -> &'static str {
    if identifier.ends_with(".test") { "NutfinderTest" } else { "Nutfinder" }
}

/// The number of our library for Explorer, as in explorer/src/shell.rs
fn class(app: &str) -> &'static str {
    if app == "NutfinderTest" { "{8A3F6C10-52D4-4E0B-9B0E-2F7D1C64E5A2}" } else { "{8A3F6C10-52D4-4E0B-9B0E-2F7D1C64E5A1}" }
}

fn offered() -> impl Iterator<Item = &'static (&'static str, &'static [&'static str])> {
    KINDS.iter().filter(|(kind, _)| *kind != NOT_OFFERED)
}

fn endings_of(kinds: &[String]) -> BTreeSet<&'static str> {
    offered().filter(|(kind, _)| kinds.iter().any(|k| k == kind)).flat_map(|(_, endings)| *endings).copied().collect()
}

/// A text in the registry
#[derive(Debug, PartialEq)]
struct Entry {
    key: String,
    name: String,
    text: String,
}

/// Everything that tells Windows about this program and these endings. `library`: what gives each file its own icon
fn entries(app: &str, program: &str, library: Option<&str>, endings: &BTreeSet<&str>) -> Vec<Entry> {
    let mut all = Vec::new();
    let mut add = |key: String, name: &str, text: String| all.push(Entry { key, name: name.into(), text });
    let about = format!(r"Software\{app}\Capabilities");
    add(about.clone(), "ApplicationName", app.into());
    add(about.clone(), "ApplicationDescription", "Shows CAD files. It only reads them.".into());
    add(about.clone(), "ApplicationIcon", format!("{program},0"));
    add(PROGRAMS.into(), app, about.clone());
    if let Some(library) = library {
        let own = format!(r"{CLASSES}\CLSID\{}", class(app));
        add(own.clone(), "", format!("{app} icons"));
        add(format!(r"{own}\InprocServer32"), "", library.into());
        add(format!(r"{own}\InprocServer32"), "ThreadingModel", "Apartment".into());
    }
    for ending in endings {
        let own = format!(r"{CLASSES}\{app}.{ending}");
        add(own.clone(), "", format!("{} file", ending.to_uppercase()));
        if library.is_some() {
            add(format!(r"{own}\DefaultIcon"), "", "%1".into());
            add(format!(r"{own}\shellex\IconHandler"), "", class(app).into());
        } else {
            add(format!(r"{own}\DefaultIcon"), "", format!("{program},0"));
        }
        add(format!(r"{own}\shell\open"), "FriendlyAppName", app.into());
        add(format!(r"{own}\shell\open\command"), "", format!("\"{program}\" \"%1\""));
        add(format!(r"{CLASSES}\.{ending}\OpenWithProgids"), &format!("{app}.{ending}"), String::new());
        add(format!(r"{about}\FileAssociations"), &format!(".{ending}"), format!("{app}.{ending}"));
    }
    all
}

/// The program in a command such as `"C:\Nutfinder\Nutfinder.exe" "%1"`
fn program_in(command: &str) -> Option<&str> {
    command.strip_prefix('"')?.split_once('"').map(|(program, _)| program)
}

/// The kinds and what opens them. None if this is not Windows
#[tauri::command(async)]
pub fn file_types(app: tauri::AppHandle) -> Option<Types> {
    #[cfg(windows)]
    return Some(windows::types(name(&app.config().identifier)));
    #[cfg(not(windows))]
    {
        let _ = app;
        None
    }
}

/// Offer Nutfinder for these kinds, and no longer for others
#[tauri::command(async)]
pub fn set_file_types(app: tauri::AppHandle, kinds: Vec<String>) -> Result<(), String> {
    #[cfg(windows)]
    {
        let result = windows::offer(name(&app.config().identifier), &endings_of(&kinds)).map_err(|e| e.to_string());
        crate::icons::follow(&app);
        result
    }
    #[cfg(not(windows))]
    {
        let _ = (app, kinds);
        Err("This works on Windows only".into())
    }
}

/// Open the page of Windows' own settings where the usual program is chosen
#[tauri::command(async)]
pub fn choose_usual_program(app: tauri::AppHandle) {
    #[cfg(windows)]
    windows::open_settings(name(&app.config().identifier));
    #[cfg(not(windows))]
    let _ = app;
}

/// The library that Explorer uses for the icons, if they are on
#[cfg_attr(not(windows), allow(unused_variables))]
pub fn library(app: &tauri::AppHandle) -> Option<PathBuf> {
    #[cfg(windows)]
    return windows::library(name(&app.config().identifier)).map(Into::into);
    #[cfg(not(windows))]
    None
}

/// Switch the icons on with this library, or off
#[cfg_attr(not(windows), allow(unused_variables))]
pub fn set_library(app: &tauri::AppHandle, library: Option<&Path>) -> io::Result<()> {
    #[cfg(windows)]
    return windows::set_library(name(&app.config().identifier), library);
    #[cfg(not(windows))]
    Ok(())
}

/// The endings of the files that need an icon
#[cfg_attr(not(windows), allow(unused_variables))]
pub fn with_icons(app: &tauri::AppHandle) -> BTreeSet<String> {
    #[cfg(windows)]
    return windows::with_icons(name(&app.config().identifier));
    #[cfg(not(windows))]
    BTreeSet::new()
}

/// Tell Explorer that these files have another icon now
#[cfg_attr(not(windows), allow(unused_variables))]
pub fn changed(paths: &[String]) {
    #[cfg(windows)]
    windows::changed(paths);
}

/// If the program's folder was moved, tell Windows the new place
#[cfg_attr(not(windows), allow(unused_variables))]
pub fn follow_move(identifier: &str) {
    #[cfg(windows)]
    windows::follow_move(name(identifier));
}

#[cfg(windows)]
mod windows {
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::UI::Shell::{
        AssocQueryStringW, SHChangeNotify, ShellExecuteW, ASSOCF_NONE, ASSOCSTR, ASSOCSTR_EXECUTABLE, ASSOCSTR_FRIENDLYAPPNAME, ASSOCSTR_PROGID,
        SHCNE_ASSOCCHANGED, SHCNE_UPDATEITEM, SHCNF_IDLIST, SHCNF_PATHW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_ALL_ACCESS};
    use winreg::RegKey;

    use super::*;

    /// More files than this are not named one by one
    const MANY: usize = 200;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    fn user() -> RegKey {
        RegKey::predef(HKEY_CURRENT_USER)
    }

    fn own_program() -> io::Result<String> {
        let program = std::env::current_exe()?;
        program.to_str().map(str::to_string).ok_or_else(|| io::Error::other("The path of the program has unusual characters"))
    }

    fn is_missing(result: io::Result<()>) -> io::Result<()> {
        match result {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }

    /// The endings that this program is offered for
    fn registered(base: &RegKey, app: &str) -> BTreeSet<String> {
        let Ok(key) = base.open_subkey(format!(r"Software\{app}\Capabilities\FileAssociations")) else {
            return BTreeSet::new();
        };
        key.enum_values().flatten().filter_map(|(name, _)| name.strip_prefix('.').map(str::to_string)).collect()
    }

    /// Remove a key with nothing in it
    fn remove_empty(base: &RegKey, path: &str) -> io::Result<()> {
        let is_empty = match base.open_subkey(path) {
            Ok(key) => key.enum_keys().next().is_none() && key.enum_values().next().is_none(),
            Err(_) => false,
        };
        if is_empty { is_missing(base.delete_subkey(path)) } else { Ok(()) }
    }

    fn take_back(base: &RegKey, app: &str, ending: &str) -> io::Result<()> {
        is_missing(base.delete_subkey_all(format!(r"{CLASSES}\{app}.{ending}")))?;
        let (type_key, name) = (format!(r"{CLASSES}\.{ending}"), format!("{app}.{ending}"));
        let list = format!(r"{type_key}\OpenWithProgids");
        if let Ok(key) = base.open_subkey_with_flags(&list, KEY_ALL_ACCESS) {
            is_missing(key.delete_value(&name))?;
        }
        remove_empty(base, &list)?;
        remove_empty(base, &type_key)?;
        // Last, because it is what says that this ending is offered
        match base.open_subkey_with_flags(format!(r"Software\{app}\Capabilities\FileAssociations"), KEY_ALL_ACCESS) {
            Ok(key) => is_missing(key.delete_value(format!(".{ending}"))),
            Err(_) => Ok(()),
        }
    }

    pub(super) fn register(base: &RegKey, app: &str, program: &str, library: Option<&str>, endings: &BTreeSet<&str>) -> io::Result<()> {
        for ending in registered(base, app).iter().filter(|e| !endings.contains(e.as_str())) {
            take_back(base, app, ending)?;
        }
        if library.is_none() || endings.is_empty() {
            for ending in endings {
                is_missing(base.delete_subkey_all(format!(r"{CLASSES}\{app}.{ending}\shellex")))?;
            }
            is_missing(base.delete_subkey_all(format!(r"{CLASSES}\CLSID\{}", class(app))))?;
            remove_empty(base, &format!(r"{CLASSES}\CLSID"))?;
        }
        if endings.is_empty() {
            if let Ok(key) = base.open_subkey_with_flags(PROGRAMS, KEY_ALL_ACCESS) {
                is_missing(key.delete_value(app))?;
            }
            is_missing(base.delete_subkey_all(format!(r"Software\{app}\Capabilities")))?;
            return remove_empty(base, &format!(r"Software\{app}"));
        }
        for Entry { key, name, text } in entries(app, program, library, endings) {
            base.create_subkey(key)?.0.set_value(name, &text)?;
        }
        Ok(())
    }

    /// Let Explorer look at the file types again
    fn announce() {
        // SAFETY: this kind of message has no further data
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, null(), null()) };
    }

    pub fn offer(app: &str, endings: &BTreeSet<&str>) -> io::Result<()> {
        let result = register(&user(), app, &own_program()?, library(app).as_deref(), endings);
        announce();
        result
    }

    fn library_in(base: &RegKey, app: &str) -> Option<String> {
        base.open_subkey(format!(r"{CLASSES}\CLSID\{}\InprocServer32", class(app))).and_then(|key| key.get_value("")).ok()
    }

    pub fn library(app: &str) -> Option<String> {
        library_in(&user(), app)
    }

    pub fn set_library(app: &str, library: Option<&Path>) -> io::Result<()> {
        let library = library.map(|path| path.to_str().ok_or_else(|| io::Error::other("The path of the library has unusual characters"))).transpose()?;
        let (base, program) = (user(), own_program()?);
        let endings = registered(&base, app);
        let result = register(&base, app, &program, library, &endings.iter().map(String::as_str).collect());
        announce();
        result
    }

    pub fn with_icons(app: &str) -> BTreeSet<String> {
        let base = user();
        if library_in(&base, app).is_some() { registered(&base, app) } else { BTreeSet::new() }
    }

    pub fn changed(paths: &[String]) {
        if paths.len() > MANY {
            return announce();
        }
        for path in paths {
            let path = wide(path);
            // SAFETY: the path ends with a zero and lives through the call. The file itself is not opened
            unsafe { SHChangeNotify(SHCNE_UPDATEITEM as i32, SHCNF_PATHW, path.as_ptr().cast(), null()) };
        }
    }

    pub fn follow_move(app: &str) {
        let base = user();
        let endings = registered(&base, app);
        let Some(first) = endings.first() else { return };
        let command: Option<String> = base.open_subkey(format!(r"{CLASSES}\{app}.{first}\shell\open\command")).and_then(|k| k.get_value("")).ok();
        let is_there = command.as_deref().and_then(program_in).is_some_and(|program| Path::new(program).is_file());
        if !is_there {
            let _ = offer(app, &endings.iter().map(String::as_str).collect());
        }
    }

    /// What Windows does with files of this ending now
    fn ask(what: ASSOCSTR, ending: &str) -> Option<String> {
        let (ending, mut text, mut size) = (wide(&format!(".{ending}")), [0u16; 512], 512);
        // SAFETY: the ending ends with a zero, and `size` is the room in `text`
        let result = unsafe { AssocQueryStringW(ASSOCF_NONE, what, ending.as_ptr(), null(), text.as_mut_ptr(), &mut size) };
        let length = text.iter().position(|c| *c == 0)?;
        (result == 0 && length > 0).then(|| String::from_utf16_lossy(&text[..length]))
    }

    fn program_for(ending: &str) -> Option<String> {
        // For a type without a program Windows names its own "Pick an app" window
        let is_none = ask(ASSOCSTR_EXECUTABLE, ending).is_some_and(|path| path.to_lowercase().ends_with(r"\openwith.exe"));
        if is_none { None } else { ask(ASSOCSTR_FRIENDLYAPPNAME, ending) }
    }

    pub fn types(app: &str) -> Types {
        let on = registered(&user(), app);
        let kinds = offered().map(|&(kind, endings)| Kind {
            kind,
            endings,
            is_on: endings.iter().any(|e| on.contains(*e)),
            program: endings.iter().find_map(|e| program_for(e)),
            is_usual: endings.iter().all(|e| ask(ASSOCSTR_PROGID, e).is_some_and(|id| id == format!("{app}.{e}"))),
        }).collect();
        Types { kinds, icons: library(app).is_some() }
    }

    pub fn open_settings(app: &str) {
        let page = wide(&format!("ms-settings:defaultapps?registeredAppUser={app}"));
        // SAFETY: the address ends with a zero and lives through the call
        unsafe { ShellExecuteW(null_mut(), null(), page.as_ptr(), null(), null(), SW_SHOWNORMAL) };
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Works below a key of its own, so that Windows does not take any of it for real
        #[test]
        #[ignore = "writes to the registry"]
        fn offers_and_takes_back_without_a_trace() {
            let place = format!(r"Software\NutfinderTests-{}", std::process::id());
            let (base, _) = user().create_subkey(&place).unwrap();
            let names = |path: &str| -> BTreeSet<String> { base.open_subkey(path).unwrap().enum_values().flatten().map(|v| v.0).collect() };
            // Another program is there already
            let (other, _) = base.create_subkey(r"Software\Classes\.stl\OpenWithProgids").unwrap();
            other.set_value("Other.stl", &"").unwrap();
            base.create_subkey(PROGRAMS).unwrap().0.set_value("Other", &"x").unwrap();

            let all: BTreeSet<_> = ["stl", "step", "stp"].into();
            register(&base, "Nutfinder", r"C:\Nut finder\Nutfinder.exe", None, &all).unwrap();
            assert_eq!(registered(&base, "Nutfinder"), all.iter().map(ToString::to_string).collect());
            assert_eq!(names(r"Software\Classes\.stl\OpenWithProgids"), ["Other.stl", "Nutfinder.stl"].map(String::from).into());
            let command: String = base.open_subkey(r"Software\Classes\Nutfinder.stl\shell\open\command").unwrap().get_value("").unwrap();
            assert_eq!(command, r#""C:\Nut finder\Nutfinder.exe" "%1""#);

            // The icons, on and off
            let icon = || base.open_subkey(r"Software\Classes\Nutfinder.stl\DefaultIcon").unwrap().get_value::<String, _>("").unwrap();
            register(&base, "Nutfinder", r"C:\Nut finder\Nutfinder.exe", Some(r"C:\N\icons.dll"), &all).unwrap();
            assert_eq!((library_in(&base, "Nutfinder").as_deref(), icon().as_str()), (Some(r"C:\N\icons.dll"), "%1"));
            let handler: String = base.open_subkey(r"Software\Classes\Nutfinder.stl\shellex\IconHandler").unwrap().get_value("").unwrap();
            assert_eq!(handler, class("Nutfinder"));
            register(&base, "Nutfinder", r"C:\Nut finder\Nutfinder.exe", None, &all).unwrap();
            assert_eq!((library_in(&base, "Nutfinder"), icon().as_str()), (None, r"C:\Nut finder\Nutfinder.exe,0"));
            assert!([r"Software\Classes\CLSID", r"Software\Classes\Nutfinder.stl\shellex"].iter().all(|key| base.open_subkey(key).is_err()));
            register(&base, "Nutfinder", r"C:\Nut finder\Nutfinder.exe", Some(r"C:\N\icons.dll"), &all).unwrap();

            register(&base, "Nutfinder", r"C:\Nut finder\Nutfinder.exe", Some(r"C:\N\icons.dll"), &["step"].into()).unwrap();
            assert_eq!(registered(&base, "Nutfinder"), ["step".to_string()].into());
            assert!(base.open_subkey(r"Software\Classes\.stp").is_err());

            register(&base, "Nutfinder", r"C:\Nut finder\Nutfinder.exe", Some(r"C:\N\icons.dll"), &BTreeSet::new()).unwrap();
            let left: Vec<_> = base.open_subkey(CLASSES).unwrap().enum_keys().flatten().collect();
            assert_eq!(left, [".stl"]);
            assert_eq!(names(r"Software\Classes\.stl\OpenWithProgids"), ["Other.stl".to_string()].into());
            assert_eq!(names(PROGRAMS), ["Other".to_string()].into());
            assert!(base.open_subkey(r"Software\Nutfinder").is_err());
            user().delete_subkey_all(&place).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_the_program_and_each_ending() {
        let endings = endings_of(&["step".into(), "revo".into(), "unknown".into()]);
        assert_eq!(endings, ["step", "stp"].into());
        let all = entries("Nutfinder", r"C:\N\Nutfinder.exe", Some(r"C:\N\icons.dll"), &endings);
        let text = |key: &str, name: &str| all.iter().find(|e| e.key == key && e.name == name).map(|e| e.text.as_str());
        assert_eq!(text(r"Software\Classes\Nutfinder.stp\shell\open\command", ""), Some(r#""C:\N\Nutfinder.exe" "%1""#));
        assert_eq!(text(r"Software\Nutfinder\Capabilities\FileAssociations", ".step"), Some("Nutfinder.step"));
        assert_eq!(text(PROGRAMS, "Nutfinder"), Some(r"Software\Nutfinder\Capabilities"));
        assert_eq!(program_in(text(r"Software\Classes\Nutfinder.stp\shell\open\command", "").unwrap()), Some(r"C:\N\Nutfinder.exe"));
        // The entry of the file type itself, which names its usual program, is never touched
        assert!(all.iter().all(|e| !e.key.starts_with(r"Software\Classes\.") || e.key.ends_with(r"\OpenWithProgids")));
        // The library knows itself by the same numbers
        let library = include_str!("../../../explorer/src/shell.rs").replace('_', "");
        for app in ["Nutfinder", "NutfinderTest"] {
            assert!(library.contains(&class(app).to_lowercase().replace(['-', '{', '}'], "")), "{app}");
        }
    }

    #[test]
    fn a_test_copy_has_its_own_name() {
        assert_eq!(name("io.github.plamennicolov.nutfinder"), "Nutfinder");
        assert_eq!(name("io.github.plamennicolov.nutfinder.test"), "NutfinderTest");
    }
}
