//! build/engine-<arch>: nutfinder-engine.exe, which runs the AI search models, with the libraries it needs. The app also
//! finds it there.
//!
//! ONNX Runtime (https://github.com/microsoft/onnxruntime, MIT License) and its part for graphics cards come ready to use,
//! see sources.rs.

use std::path::PathBuf;

use crate::compiler::{Compiler, RUNTIME, RUNTIME_LICENCE};
use crate::sources::{parts, ONNX, WEBGPU};
use crate::{built, copy_into, entries, fresh, name, notices, private, root, run, text, Arch, Result};

const MIT: &str = "LICENSE";
const OTHERS: &str = "ThirdPartyNotices.txt";

fn onnx_part(name: &str) -> Option<String> {
    let file = name.strip_prefix("onnxruntime/")?;
    let file = file.strip_prefix("capi/").unwrap_or(file);
    ["onnxruntime.dll", "onnxruntime_providers_shared.dll", MIT, OTHERS].contains(&file).then(|| file.to_string())
}

fn webgpu_part(name: &str) -> Option<String> {
    let (folder, file) = name.rsplit_once('/')?;
    // The folder D3D12 stays out: a trial version of Direct3D, which nobody else may pass on. Windows uses it only in its
    // developer mode
    let wanted = name.contains("/licenses/") || folder == "onnxruntime_ep_webgpu" && file.ends_with(".dll");
    (wanted && !file.is_empty()).then(|| file.to_string())
}

/// The folder with the engine, its libraries and NOTICES.txt
pub fn build(arch: Arch, test: bool) -> Result<PathBuf> {
    let compiler = Compiler::new(arch)?;
    let (manifest, work) = (root().join("engine/Cargo.toml"), built("engine-work"));
    let cargo = |action: &str| {
        let mut command = compiler.cargo(action);
        command.args(["--locked", "--target", arch.target(), "--manifest-path"]).arg(&manifest).arg("--target-dir").arg(&work);
        command
    };
    run(cargo("build").arg("--release"))?;
    if test {
        run(cargo("clippy").args(["--all-targets", "--", "-D", "warnings"]))?;
        run(&mut cargo("test"))?;
    }

    let out = built(&format!("engine-{}", arch.name()));
    fresh(&out)?;
    let program = work.join(arch.target()).join("release/nutfinder-engine.exe");
    private::check(&program, &[])?;
    let runtime = [&RUNTIME[..], &["msvcp140_1.dll", "msvcp140_atomic_wait.dll"]].concat();
    copy_into(&out, [vec![program], compiler.runtime(arch, &runtime)?].concat())?;
    let (onnx, webgpu) = (parts(&ONNX, arch, onnx_part)?, parts(&WEBGPU, arch, webgpu_part)?);
    for folder in [&onnx, &webgpu] {
        copy_into(&out, entries(folder)?.into_iter().filter(|file| name(file).ends_with(".dll")))?;
    }
    let mut others = vec![text(&onnx.join(OTHERS))?, text(&webgpu.join(OTHERS))?];
    others.dedup(); // they are often the same
    std::fs::write(out.join("NOTICES.txt"), format!("\
== {} and {} (engine/onnxruntime*.dll), https://github.com/microsoft/onnxruntime ==
{}

== What these libraries contain ==
{}

== DirectX Shader Compiler (engine/dxcompiler.dll), https://github.com/microsoft/DirectXShaderCompiler ==
{}

== Microsoft Visual C++ runtime ({}) ==
{RUNTIME_LICENCE}

== Rust crates compiled into nutfinder-engine.exe ==
{}", ONNX.name, WEBGPU.name, text(&onnx.join(MIT))?, others.join("\n"), text(&root().join("tools/dxcompiler-license.txt"))?,
        runtime.join(", "), notices::crates(&manifest, arch.target(), &[])?))?;
    println!("{} is ready", out.display());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_may_not_be_passed_on_stays_out() {
        assert_eq!(onnx_part("onnxruntime/capi/onnxruntime.dll").as_deref(), Some("onnxruntime.dll"));
        assert_eq!(onnx_part("onnxruntime/LICENSE").as_deref(), Some(MIT));
        assert!(onnx_part("onnxruntime/capi/onnxruntime_pybind11_state.pyd").is_none());
        assert_eq!(webgpu_part("onnxruntime_ep_webgpu/dxcompiler.dll").as_deref(), Some("dxcompiler.dll"));
        assert_eq!(webgpu_part("a.dist-info/licenses/ThirdPartyNotices.txt").as_deref(), Some(OTHERS));
        assert!(webgpu_part("onnxruntime_ep_webgpu/D3D12/D3D12Core.dll").is_none());
    }
}
