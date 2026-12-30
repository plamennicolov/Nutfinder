//! The Windows packages in "dist": a zip for each kind of PC, their checksums and the text for the release

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;
use zip::write::SimpleFileOptions;

use crate::sources::sha256;
use crate::{built, cadmpeg, engine, entries, name, notices, private, reader, root, run, said, text, Arch, Result};

const PLAIN: [&str; 5] = ["LICENSE", "NOTICE", "NOTICE.md", "README.md", "config.example.json"];

/// The files in "dist"
pub struct Names {
    pub archives: Vec<PathBuf>,
    pub checksums: PathBuf,
    pub notes: PathBuf,
}

pub fn names(version: &str, kinds: &[Arch]) -> Names {
    let dist = root().join("dist");
    let archive = |arch: &Arch| dist.join(format!("Nutfinder-{version}-windows-{}.zip", arch.name()));
    Names {
        archives: kinds.iter().map(archive).collect(),
        checksums: dist.join("SHA256SUMS.txt"),
        notes: dist.join("RELEASE_NOTES.md"),
    }
}

pub fn current_version() -> Result<String> {
    let settings: Value = serde_json::from_str(&text(&root().join("app/src-tauri/tauri.conf.json"))?)?;
    Ok(settings["version"].as_str().ok_or("The app has no version")?.to_string())
}

/// What CHANGELOG.md says about a version, or what is not released yet
fn changes(version: &str, log: &str) -> String {
    let part = |wanted: &str| log.split("\n## [").skip(1).find_map(|part| {
        let (heading, body) = part.split_once('\n').unwrap_or((part, ""));
        heading.split(']').next().filter(|name| *name == wanted).map(|_| body.trim().to_string())
    });
    part(version).or_else(|| part("Unreleased")).unwrap_or_default()
}

fn window_program(target: &str) -> Result<PathBuf> {
    let work = built("shell");
    // custom-protocol is Tauri's word for a finished program, with the interface inside
    run(private::cargo("build", private::flags(&[], &[])).args(["--locked", "--release", "--features", "tauri/custom-protocol",
        "--target", target, "--target-dir"]).arg(&work).current_dir(root().join("app/src-tauri")))?;
    let program = work.join(target).join("release/nutfinder.exe");
    private::check(&program, &[])?;
    Ok(program)
}

/// What Explorer loads for the icons. It holds Microsoft's runtime, which Explorer would not find beside it
fn icon_library(target: &str) -> Result<PathBuf> {
    let work = built("explorer");
    run(private::cargo("build", private::flags(&[], &["-Ctarget-feature=+crt-static"])).args(["--locked", "--release", "--lib",
        "--target", target, "--target-dir"]).arg(&work).current_dir(root().join("explorer")))?;
    let library = work.join(target).join("release/nutfinder_explorer.dll");
    private::check(&library, &[])?;
    Ok(library)
}

fn package(arch: Arch, version: &str, archive: &Path, jobs: usize) -> Result<()> {
    let target = arch.target();
    let folders = [cadmpeg::build(arch)?, reader::build(arch, false, jobs)?, engine::build(arch, false)?];
    let mut content = vec![("Nutfinder.exe".to_string(), window_program(target)?),
        ("cadmpeg.exe".into(), folders[0].join("cadmpeg.exe")),
        ("explorer/nutfinder_explorer.dll".into(), icon_library(target)?)];
    for (folder, part) in folders[1..].iter().zip(["reader", "engine"]) {
        let programs = entries(folder)?.into_iter().filter(|file| name(file).ends_with(".exe") || name(file).ends_with(".dll"));
        content.extend(programs.map(|file| (format!("{part}/{}", name(&file)), file)));
    }
    content.extend(PLAIN.map(|name| (name.to_string(), root().join(name))));
    let crates = |manifest: &str| notices::crates(&root().join(manifest), target, &[]);
    let licences = format!("\
Nutfinder {version}: licences of what the package holds

The AI models are not in the package. The app downloads one when it is chosen, under its own licence.

== Rust crates compiled into Nutfinder.exe ==
{}
== Rust crates compiled into explorer/nutfinder_explorer.dll ==
{}
{}\n", crates("app/src-tauri/Cargo.toml")?, crates("explorer/Cargo.toml")?,
        folders.iter().map(|folder| text(&folder.join("NOTICES.txt"))).collect::<Result<Vec<_>>>()?.join("\n\n"));
    let date = said(Command::new("git").args(["log", "-1", "--date=format:%Y %m %d %H %M", "--format=%cd"]).current_dir(root()))?;
    let date: Vec<u16> = date.split(' ').map(str::parse).collect::<std::result::Result<_, _>>()?;
    let &[year, month, day, hour, minute] = &date[..] else { return Err("git gives no date".into()) };
    let date = zip::DateTime::from_date_and_time(year, month as u8, day as u8, hour as u8, minute as u8, 0)?;
    let options = SimpleFileOptions::default().compression_level(Some(9)).last_modified_time(date);
    // One folder without a version in its name, so that a new version can be extracted over the old one
    let mut out = zip::ZipWriter::new(File::create(archive)?);
    for (name, file) in content {
        out.start_file(format!("Nutfinder/{name}"), options)?;
        std::io::copy(&mut File::open(file)?, &mut out)?;
    }
    // The app looks at the version before it installs an update
    for (name, text) in [("version.txt", format!("{version}\n")), ("THIRD_PARTY_NOTICES.txt", licences)] {
        out.start_file(format!("Nutfinder/{name}"), options)?;
        out.write_all(text.as_bytes())?;
    }
    out.finish()?;
    println!("{} is ready", archive.display());
    Ok(())
}

pub fn build(kinds: &[Arch], jobs: usize) -> Result<()> {
    let version = current_version()?;
    let names = names(&version, kinds);
    std::fs::create_dir_all(root().join("dist"))?;
    let (mut sums, mut listed) = (String::new(), String::new());
    for (arch, archive) in kinds.iter().zip(&names.archives) {
        package(*arch, &version, archive, jobs)?;
        let digest = sha256(archive)?;
        sums += &format!("{digest}  {}\n", name(archive));
        listed += &format!("- `{}`: `{digest}`\n", name(archive));
    }
    std::fs::write(names.checksums, sums)?;
    std::fs::write(names.notes, format!("\
Extract the zip to a folder of your own, not to Program Files, and start **Nutfinder.exe**. AI models are optional and are
downloaded only when you choose one.

To update by hand, close the app and extract the zip over the old folder. Settings, notes and the index stay.

{}

SHA-256:

{listed}", changes(&version, &text(&root().join("CHANGELOG.md"))?)))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_release_text_is_the_part_of_its_version() {
        let log = "# Changelog\n\n## [Unreleased]\n\n- soon\n\n## [1.2.0] - 2026-01-01\n\n- new\n- better\n\n\
            ## [1.1.0]\n\n- old\n";
        assert_eq!(changes("1.2.0", log), "- new\n- better");
        assert_eq!(changes("1.1.0", log), "- old");
        assert_eq!(changes("1.3.0", log), "- soon");
    }

    /// Else the package gets the wrong name
    #[test]
    fn versions_agree() {
        let version = current_version().unwrap();
        let read = |path: &str| text(&root().join(path)).unwrap();
        for path in ["app/package.json", "app/package-lock.json"] {
            assert_eq!(serde_json::from_str::<Value>(&read(path)).unwrap()["version"], version.as_str(), "{path}");
        }
        for path in ["app/src-tauri/Cargo.toml", "app/src-tauri/Cargo.lock"] {
            assert!(read(path).contains(&format!("name = \"nutfinder\"\nversion = \"{version}\"\n")), "{path}");
        }
        assert!(read("CHANGELOG.md").contains(&format!("\n## [{version}]")));
    }
}
