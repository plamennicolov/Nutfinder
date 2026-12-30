//! The programs that open files from the gallery. For each kind of file the owner can choose one; for the others it is the
//! one that Windows opens them with. Nutfinder itself never counts, or the button would lead back to where it is.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::kinds::{ending, is_scan, kind_of, KINDS};

/// Where people can thank the maker of Nutfinder
const SUPPORT: &str = "https://buymeacoffee.com/plamennicolov";

/// A program on this computer
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Program {
    /// As the button names it
    pub name: String,
    /// Where it is. Apps from the Microsoft Store have only a name here, and Windows starts them just for their own kinds
    pub path: String,
}

/// The chosen program for each kind of file
pub type Chosen = BTreeMap<String, Program>;

/// Why a file was not opened
#[derive(Debug, PartialEq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Refused {
    /// Nothing is chosen, and Windows knows no other program than this one
    None,
    /// The chosen program is no longer there
    Missing,
    /// What Windows says about it
    Failed(String),
    /// Not on this system
    #[cfg_attr(windows, allow(dead_code))]
    WindowsOnly,
}

/// The kinds whose files a program can open. A scan is opened as the PLY file that it consists of
fn kinds() -> impl Iterator<Item = &'static (&'static str, &'static [&'static str])> {
    KINDS.iter().filter(|(_, endings)| !endings.iter().any(|e| is_scan(e)))
}

pub fn is_choosable(kind: &str) -> bool {
    kinds().any(|(name, _)| *name == kind)
}

fn is_program(path: &Path) -> bool {
    path.is_absolute() && ending(&path.to_string_lossy()) == "exe"
}

/// Whether this is Nutfinder, also another copy of it
fn is_own(path: &str) -> bool {
    let name = path.rsplit(['\\', '/']).next().unwrap_or_default();
    name.eq_ignore_ascii_case("nutfinder.exe")
        || std::env::current_exe().is_ok_and(|own| own.to_string_lossy().eq_ignore_ascii_case(path))
}

/// What opens each kind, for the button and the settings
pub fn report(chosen: &Chosen) -> Value {
    let all: Vec<_> = kinds().map(|(kind, endings)| {
        let usual: BTreeMap<_, _> = endings.iter().map(|e| (*e, system::usual(e))).collect();
        json!({"kind": kind, "chosen": chosen.get(*kind), "usual": usual})
    }).collect();
    json!({"kinds": all})
}

/// The programs that Windows knows for each kind. This takes a moment
pub fn offered() -> BTreeMap<&'static str, Vec<Program>> {
    system::offered(&kinds().copied().collect::<Vec<_>>())
}

fn is_gone(program: &Program) -> bool {
    let path = Path::new(&program.path);
    is_program(path) && !path.is_file()
}

/// The chosen programs that have moved, each with its new place. Some, like Fusion, get another folder with every update
pub fn moved(chosen: &Chosen) -> Chosen {
    if !chosen.values().any(is_gone) {
        return Chosen::new(); // the usual case, without asking Windows
    }
    let now = offered();
    chosen.iter().filter(|(_, program)| is_gone(program)).filter_map(|(kind, program)| {
        Some((kind.clone(), found_again(program, now.get(kind.as_str())?)?))
    }).collect()
}

/// Only if there is no doubt which one it is
fn found_again(program: &Program, all: &[Program]) -> Option<Program> {
    let file = |p: &Program| Path::new(&p.path).file_name().map(|n| n.to_ascii_lowercase());
    let mut same = all.iter().filter(|p| p.name == program.name && file(p) == file(program));
    same.next().filter(|_| same.next().is_none()).cloned()
}

/// The program at this place, if it can open files of this kind
pub fn find(kind: &str, path: &str) -> Option<Program> {
    if is_own(path) {
        return None;
    }
    if let Some(known) = offered().remove(kind).into_iter().flatten().find(|p| p.path.eq_ignore_ascii_case(path)) {
        return Some(known);
    }
    let file = Path::new(path);
    let name = system::name(path).or_else(|| Some(file.file_stem()?.to_string_lossy().into_owned()));
    name.filter(|_| is_program(file) && file.is_file()).map(|name| Program { name, path: path.into() })
}

/// Open the file with the program chosen for its kind, or else with the usual one
pub fn open(file: &Path, chosen: &Chosen) -> Result<(), Refused> {
    let ending = ending(&file.to_string_lossy());
    match kind_of(&ending).and_then(|kind| chosen.get(kind)) {
        Some(program) if is_gone(program) => Err(Refused::Missing),
        Some(program) => system::open_with(file, &ending, program),
        None => system::open(file, &ending),
    }
}

/// Show the page for support in the usual browser
pub fn open_support() -> Result<(), Refused> {
    system::browse(SUPPORT)
}

#[cfg(windows)]
mod system {
    use windows::core::{HSTRING, PCWSTR, PWSTR};
    use windows::Win32::Foundation::ERROR_CANCELLED;
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, IDataObject, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
    use windows::Win32::UI::Shell::{
        AssocQueryStringW, IAssocHandler, IShellItem, SHAssocEnumHandlers, SHCreateItemFromParsingName, ShellExecuteExW, ASSOCF_NONE, ASSOCSTR,
        ASSOCSTR_EXECUTABLE, ASSOCSTR_FRIENDLYAPPNAME, ASSOC_FILTER_RECOMMENDED, BHID_DataObject, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC,
        SHELLEXECUTEINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    use super::*;

    /// Run this where the shell of Windows wants it: on a thread that is prepared for it, and does nothing else
    fn in_shell<T: Send>(act: impl FnOnce() -> T + Send) -> T {
        let work = || {
            // SAFETY: each success is paired with the call below, on the same thread, after everything of the shell was dropped
            let is_ready = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.is_ok();
            let result = act();
            if is_ready {
                unsafe { CoUninitialize() };
            }
            result
        };
        std::thread::scope(|s| s.spawn(work).join()).unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    }

    /// A text that the shell made for us
    fn taken(text: windows::core::Result<PWSTR>) -> Option<String> {
        let text = text.ok().filter(|t| !t.is_null())?;
        // SAFETY: it ends with a zero, and it is ours to free
        let copy = unsafe { text.to_string() }.ok();
        unsafe { CoTaskMemFree(Some(text.0.cast())) };
        copy.filter(|t| !t.is_empty())
    }

    /// What Windows does with files of this ending
    fn ask(what: ASSOCSTR, ending: &str) -> Option<String> {
        let (ending, mut text, mut size) = (HSTRING::from(format!(".{ending}")), [0u16; 1024], 1024);
        // SAFETY: `size` is the room in `text`
        let result = unsafe { AssocQueryStringW(ASSOCF_NONE, what, &ending, PCWSTR::null(), Some(PWSTR(text.as_mut_ptr())), &mut size) };
        let length = text.iter().position(|c| *c == 0).filter(|n| *n > 0)?;
        result.is_ok().then(|| String::from_utf16_lossy(&text[..length]))
    }

    /// The name of the usual program, unless that is this one
    pub fn usual(ending: &str) -> Option<String> {
        let program = ask(ASSOCSTR_EXECUTABLE, ending);
        // For a type without a program Windows names its own "Pick an app" window
        if program.as_deref().is_some_and(|p| is_own(p) || p.to_lowercase().ends_with(r"\openwith.exe")) {
            return None;
        }
        ask(ASSOCSTR_FRIENDLYAPPNAME, ending).or_else(|| name(&program?))
    }

    /// The name that a program has in its own description
    pub fn name(path: &str) -> Option<String> {
        let path = HSTRING::from(path);
        // SAFETY: the sizes are those of the buffer, and what is found in it lives as long as the buffer
        unsafe {
            let mut data = vec![0u8; GetFileVersionInfoSizeW(&path, None) as usize];
            GetFileVersionInfoW(&path, None, data.len() as u32, data.as_mut_ptr().cast()).ok()?;
            let value = |key: &str| {
                let (mut found, mut length) = (std::ptr::null_mut(), 0);
                let is_there = VerQueryValueW(data.as_ptr().cast(), &HSTRING::from(key), &mut found, &mut length).as_bool();
                (is_there && !found.is_null() && length > 0).then_some((found, length as usize))
            };
            let (languages, bytes) = value(r"\VarFileInfo\Translation")?;
            let languages = std::slice::from_raw_parts(languages.cast::<[u16; 2]>(), bytes / 4);
            languages.iter().find_map(|[language, page]| {
                let (text, length) = value(&format!(r"\StringFileInfo\{language:04x}{page:04x}\FileDescription"))?;
                let text = String::from_utf16_lossy(std::slice::from_raw_parts(text.cast::<u16>(), length));
                let text = text.trim_end_matches('\0').trim();
                (!text.is_empty()).then(|| text.to_string())
            })
        }
    }

    fn handlers(ending: &str) -> Vec<IAssocHandler> {
        let mut all = Vec::new();
        // SAFETY: only on a thread of `in_shell`. Each call fills one place and says whether it did
        unsafe {
            let Ok(list) = SHAssocEnumHandlers(&HSTRING::from(format!(".{ending}")), ASSOC_FILTER_RECOMMENDED) else { return all };
            loop {
                let (mut one, mut count) = ([None], 0);
                if list.Next(&mut one, Some(&mut count)).is_err() || count == 0 {
                    return all;
                }
                all.extend(one.into_iter().flatten());
            }
        }
    }

    fn describe(handler: &IAssocHandler) -> Option<Program> {
        // SAFETY: both only hand out texts
        let (path, name) = unsafe { (taken(handler.GetName())?, taken(handler.GetUIName())?) };
        // Windows takes the name of the file if the program does not describe itself
        let name = name.strip_suffix(".exe").map(str::to_string).unwrap_or(name);
        let program = Program { name, path };
        (!is_gone(&program) && !is_own(&program.path)).then_some(program)
    }

    pub fn offered(kinds: &[(&'static str, &'static [&'static str])]) -> BTreeMap<&'static str, Vec<Program>> {
        in_shell(|| kinds.iter().map(|(kind, endings)| {
            let mut all: Vec<Program> = Vec::new();
            for program in endings.iter().flat_map(|e| handlers(e)).filter_map(|h| describe(&h)) {
                if !all.iter().any(|p| p.path.eq_ignore_ascii_case(&program.path)) {
                    all.push(program);
                }
            }
            all.sort_by_key(|p| p.name.to_lowercase());
            (*kind, all)
        }).collect())
    }

    fn failed(e: windows::core::Error) -> Result<(), Refused> {
        // Windows asked whether the program may make changes, and the answer was no
        if e.code() == ERROR_CANCELLED.to_hresult() { Ok(()) } else { Err(Refused::Failed(e.message())) }
    }

    fn execute(what: &Path, with: &str, folder: Option<&Path>) -> Result<(), Refused> {
        let (what, with, folder) = (HSTRING::from(what), HSTRING::from(with), folder.map(HSTRING::from));
        let mut order = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI, // this thread ends soon, and the page says what went wrong
            lpFile: PCWSTR(what.as_ptr()),
            lpParameters: if with.is_empty() { PCWSTR::null() } else { PCWSTR(with.as_ptr()) },
            lpDirectory: folder.as_ref().map_or(PCWSTR::null(), |f| PCWSTR(f.as_ptr())),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // SAFETY: the texts live through the call
        unsafe { ShellExecuteExW(&mut order) }.or_else(failed)
    }

    pub fn open(file: &Path, ending: &str) -> Result<(), Refused> {
        if usual(ending).is_none() {
            return Err(Refused::None);
        }
        in_shell(|| execute(file, "", None))
    }

    /// Only for an address that is part of this program
    pub fn browse(address: &'static str) -> Result<(), Refused> {
        in_shell(|| execute(Path::new(address), "", None))
    }

    /// The way in which the program wants to be started for such files, if Windows knows it
    fn invoke(file: &Path, ending: &str, program: &Program) -> Option<windows::core::Result<()>> {
        // SAFETY: only on a thread of `in_shell`, with objects that live through the calls
        unsafe {
            let is_it = |h: &IAssocHandler| taken(h.GetName()).is_some_and(|p| p.eq_ignore_ascii_case(&program.path));
            let handler = handlers(ending).into_iter().find(is_it)?;
            Some(SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(file), None)
                .and_then(|item| item.BindToHandler::<_, IDataObject>(None, &BHID_DataObject))
                .and_then(|data| handler.Invoke(&data)))
        }
    }

    pub fn open_with(file: &Path, ending: &str, program: &Program) -> Result<(), Refused> {
        in_shell(|| match invoke(file, ending, program) {
            Some(result) => result.or_else(failed),
            None => {
                let path = Path::new(&program.path);
                if !is_program(path) {
                    return Err(Refused::Missing); // an app from the Store that is gone, or no longer takes such files
                }
                // The names of files cannot hold quotes on Windows
                execute(path, &format!("\"{}\"", file.display()), path.parent())
            }
        })
    }
}

#[cfg(not(windows))]
mod system {
    use super::*;

    pub fn usual(_: &str) -> Option<String> {
        None
    }

    pub fn name(_: &str) -> Option<String> {
        None
    }

    pub fn offered(kinds: &[(&'static str, &'static [&'static str])]) -> BTreeMap<&'static str, Vec<Program>> {
        kinds.iter().map(|(kind, _)| (*kind, Vec::new())).collect()
    }

    pub fn open(_: &Path, _: &str) -> Result<(), Refused> {
        Err(Refused::WindowsOnly)
    }

    pub fn browse(_: &'static str) -> Result<(), Refused> {
        Err(Refused::WindowsOnly)
    }

    pub fn open_with(_: &Path, _: &str, _: &Program) -> Result<(), Refused> {
        Err(Refused::WindowsOnly)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(path: &Path) -> Program {
        Program { name: "Some CAD".into(), path: path.to_string_lossy().into_owned() }
    }

    #[test]
    fn nutfinder_is_never_the_other_program() {
        assert!(is_own(r"G:\Nutfinder\Nutfinder\Nutfinder.exe") && is_own("nutfinder.exe"));
        assert!(!is_own(r"C:\Nutfinder\SolidCraft.exe"));
        assert!(is_own(&std::env::current_exe().unwrap().to_string_lossy()));
    }

    #[test]
    fn only_programs_that_are_there_can_be_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let [there, gone, text, own] = ["CAD.exe", "gone.exe", "notes.txt", "Nutfinder.exe"].map(|n| dir.path().join(n));
        [&there, &text, &own].iter().for_each(|p| std::fs::write(p, "").unwrap());
        assert_eq!(find("step", &there.to_string_lossy()), Some(Program { name: "CAD".into(), ..program(&there) }));
        assert!([gone, text, own].iter().all(|p| find("step", &p.to_string_lossy()).is_none()));
        assert_eq!(find("step", "CAD.exe"), None);
    }

    #[test]
    fn a_program_that_was_removed_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let chosen = Chosen::from([("step".into(), program(&dir.path().join("gone.exe")))]);
        assert_eq!(open(&dir.path().join("a.STP"), &chosen), Err(Refused::Missing));
    }

    #[test]
    fn a_program_that_moved_is_found_again() {
        let dir = tempfile::tempdir().unwrap();
        let [old, new, other] = ["1/CAD.exe", "2/cad.EXE", "2/helper.exe"].map(|p| program(&dir.path().join(p)));
        assert_eq!(found_again(&old, &[other.clone(), new.clone()]), Some(new.clone()));
        assert_eq!(found_again(&old, &[other]), None);
        assert_eq!(found_again(&old, &[Program { name: "Another CAD".into(), ..new.clone() }]), None);
        assert_eq!(found_again(&old, &[new, program(&dir.path().join("3/CAD.exe"))]), None);
    }

    #[test]
    fn scans_open_as_the_file_they_consist_of() {
        assert!(is_choosable("ply") && !is_choosable("revo") && !is_choosable("unknown"));
        assert!(report(&Chosen::new())["kinds"].as_array().unwrap().iter().all(|k| k["kind"] != "revo"));
    }

    /// To see what Windows says on a computer: cargo test shows_programs -- --ignored --nocapture
    #[test]
    #[ignore = "depends on the computer"]
    fn shows_programs() {
        println!("{:#}\n{:#?}", report(&Chosen::new()), offered());
    }
}
