//! The overlay drawn by the GPU renderer, and optionally set beside another picture of it.
//!   cargo run --release -p overlay-gpu --example scene -- [out-prefix [other.png]]   writes <prefix>-gpu.png; given
//!       another picture (tests/reference/scene-vinyl.png, another GPU's), also <prefix>-diff.png and -side.png
//!   ... --example scene -- --bench                                                     times frames the way the app draws them
//! Environment: MO_FLAG_vinyl=0 for the CD, MO_SCALE (default 2), MO_TILT="x,y" (degrees), MO_PICTURE=1.

use std::rc::Rc;

use overlay_core::geom::Size;
use overlay_core::platform::window_size;
use overlay_core::{Model, NullMedia, SilentAudio, Vector};
use overlay_draw::scene::draw_overlay;
use overlay_draw::Image;
use overlay_gpu::{Output, Presented, Renderer};

fn model() -> Model {
    let mut m = Model::new(Rc::new(NullMedia), Rc::new(SilentAudio));
    m.apply_style_flags();
    if std::env::var_os("MO_PICTURE").is_some() {
        m.picture_disc = true;
    }
    for _ in 0..30 {
        m.tick(1.0 / 60.0, Vector::ZERO, None, None);
    }
    if let Ok(t) = std::env::var("MO_TILT") {
        let v: Vec<f64> = t.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if v.len() == 2 {
            m.tilt_x.x = v[0];
            m.tilt_y.x = v[1];
        }
    }
    m
}

fn gpu_frame(r: &mut Renderer, m: &Model, size: Size, scale: f64) -> Option<Image> {
    match r.frame(size, scale, &Output::Pixels, |comp| {
        draw_overlay(m, comp, size);
        true
    }) {
        Ok(Some(Presented::Pixels(img))) => Some(img),
        Ok(_) => None,
        Err(e) => panic!("gpu frame: {e}"),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let scale: f64 = std::env::var("MO_SCALE").ok().and_then(|v| v.parse().ok()).unwrap_or(2.0);
    let size = window_size();
    let mut r = Renderer::new().expect("a Vulkan GPU");
    eprintln!("GPU: {}", r.device_name());
    if args.first().map(String::as_str) == Some("--bench") {
        return bench(&mut r, size, scale);
    }
    let prefix = args.first().cloned().unwrap_or("/tmp/scene".into());
    let m = model();
    let gpu = gpu_frame(&mut r, &m, size, scale).expect("a first frame");
    gpu.write_png(std::path::Path::new(&format!("{prefix}-gpu.png"))).unwrap();
    println!("wrote {prefix}-gpu.png");
    if let Some(path) = args.get(1) {
        let other = load(path);
        assert_eq!((other.width, other.height), (gpu.width, gpu.height), "{path} is a different size");
        // The difference, amplified 4×, on black.
        let (mut sum, mut max) = (0u64, 0u8);
        let mut diff = vec![0u8; gpu.pixels.len()];
        for (i, (a, b)) in gpu.pixels.iter().zip(other.pixels.iter()).enumerate() {
            let d = a.abs_diff(*b);
            sum += d as u64;
            max = max.max(d);
            diff[i] = if i % 4 == 3 { 255 } else { d.saturating_mul(4) };
        }
        Image::from_premultiplied(gpu.width, gpu.height, diff).write_png(std::path::Path::new(&format!("{prefix}-diff.png"))).unwrap();
        println!("mean |gpu - other| {:.3}/255, max {max}/255; wrote {prefix}-{{diff,side}}.png", sum as f64 / gpu.pixels.len() as f64);
        // Side by side on grey (GPU left, the other right), cropped to MO_CROP="x,y,w,h" (pixels) when given.
        let crop: Vec<u32> = std::env::var("MO_CROP").ok().map(|v| v.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or_default();
        let (cx, cy, cw, ch) = if crop.len() == 4 { (crop[0], crop[1], crop[2], crop[3]) } else { (0, 0, gpu.width, gpu.height) };
        let mut side = vec![0u8; (cw * 2 * ch * 4) as usize];
        for (k, img) in [&gpu, &other].into_iter().enumerate() {
            for y in 0..ch {
                for x in 0..cw {
                    let s = (((cy + y) * img.width + cx + x) * 4) as usize;
                    let d = ((y * cw * 2 + x + k as u32 * cw) * 4) as usize;
                    let a = img.pixels[s + 3] as u32;
                    for c in 0..3 {
                        side[d + c] = (img.pixels[s + c] as u32 + 128 * (255 - a) / 255).min(255) as u8;
                    }
                    side[d + 3] = 255;
                }
            }
        }
        Image::from_premultiplied(cw * 2, ch, side).write_png(std::path::Path::new(&format!("{prefix}-side.png"))).unwrap();
    }
    // A second frame of the same model changes nothing, so nothing is drawn or shown.
    assert!(gpu_frame(&mut r, &m, size, scale).is_none(), "an unchanged frame should produce no picture");
}

fn bench(r: &mut Renderer, size: Size, scale: f64) {
    let mut m = model();
    let n: usize = std::env::var("MO_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(240);
    let t = std::time::Instant::now();
    let mut shown = 0;
    for i in 0..n {
        // Spinning, drifting and lit as it is while a song plays.
        m.disc_angle += 0.05;
        m.tilt_x.x = 6.0 * (i as f64 * 0.05).sin();
        m.tilt_y.x = 4.0 * (i as f64 * 0.04).cos();
        shown += gpu_frame(r, &m, size, scale).is_some() as u32;
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
    println!("{n} frames at {}×{} @{scale}x: {ms:.2} ms a frame (with read-back), {shown} shown", size.width, size.height);
}

/// A PNG as premultiplied pixels.
fn load(path: &str) -> Image {
    let png = image::open(path).unwrap_or_else(|e| panic!("{path}: {e}")).into_rgba8();
    let (w, h) = png.dimensions();
    let mut px = png.into_raw();
    for p in px.as_chunks_mut::<4>().0 {
        let a = p[3] as u32;
        for c in &mut p[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
    }
    Image::from_premultiplied(w, h, px)
}
