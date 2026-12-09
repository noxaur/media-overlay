//! Prints what the engine reads from a font file: faces, names, metrics, axes, tracking and
//! (for emoji fonts) bitmap strikes. `cargo run -p overlay-text --example faceinfo -- <path> [char]`
//!
//! `faceinfo advances <font> <index> <char> [tag=value,...]...` prints the advance of one glyph at
//! each explicit variation instance.

use overlay_text::inspect;
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => eprintln!("usage: faceinfo <font file> [char] | faceinfo advances <font file> <index> <char> [tag=value,...]..."),
        [cmd, font, index, c, specs @ ..] if cmd == "advances" => advances(font, index.parse().unwrap(), c.chars().next().unwrap(), specs),
        [path, c @ ..] => info(path, c.first().and_then(|s| s.chars().next())),
    }
}

fn advances(path: &str, index: u32, c: char, specs: &[String]) {
    let face = inspect::load_face(Path::new(path), index).unwrap();
    let gid = face.glyph_index(c).unwrap();
    for spec in specs {
        let values: Vec<([u8; 4], f32)> = spec
            .split(',')
            .filter_map(|kv| {
                let (k, v) = kv.split_once('=')?;
                let mut tag = [b' '; 4];
                tag[..k.len().min(4)].copy_from_slice(&k.as_bytes()[..k.len().min(4)]);
                Some((tag, v.parse().ok()?))
            })
            .collect();
        let coords = inspect::coords(&face, &values);
        println!("{spec}: coords {coords:?} advance {}", inspect::advance(&face, gid, &coords));
    }
}

fn info(path: &str, c: Option<char>) {
    let bytes = std::fs::read(path).map(|b| b[..b.len().min(1 << 16)].to_vec()).unwrap_or_default();
    for i in 0..inspect::face_count(&bytes) {
        let Some(face) = inspect::load_face(Path::new(path), i) else { continue };
        println!(
            "face {i}: {:?} ps {:?} upem {} ascent/descent {:?} weight {} italic {} outlines {:?} glyphs {}",
            face.family_names(),
            face.postscript_name(),
            face.units_per_em,
            face.line_metrics(&[]),
            face.weight_class(),
            face.is_italic(),
            face.outlines,
            face.num_glyphs
        );
        for a in &face.axes {
            println!("  axis {} {}..{}..{}", String::from_utf8_lossy(&a.tag), a.min, a.default, a.max);
        }
        for s in [9.0, 12.0, 13.0, 17.0, 20.0, 24.0, 28.0] {
            print!("  trak@{s}={:.1}", inspect::tracking(&face, s));
        }
        println!();
        let Some((c, g)) = c.and_then(|c| Some((c, face.glyph_index(c)?))) else { continue };
        println!("  {c:?} → gid {g}, advance {}", inspect::advance(&face, g, &[]));
        if let Some(p) = inspect::glyph_outline(&face, g, &[]) {
            println!("  outline bounds (em, y down) {:?}", p.bounds());
        }
        for ppem in [20.0, 32.0, 40.0, 64.0, 96.0, 160.0] {
            if let Some(b) = inspect::bitmap_placement(&face, g, ppem) {
                println!("  bitmap for {ppem}: {b:?}");
            }
        }
    }
}
