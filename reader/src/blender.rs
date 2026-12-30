//! BLEND files, opened by the Blender installed on this computer.
//!
//! Blender only ever gets a copy in the reader's own work folder, never the file itself. Scripts inside the file do not
//! run, and the copy is thrown away afterwards.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use serde::Deserialize;

const SCRIPT: &str = include_str!("blender_export.py");
/// Bytes that stay free on the drive with the copies
const SPARE: u64 = 1 << 30;

#[derive(Deserialize)]
pub struct Found {
    /// The numbers in the file have a unit that somebody chose
    pub real_units: bool,
    /// Metres for each unit
    pub scale: f64,
}

/// The model as a GLB file
pub fn export(program: Option<&Path>, source: &Path, folder: &Path) -> Result<(Vec<u8>, Found), String> {
    let program = program.ok_or("Blender is not installed")?;
    let folder = folder.join("blend");
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let out = run(program, source, &folder);
    let _ = fs::remove_dir_all(&folder);
    out
}

fn run(program: &Path, source: &Path, folder: &Path) -> Result<(Vec<u8>, Found), String> {
    let failed = |e: std::io::Error| e.to_string();
    let [copy, script, out, facts] =
        ["model.blend", "export.py", "model.glb", "facts.json"].map(|name| folder.join(name));
    let size = fs::metadata(source).map_err(failed)?.len();
    if fs4::available_space(folder).is_ok_and(|free| free < 2 * size + SPARE) {
        return Err("There is not enough free disk space to open a copy of this file".into());
    }
    let mut from = fs::File::open(source).map_err(failed)?;
    std::io::copy(&mut from, &mut fs::File::create(&copy).map_err(failed)?).map_err(failed)?;
    drop(from);
    fs::write(&script, SCRIPT).map_err(failed)?;
    let mut run = Command::new(program);
    run.args(["--background", "--factory-startup", "--disable-autoexec"]).arg(&copy)
        .args(["--python-exit-code", "3", "--python"]).arg(&script).arg("--").arg(&out).arg(&facts)
        .current_dir(folder).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut run, 0x0800_0000); // no black console window
    let done = run.output().map_err(failed)?;
    let found = fs::read(&out).ok().zip(fs::read(&facts).ok().and_then(|f| serde_json::from_slice(&f).ok()));
    found.ok_or_else(|| {
        let said = [done.stderr, done.stdout].map(|text| String::from_utf8_lossy(&text).into_owned());
        let reason = said.iter().find_map(|text| text.lines().rev().find(|line| line.contains("Error")));
        format!("Blender could not open this file. {}", reason.unwrap_or("").trim()).trim().to_string()
    })
}
