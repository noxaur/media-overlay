//! Times the vinyl surface layer as the app redraws it while the record drifts (a new tilt every draw):
//! `cargo run --release -p overlay-raster --example surface`. MO_PICTURE=1 for a picture disc.
use overlay_core::geom::{pt, Rect};
use overlay_draw::scene::vinyl::{draw_vinyl_layers, snapshot::SnapshotOptions, ASSEMBLY_SIZE};
use overlay_draw::{Canvas, Compositor, LayerSpec, Transform3D};
use overlay_raster::RasterCanvas;

/// Draws only the surface layer, into its own canvas, as the macOS compositor does.
struct OnlySurface;

impl Compositor for OnlySurface {
    fn layer(&mut self, spec: &LayerSpec, draw: &mut dyn FnMut(&mut dyn Canvas)) {
        if spec.id != "record-surface" {
            return;
        }
        let b = spec.bounds;
        let mut c = RasterCanvas::new(b.width.ceil(), b.height.ceil(), 2.0);
        c.translate(-b.x, -b.y);
        draw(&mut c);
        std::hint::black_box(c.into_image());
    }
}

fn main() {
    let o = SnapshotOptions { art: None, picture_disc: std::env::var_os("MO_PICTURE").is_some(), ..Default::default() };
    let m = o.model();
    let center = pt(ASSEMBLY_SIZE / 2.0 + 0.37, ASSEMBLY_SIZE / 2.0 + 0.21);
    let bounds = Rect::new(0.0, 0.0, ASSEMBLY_SIZE, ASSEMBLY_SIZE);
    let frames: usize = std::env::var("MO_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(400);
    let draw = |i: usize| {
        let t = i as f64 * 0.02;
        let n = overlay_core::v3(0.06 * t.sin(), 0.05 * (t * 1.3).cos(), 1.0).normalized();
        draw_vinyl_layers(&mut OnlySurface, &m, n, center, bounds, &Transform3D::IDENTITY, 1.0);
    };
    draw(0);
    let t0 = std::time::Instant::now();
    for i in 1..=frames {
        draw(i);
    }
    println!("surface: {:.3} ms/draw", t0.elapsed().as_secs_f64() * 1000.0 / frames as f64);
}
