//! Every dream pressing runs its own shader: each must fill its disc and leave the corners clear, still and
//! half-way through a transition.

mod common;

use overlay_core::geom::pt;
use overlay_draw::scene::dream::{draw_pressing, record, state, Pressing, STYLES};
use overlay_draw::{Canvas, Image};

const SIZE: f64 = 64.0;

fn px(img: &Image, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * img.width + x) * 4) as usize;
    [img.pixels[at], img.pixels[at + 1], img.pixels[at + 2], img.pixels[at + 3]]
}

#[test]
fn every_pressing_fills_its_disc_and_transitions() {
    let mut r = common::renderer();
    for s in STYLES {
        assert!(record(s.id, s.state).is_some(), "{}: no record raster", s.id);
        let from = if s.state == "unknown" { state("idle") } else { state("unknown") };
        for p in [Pressing { time: 2.0, ..Pressing::new(s) }, Pressing { time: 2.0, from, mix: 0.5, ..Pressing::new(s) }] {
            let img = r
                .render_image(SIZE, SIZE, 2.0, |c: &mut dyn Canvas| draw_pressing(c, &p, pt(SIZE / 2.0, SIZE / 2.0), SIZE * 0.45))
                .unwrap_or_else(|e| panic!("{e}"));
            let mid = img.width / 2;
            // Just off the spindle hole: inside the disc, opaque.
            assert!(px(&img, mid + 12, mid)[3] > 200, "{} (mix {}): the disc is not drawn", s.id, p.mix);
            assert_eq!(px(&img, 1, 1)[3], 0, "{} (mix {}): drawn outside the disc", s.id, p.mix);
            let lit = img.pixels.chunks(4).filter(|c| c[3] > 0).count();
            assert!(lit > (img.width * img.height) as usize / 2, "{}: too little of the disc drawn", s.id);
        }
    }
}
