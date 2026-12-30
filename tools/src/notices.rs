//! The licences of the Rust crates in a program as text: a list, and then each licence text once

use std::collections::HashSet;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

use crate::{entries, name, said, text, Result};

fn is_licence(file: &Path) -> bool {
    let name = name(file).to_ascii_uppercase();
    ["LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE"].iter().any(|start| name.starts_with(start))
}

/// `options`: the features that the program is built with
pub fn crates(manifest: &Path, target: &str, options: &[&str]) -> Result<String> {
    let cargo = |args: &[&str]| {
        let mut command = Command::new("cargo");
        // The folder counts too, because the source may choose its own version of Rust
        command.args(args).args(["--locked", "--manifest-path"]).arg(manifest).env_remove("RUSTUP_TOOLCHAIN")
            .current_dir(manifest.parent().ok_or("the manifest has no folder")?);
        said(&mut command)
    };
    let tree = [&["tree", "-e", "normal", "--target", target, "--prefix", "none", "--format", "{p}"], options].concat();
    let tree = cargo(&tree)?;
    let used: HashSet<(&str, &str)> = tree.lines().filter_map(|line| {
        let mut words = line.split_whitespace();
        Some((words.next()?, words.next()?))
    }).collect();
    let about: Value = serde_json::from_str(&cargo(&["metadata", "--format-version", "1"])?)?;
    let mut packages: Vec<[&str; 5]> = about["packages"].as_array().ok_or("cargo names no crates")?.iter()
        .filter(|c| c["source"].is_string())
        .map(|c| ["name", "version", "license", "repository", "manifest_path"].map(|key| c[key].as_str().unwrap_or("")))
        .collect();
    packages.sort_unstable();
    let mut out = String::new();
    let mut texts: Vec<(String, Vec<String>)> = Vec::new();
    for [name, version, licence, repository, manifest] in packages {
        if !used.contains(&(name, &format!("v{version}"))) {
            continue;
        }
        let shown = format!("{name} {version}");
        out += &format!("{shown}  {licence}  {repository}\n");
        let folder = Path::new(manifest).parent().ok_or("the crate has no folder")?;
        let vendored = entries(&folder.join("vendor")).unwrap_or_default(); // C code that a crate brings along
        for file in entries(folder)?.into_iter().chain(vendored).filter(|f| is_licence(f) && f.is_file()) {
            let content = text(&file)?;
            match texts.iter_mut().find(|(known, _)| *known == content) {
                _ if content.is_empty() => {}
                Some((_, names)) if names.contains(&shown) => {}
                Some((_, names)) => names.push(shown.clone()),
                None => texts.push((content, vec![shown.clone()])),
            }
        }
    }
    for (content, names) in texts {
        out += &format!("\n== License text used by: {} ==\n{content}\n", names.join(", "));
    }
    Ok(out)
}
