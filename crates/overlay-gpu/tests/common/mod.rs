#![allow(dead_code)]

pub mod cases;

use std::path::PathBuf;

use overlay_draw::Image;
use overlay_gpu::Renderer;

/// The renderer, or a failed test: there is no other renderer to fall back on, so no GPU is an error.
/// (On a Mac, MoltenVK provides Vulkan: `brew install molten-vk`. On Linux without a GPU, Mesa's lavapipe.)
pub fn renderer() -> Renderer {
    Renderer::new().unwrap_or_else(|e| panic!("no Vulkan GPU to test on: {e}"))
}

fn reference_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/reference").join(format!("{name}.png"))
}

/// The reference picture for `name`. With `MO_BLESS=1`, `drawn` becomes the reference instead (after a
/// deliberate change to how something is drawn; look at the new pictures before committing them).
pub fn reference(name: &str, drawn: &Image) -> Image {
    let path = reference_path(name);
    if std::env::var_os("MO_BLESS").is_some() {
        drawn.write_png(&path).unwrap();
    }
    let png = image::open(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())).into_rgba8();
    let (w, h) = png.dimensions();
    // The PNGs are straight alpha; the renderer's pixels are premultiplied.
    let mut px = png.into_raw();
    for p in px.as_chunks_mut::<4>().0 {
        let a = p[3] as u32;
        for c in &mut p[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
    }
    Image::from_premultiplied(w, h, px)
}

/// Mean and largest per-channel difference, in 8-bit levels, and how many pixels differ by more than `loose`.
pub fn compare(a: &Image, b: &Image, loose: u8) -> (f64, u8, usize) {
    assert_eq!((a.width, a.height), (b.width, b.height), "pictures of different sizes");
    let (mut sum, mut max, mut off) = (0u64, 0u8, 0usize);
    for (pa, pb) in a.pixels.as_chunks::<4>().0.iter().zip(b.pixels.as_chunks::<4>().0.iter()) {
        let mut worst = 0;
        for c in 0..4 {
            let d = pa[c].abs_diff(pb[c]);
            sum += d as u64;
            worst = worst.max(d);
        }
        max = max.max(worst);
        off += (worst > loose) as usize;
    }
    (sum as f64 / a.pixels.len() as f64, max, off)
}
