//! The C++ compiler of Visual Studio, and the libraries that its programs need

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{built, entries, name, private, said, Arch, Result};

/// OpenCASCADE for ARM64 crashes this compiler and newer ones
const TOO_NEW: [u32; 2] = [14, 50];
/// Microsoft allows programs to bring these along. Not every PC has them
pub const RUNTIME: [&str; 3] = ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"];
pub const RUNTIME_LICENCE: &str = "Copyright (c) Microsoft Corporation. Distributed under the terms of Visual Studio 2022 \
    for its redistributable files.";

/// The environment in which programs for one kind of PC are built
pub struct Compiler {
    variables: Vec<(String, String)>,
}

/// The newest compiler before 14.50 for a kind of PC. For x64 any other will do
fn choose(arch: Arch) -> Result<(Vec<u32>, PathBuf)> {
    let finder = Path::new(&std::env::var("ProgramFiles(x86)")?).join("Microsoft Visual Studio/Installer/vswhere.exe");
    let folders = said(Command::new(finder).args(["-all", "-products", "*", "-property", "installationPath", "-utf8"]))?;
    let mut found = Vec::new();
    for folder in folders.lines().map(PathBuf::from) {
        for tools in entries(&folder.join("VC/Tools/MSVC")).unwrap_or_default() {
            let version: Vec<u32> = name(&tools).split('.').filter_map(|n| n.parse().ok()).collect();
            let hosts = entries(&tools.join("bin")).unwrap_or_default();
            if hosts.iter().any(|host| host.join(arch.name()).join("cl.exe").is_file()) {
                found.push((version, folder.clone()));
            }
        }
    }
    let good = found.iter().filter(|(version, _)| version[..] < TOO_NEW[..]).max();
    let any = found.iter().max().filter(|_| arch == Arch::X64);
    let missing = || format!("The C++ build tools 14.44 for {} are missing (Visual Studio Build Tools 2022)", arch.name());
    Ok(good.or(any).cloned().ok_or_else(missing)?)
}

impl Compiler {
    /// As vcvarsall.bat sets it up
    pub fn new(arch: Arch) -> Result<Self> {
        let (version, folder) = choose(arch)?;
        let version = version.iter().map(u32::to_string).collect::<Vec<_>>().join(".");
        let own = Arch::own().name();
        let kind = if arch == Arch::own() { own.to_string() } else { format!("{own}_{}", arch.name()) };
        // A file, because cmd has rules of its own for quotes
        let starter = built(&format!("compiler-{}.cmd", arch.name()));
        std::fs::create_dir_all(built(""))?;
        std::fs::write(&starter, format!("@chcp 65001 >nul\r\n@call \"{}\\VC\\Auxiliary\\Build\\vcvarsall.bat\" {kind} \
            -vcvars_ver={version} >nul || exit /b 1\r\n@set\r\n", folder.display()))?;
        // The batch files of Visual Studio may start PowerShell to report usage to Microsoft
        let answer = said(Command::new("cmd").args(["/d", "/c"]).arg(&starter).env("VSCMD_SKIP_SENDTELEMETRY", "1"))?;
        println!("Compiler {version} for {}", arch.name());
        let split = |line: &str| line.trim_end().split_once('=').map(|(k, v)| (k.to_string(), v.to_string()));
        // Names that start with "=" are notes of cmd for itself
        Ok(Compiler { variables: answer.lines().filter_map(split).filter(|(name, _)| !name.is_empty()).collect() })
    }

    fn get(&self, name: &str) -> &str {
        self.variables.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map_or("", |(_, value)| value)
    }

    /// A program that finds the compiler
    pub fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command.env_clear().envs(self.variables.iter().map(|(name, value)| (name, value)));
        command
    }

    /// The same for cargo, so that the result does not tell where it was built
    pub fn cargo(&self, action: &str) -> Command {
        let mut command = self.command("cargo");
        command.arg(action).env(private::FLAGS, private::flags(&[], &[]));
        command
    }

    /// PATH with one more folder in front
    pub fn path_with(&self, folder: &Path) -> String {
        format!("{};{}", folder.display(), self.get("PATH"))
    }

    pub fn runtime(&self, arch: Arch, names: &[&str]) -> Result<Vec<PathBuf>> {
        let folders = entries(&Path::new(self.get("VCToolsRedistDir")).join(arch.name()))?;
        let fits = |f: &&PathBuf| name(f).starts_with("Microsoft.VC") && name(f).ends_with(".CRT");
        let folder = folders.iter().find(fits).ok_or("Microsoft's runtime is missing in the C++ build tools")?;
        Ok(names.iter().map(|name| folder.join(name)).collect())
    }
}
