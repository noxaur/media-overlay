//! Renders the vinyl scene like `MediaOverlay --render-vinyl` does, for comparing with the SwiftUI original.
//!   cargo run --release -p overlay-raster --example vinyl -- out.png [angleDeg progress lift tiltX tiltY]
//! Environment: MO_PICTURE=1, MO_ART=/path/to/image, MO_DARK=1, MO_SCALE (default 3),
//! and for the cases the Swift CLI has no switch for: MO_KEY=0|1 (pressed key), MO_KNOB=0..1, MO_NOVOLUME=1.
//!   ... --example vinyl -- --motion out.png      the cue-sequence filmstrip
//!   ... --example vinyl -- --bench               times 120 draws at 400x400@2x
use overlay_core::turntable;
use overlay_draw::scene::vinyl::snapshot::*;
use overlay_draw::scene::vinyl::{draw_vinyl_assembly, ASSEMBLY_SIZE};

fn env_f(name: &str) -> Option<f64> {
    std::env::var(name).ok().and_then(|v| v.parse().ok())
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let scale = env_f("MO_SCALE").unwrap_or(3.0);
    if args.first().map(String::as_str) == Some("--micro") {
        return micro();
    }
    if args.first().map(String::as_str) == Some("--light") {
        // --light <degrees> out.png: the record lit from that direction (0 = right, 90 = up).
        let deg: f64 = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(180.0);
        let out = args.get(2).cloned().unwrap_or("/tmp/vinyl-light.png".into());
        let o = SnapshotOptions { picture_disc: std::env::var_os("MO_PICTURE").is_some(), ..SnapshotOptions::from_args(&[]) };
        let mut m = o.model();
        let a = deg.to_radians();
        m.light.direction = overlay_core::v3(a.cos(), a.sin(), 0.6).normalized();
        let mut n = overlay_core::v3(0.0, 0.0, 1.0);
        // MO_LIVE="dx,dy,dz,nx,ny,nz,r,g,b,intensity,ambient": a light and tilt as the app logs them.
        if let Ok(v) = std::env::var("MO_LIVE") {
            let f: Vec<f64> = v.split(',').map(|x| x.trim().parse().unwrap()).collect();
            m.light.direction = overlay_core::v3(f[0], f[1], f[2]);
            n = overlay_core::v3(f[3], f[4], f[5]);
            m.light.color = overlay_core::v3(f[6], f[7], f[8]);
            m.light.intensity = f[9];
            m.light.ambient = f[10];
        }
        // MO_REPEAT=n draws it n times first, so the last one comes from the renderer's caches.
        for _ in 0..env_f("MO_REPEAT").unwrap_or(0.0) as usize {
            let mut c = overlay_raster::RasterCanvas::new(ASSEMBLY_SIZE, ASSEMBLY_SIZE, scale);
            draw_vinyl_assembly(&mut c, &m, n, overlay_core::geom::pt(200.0, 200.0));
        }
        overlay_raster::render_png(&out, ASSEMBLY_SIZE, ASSEMBLY_SIZE, scale, |c| draw_vinyl_assembly(c, &m, n, overlay_core::geom::pt(200.0, 200.0))).unwrap();
        println!("wrote {out}");
        return;
    }
    if args.first().map(String::as_str) == Some("--profile") {
        return profile();
    }
    if args.first().map(String::as_str) == Some("--bench") {
        return bench();
    }
    if args.first().map(String::as_str) == Some("--motion") {
        let out = args.get(1).cloned().unwrap_or("/tmp/vinyl-motion.png".into());
        let (w, h) = motion_strip_size();
        let mut report = String::new();
        overlay_raster::render_png(&out, w, h, 2.0, |c| report = draw_vinyl_motion_strip(c)).unwrap();
        println!("{report}");
        println!("wrote {out}");
        return;
    }
    let out = if args.is_empty() { "/tmp/vinyl.png".to_string() } else { args.remove(0) };
    let mut o = SnapshotOptions::from_args(&args);
    o.pressed_key = env_f("MO_KEY").map(|k| k as usize);
    if let Some(k) = env_f("MO_KNOB") {
        o.knob = k;
    }
    if std::env::var_os("MO_NOVOLUME").is_some() {
        o.output_level = None;
        o.dial_turn = env_f("MO_KNOB").unwrap_or(1.0);
    }
    let _ = turntable::R;
    overlay_raster::render_png(&out, SNAPSHOT_SIZE, SNAPSHOT_SIZE, scale, |c| draw_vinyl_snapshot(c, &o)).unwrap();
    println!("wrote {out}");
}

/// The record's normal for the model's tilt, rounded as the app's scene rounds it.
fn normal_of(m: &overlay_core::Model) -> overlay_core::Vec3 {
    let n = overlay_draw::scene::disc::surface_normal(m.tilt_x.x, m.tilt_y.x);
    let q = |v: f64| (v * 1024.0).round() / 1024.0;
    overlay_core::v3(q(n.x), q(n.y), q(n.z))
}

fn bench() {
    use overlay_raster::RasterCanvas;
    use overlay_core::geom::pt;
    let o = SnapshotOptions { art: None, ..Default::default() };
    let mut m = o.model();
    let n = overlay_core::v3(0.0, 0.0, 1.0);
    let mut b = RasterCanvas::new(ASSEMBLY_SIZE, ASSEMBLY_SIZE, 2.0);
    let mut run = |m: &mut overlay_core::Model, label: &str| {
        // One warm-up frame builds the caches (grooves, label layout, wood).
        b.draw(|c| draw_vinyl_assembly(c, m, n, pt(200.0, 200.0)));
        let t0 = std::time::Instant::now();
        let frames: usize = std::env::var("MO_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(120);
        for i in 0..frames {
            m.disc_angle = i as f64 * 0.05;
            if std::env::var_os("MO_STILL").is_none() {
                m.tilt_x.x = 4.0 + (i as f64 * 0.1).sin() * 2.0;
            }
            b.clear();
            let n = normal_of(m);
            b.draw(|c| draw_vinyl_assembly(c, m, n, pt(200.0, 200.0)));
        }
        let ms = t0.elapsed().as_secs_f64() * 1000.0 / frames as f64;
        println!("{label}: {ms:.2} ms/frame");
    };
    m.deck_presence.x = 0.0;
    run(&mut m, "record only");
    m.deck_presence.x = 1.0;
    run(&mut m, "default cover");
    m.picture_disc = true;
    run(&mut m, "picture disc");
}

#[allow(dead_code)]
pub fn micro() {
    use overlay_raster::RasterCanvas;
    use overlay_core::geom::pt;
    use overlay_draw::*;
    let mut b = RasterCanvas::new(400.0, 400.0, 2.0);
    let stops: Vec<Stop> = (0..=72).map(|i| stop(i as f64 / 72.0, Color::white(1.0, (i % 9) as f64 / 20.0))).collect();
    let time = |b: &mut RasterCanvas, label: &str, f: &dyn Fn(&mut dyn Canvas)| {
        let t0 = std::time::Instant::now();
        for _ in 0..50 { b.draw(|c| f(c)); }
        println!("{label}: {:.3} ms", t0.elapsed().as_secs_f64() * 1000.0 / 50.0);
    };
    let disc = Path::circle(pt(200.0, 200.0), 84.0);
    time(&mut b, "conic disc fill", &|c| c.fill(&disc, FillRule::NonZero, &Paint::Conic { center: pt(200.0, 200.0), angle: 0.0, stops: stops.clone() }));
    time(&mut b, "conic thin ring stroke", &|c| c.stroke(&Path::circle(pt(200.0, 200.0), 60.0), &StrokeStyle::new(0.3), &Paint::Conic { center: pt(200.0, 200.0), angle: 0.0, stops: stops.clone() }));
    time(&mut b, "radial disc", &|c| c.fill(&disc, FillRule::NonZero, &Paint::Radial { center: pt(200.0, 200.0), start_radius: 0.0, end_radius: 84.0, stops: stops[..2].to_vec() }));
    time(&mut b, "blurred circle r=5 blur 2", &|c| c.fill_blurred(&Path::circle(pt(200.0, 200.0), 5.0), Color::BLACK.opacity(0.5), 2.0));
    time(&mut b, "blurred rect 130x20 blur 5", &|c| c.fill_blurred(&Path::rect(overlay_core::geom::Rect::new(100.0, 100.0, 130.0, 20.0)), Color::BLACK.opacity(0.5), 5.0));
    time(&mut b, "solid circle", &|c| c.fill(&disc, FillRule::NonZero, &Paint::Solid(Color::BLACK)));
    time(&mut b, "text 1 glyph", &|c| c.draw_text("A", &Font::system(3.4, 600), pt(200.0, 200.0), Color::WHITE));
    time(&mut b, "layer", &|c| { c.begin_layer(0.5, BlendMode::Normal); c.fill(&disc, FillRule::NonZero, &Paint::Solid(Color::BLACK)); c.end_layer(); });
}

/// Where a frame's time goes, by canvas call: `--profile`.
#[allow(dead_code)]
pub fn profile() {
    use overlay_core::geom::{pt, Point, Rect};
    use overlay_draw::*;
    use overlay_raster::RasterCanvas;
    use std::collections::HashMap;
    use std::time::Instant;
    struct Timed<'a> {
        c: &'a mut RasterCanvas,
        t: HashMap<String, (f64, usize)>,
    }
    impl Timed<'_> {
        fn time<R>(&mut self, k: String, f: impl FnOnce(&mut RasterCanvas) -> R) -> R {
            let t0 = Instant::now();
            let r = f(self.c);
            let e = self.t.entry(k).or_default();
            e.0 += t0.elapsed().as_secs_f64() * 1000.0;
            e.1 += 1;
            r
        }
    }
    fn kind(p: &Paint) -> &'static str {
        match p {
            Paint::Solid(_) => "solid",
            Paint::Linear { .. } => "linear",
            Paint::Radial { .. } => "radial",
            Paint::Conic { .. } => "conic",
            Paint::Custom(_) => "custom",
        }
    }
    impl Canvas for Timed<'_> {
        fn save(&mut self) { self.c.save() }
        fn restore(&mut self) { self.c.restore() }
        fn concat(&mut self, t: Affine) { self.c.concat(t) }
        fn clip(&mut self, p: &Path, r: FillRule) { self.time("clip".into(), |c| c.clip(p, r)) }
        fn clip_out(&mut self, p: &Path, r: FillRule) { self.time("clip_out".into(), |c| c.clip_out(p, r)) }
        fn fill(&mut self, p: &Path, r: FillRule, paint: &Paint) { self.time(format!("fill {}", kind(paint)), |c| c.fill(p, r, paint)) }
        fn stroke(&mut self, p: &Path, s: &StrokeStyle, paint: &Paint) { self.time(format!("stroke {} w<1:{}", kind(paint), s.width < 1.0), |c| c.stroke(p, s, paint)) }
        fn set_alpha(&mut self, a: f64) { self.c.set_alpha(a) }
        fn set_blend_mode(&mut self, m: BlendMode) { self.c.set_blend_mode(m) }
        fn set_shadow(&mut self, s: Option<Shadow>) { self.c.set_shadow(s) }
        fn begin_layer(&mut self, a: f64, b: BlendMode) { self.time("begin_layer".into(), |c| c.begin_layer(a, b)) }
        fn begin_layer_in(&mut self, a: f64, b: BlendMode, r: Rect) { self.time("begin_layer".into(), |c| c.begin_layer_in(a, b, r)) }
        fn end_layer(&mut self) { self.time("end_layer".into(), |c| c.end_layer()) }
        fn cached(&mut self, k: u64, b: Rect, d: &mut dyn FnMut(&mut dyn Canvas)) {
            // MO_OPEN draws groups in place, so what is inside them is timed too.
            if std::env::var_os("MO_OPEN").is_some() { d(self) } else { self.time("cached".into(), |c| c.cached(k, b, d)) }
        }
        fn fill_blurred(&mut self, p: &Path, col: Color, r: f64) { self.time("fill_blurred".into(), |c| c.fill_blurred(p, col, r)) }
        fn draw_image(&mut self, i: &Image, d: Rect) { self.time("draw_image".into(), |c| c.draw_image(i, d)) }
        fn measure_text(&mut self, t: &str, f: &Font) -> TextMetrics { self.c.measure_text(t, f) }
        fn draw_text(&mut self, t: &str, f: &Font, o: Point, col: Color) { self.time("draw_text".into(), |c| c.draw_text(t, f, o, col)) }
        fn snapshot(&mut self, w: f64, h: f64, d: &mut dyn FnMut(&mut dyn Canvas)) -> Option<Image> { self.time("snapshot".into(), |c| c.snapshot(w, h, d)) }
        fn pixel_scale(&self) -> f64 { self.c.pixel_scale() }
    }
    let o = SnapshotOptions { art: None, ..Default::default() };
    let mut m = o.model();
    m.deck_presence.x = 1.0;
    m.picture_disc = std::env::var_os("MO_PICTURE").is_some();
    let n = overlay_core::v3(0.0, 0.0, 1.0);
    let mut b = RasterCanvas::new(ASSEMBLY_SIZE, ASSEMBLY_SIZE, 2.0);
    draw_vinyl_assembly(&mut b, &m, n, pt(200.0, 200.0));
    let mut tc = Timed { c: &mut b, t: HashMap::new() };
    let frames: usize = std::env::var("MO_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(30);
    let t0 = Instant::now();
    for i in 0..frames {
        m.disc_angle = i as f64 * 0.05;
        if std::env::var_os("MO_TILT").is_some() {
            m.tilt_x.x = 4.0 + (i as f64 * 0.1).sin() * 2.0;
        }
        let n = normal_of(&m);
        draw_vinyl_assembly(&mut tc, &m, n, pt(200.0, 200.0));
    }
    let total = t0.elapsed().as_secs_f64() * 1000.0 / frames as f64;
    let mut v: Vec<_> = tc.t.into_iter().collect();
    v.sort_by(|a, b| b.1 .0.total_cmp(&a.1 .0));
    println!("frame {total:.2} ms  cache (hits, kept, first, bytes) {:?}", overlay_raster::cache::stats());
    for (k, (ms, n)) in v {
        println!("{:>8.3} ms  {:>5} calls  {k}", ms / frames as f64, n / frames);
    }
}
