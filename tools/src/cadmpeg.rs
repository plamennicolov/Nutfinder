//! build/cadmpeg-<arch>: cadmpeg.exe, the program that reads SolidWorks, Inventor and some Rhino files.
//!
//! cadmpeg (https://github.com/cadmpeg/cadmpeg, Apache License 2.0) is published as a program of 384 MB for 34 formats.
//! This builds the same source with only the formats that Nutfinder needs. That takes 10 minutes or more, so the result is
//! kept until a setting below changes.

use std::path::PathBuf;
use std::process::Command;

use crate::{built, notices, private, run, said, text, Arch, Result};

const VERSION: &str = "0.7.18";
const COMMIT: &str = "078ab5ab09770ae943af19aaf554fddfff41ff62"; // the tag v0.7.18
const FEATURES: &str = "step,sldprt,inventor,rhino";
const FLAGS: [&str; 1] = ["-Ctarget-feature=+crt-static"];
/// With the settings of cadmpeg itself the build takes far longer and the program is larger
const PROFILE: [(&str, &str); 2] = [("CARGO_PROFILE_DIST_OPT_LEVEL", "s"), ("CARGO_PROFILE_DIST_LTO", "off")];

/// The folder with the program and NOTICES.txt
pub fn build(arch: Arch) -> Result<PathBuf> {
    let (target, out) = (arch.target(), built(&format!("cadmpeg-{}", arch.name())));
    let (stamp, program) = (out.join("stamp.txt"), out.join("cadmpeg.exe"));
    let wanted = format!("{:?}", (VERSION, COMMIT, FEATURES, target, FLAGS, PROFILE));
    if program.is_file() && std::fs::read_to_string(&stamp).is_ok_and(|found| found == wanted) {
        println!("cadmpeg {VERSION} is already built");
        return Ok(out);
    }
    let source = built("cadmpeg-source");
    std::fs::create_dir_all(&out)?;
    std::fs::create_dir_all(&source)?;
    let git = |args: &[&str]| said(Command::new("git").args(args).current_dir(&source));
    git(&["init", "-q"])?;
    git(&["fetch", "-q", "--depth", "1", "https://github.com/cadmpeg/cadmpeg", COMMIT])?;
    git(&["checkout", "-q", "--force", COMMIT])?;
    if git(&["rev-parse", "HEAD"])? != COMMIT {
        return Err("This is not the expected source of cadmpeg".into());
    }

    let choice = ["-p", "cadmpeg", "--no-default-features", "--features", FEATURES];
    // cadmpeg chooses its own version of Rust, which may not have the parts for the other kind of PC yet
    run(Command::new("rustup").args(["target", "add", target]).env_remove("RUSTUP_TOOLCHAIN").current_dir(&source))?;
    run(private::cargo("build", private::flags(&[&source], &FLAGS)).args(["--locked", "--profile", "dist", "--target", target])
        .args(choice).envs(PROFILE).current_dir(&source))?;
    let made = source.join("target").join(target).join("dist/cadmpeg.exe");
    private::check(&made, &[&source])?;
    std::fs::copy(made, &program)?;
    if arch == Arch::own() { // a program for the other kind of PC may not start on this one
        let answer = said(Command::new(&program).arg("--version"))?;
        if !answer.contains(VERSION) {
            return Err(format!("The new cadmpeg gives another version: {answer}").into());
        }
    }
    std::fs::write(out.join("NOTICES.txt"), format!("\
== cadmpeg {VERSION} (cadmpeg.exe), Apache License 2.0, https://github.com/cadmpeg/cadmpeg, commit {COMMIT} ==
Built from the unchanged source, with only these formats: {FEATURES}
{}

== Rust crates compiled into cadmpeg.exe ==
{}", text(&source.join("LICENSE"))?, notices::crates(&source.join("Cargo.toml"), target, &choice)?))?;
    std::fs::write(stamp, wanted)?;
    println!("{} is ready", program.display());
    Ok(out)
}
