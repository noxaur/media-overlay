//! Offscreen experiment. Model inputs are known ahead of time in this
//! fixture. A live renderer would have to invalidate predicted frames.
use super::*;
use overlay_core::platform::window_size;
use overlay_draw::scene::draw_overlay;
use std::time::{Duration, Instant};

#[path = "../../overlay-draw/examples/support/fixture.rs"]
mod fixture;

#[test]
#[ignore = "manual offscreen resource measurement"]
fn burst_probe() {
    let mut r = Renderer::new().unwrap();
    let mut m = fixture::model();
    let n = std::env::var("MO_BURST").map_or(4, |s| s.parse::<usize>().unwrap());
    assert!((1..=5).contains(&n));
    let verify = std::env::var_os("MO_COMPARE").is_some();
    let mut reference = verify.then(|| Renderer::new().unwrap());
    let size = window_size();
    let animated = std::env::var_os("MO_SYNTHETIC").is_some();
    m.scribble.x = if animated { 1. } else { 0. };
    m.light = overlay_core::Lighting::default();
    m.analyzer.level = 0.6;
    m.analyzer.bands = std::array::from_fn(|i| (i as f32 * 0.7).cos().abs());
    let mut held = None;
    let start = Instant::now();
    let mut slow = 0;
    for base in (0..if verify { 20 } else { 3600 }).step_by(n) {
        let mut rec = r.enc.recording();
        let mut frames = Vec::with_capacity(n);
        let mut expected = Vec::new();
        let t = Instant::now();
        for i in base..base + n {
            m.t = i as f64 / 60.;
            m.disc_angle = m.t * overlay_core::Deck::OMEGA;
            if animated {
                m.analyzer.wave = std::array::from_fn(|j| ((i + j) as f32 * 0.33).sin());
                m.tilt_x.x = 5. + 1.6 * (m.t * 0.31).sin() + 0.9 * (m.t * 0.73 + 1.3).sin();
                m.tilt_y.x = 7. + 1.6 * (m.t * 0.27 + 2.1).sin() + 0.9 * (m.t * 0.61 + 0.4).sin();
            }
            let scene = |c: &mut dyn Compositor| {
                draw_overlay(&m, c, size);
                true
            };
            if let Some(renderer) = reference.as_mut() {
                let Some(Presented::Pixels(image)) = renderer.frame(size, 2., &Output::Pixels, scene).unwrap() else {
                    panic!()
                };
                expected.push(image);
            }
            let pending = r
                .record_frame(&mut rec, size, 2., &Output::Surface, scene)
                .unwrap()
                .unwrap();
            // Reserve this slot for the burst. Nothing reads it until the fence signals.
            let surface = pending.out.tex.surface.as_ref().unwrap();
            frames.push(crate::SurfaceFrame::new(surface, pending.region));
        }
        r.enc.run(rec).unwrap();
        r.res.end_frame();
        slow += usize::from(base > 0 && t.elapsed().as_secs_f64() > 1. / 60.);
        for (j, frame) in frames.into_iter().enumerate() {
            if verify {
                compare(&frame, &expected[j], base + j);
            } else {
                std::thread::sleep(
                    Duration::from_secs_f64((base + j + 1) as f64 / 60.).saturating_sub(start.elapsed()),
                );
            }
            held = Some(frame);
        }
        if (base + n) % 120 == 0 || verify {
            eprintln!(
                "frames={} elapsed={:?} bursts_over_one_tick={slow}",
                base + n,
                start.elapsed()
            );
        }
    }
    drop(held);
}

fn compare(frame: &crate::SurfaceFrame, image: &Image, i: usize) {
    use objc2_io_surface::IOSurfaceLockOptions;
    let s = frame.surface();
    let mut actual = vec![0; image.pixels.len()];
    // SAFETY: the GPU is finished and the frame lease and lock protect the rows.
    unsafe {
        let flags = IOSurfaceLockOptions::ReadOnly;
        assert_eq!(s.lock(flags, std::ptr::null_mut()), 0);
        for y in 0..s.height() {
            let ptr = s.base_address().as_ptr().cast::<u8>().add(y * s.bytes_per_row());
            let row = std::slice::from_raw_parts(ptr, s.width() * 4);
            let off = ((y + frame.region.y as usize) * image.width as usize + frame.region.x as usize) * 4;
            for (out, &[b, g, r, a]) in actual[off..].chunks_exact_mut(4).zip(row.as_chunks::<4>().0) {
                out.copy_from_slice(&[r, g, b, a]);
            }
        }
        assert_eq!(s.unlock(flags, std::ptr::null_mut()), 0);
    }
    let diff = actual.iter().zip(image.pixels.iter()).filter(|(a, b)| a != b).count();
    assert_eq!(diff, 0, "frame {i}");
}
