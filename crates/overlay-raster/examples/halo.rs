//! Times the scribble halo, a frame at a time as it moves: `cargo run --release -p overlay-raster --example halo`.
use overlay_core::geom::pt;
use overlay_core::{metrics, Model};
use overlay_draw::scene::halo::draw_halo;
use overlay_raster::RasterCanvas;

fn main() {
    let mut m = Model::default();
    for (i, b) in m.analyzer.bands.iter_mut().enumerate() {
        *b = (0.85 - 0.6 * i as f32 / 40.0).clamp(0.05, 1.0);
    }
    for (i, w) in m.analyzer.wave.iter_mut().enumerate() {
        *w = (i as f32 * 0.55).sin() * 0.7;
    }
    m.analyzer.level = 0.6;
    let r = metrics::DISC_DIAMETER / 2.0;
    let side = r * 3.5 + 6.0;
    let frames = 600;
    let t0 = std::time::Instant::now();
    for i in 0..frames {
        m.t = i as f64 / 60.0;
        let mut c = RasterCanvas::new(side, side, 2.0);
        draw_halo(&mut c, &m, pt(side / 2.0, side / 2.0), r);
        std::hint::black_box(c.into_image());
    }
    println!("halo: {:.3} ms/frame", t0.elapsed().as_secs_f64() * 1000.0 / frames as f64);
}
