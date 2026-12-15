//! Store the immutable deck plates as file-backed, premultiplied pixels. The OS can
//! evict their pages after upload without the app retaining a decoded heap copy.
#[path = "src/default_cover.rs"]
mod default_cover;
#[path = "src/premultiply.rs"]
mod premultiply;

fn main() {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=src/premultiply.rs");
    println!("cargo:rerun-if-changed=src/default_cover.rs");
    std::fs::write(out.join("cover.rgba"), default_cover::pixels()).unwrap();
    for name in [
        "drive", "hub", "cradle", "arm",
        "cabinet2", "cabinet3", "cabinet4",
        "keybed2", "keybed3", "keybed4",
        "key-dial", "key-middle", "key-pulley",
    ] {
        let path = format!("../../assets/solstice/{name}.png");
        println!("cargo:rerun-if-changed={path}");
        let mut image = image::open(path).unwrap().into_rgba8();
        premultiply::rgba(&mut image);
        let mut file = std::fs::File::create(out.join(format!("{name}.rgba"))).unwrap();
        use std::io::Write;
        file.write_all(&image.width().to_le_bytes()).unwrap();
        file.write_all(&image.height().to_le_bytes()).unwrap();
        file.write_all(&image).unwrap();
    }
}
