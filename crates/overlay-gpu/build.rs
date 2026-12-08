//! Shaders: compiled from `shaders/` with glslc when it is installed, else the checked-in SPIR-V in
//! `shaders/spv/` is used (so building the app never needs a shader compiler). `scripts/shaders.sh`
//! refreshes the checked-in copies; a build that finds them stale says so.

use std::path::{Path, PathBuf};
use std::process::Command;

/// (source, defines, output name)
const SHADERS: &[(&str, &[&str], &str)] = &[
    ("fill.vert", &[], "fill.vert.spv"),
    ("fill.frag", &[], "fill.frag.spv"),
    ("fill.frag", &["DUAL"], "fill_dual.frag.spv"),
    ("full.vert", &[], "full.vert.spv"),
    ("blur.frag", &[], "blur.frag.spv"),
    ("composite.vert", &[], "composite.vert.spv"),
    ("composite.frag", &[], "composite.frag.spv"),
    ("resolve.frag", &[], "resolve.frag.spv"),
];

fn main() {
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("shaders");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=shaders");
    let glslc = Command::new("glslc").arg("--version").output().is_ok_and(|o| o.status.success());
    let mut stale = Vec::new();
    for (src, defines, name) in SHADERS {
        let dst = out.join(name);
        let checked_in = dir.join("spv").join(name);
        if glslc && compile(&dir, src, defines, &dst) {
            if std::fs::read(&dst).ok() != std::fs::read(&checked_in).ok() {
                stale.push(*name);
            }
            continue;
        }
        std::fs::copy(&checked_in, &dst).unwrap_or_else(|e| panic!("{}: {e}", checked_in.display()));
    }
    if !stale.is_empty() {
        println!("cargo:warning=overlay-gpu: checked-in SPIR-V is out of date ({}); run scripts/shaders.sh", stale.join(", "));
    }
}

fn compile(dir: &Path, src: &str, defines: &[&str], dst: &Path) -> bool {
    let mut cmd = Command::new("glslc");
    cmd.current_dir(dir).args(["-O", "--target-env=vulkan1.2"]);
    for d in defines {
        cmd.arg(format!("-D{d}"));
    }
    cmd.arg(src).arg("-o").arg(dst);
    match cmd.output() {
        Ok(o) if o.status.success() => true,
        Ok(o) => panic!("glslc {src}: {}", String::from_utf8_lossy(&o.stderr)),
        Err(_) => false,
    }
}
