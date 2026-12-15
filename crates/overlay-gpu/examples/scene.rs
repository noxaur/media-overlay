//! The overlay drawn by the GPU renderer.
//!   cargo run --release -p overlay-gpu --example scene -- [out-prefix]   writes <prefix>-gpu.png
//!   ... --example scene -- --bench                                       times frames the way the app draws them
//!   ... --example scene -- --bench-steady                                fixed 60 Hz playback scene for an external sampler
//!   ... --example scene -- --bench-motion                                12 rpm, natural tilt drift and synthetic waveform at 60 Hz
//!   ... --example scene -- --bench-resize                                sweeps macOS zoom from 50% to 200% and back
//!   ... --example scene -- --damage                                      measure frame differences offscreen
//! Environment: MO_FLAG_vinyl=0 for the CD, MO_SCALE (default 2), MO_TILT="x,y" (degrees), MO_PICTURE=1.
//! MO_CUE=0.38 previews a song at 38%, MO_SIDE=0 puts the cabinet on the right, MO_WALL=1 holds it still against the wall.
//! MO_SPOTIFY=1 plays from Spotify, which adds the Spotify key. MO_SPOTIFY=heart adds the heart too.
//! MO_PRESS=1 holds down the key in slot 1 (slots count from the pulley end).

#[path = "../../overlay-draw/examples/support/fixture.rs"]
mod fixture;
use fixture::model;

use overlay_core::geom::Size;
use overlay_core::platform::window_size;
use overlay_core::Model;
use overlay_draw::scene::draw_overlay;
use overlay_draw::Image;
use overlay_gpu::{Output, Presented, Renderer};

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
    let mode = args.first().map(String::as_str);
    let benchmarking = matches!(mode, Some("--bench" | "--bench-idle"));
    if benchmarking {
        // Pin the normally random error-record shader before Vulkan starts worker threads.
        let style = std::env::var("MO_DREAM").unwrap_or_else(|_| "riso".into());
        assert!(overlay_draw::scene::dream::style(&style).is_some(), "Unknown MO_DREAM style: {style}");
        std::env::set_var("MO_DREAM", &style);
        eprintln!("Dream style: {style}");
    }
    let scale: f64 = std::env::var("MO_SCALE").ok().and_then(|v| v.parse().ok()).unwrap_or(2.0);
    let size = window_size();
    let mut r = Renderer::new().expect("a Vulkan GPU");
    eprintln!("GPU: {}", r.device_name());
    #[cfg(target_os = "macos")]
    if matches!(mode, Some("--bench-steady" | "--bench-motion")) {
        let drift = mode == Some("--bench-motion");
        let mut m = model();
        m.light = overlay_core::Lighting::default();
        m.scribble.x = 1.;
        m.analyzer.level = 0.6;
        m.analyzer.bands = std::array::from_fn(|i| (i as f32 * 0.7).cos().abs());
        let mut held = None;
        let start = std::time::Instant::now();
        let mut late = 0;
        for i in 0..3600 {
            playback_frame(&mut m, i, true, drift);
            if !drift {
                // Preserve the original fixture for comparisons with earlier measurements.
                m.disc_angle = m.t * std::f64::consts::TAU / 1.8;
            }
            let frame = r.frame(size, scale, &Output::Surface, |comp| {
                draw_overlay(&m, comp, size);
                true
            }).unwrap();
            assert!(matches!(frame, Some(Presented::Surface(_))));
            drop(std::mem::replace(&mut held, frame));
            let deadline = std::time::Duration::from_secs_f64(m.t + 1. / 60.);
            let elapsed = start.elapsed();
            late += usize::from(i >= 60 && elapsed > deadline);
            std::thread::sleep(deadline.saturating_sub(elapsed));
        }
        eprintln!("frames=3600 elapsed={:?} late_after_first_second={late}", start.elapsed());
        return;
    }
    #[cfg(target_os = "macos")]
    if mode == Some("--bench-resize") {
        let mut m = model();
        m.light = overlay_core::Lighting::default();
        m.scribble.x = 1.;
        let mut held = None;
        for step in (10..=40).chain((10..40).rev()) {
            let start = std::time::Instant::now();
            let frame = r.frame(size, step as f64 / 10., &Output::Surface, |comp| {
                draw_overlay(&m, comp, size);
                true
            }).unwrap();
            assert!(matches!(frame, Some(Presented::Surface(_))));
            drop(std::mem::replace(&mut held, frame));
            println!("{}% {:?}", step * 5, start.elapsed());
        }
        return;
    }
    if mode == Some("--damage") {
        return damage(&mut r, size, scale);
    }
    if benchmarking {
        return bench(&mut r, size, scale, mode == Some("--bench-idle"));
    }
    let prefix = args.first().cloned().unwrap_or("/tmp/scene".into());
    let m = model();
    let gpu = gpu_frame(&mut r, &m, size, scale).expect("a first frame");
    gpu.write_png(std::path::Path::new(&format!("{prefix}-gpu.png"))).unwrap();
    println!("wrote {prefix}-gpu.png");
    // A second frame of the same model changes nothing, so nothing is drawn or shown.
    assert!(gpu_frame(&mut r, &m, size, scale).is_none(), "an unchanged frame should produce no picture");
}

fn bench(r: &mut Renderer, size: Size, scale: f64, idle: bool) {
    use std::time::Instant;

    assert!(scale.is_finite() && scale > 0.0, "MO_SCALE must be positive");
    let mut m = model();
    // The live sky depends on local time. Keep both workloads identical across runs.
    m.light = overlay_core::Lighting::default();
    let n = std::env::var("MO_FRAMES").map_or(240, |v| v.parse::<usize>().expect("MO_FRAMES is a count"));
    assert!(n > 0, "MO_FRAMES must be positive");
    let mut draw = |r: &mut Renderer, i: usize| {
        if !idle {
            m.disc_angle += 0.05;
            m.tilt_x.x = 6.0 * (i as f64 * 0.05).sin();
            m.tilt_y.x = 4.0 * (i as f64 * 0.04).cos();
        }
        gpu_frame(r, &m, size, scale).is_some()
    };
    const WARMUP: usize = 20;
    for i in 0..WARMUP {
        draw(r, i);
    }
    let mut samples = Vec::with_capacity(n);
    let name = if idle { "unchanged" } else { "spinning" };
    r.start_benchmark(name).expect("open benchmark report");
    let mut shown = 0;
    for i in 0..n {
        let start = Instant::now();
        shown += usize::from(draw(r, WARMUP + i));
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    let report = r.finish_benchmark(&mut samples, scale).expect("write benchmark report");
    if std::env::args().any(|arg| arg == "--json") {
        println!("{report}");
        return;
    }
    let times = &report["frame_ms"];
    println!("{name}: {n} frames at {}×{} @{scale}x: {:.3} ms mean, {:.3} ms p95 (with read-back), {shown} shown",
        size.width, size.height, times["mean"].as_f64().unwrap(), times["p95"].as_f64().unwrap());
}

fn playback_frame(m: &mut Model, i: usize, wave: bool, tilt: bool) {
    m.t = i as f64 / 60.;
    m.disc_angle = m.t * overlay_core::deck::Deck::OMEGA;
    if wave {
        m.analyzer.wave = std::array::from_fn(|j| ((i + j) as f32 * 0.33).sin());
    }
    if tilt {
        m.tilt_x.x = 5. + 1.6 * (m.t * 0.31).sin() + 0.9 * (m.t * 0.73 + 1.3).sin();
        m.tilt_y.x = 7. + 1.6 * (m.t * 0.27 + 2.1).sin() + 0.9 * (m.t * 0.61 + 0.4).sin();
    }
}

// Compare final RGBA, including dithering. This is an optimistic lower bound
// on dirty tiles: the renderer cannot know the final pixels ahead of time.
fn damage(r: &mut Renderer, size: Size, scale: f64) {
    const TILE: usize = 32;
    const N: usize = 120;
    for motion in ["spin", "spin+halo", "spin+halo+tilt"] {
        let mut m = model();
        m.light = overlay_core::Lighting::default();
        m.scribble.x = if motion == "spin" { 0. } else { 1. };
        m.analyzer.level = 0.6;
        m.analyzer.bands = std::array::from_fn(|i| (i as f32 * 0.7).cos().abs());
        let mut previous = None;
        let mut dirty = 0;
        let mut visible = 0;
        let mut changes = 0;
        let mut skipped = 0;
        for i in 0..=N {
            playback_frame(&mut m, i, motion != "spin", motion.ends_with("tilt"));
            let Some(image) = gpu_frame(r, &m, size, scale) else { skipped += 1; continue };
            if i == 0 {
                assert!(gpu_frame(r, &m, size, scale).is_none());
            }
            let Some(old) = previous.replace(image) else { continue };
            let new = previous.as_ref().unwrap();
            changes += usize::from(old.pixels != new.pixels);
            let w = new.width as usize;
            let h = new.height as usize;
            for y in (0..h).step_by(TILE) {
                for x in (0..w).step_by(TILE) {
                    let mut painted = false;
                    for row in y..(y + TILE).min(h) {
                        let range = 4 * (row * w + x)..4 * (row * w + (x + TILE).min(w));
                        let (a, b) = (&old.pixels[range.clone()], &new.pixels[range]);
                        if a != b {
                            dirty += 1;
                            painted = true;
                            break;
                        }
                        painted |= a.chunks_exact(4).any(|p| p[3] != 0);
                    }
                    visible += usize::from(painted);
                }
            }
        }
        println!("{}", serde_json::json!({
            "motion": motion, "transitions": N, "skipped": skipped,
            "changed_frames": changes, "changed_tiles": dirty,
            "occupied_tiles": visible, "tile_side": TILE,
        }));
    }
}
