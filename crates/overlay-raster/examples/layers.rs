//! The record and deck drawn as separate layers through the flat compositor, for checking that the parts
//! line up: `cargo run --release -p overlay-raster --example layers -- out.png`.
use overlay_core::geom::{pt, Rect};
use overlay_draw::compose::{FlatCompositor, Transform3D};
use overlay_draw::scene::vinyl::{draw_vinyl_layers, snapshot::SnapshotOptions, ASSEMBLY_SIZE};

fn main() {
    let out = std::env::args().nth(1).unwrap_or("/tmp/vinyl-layers.png".into());
    let o = SnapshotOptions { art: None, ..Default::default() };
    let mut m = o.model();
    m.disc_angle = 0.7;
    let n = overlay_core::v3(0.0, 0.0, 1.0);
    let center = pt(ASSEMBLY_SIZE / 2.0, ASSEMBLY_SIZE / 2.0);
    overlay_raster::render_png(&out, ASSEMBLY_SIZE, ASSEMBLY_SIZE, 2.0, |c| {
        let bounds = Rect::new(0.0, 0.0, ASSEMBLY_SIZE, ASSEMBLY_SIZE);
        draw_vinyl_layers(&mut FlatCompositor::new(c), &m, n, center, bounds, &Transform3D::IDENTITY, 1.0);
    })
    .unwrap();
    println!("wrote {out}");
}
