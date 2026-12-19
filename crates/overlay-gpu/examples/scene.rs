//! The overlay drawn by the GPU renderer.
//!   cargo run --release -p overlay-gpu --example scene -- [out-prefix]   writes <prefix>-gpu.png
//!   ... --example scene -- --bench                                       times frames the way the app draws them
//!   ... --example scene -- --bench-mounted-idle                          stationary vinyl with live model ticks
//!   ... --example scene -- --bench-motion                                12 rpm, natural tilt drift and synthetic waveform at 60 Hz
//! Environment: MO_FLAG_vinyl=0 for the CD, MO_SCALE (default 2), MO_TILT="x,y" (degrees), MO_PICTURE=1.
//! MO_COMPACT=1 shows the stashed vinyl tab.
//! MO_CUE=0.38 previews a song at 38%, MO_SIDE=0 puts the cabinet on the right, MO_WALL=1 holds it still against the wall.
//! MO_SPOTIFY=1 plays from Spotify, which adds the Spotify key. MO_SPOTIFY=heart adds the heart too.
//! MO_PRESS=1 holds down the key in slot 1 (slots count from the pulley end).

use std::rc::Rc;

use overlay_core::geom::Size;
use overlay_core::platform::window_size;
use overlay_core::{FeatureFlag, MediaController, Model, NullMedia, SilentAudio, TrackInfo, Vector};
use overlay_draw::scene::draw_overlay;
use overlay_draw::Image;
use overlay_gpu::{Output, Presented, Renderer};

/// A Spotify player that never plays, for the cabinet's Spotify and heart keys.
struct Spotify {
    heart: bool,
}

impl MediaController for Spotify {
    fn info(&self) -> TrackInfo {
        TrackInfo::new("Northern Lights", "Solstice", None)
    }
    fn app_name(&self) -> Option<String> {
        Some("Spotify".into())
    }
    fn is_playing(&self) -> bool {
        false
    }
    fn duration(&self) -> f64 {
        0.0
    }
    fn elapsed(&self) -> f64 {
        0.0
    }
    fn toggle(&self) {}
    fn next(&self) {}
    fn previous(&self) {}
    fn seek(&self, _seconds: f64) {}
    fn can_toggle_like(&self) -> bool {
        self.heart
    }
    fn show_app(&self) {}
}

fn model() -> Model {
    let spotify = std::env::var("MO_SPOTIFY").ok();
    let media: Rc<dyn MediaController> = match spotify.as_deref() {
        Some("heart") => Rc::new(Spotify { heart: true }),
        Some(_) => Rc::new(Spotify { heart: false }),
        None => Rc::new(NullMedia),
    };
    let mut m = Model::new(media, Rc::new(SilentAudio));
    if spotify.is_some() {
        m.flags.set(FeatureFlag::SPOTIFY_HEART, spotify.as_deref() == Some("heart"));
    }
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
    if let Ok(slot) = std::env::var("MO_PRESS") {
        m.pressed_deck_button = Some(slot.parse().expect("MO_PRESS is a key slot"));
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
    if std::env::var_os("MO_COMPACT").is_some() {
        m.vinyl = true;
        m.stash.x = 1.0;
    }
    m
}

fn gpu_frame(r: &mut Renderer, m: &Model, size: Size, scale: f64) -> (Option<Image>, std::time::Duration) {
    let mut recording = std::time::Duration::ZERO;
    match r.frame(size, scale, &Output::Pixels, |comp| {
        let start = std::time::Instant::now();
        draw_overlay(m, comp, size);
        recording = start.elapsed();
        true
    }) {
        Ok(Some(Presented::Pixels(img))) => (Some(img), recording),
        Ok(_) => (None, recording),
        Err(e) => panic!("gpu frame: {e}"),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args.first().map(String::as_str);
    let benchmarking = matches!(mode, Some("--bench" | "--bench-idle" | "--bench-mounted-idle"));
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
    if mode == Some("--bench-motion") {
        let mut m = model();
        m.light = overlay_core::Lighting::default();
        m.scribble.x = 1.;
        m.analyzer.level = 0.6;
        m.analyzer.bands = std::array::from_fn(|i| (i as f32 * 0.7).cos().abs());
        let mut held = None;
        let start = std::time::Instant::now();
        let mut late = 0;
        for i in 0..3600 {
            m.t = i as f64 / 60.;
            m.disc_angle = m.t * overlay_core::Deck::OMEGA;
            m.analyzer.wave = std::array::from_fn(|j| ((i + j) as f32 * 0.33).sin());
            m.tilt_x.x = 5. + 1.6 * (m.t * 0.31).sin() + 0.9 * (m.t * 0.73 + 1.3).sin();
            m.tilt_y.x = 7. + 1.6 * (m.t * 0.27 + 2.1).sin() + 0.9 * (m.t * 0.61 + 0.4).sin();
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
    if benchmarking {
        return bench(&mut r, size, scale, mode.unwrap());
    }
    let prefix = args.first().cloned().unwrap_or("/tmp/scene".into());
    let m = model();
    let gpu = gpu_frame(&mut r, &m, size, scale).0.expect("a first frame");
    gpu.write_png(std::path::Path::new(&format!("{prefix}-gpu.png"))).unwrap();
    println!("wrote {prefix}-gpu.png");
    // A second frame of the same model changes nothing, so nothing is drawn or shown.
    assert!(gpu_frame(&mut r, &m, size, scale).0.is_none(), "an unchanged frame should produce no picture");
}

fn bench(r: &mut Renderer, size: Size, scale: f64, mode: &str) {
    use std::time::Instant;

    assert!(scale.is_finite() && scale > 0.0, "MO_SCALE must be positive");
    let mut m = model();
    // The live sky depends on local time. Keep all workloads identical across runs.
    m.light = overlay_core::Lighting::default();
    let n = std::env::var("MO_FRAMES").map_or(240, |v| v.parse::<usize>().expect("MO_FRAMES is a count"));
    assert!(n > 0, "MO_FRAMES must be positive");
    let mounted_idle = mode == "--bench-mounted-idle";
    if mounted_idle {
        m.vinyl = true;
        m.dock = overlay_core::Dock::Mounted;
        m.stash.x = 0.;
        // The paused Spotify fixture first lifts the arm and then moves it
        // to the groove. Even tiny changes in its transform submit a frame.
        for _ in 0..900 {
            m.tick(1. / 60., Vector::ZERO, None, None);
        }
    }
    let mut draw = |r: &mut Renderer, i: usize| {
        if mounted_idle {
            m.tick(1. / 60., Vector::ZERO, None, None);
            // Isolate idle motion from the no-player shader and changes in daylight.
            m.record = overlay_core::RecordState::MUSIC;
            m.light = overlay_core::Lighting::default();
        } else if mode == "--bench" {
            m.disc_angle += 0.05;
            m.tilt_x.x = 6.0 * (i as f64 * 0.05).sin();
            m.tilt_y.x = 4.0 * (i as f64 * 0.04).cos();
        }
        gpu_frame(r, &m, size, scale)
    };
    const WARMUP: usize = 20;
    for i in 0..WARMUP {
        draw(r, i);
    }
    let mut samples = Vec::with_capacity(n);
    let name = match (std::env::var_os("MO_COMPACT").is_some(), mode) {
        (_, "--bench-mounted-idle") => "mounted-idle",
        (true, "--bench-idle") => "compact-unchanged",
        (true, _) => "compact-spinning",
        (false, "--bench-idle") => "unchanged",
        (false, _) => "spinning",
    };
    r.start_benchmark(name).expect("open benchmark report");
    let mut recording = std::time::Duration::ZERO;
    let mut shown = 0;
    for i in 0..n {
        let start = Instant::now();
        let (image, elapsed) = draw(r, WARMUP + i);
        recording += elapsed;
        shown += usize::from(image.is_some());
        drop(image);
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    let report = r.finish_benchmark(&mut samples, scale).expect("write benchmark report");
    if std::env::args().any(|arg| arg == "--json") {
        println!("{report}");
        return;
    }
    println!("Scene recording: {:.2} µs/frame", recording.as_secs_f64() * 1e6 / n as f64);
    let times = &report["frame_ms"];
    println!("{name}: {n} frames at {}×{} @{scale}x: {:.3} ms mean, {:.3} ms p95 (with read-back), {shown} shown",
        size.width, size.height, times["mean"].as_f64().unwrap(), times["p95"].as_f64().unwrap());
}
