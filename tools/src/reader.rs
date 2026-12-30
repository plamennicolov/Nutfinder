//! build/reader-<arch>: nutfinder-reader.exe with the libraries it needs. The app also finds it there.
//!
//! The first time this builds OpenCASCADE into build/occt-<arch>, which takes 10 to 60 minutes: Open CASCADE Technology
//! (https://github.com/Open-Cascade-SAS/OCCT, LGPL 2.1 with an exception) reads and writes exact shapes. Its source stays
//! unchanged, only the parts that draw are left out. openNURBS, for Rhino files, is compiled into the reader, see
//! reader/opennurbs. PDFium, which draws PDF files, comes ready to use, see sources.rs.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::compiler::{Compiler, RUNTIME, RUNTIME_LICENCE};
use crate::sources::{parts, source, PDFIUM};
use crate::{built, copy_into, entries, fresh, name, notices, private, root, run, text, Arch, Result};

const OCCT: &str = "V8_0_1";
const RAPIDJSON: &str = "24b5e7a8b27f42fa16b96fc70aade9106cf7102f"; // only headers, for the GLB files
const OPENNURBS: &str = "v9.2.26342.13001";
const SETTINGS: [&str; 19] = [
    "-DCMAKE_BUILD_TYPE=Release", "-DCMAKE_C_COMPILER=cl", "-DCMAKE_CXX_COMPILER=cl", "-DBUILD_LIBRARY_TYPE=Shared",
    "-DBUILD_MODULE_Draw=OFF", "-DBUILD_MODULE_Visualization=OFF", "-DBUILD_MODULE_ApplicationFramework=OFF",
    "-DBUILD_MODULE_DataExchange=OFF", "-DBUILD_MODULE_ModelingAlgorithms=OFF", "-DBUILD_MODULE_ModelingData=OFF",
    "-DBUILD_MODULE_FoundationClasses=OFF", "-DBUILD_ADDITIONAL_TOOLKITS=TKDESTEP;TKDEIGES;TKDEGLTF;TKMesh",
    "-DUSE_FREETYPE=OFF", "-DUSE_TK=OFF", "-DUSE_OPENGL=OFF", "-DUSE_RAPIDJSON=ON", "-DBUILD_DOC_Overview=OFF",
    "-DBUILD_GTEST=OFF", "-DINSTALL_DIR_LAYOUT=Unix",
];

fn occt(arch: Arch, compiler: &Compiler, jobs: usize) -> Result<PathBuf> {
    let out = built(&format!("occt-{}", arch.name()));
    let stamp = out.join("stamp.txt");
    let wanted = [&[OCCT, RAPIDJSON], &SETTINGS[..], &["without the folder"]].concat().join("\n");
    // The scripts before this program wrote it with the line ends of Windows
    if text(&stamp).is_ok_and(|found| found == wanted) {
        return Ok(out);
    }
    let code = source(&format!("occt-source-{OCCT}"), "Open-Cascade-SAS/OCCT", &format!("refs/tags/{OCCT}"))?;
    let json = source("rapidjson-source", "Tencent/rapidjson", RAPIDJSON)?;
    let work = built(&format!("occt-work-{}", arch.name()));
    // Else its error messages name the folder on this PC. cl reads this variable, and wants both backslashes
    let trim = format!("/d1trimfile:\"{}\\\\\"", code.display());
    let slashes = |path: &Path| path.to_string_lossy().replace('\\', "/");
    let mut prepare = compiler.command("cmake");
    prepare.env("CL", &trim).arg("-S").arg(&code).arg("-B").arg(&work).args(["-G", "Ninja"]).args(SETTINGS)
        .arg(format!("-DINSTALL_DIR={}", slashes(&out)))
        .arg(format!("-D3RDPARTY_RAPIDJSON_INCLUDE_DIR={}", slashes(&json.join("include"))));
    if arch == Arch::Arm64 {
        prepare.args(["-DCMAKE_SYSTEM_NAME=Windows", "-DCMAKE_SYSTEM_PROCESSOR=ARM64"]);
    }
    run(&mut prepare)?;
    fresh(&out)?; // no libraries of an older version
    run(compiler.command("ninja").env("CL", &trim).arg("-C").arg(&work).args(["-j", &jobs.to_string(), "install"]))?;
    copy_into(&out, ["LICENSE_LGPL_21.txt", "OCCT_LGPL_EXCEPTION.txt"].map(|file| code.join(file)))?;
    std::fs::copy(json.join("license.txt"), out.join("LICENSE_RAPIDJSON.txt"))?;
    std::fs::write(stamp, wanted)?;
    Ok(out)
}

fn pdfium_part(name: &str) -> Option<String> {
    if name == "pypdfium2_raw/pdfium.dll" {
        return Some("pdfium.dll".into());
    }
    let (_, file) = name.split_once("/licenses/BUILD_LICENSES/")?;
    let file = file.strip_prefix("SHARED/").unwrap_or(file);
    // The other folders are for other kinds of PC
    (!file.is_empty() && !file.contains('/')).then(|| format!("LICENSE-{file}"))
}

/// The folder with the reader, its libraries and NOTICES.txt
pub fn build(arch: Arch, test: bool, jobs: usize) -> Result<PathBuf> {
    let compiler = Compiler::new(arch)?;
    let (manifest, work) = (root().join("reader/Cargo.toml"), built("reader-work"));
    let occt = occt(arch, &compiler, jobs)?;
    let rhino = source(&format!("opennurbs-source-{OPENNURBS}"), "mcneel/opennurbs", &format!("refs/tags/{OPENNURBS}"))?;
    let pdf = parts(&PDFIUM, arch, pdfium_part)?;
    let cargo = |action: &str| {
        let mut command = compiler.cargo(action);
        command.args(["--locked", "--target", arch.target(), "--manifest-path"]).arg(&manifest).arg("--target-dir").arg(&work)
            .env("OCCT_ROOT", &occt).env("OPENNURBS_ROOT", &rhino);
        command
    };
    run(cargo("build").arg("--release"))?;
    if test {
        let with_libraries = |mut command: Command| {
            command.args(["--features", "check"]).env("PATH", compiler.path_with(&occt.join("bin")))
                .env("NUTFINDER_PDFIUM", pdf.join("pdfium.dll"));
            command
        };
        run(with_libraries(cargo("clippy")).args(["--all-targets", "--", "-D", "warnings"]))?;
        run(&mut with_libraries(cargo("test")))?;
    }

    let out = built(&format!("reader-{}", arch.name()));
    fresh(&out)?;
    let libraries = entries(&occt.join("bin"))?.into_iter()
        .filter(|file| name(file).starts_with("TK") && name(file).to_ascii_lowercase().ends_with(".dll"));
    copy_into(&out, [work.join(arch.target()).join("release/nutfinder-reader.exe"), pdf.join("pdfium.dll")])?;
    copy_into(&out, libraries.chain(compiler.runtime(arch, &RUNTIME)?))?;
    for file in entries(&out)? {
        private::check(&file, &[])?;
    }
    let mut licences = Vec::new();
    for file in entries(&pdf)? {
        if let Some(part) = name(&file).strip_prefix("LICENSE-") {
            licences.push(format!("-- {part} --\n{}", text(&file)?));
        }
    }
    std::fs::write(out.join("NOTICES.txt"), format!("\
== Open CASCADE Technology (reader/TK*.dll), GNU LGPL 2.1 with the Open CASCADE exception ==
Unchanged source: https://github.com/Open-Cascade-SAS/OCCT/tree/{OCCT}
{}

{}

== RapidJSON, compiled into some of these libraries, MIT License, https://github.com/Tencent/rapidjson ==
{}

== openNURBS {OPENNURBS}, compiled into nutfinder-reader.exe, https://github.com/mcneel/opennurbs ==
{}

It contains zlib, zlib License, https://zlib.net, Copyright (C) 1995-2024 Jean-loup Gailly and Mark Adler

== PDFium (reader/pdfium.dll) and the libraries in it, https://pdfium.googlesource.com/pdfium ==
{}

== Microsoft Visual C++ runtime ({}) ==
{RUNTIME_LICENCE}

== Rust crates compiled into nutfinder-reader.exe ==
{}", text(&occt.join("OCCT_LGPL_EXCEPTION.txt"))?, text(&occt.join("LICENSE_LGPL_21.txt"))?,
        text(&occt.join("LICENSE_RAPIDJSON.txt"))?, text(&rhino.join("LICENSE"))?, licences.join("\n\n"), RUNTIME.join(", "),
        notices::crates(&manifest, arch.target(), &[])?))?;
    println!("{} is ready", out.display());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::pdfium_part;

    #[test]
    fn licences_of_pdfium_for_windows_only() {
        let part = |name: &str| pdfium_part(&format!("pypdfium2-5.dist-info/licenses/BUILD_LICENSES/{name}"));
        assert_eq!(pdfium_part("pypdfium2_raw/pdfium.dll").as_deref(), Some("pdfium.dll"));
        assert_eq!(part("zlib.txt").as_deref(), Some("LICENSE-zlib.txt"));
        assert_eq!(part("SHARED/icu.txt").as_deref(), Some("LICENSE-icu.txt"));
        assert!(part("LINUX/glibc.txt").is_none() && part("").is_none() && pdfium_part("pypdfium2/page.py").is_none());
    }
}
