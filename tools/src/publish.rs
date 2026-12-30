//! Puts the packages that SHA256SUMS.txt in "dist" lists, those of the last build, into the Releases on GitHub, with
//! GitHub's program gh

use std::process::Command;

use serde_json::Value;

use crate::package::{current_version, names};
use crate::sources::sha256;
use crate::{name, root, said, text, Arch, Result};

const REPOSITORY: &str = "plamennicolov/Nutfinder";

fn ask(program: &str, args: &[&str]) -> Result<String> {
    said(Command::new(program).args(args).current_dir(root()))
}

fn about(path: &str) -> Result<Value> {
    Ok(serde_json::from_str(&ask("gh", &["api", &format!("repos/{REPOSITORY}{path}")])?)?)
}

pub fn publish() -> Result<()> {
    let version = current_version()?;
    let mut files = names(&version, &Arch::ALL);
    let sums = text(&files.checksums)?;
    files.archives.retain(|archive| sums.contains(name(archive))); // one kind of PC is enough
    if files.archives.is_empty() || files.archives.iter().chain([&files.notes]).any(|file| !file.is_file()) {
        return Err(format!("The packages of {version} are missing: run \"cargo tools package\" first").into());
    }
    let digests = files.archives.iter().map(|a| Ok((name(a), sha256(a)?))).collect::<Result<Vec<_>>>()?;
    let listed: Vec<String> = digests.iter().map(|(name, digest)| format!("{digest}  {name}")).collect();
    if sums != listed.join("\n") {
        return Err("The checksums belong to other packages".into());
    }
    if !ask("git", &["status", "--porcelain", "--untracked-files=no"])?.is_empty() {
        return Err("Some changes are not committed".into());
    }
    let commit = ask("git", &["rev-parse", "HEAD"])?;
    about(&format!("/commits/{commit}"))?; // fails if GitHub does not have it
    let mut release = Command::new("gh");
    release.args(["release", "create", &format!("v{version}")]).args(&files.archives).arg(&files.checksums)
        .args(["--repo", REPOSITORY, "--target", &commit, "--title", &format!("Nutfinder {version}"), "--notes-file"])
        .arg(&files.notes).current_dir(root());
    println!("{}", said(&mut release)?);
    let shown = about(&format!("/releases/tags/v{version}"))?;
    let shown = shown["assets"].as_array().ok_or("GitHub shows no packages")?;
    for (name, digest) in digests {
        if !shown.iter().any(|a| a["name"] == name && a["digest"] == format!("sha256:{digest}")) {
            return Err("GitHub shows another checksum than this PC".into());
        }
    }
    Ok(())
}
