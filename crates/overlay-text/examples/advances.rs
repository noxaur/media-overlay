//! Dev aid: advances of one glyph at a few explicit variation instances.
//! `cargo run -p overlay-text --example advances -- <font> <index> <char> [tag=value ...]...`
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let face = overlay_text::inspect::load_face(std::path::Path::new(&args[1]), args[2].parse().unwrap()).unwrap();
    let c = args[3].chars().next().unwrap();
    let gid = face.glyph_index(c).unwrap();
    for spec in &args[4..] {
        let values: Vec<([u8; 4], f32)> = spec
            .split(',')
            .filter_map(|kv| {
                let (k, v) = kv.split_once('=')?;
                let mut tag = [b' '; 4];
                tag[..k.len().min(4)].copy_from_slice(&k.as_bytes()[..k.len().min(4)]);
                Some((tag, v.parse().ok()?))
            })
            .collect();
        let coords = overlay_text::inspect::coords(&face, &values);
        println!("{spec}: coords {coords:?} advance {}", overlay_text::inspect::advance(&face, gid, &coords));
    }
}
