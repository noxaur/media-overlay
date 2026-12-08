//! The whole overlay through the GPU renderer: it must look like the CPU reference, and a frame that
//! changes nothing must produce no picture (so an idle overlay costs the desktop nothing).
//! Skipped when there is no Vulkan GPU.

use std::rc::Rc;

use overlay_core::platform::window_size;
use overlay_core::{Model, NullMedia, SilentAudio, Vector};
use overlay_draw::scene::draw_overlay;
use overlay_draw::{FlatCompositor, Image};
use overlay_gpu::{Output, Presented, Renderer};
use overlay_raster::RasterCanvas;

fn model(vinyl: bool) -> Model {
    let mut m = Model::new(Rc::new(NullMedia), Rc::new(SilentAudio));
    m.vinyl = vinyl;
    for _ in 0..30 {
        m.tick(1.0 / 60.0, Vector::ZERO, None, None);
    }
    m
}

fn frame(r: &mut Renderer, m: &Model) -> Option<Image> {
    let size = window_size();
    match r.frame(size, 2.0, &Output::Pixels, |c| {
        draw_overlay(m, c, size);
        true
    }) {
        Ok(Some(Presented::Pixels(img))) => Some(img),
        Ok(_) => None,
        Err(e) => panic!("{e}"),
    }
}

#[test]
fn the_overlay_matches_the_cpu_and_idles() {
    let Ok(mut r) = Renderer::new() else {
        eprintln!("skipped: no Vulkan GPU");
        return;
    };
    for vinyl in [true, false] {
        let m = model(vinyl);
        let gpu = frame(&mut r, &m).expect("a first frame");
        let size = window_size();
        let mut cpu = RasterCanvas::new(size.width, size.height, 2.0);
        draw_overlay(&m, &mut FlatCompositor::new(&mut cpu), size);
        let cpu = cpu.into_image();
        let sum: u64 = gpu.pixels.iter().zip(cpu.pixels.iter()).map(|(a, b)| a.abs_diff(*b) as u64).sum();
        let mean = sum as f64 / gpu.pixels.len() as f64;
        // The GPU places tilted layers with true perspective where the CPU flattens them, so edges move a
        // little; on average the pictures agree to well under one level.
        assert!(mean < 1.0, "vinyl {vinyl}: mean difference {mean:.3}");
        assert!(frame(&mut r, &m).is_none(), "vinyl {vinyl}: an unchanged frame produced a picture");
    }
}
