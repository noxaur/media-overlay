//! The overlay drawn by the GPU renderer.
//!   cargo run --release -p overlay-gpu --example scene -- [out-prefix]   writes <prefix>-gpu.png
//!   ... --example scene -- --bench                                       times frames the way the app draws them
//! Environment: MO_FLAG_vinyl=0 for the CD, MO_SCALE (default 2), MO_TILT="x,y" (degrees), MO_PICTURE=1.
//! MO_CUE=0.38 previews a song at 38%, MO_SIDE=0 puts the cabinet on the right, MO_WALL=1 holds it still against the wall.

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
    if let Ok(value) = std::env::var("MO_CUE") {
        m.record = overlay_core::RecordState::MUSIC;
        m.light = overlay_core::Lighting::default();
        m.info = overlay_core::media::TrackInfo::new("Northern Lights", "Solstice", None);
        m.arm_travel.x = overlay_core::turntable::stylus(value.parse().expect("MO_CUE is a fraction"));
        m.arm_lift.x = 0.0;
        m.output_level = Some(0.66);
        m.knob.x = 0.66;
    }
    if let Ok(side) = std::env::var("MO_SIDE") {
        m.deck_angle.x = side.parse::<f64>().expect("MO_SIDE is in degrees").to_radians();
    }
    if std::env::var("MO_WALL").as_deref() == Ok("1") {
        m.dock = overlay_core::Dock::Mounted;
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
