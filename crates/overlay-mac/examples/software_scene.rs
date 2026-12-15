//! Render the same scene fixture as overlay-gpu/examples/scene.rs.
#[cfg(all(target_os = "macos", feature = "software-mac"))]
#[path = "../../overlay-draw/examples/support/fixture.rs"]
mod fixture;

#[cfg(all(target_os = "macos", feature = "software-mac"))]
fn main() {
    let scale = std::env::var("MO_SCALE").map_or(2., |v| v.parse().expect("MO_SCALE"));
    let path = std::env::args_os().nth(1).expect("output PNG path");
    overlay_mac::snapshot(&fixture::model(), scale)
        .write_png(std::path::Path::new(&path))
        .expect("write software scene");
}

#[cfg(not(all(target_os = "macos", feature = "software-mac")))]
fn main() {
    eprintln!("Use --no-default-features --features software-mac on macOS");
}
