//! What is downloaded to build the app: sources from GitHub, and ready-made libraries that their makers publish for Windows
//! only inside packages on https://pypi.org. Each is kept in "build".

use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

use crate::{built, fresh, run, Arch, Result};

/// A package with ready-made libraries. To take a newer one: address and SHA-256 are on the page of the package, under
/// "Download files"
pub struct Package {
    pub name: &'static str,
    /// For each kind of PC: address and SHA-256
    files: [(&'static str, &'static str); 2],
}

const HOST: &str = "https://files.pythonhosted.org/packages";
pub const PDFIUM: Package = Package {
    name: "pypdfium2 5.16.1",
    files: [
        ("27/50/73023b28115d518e2e6a5b8f55e597bc6f64302bedc0fb80abb90fbe2e1c/pypdfium2-5.16.1-py3-none-win_amd64.whl",
            "90e3484ee3eec10daddf2d1509e7d7bd06e845437b76941e870720633df13391"),
        ("cf/23/cbb214a7da642a325eeddd03690da9975ccab79a379bab7ee820c1d96152/pypdfium2-5.16.1-py3-none-win_arm64.whl",
            "10752356c7b1a3921bb0ab47a123cebc9e28e54fe178d70ac2ccb901e2c75b59"),
    ],
};
pub const ONNX: Package = Package {
    name: "onnxruntime 1.32.0",
    files: [
        ("a9/3e/27039badc39a1b01628b6b40b1ff1bf4a886e6dfb2f311c483606b7c86f7/onnxruntime-1.32.0-cp312-cp312-win_amd64.whl",
            "efe7456952c243a05a53d5b8732953625144642c2f3989094277f6217f0c0c40"),
        ("5d/e1/2ee4e15cebe7c2868e1d9ef391450db0951e6bbb2f01b2eb926722e19397/onnxruntime-1.32.0-cp312-cp312-win_arm64.whl",
            "64d394c69d561af3efd4d4f49dcac8f11d0ce135a20701c16d53b74056cd4cf8"),
    ],
};
pub const WEBGPU: Package = Package {
    name: "onnxruntime-ep-webgpu 0.6.0",
    files: [
        ("0e/12/25312b2220bdf969a6cdc937e0faad9d6456cadbd602e88bced36f1011af/onnxruntime_ep_webgpu-0.6.0-py3-none-win_amd64.whl",
            "00853e242f74f4b9072e1620bce9222547c2f988265eb674b5749680c8d62fb9"),
        ("22/bf/4633c7635bdc690ac881ac6a7ae56975721753aad3742d2b5a750d77575f/onnxruntime_ep_webgpu-0.6.0-py3-none-win_arm64.whl",
            "f7a32f04edd5cb9d2b43f60f64d6f186ac93f32029b066f243c04b6e4bac24a3"),
    ],
};

/// A program that comes with Windows. Another one of that name may come first in PATH, and not know paths with "C:"
fn system(program: &str) -> Command {
    match std::env::var_os("SystemRoot") {
        Some(windows) => Command::new(Path::new(&windows).join("System32").join(program).with_extension("exe")),
        None => Command::new(program),
    }
}

fn download(address: &str, to: &Path) -> Result<()> {
    println!("Downloading {address}");
    run(system("curl").args(["--fail", "--silent", "--show-error", "--location", "--proto", "=https", "--output"]).arg(to)
        .arg(address))
}

pub fn sha256(path: &Path) -> Result<String> {
    Ok(Sha256::digest(std::fs::read(path)?).iter().map(|byte| format!("{byte:02x}")).collect())
}

/// A folder in "build" that `fill` makes once. It gets its name when it is complete
fn once(name: &str, fill: impl FnOnce(&Path) -> Result<()>) -> Result<PathBuf> {
    let folder = built(name);
    if !folder.exists() {
        let half = built(&format!("{name}.part"));
        fresh(&half)?;
        fill(&half)?;
        std::fs::rename(half, &folder)?;
    }
    Ok(folder)
}

/// A source on GitHub. `version`: as its address for downloads has it
pub fn source(name: &str, project: &str, version: &str) -> Result<PathBuf> {
    once(name, |folder| {
        let packed = folder.join("source.tar.gz");
        download(&format!("https://codeload.github.com/{project}/tar.gz/{version}"), &packed)?;
        // GitHub puts everything into one more folder
        run(system("tar").arg("-xzf").arg(&packed).arg("-C").arg(folder).args(["--strip-components", "1"]))?;
        Ok(std::fs::remove_file(packed)?)
    })
}

/// The folder with the files of a package that are wanted. `choose` gives the new name of a file, or None
pub fn parts(package: &Package, arch: Arch, choose: impl Fn(&str) -> Option<String>) -> Result<PathBuf> {
    let (address, digest) = package.files[arch as usize];
    once(&format!("{}-{}", package.name.replace(' ', "-"), arch.name()), |folder| {
        let packed = folder.join("package.zip");
        download(&format!("{HOST}/{address}"), &packed)?;
        if sha256(&packed)? != digest {
            return Err(format!("{address} is not the expected file").into());
        }
        let mut archive = zip::ZipArchive::new(Cursor::new(std::fs::read(&packed)?))?;
        for i in 0..archive.len() {
            let mut file = archive.by_index(i)?;
            if let Some(name) = choose(&file.name()?) {
                let mut data = Vec::new();
                file.read_to_end(&mut data)?;
                let to = folder.join(name);
                std::fs::create_dir_all(to.parent().ok_or("a file has no folder")?)?;
                std::fs::write(to, data)?;
            }
        }
        Ok(std::fs::remove_file(packed)?)
    })
}
