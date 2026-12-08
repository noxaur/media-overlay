//! Prints what the engine reads from a font file: faces, names, metrics, axes, tracking and
//! (for emoji fonts) bitmap strikes. `cargo run -p overlay-text --example faceinfo -- <path> [char]`

use overlay_text::inspect;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let Some(path) = args.get(1) else {
        eprintln!("usage: faceinfo <font file> [char]");
        return;
    };
    let c = args.get(2).and_then(|s| s.chars().next());
    let bytes = std::fs::read(path).map(|b| b[..b.len().min(1 << 16)].to_vec()).unwrap_or_default();
    let n = inspect::face_count(&bytes);
    for i in 0..n {
        let Some(face) = inspect::load_face(std::path::Path::new(path), i) else { continue };
        println!(
            "face {i}: {:?} ps {:?} upem {} hhea {}/{}/{} os2 {:?} outlines {:?} glyphs {}",
            face.family_names(),
            face.postscript_name(),
            face.units_per_em,
            face.ascender,
            face.descender,
            face.line_gap,
            face.os2,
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
        if let Some(c) = c {
            if let Some(g) = face.glyph_index(c) {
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
    }
}
