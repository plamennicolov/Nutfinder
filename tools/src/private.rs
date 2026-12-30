//! Programs that we give away must not tell where on whose PC they were built

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{root, Result};

/// The variable for `flags`
pub const FLAGS: &str = "CARGO_ENCODED_RUSTFLAGS";

/// The folders whose paths Rust would write into a program: the owner's, those of Rust, the project and `more`
fn folders(more: &[&Path]) -> Vec<String> {
    let named = ["USERPROFILE", "CARGO_HOME", "RUSTUP_HOME"].iter().filter_map(std::env::var_os).map(PathBuf::from);
    in_order(named.chain([root()]).chain(more.iter().map(|p| p.to_path_buf())).collect())
}

/// The most exact one comes last, because Rust takes the last that fits
fn in_order(folders: Vec<PathBuf>) -> Vec<String> {
    let mut found: Vec<String> = folders.iter().filter(|p| p.is_absolute() && p.parent().is_some())
        .map(|p| p.to_string_lossy().trim_end_matches(['/', '\\']).to_string()).collect();
    found.sort_by(|a, b| (a.len(), a).cmp(&(b.len(), b)));
    found.dedup();
    found
}

/// What tells Rust to leave those paths out, and `extra` flags
pub fn flags(more: &[&Path], extra: &[&str]) -> String {
    let hidden = folders(more).into_iter().map(|folder| format!("--remap-path-prefix={folder}=."));
    hidden.chain(extra.iter().map(|flag| flag.to_string())).collect::<Vec<_>>().join("\x1f")
}

/// cargo with these flags, as if somebody had started it by hand. It runs inside a cargo, whose choice of Rust would count
/// more than that of the source
pub fn cargo(action: &str, flags: String) -> Command {
    let mut command = Command::new("cargo");
    command.arg(action).env(FLAGS, flags).env_remove("RUSTUP_TOOLCHAIN");
    command
}

/// Stop if a program holds one of the paths after all
pub fn check(program: &Path, more: &[&Path]) -> Result<()> {
    match tells(&std::fs::read(program)?, &folders(more)) {
        Some(folder) => Err(format!("{} tells where it was built: {folder}", program.display()).into()),
        None => Ok(()),
    }
}

/// The first of the folders that is written in a program, in either of Windows' ways of writing text
fn tells(program: &[u8], folders: &[String]) -> Option<String> {
    let program = program.to_ascii_lowercase();
    let holds = |wanted: &[u8]| program.windows(wanted.len()).any(|part| part == wanted);
    folders.iter().flat_map(|folder| [folder.clone(), folder.replace('\\', "/")]).find(|folder| {
        let folder = folder.to_ascii_lowercase();
        holds(folder.as_bytes()) || holds(&folder.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_tells_where_it_was_built_is_found() {
        let wide = |text: &str| text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        let folders = [r"C:\Users\Somebody".to_string()];
        assert_eq!(tells(b"\0\0nothing to see in C:\\Users", &folders), None);
        for path in [r"C:\USERS\SOMEBODY\project\main.rs", "c:/users/somebody/project/main.rs"] {
            assert!(tells(&[b"\0\0\0", path.as_bytes()].concat(), &folders).is_some());
            assert!(tells(&[b"\0\0\0", &wide(path)[..]].concat(), &folders).is_some());
        }
    }

    #[test]
    fn the_most_exact_folder_comes_last() {
        let base = std::env::temp_dir().join("somebody");
        let given = [base.join("a/b"), base.clone(), base.join("a"), base.clone(), PathBuf::from("/"), PathBuf::from("c")];
        let wanted = [base.clone(), base.join("a"), base.join("a/b")].map(|p| p.to_string_lossy().into_owned());
        assert_eq!(in_order(given.to_vec()), wanted);
        assert!(flags(&[&base], &["-Cextra"]).ends_with("\x1f-Cextra"));
    }
}
