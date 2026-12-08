//! Compares two renders: `cargo run -p overlay-raster --example imgdiff -- a.png b.png [diff.png]`.
//! Prints the mean and largest per-channel difference and the share of pixels off by more than 8/255,
//! and writes `a | b | difference ×4` side by side.
use overlay_draw::Image;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let load = |p: &str| Image::decode(&std::fs::read(p).unwrap_or_else(|e| panic!("{p}: {e}"))).expect("decode");
    let (a, b) = (load(&args[0]), load(&args[1]));
    if (a.width, a.height) != (b.width, b.height) {
        println!("size differs: {}x{} vs {}x{}", a.width, a.height, b.width, b.height);
        return;
    }
    let (pa, pb) = (a.to_straight(), b.to_straight());
    let (w, h) = (a.width as usize, a.height as usize);
    let mut sum = 0u64;
    let mut max = 0u8;
    let mut off = 0usize;
    let mut out = vec![0u8; w * 3 * h * 4];
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 4;
            let mut worst = 0u8;
            for c in 0..4 {
                let d = pa[i + c].abs_diff(pb[i + c]);
                // Colour doesn't matter where both are transparent.
                let d = if c < 3 && pa[i + 3] == 0 && pb[i + 3] == 0 { 0 } else { d };
                sum += d as u64;
                worst = worst.max(d);
            }
            max = max.max(worst);
            if worst > 8 {
                off += 1;
            }
            let o = (y * w * 3 + x) * 4;
            out[o..o + 4].copy_from_slice(&pa[i..i + 4]);
            out[o + w * 4..o + w * 4 + 4].copy_from_slice(&pb[i..i + 4]);
            let v = (worst as u32 * 4).min(255) as u8;
            out[o + w * 8..o + w * 8 + 4].copy_from_slice(&[v, v, v, 255]);
        }
    }
    println!(
        "mean {:.2}/255  max {}  >8: {:.2}%",
        sum as f64 / (w * h * 4) as f64,
        max,
        off as f64 * 100.0 / (w * h) as f64
    );
    // As seen: premultiplied, where a colour difference under a faint alpha is a faint difference.
    let (at, seen) = a.pixels.iter().zip(b.pixels.iter()).map(|(x, y)| x.abs_diff(*y)).enumerate().max_by_key(|e| e.1).unwrap_or((0, 0));
    let (px, py) = ((at / 4) % w, (at / 4) / w);
    println!("as composited (premultiplied): max {seen} at ({px}, {py}): {:?} vs {:?}", &a.pixels[at / 4 * 4..at / 4 * 4 + 4], &b.pixels[at / 4 * 4..at / 4 * 4 + 4]);
    if let Some(p) = args.get(2) {
        Image::from_straight((w * 3) as u32, h as u32, out).write_png(std::path::Path::new(p)).unwrap();
    }
}
