//! Shaders: compiled from `shaders/` with glslc when it is installed, else the checked-in SPIR-V in
//! `shaders/spv/` is used (so building the app never needs a shader compiler). `scripts/shaders.sh`
//! refreshes the checked-in copies; a build that finds them stale says so.

use std::path::{Path, PathBuf};
use std::process::Command;

/// (source, defines, output name)
const SHADERS: &[(&str, &[&str], &str)] = &[
    ("fill.vert", &[], "fill.vert.spv"),
    ("fill.frag", &[], "fill.frag.spv"),
    ("fill.frag", &["INK"], "ink.frag.spv"),
    ("composite.frag", &["INK"], "ink_composite.frag.spv"),
    ("composite.frag", &["VINYL"], "vinyl_composite.frag.spv"),
    ("fill.frag", &["DUAL"], "fill_dual.frag.spv"),
    ("full.vert", &[], "full.vert.spv"),
    ("blur.frag", &[], "blur.frag.spv"),
    ("mesh.vert", &[], "mesh.vert.spv"),
    ("mesh.frag", &[], "mesh.frag.spv"),
    ("mesh.frag", &["SOLID"], "solid.frag.spv"),
    ("composite.vert", &[], "composite.vert.spv"),
    ("composite.frag", &[], "composite.frag.spv"),
    ("resolve.frag", &[], "resolve.frag.spv"),
];

fn main() {
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("shaders");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=shaders");
    let glslc = Command::new("glslc").arg("--version").output().is_ok_and(|o| o.status.success());
    let mut stale: Vec<String> = Vec::new();
    // Compiles `src` to `name` in OUT_DIR, or copies the checked-in copy when there is no glslc.
    let mut build = |src: &str, defines: &[&str], name: &str| {
        let dst = out.join(name);
        let checked_in = dir.join("spv").join(name);
        if glslc && compile(&dir, src, defines, &dst) {
            if std::fs::read(&dst).ok() != std::fs::read(&checked_in).ok() {
                stale.push(name.to_string());
            }
        } else {
            std::fs::copy(&checked_in, &dst).unwrap_or_else(|e| panic!("{}: {e}", checked_in.display()));
        }
    };
    for (src, defines, name) in SHADERS {
        build(src, defines, name);
    }
    // The dream pressings: one fragment shader each, in the order `shaders/dream/ORDER` gives (which is
    // the order of overlay-draw's `scene::dream::STYLES`), handed to `pipes` as a list.
    let order = std::fs::read_to_string(dir.join("dream/ORDER")).expect("shaders/dream/ORDER");
    let mut list = String::from("pub const DREAMS: &[&[u8]] = &[\n");
    for id in order.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let name = format!("dream_{id}.frag.spv");
        build(&format!("dream/{id}.frag"), &[], &name);
        list += &format!("    include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{name}\")),\n");
    }
    list += "];\n";
    std::fs::write(out.join("dreams.rs"), list).unwrap();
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
