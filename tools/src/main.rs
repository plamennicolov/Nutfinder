//! Builds what Nutfinder consists of, on Windows. Everything lands in the folder "build", and the packages in "dist".
//!
//!     cargo tools reader  [--arch x64|arm64] [--test] [--jobs N]
//!     cargo tools engine  [--arch x64|arm64] [--test]
//!     cargo tools cadmpeg [--arch x64|arm64]
//!     cargo tools package [--arch x64|arm64]      both kinds of PC without --arch
//!     cargo tools publish
//!
//! A PC of either kind can build both. --test also lints and tests the program, on a PC of that kind.
//!
//! Needs Rust with both targets, CMake, Ninja, git and the C++ build tools of Visual Studio 2022. The compilers 14.50 and
//! newer crash on OpenCASCADE for ARM64. curl and tar are part of Windows. Nothing here starts PowerShell.

mod cadmpeg;
mod compiler;
mod engine;
mod notices;
mod package;
mod private;
mod publish;
mod reader;
mod sources;

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// The kinds of PC
#[derive(Clone, Copy, PartialEq)]
enum Arch {
    X64,
    Arm64,
}

impl Arch {
    const ALL: [Arch; 2] = [Arch::X64, Arch::Arm64];

    /// That of this PC
    fn own() -> Self {
        if cfg!(target_arch = "aarch64") { Arch::Arm64 } else { Arch::X64 }
    }

    fn name(self) -> &'static str {
        match self {
            Arch::X64 => "x64",
            Arch::Arm64 => "arm64",
        }
    }

    fn target(self) -> &'static str {
        match self {
            Arch::X64 => "x86_64-pc-windows-msvc",
            Arch::Arm64 => "aarch64-pc-windows-msvc",
        }
    }
}

struct Options {
    arch: Option<Arch>,
    test: bool,
    jobs: usize,
}

/// The folder of the project
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("the project").to_path_buf()
}

fn built(name: &str) -> PathBuf {
    root().join("build").join(name)
}

/// Run a program and stop if it fails
fn run(command: &mut Command) -> Result<()> {
    let name = command.get_program().to_string_lossy().into_owned();
    let done = command.status().map_err(|e| format!("{name} could not be started: {e}"))?;
    if done.success() { Ok(()) } else { Err(format!("{name} failed ({done})").into()) }
}

/// What a program says
fn said(command: &mut Command) -> Result<String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let done = command.stderr(Stdio::inherit()).output().map_err(|e| format!("{name} could not be started: {e}"))?;
    if !done.status.success() {
        return Err(format!("{name} failed ({})", done.status).into());
    }
    Ok(String::from_utf8(done.stdout)?.trim().to_string())
}

/// A text file, without empty lines around it
fn text(path: &Path) -> Result<String> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(String::from_utf8_lossy(&data).trim().replace("\r\n", "\n"))
}

/// The files and folders in a folder, in the order of their names
fn entries(folder: &Path) -> Result<Vec<PathBuf>> {
    let found = std::fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let mut found = found.map(|entry| Ok(entry?.path())).collect::<Result<Vec<_>>>()?;
    found.sort();
    Ok(found)
}

fn name(path: &Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or("")
}

fn copy_into(folder: &Path, files: impl IntoIterator<Item = PathBuf>) -> Result<()> {
    for file in files {
        std::fs::copy(&file, folder.join(name(&file))).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    Ok(())
}

/// An empty folder in "build", for something that is built anew each time
fn fresh(folder: &Path) -> Result<()> {
    if folder.exists() {
        std::fs::remove_dir_all(folder)?;
    }
    Ok(std::fs::create_dir_all(folder)?)
}

fn options(args: &[String]) -> Result<Options> {
    let mut found = Options { arch: None, test: false, jobs: std::thread::available_parallelism()?.get() };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--test" => found.test = true,
            "--jobs" => found.jobs = args.next().ok_or("--jobs needs a number")?.parse()?,
            "--arch" => {
                let wanted = args.next().map_or("", String::as_str);
                found.arch = Some(Arch::ALL.into_iter().find(|a| a.name() == wanted).ok_or("--arch is x64 or arm64")?);
            }
            other => return Err(format!("{other} is unknown").into()),
        }
    }
    Ok(found)
}

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (command, rest) = args.split_first().map_or(("", &args[..]), |(first, rest)| (first.as_str(), rest));
    let done = options(rest).and_then(|options| {
        let arch = options.arch.unwrap_or(Arch::X64);
        match command {
            "reader" => reader::build(arch, options.test, options.jobs).map(drop),
            "engine" => engine::build(arch, options.test).map(drop),
            "cadmpeg" => cadmpeg::build(arch).map(drop),
            "package" => package::build(&options.arch.map_or(Arch::ALL.to_vec(), |arch| vec![arch]), options.jobs),
            "publish" => publish::publish(),
            _ => Err("Say what to build: reader, engine, cadmpeg, package or publish. See tools/src/main.rs".into()),
        }
    });
    match done {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::FAILURE
        }
    }
}
