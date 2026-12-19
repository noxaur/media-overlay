//! The whole overlay through the GPU renderer: it must look like the reference pictures, and a frame
//! that changes nothing must produce no picture (so an idle overlay costs the desktop nothing).

mod common;

use std::collections::HashMap;
use std::rc::Rc;

use overlay_core::geom::{pt, Rect, Size};
use overlay_core::platform::window_size;
use overlay_core::{Lighting, Model, NullMedia, Place, SilentAudio, Vector};
use overlay_draw::scene::draw_overlay;
use overlay_draw::{Color, Compositor, FillRule, Image, LayerSpec, Paint, Path};
use overlay_gpu::{DrawnLayer, Output, Presented, Renderer};

fn model(vinyl: bool) -> Model {
    let mut m = Model::new(Rc::new(NullMedia), Rc::new(SilentAudio));
    m.vinyl = vinyl;
    for _ in 0..30 {
        m.tick(1.0 / 60.0, Vector::ZERO, None, None);
    }
    // Match the reference lighting in Oslo at night.
    m.place = Place::for_zone("Europe/Oslo", 3600);
    m.light = Lighting::at(REFERENCE_EPOCH, &m.place);
    m
}

/// 2026-12-09 00:46 UTC, when `tests/reference/scene-*.png` were drawn.
const REFERENCE_EPOCH: f64 = 1_796_777_160.0;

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
fn the_overlay_matches_the_reference_and_idles() {
    let mut r = common::renderer();
    for vinyl in [true, false] {
        let mut m = model(vinyl);
        // The reference shows black vinyl with the cover on the label.
        m.picture_disc = false;
        let gpu = frame(&mut r, &m).expect("a first frame");
        let want = common::reference(if vinyl { "scene-vinyl" } else { "scene-cd" }, &gpu);
        let (mean, ..) = common::compare(&gpu, &want, 24);
        // Perspective and system font differences shift some reference edges.
        assert!(mean < 1.0, "vinyl {vinyl}: mean difference {mean:.3}");
        assert!(frame(&mut r, &m).is_none(), "vinyl {vinyl}: an unchanged frame produced a picture");
    }
}

#[test]
fn mounted_vinyl_ignores_drift_but_tracks_visible_changes() {
    let mut r = common::renderer();
    let mut m = model(true);
    m.dock = overlay_core::Dock::Mounted;
    // Let the arm, idle record transition and scribble settle.
    for _ in 0..240 {
        m.tick(1. / 60., Vector::ZERO, None, None);
    }
    m.record = overlay_core::RecordState::MUSIC;
    assert!(m.scribble.x > 0.99);
    assert!(frame(&mut r, &m).is_some());
    let phase = m.drift_time();
    for _ in 0..10 {
        m.tick(1. / 60., Vector::ZERO, None, None);
        m.record = overlay_core::RecordState::MUSIC;
        assert_eq!(m.drift_time(), phase);
        assert!(frame(&mut r, &m).is_none(), "floating drift woke a mounted record");
    }
    m.disc_angle += 0.1;
    assert!(frame(&mut r, &m).is_some(), "record rotation");
    m.analyzer.bass = 0.8;
    assert!(frame(&mut r, &m).is_some(), "bass pulse");
    m.light.intensity += 0.1;
    assert!(frame(&mut r, &m).is_some(), "daylight");
    m.tick(1. / 60., Vector::ZERO, None, None);
    assert!(m.drift_time() > phase, "audio should restart the mounted animation");
    let resumed = m.drift_time();
    m.dock = overlay_core::Dock::Free;
    assert_eq!(m.drift_time(), resumed);
    m.tick(1. / 60., Vector::ZERO, None, None);
    assert_eq!(m.drift_time(), resumed + 1. / 60.);
    m.record = overlay_core::RecordState::MUSIC;
    assert!(frame(&mut r, &m).is_some());
    m.tilt_y.x += 3.;
    assert!(frame(&mut r, &m).is_some(), "floating tilt");
}

fn layers(r: &mut Renderer, m: &Model, size: Size) -> Vec<DrawnLayer> {
    let mut batch = r.batch();
    batch.set_scale(2.0);
    draw_overlay(m, &mut batch, size);
    let visible = batch.submit().expect("batch");
    let mut latest: HashMap<&'static str, Image> = HashMap::new();
    for d in r.collect(true).expect("collect") {
        latest.extend(d.image.map(|img| (d.spec.id, img)));
    }
    visible.into_iter().map(|spec| DrawnLayer { image: latest.remove(spec.id), spec }).collect()
}

#[test]
fn layers_are_handed_over_once_and_match() {
    let mut r = common::renderer();
    let m = model(true);
    let size = window_size();
    let first = layers(&mut r, &m, size);
    assert!(first.len() > 3, "only {} layers", first.len());
    let mut alone = common::renderer();
    for l in &first {
        let img = l.image.as_ref().unwrap_or_else(|| panic!("{}: no pixels the first time", l.spec.id));
        let mut only = Only { id: l.spec.id, r: &mut alone, image: None };
        draw_overlay(&m, &mut only, size);
        let want = only.image.unwrap();
        assert_eq!((img.width, img.height), (want.width, want.height), "{}", l.spec.id);
        // Only the dithering differs: layers are dithered as they are made 8-bit, render_image's pictures not.
        let (mean, max, _) = common::compare(img, &want, 24);
        assert!(mean < 0.5 && max <= 2, "{}: mean difference {mean:.3}, max {max}", l.spec.id);
    }
    let again = layers(&mut r, &m, size);
    assert_eq!(again.len(), first.len());
    for l in &again {
        assert!(l.image.is_none(), "{}: unchanged, but drawn again", l.spec.id);
    }
}

struct Only<'a> {
    id: &'static str,
    r: &'a mut Renderer,
    image: Option<Image>,
}

impl overlay_draw::Compositor for Only<'_> {
    fn layer(&mut self, spec: &overlay_draw::LayerSpec, draw: &mut dyn FnMut(&mut dyn overlay_draw::Canvas)) {
        if spec.id == self.id {
            let b = spec.bounds;
            let img = self.r.render_image(b.width.ceil().max(1.0), b.height.ceil().max(1.0), 2.0, |c| {
                c.translate(-b.x, -b.y);
                draw(c);
            });
            self.image = Some(img.unwrap());
        }
    }
}

/// Returns whether the GPU accepted the batch and how many layers it delivered.
fn send(r: &mut Renderer, layers: &[(&LayerSpec, Color)]) -> (bool, usize) {
    let mut batch = r.batch();
    batch.set_scale(2.0);
    let drew = batch.drawing();
    for (spec, color) in layers {
        batch.layer(spec, &mut |c| c.fill(&Path::circle(pt(20.0, 20.0), 15.0), FillRule::NonZero, &Paint::Solid(*color)));
    }
    (drew, batch.submit().unwrap().len())
}

fn centre(img: &Image) -> [u8; 4] {
    let i = ((img.height / 2 * img.width + img.width / 2) * 4) as usize;
    [img.pixels[i], img.pixels[i + 1], img.pixels[i + 2], img.pixels[i + 3]]
}

#[test]
fn batches_run_without_waiting_and_lose_nothing() {
    let mut r = common::renderer();
    let spec = |id| LayerSpec::new(id, Rect::new(0.0, 0.0, 40.0, 40.0));
    let (a, b) = (spec("a"), spec("b"));
    let (red, green, blue, white) = (Color::rgb(1.0, 0.0, 0.0), Color::rgb(0.0, 1.0, 0.0), Color::rgb(0.0, 0.0, 1.0), Color::WHITE);

    assert_eq!(send(&mut r, &[(&a, red), (&b, blue)]), (true, 2));

    // If the first fence is still pending, retry the change after collection.
    let (drew, _) = send(&mut r, &[(&a, green), (&b, blue)]);
    let mut got: Vec<(&str, [u8; 4])> = Vec::new();
    let mut collect = |r: &mut Renderer| {
        for d in r.collect(true).unwrap() {
            got.push((d.spec.id, centre(d.image.as_ref().unwrap())));
        }
    };
    collect(&mut r);
    if !drew {
        assert!(send(&mut r, &[(&a, green), (&b, blue)]).0);
        collect(&mut r);
    }
    assert_eq!(got.iter().filter(|(id, _)| *id == "b").count(), 1, "{got:?}");
    assert_eq!(got.iter().rev().find(|(id, _)| *id == "a").unwrap().1, [0, 255, 0, 255], "{got:?}");

    // A batch with only "a" keeps "b": asked for again unchanged, it isn't drawn.
    send(&mut r, &[(&a, green)]);
    send(&mut r, &[(&b, blue)]);
    assert!(r.collect(true).unwrap().is_empty(), "unchanged layers were drawn again");

    // Something else using the renderer finishes a batch in flight; its pixels still come through.
    send(&mut r, &[(&a, white)]);
    r.render_image(10.0, 10.0, 1.0, |c| c.fill(&Path::circle(pt(20.0, 20.0), 15.0), FillRule::NonZero, &Paint::Solid(Color::BLACK))).unwrap();
    let after = r.collect(false).unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(centre(after[0].image.as_ref().unwrap()), [255, 255, 255, 255]);
}

#[test]
fn frames_sent_without_waiting_match_and_lose_nothing() {
    let size = window_size();
    let picture = |p: Option<Presented>| match p {
        Some(Presented::Pixels(img)) => img,
        _ => panic!("no picture"),
    };
    let m = model(true);
    let mut waited = common::renderer();
    let want = frame(&mut waited, &m).expect("a first frame");

    let mut r = common::renderer();
    let send = |r: &mut Renderer, m: &Model| {
        r.submit_frame(size, 2.0, &Output::Pixels, |c| {
            draw_overlay(m, c, size);
            true
        })
        .unwrap()
    };
    assert!(send(&mut r, &m));
    let got = picture(r.presented(true).unwrap());
    let (mean, max, _) = common::compare(&got, &want, 24);
    assert!(mean == 0.0 && max == 0, "mean {mean:.3}, max {max}");
    assert!(!send(&mut r, &m), "an unchanged frame was sent");
    assert!(r.presented(true).unwrap().is_none());

    // A busy GPU may skip the intermediate frame.
    let mut a = model(true);
    a.disc_angle += 0.5;
    let mut b = model(true);
    b.disc_angle += 1.0;
    assert!(send(&mut r, &a));
    let sent_b = send(&mut r, &b);
    let mut last = r.presented(true).unwrap();
    if !sent_b {
        assert!(send(&mut r, &b), "the change made while busy was lost");
        last = r.presented(true).unwrap();
    }
    let want_b = frame(&mut waited, &b).expect("b");
    let (mean, max, _) = common::compare(&picture(last), &want_b, 24);
    assert!(mean == 0.0 && max == 0, "b: mean {mean:.3}, max {max}");
}

#[test]
fn a_batch_carries_a_frame_and_views_together() {
    let size = window_size();
    let m = model(false);
    let mut waited = common::renderer();
    let want = frame(&mut waited, &m).expect("a frame");

    let mut r = common::renderer();
    let mut batch = r.batch();
    assert!(batch
        .frame(size, 2.0, &Output::Pixels, |c| {
            draw_overlay(&m, c, size);
            true
        })
        .unwrap());
    batch.set_scale(2.0);
    let view = LayerSpec::new("view", Rect::new(0.0, 0.0, 30.0, 20.0));
    batch.layer(&view, &mut |c| c.fill(&Path::rect(Rect::new(0.0, 0.0, 30.0, 20.0)), FillRule::NonZero, &Paint::Solid(Color::rgb(0.0, 0.0, 1.0))));
    batch.submit().unwrap();
    let (views, scene) = r.collect_batch(true).unwrap();
    assert_eq!(views.len(), 1);
    let img = views[0].image.as_ref().unwrap();
    assert_eq!((img.width, img.height), (60, 40));
    assert_eq!(&img.pixels[..4], &[0, 0, 255, 255]);
    let Some(Presented::Pixels(got)) = scene else { panic!("no frame") };
    let (again, scene) = r.collect_batch(false).unwrap();
    assert!(again.is_empty() && scene.is_none());
    let (mean, max, _) = common::compare(&got, &want, 24);
    assert!(mean == 0.0 && max == 0, "mean {mean:.3}, max {max}");
}

#[test]
fn a_view_only_batch_keeps_an_undelivered_scene() {
    let mut r = common::renderer();
    let size = window_size();
    let m = model(true);
    assert!(r.submit_frame(size, 2.0, &Output::Pixels, |c| {
        draw_overlay(&m, c, size);
        true
    }).unwrap());
    // Finish the scene without taking its picture, as batch() can do on entry.
    assert!(r.collect(true).unwrap().is_empty());
    let view = LayerSpec::new("view", Rect::new(0.0, 0.0, 40.0, 40.0));
    assert!(send(&mut r, &[(&view, Color::rgb(1.0, 0.0, 0.0))]).0);
    let (views, scene) = r.collect_batch(true).unwrap();
    assert_eq!(views.len(), 1);
    assert_eq!(centre(views[0].image.as_ref().unwrap()), [255, 0, 0, 255]);
    assert!(matches!(scene, Some(Presented::Pixels(_))));
    let (views, scene) = r.collect_batch(false).unwrap();
    assert!(views.is_empty() && scene.is_none());
}

#[test]
fn solstice_moves_rigid_parts_without_repainting_them() {
    let mut r = common::renderer();
    let mut m = model(true);
    let size = window_size();
    let first = layers(&mut r, &m, size);
    m.arm_travel.x = overlay_core::turntable::stylus(0.38);
    m.disc_angle += 0.25;
    let moved = layers(&mut r, &m, size);
    // The carved upper rail occludes the hinge but leaves the parked beam and
    // headshell visible. The felt lining must always be underneath the pickup.
    let stack: Vec<_> = first.iter().map(|l| l.spec.id).filter(|id| id.starts_with("deck-")).collect();
    assert_eq!(stack, ["deck-drive", "deck-hub", "deck-cradle", "deck-arm", "deck-body", "deck-keybed"]);
    let top = first.iter().find(|l| l.spec.id == "deck-body").unwrap();
    let image = top.image.as_ref().unwrap();
    let bounds = top.spec.bounds;
    let alpha = |along: f64, out: f64| {
        let x = ((size.width / 2. + along - bounds.x) * 2.) as usize;
        let y = ((size.height / 2. - out - bounds.y) * 2.) as usize;
        image.pixels[(y * image.width as usize + x) * 4 + 3]
    };
    use overlay_core::turntable::{PIVOT, REACH};
    assert_eq!(alpha(PIVOT.along, PIVOT.out), 255);
    assert_eq!(alpha(PIVOT.along + REACH / 2., PIVOT.out), 0);
    assert_eq!(alpha(PIVOT.along + REACH, PIVOT.out), 0);
    for &id in &stack {
        let before = first.iter().find(|l| l.spec.id == id).unwrap();
        let after = moved.iter().find(|l| l.spec.id == id).unwrap();
        assert!(after.image.is_none(), "{id} repainted during motion");
        assert_eq!(before.spec.transform != after.spec.transform, matches!(id, "deck-arm" | "deck-hub"));
    }
    m.dock = overlay_core::Dock::Mounted;
    let wall = layers(&mut r, &m, size);
    let hardware: Vec<_> = wall.iter().map(|l| l.spec.id).filter(|id| id.starts_with("deck-")).collect();
    assert_eq!(hardware, stack);
    m.dock = overlay_core::Dock::Hidden;
    m.deck_presence.x = 0.;
    let hidden = layers(&mut r, &m, size);
    let ids: Vec<_> = hidden.iter().map(|l| l.spec.id).collect();
    assert!(ids.contains(&"record-base") && ids.contains(&"deck-arm"));
    assert!(!ids.contains(&"tab"));
    assert_eq!(ids.iter().filter(|id| id.starts_with("deck-")).count(), 1);
}

#[test]
fn vinyl_swaps_with_its_tab_without_ever_drawing_both() {
    let mut r = common::renderer();
    let mut m = model(true);
    let size = window_size();
    m.tab_side = overlay_core::Side::Right;
    m.tab_offset = 105.;
    for compact in [0., 0.25, 0.499, 0.5, 0.501, 0.75, 1., 0.6, 0.4, 0.] {
        m.stash.x = compact;
        let drawn = layers(&mut r, &m, size);
        let tab = drawn.iter().find(|layer| layer.spec.id == "tab");
        let player = drawn.iter().any(|layer| layer.spec.id == "disc" || layer.spec.id.starts_with("deck-"));
        assert_ne!(tab.is_some(), player, "expected exactly one visible state at {compact}");
        assert_eq!(tab.is_some(), compact >= 0.5);
        if let Some(tab) = tab {
            assert!((tab.spec.bounds.mid_x() - size.width / 2. - m.tab_offset).abs() < 0.001);
        }
    }
}

#[test]
fn compact_spin_reuses_the_panel_and_disc_pixels() {
    let mut r = common::renderer();
    let mut m = model(true);
    let size = window_size();
    m.stash.x = 0.99999;
    let first = layers(&mut r, &m, size);
    let disc = first.iter().find(|l| l.spec.id == "tab-disc").unwrap();
    m.disc_angle += 0.5;
    let next = layers(&mut r, &m, size);
    assert_eq!(next.len(), 2);
    assert!(next.iter().all(|l| l.image.is_none()));
    let spun = next.iter().find(|l| l.spec.id == "tab-disc").unwrap();
    assert_ne!(disc.spec.transform, spun.spec.transform);

    m.stash.x = 0.75;
    let fading = layers(&mut r, &m, size);
    assert_eq!(fading.len(), 1);
    assert_eq!(fading[0].spec.id, "tab");
    assert!(fading[0].image.is_some());
}

static TRIANGLE: &[u8] = &[
    3, 0, 0, 0,
    0x18, 0xfc, 0x18, 0xfc, 0x90, 1, 0, 0,
    0xe8, 3, 0x18, 0xfc, 0x90, 1, 0, 0,
    0, 0, 0xe8, 3, 0x90, 1, 0, 0,
    0, 0, 1, 0, 2, 0,
];

#[test]
fn indexed_layers_project_height_and_occlude_by_depth() {
    // A triangle at z=4. Translating along z changes visibility without
    // changing the cached paint. The red triangle is submitted first.
    let mut r = common::renderer();
    let mut render = |z: f64, tilt: f64| {
        let bounds = Rect::new(0., 0., 40., 40.);
        let result = r.frame(Size::new(40., 40.), 1., &Output::Pixels, |comp| {
            let meshes = comp.meshes().expect("GPU mesh compositor");
            for (id, height, color) in [("near", z, Color::rgb(1., 0., 0.)), ("far", -4., Color::rgb(0., 0., 1.))] {
                let transform = overlay_draw::Transform3D::translate(-20., -20., height)
                    .then(&overlay_draw::Transform3D::rotate(tilt, 0., 1., 0.))
                    .then(&overlay_draw::Transform3D::translate(20., 20., 0.));
                let spec = LayerSpec::new(id, bounds).key(0).transform(transform);
                meshes.mesh_layer(&spec, TRIANGLE, pt(20., 20.), 1., &mut |c| {
                    c.fill(&Path::rect(bounds), FillRule::NonZero, &Paint::Solid(color));
                });
            }
            true
        }).unwrap();
        let Some(Presented::Pixels(img)) = result else { panic!("expected changed frame") };
        img
    };
    assert!(centre(&render(0., 0.))[0] > 250);
    assert!(centre(&render(-8., 0.))[2] > 250);
    let tilted = render(8., std::f64::consts::FRAC_PI_4);
    assert!(centre(&tilted)[2] > 250);
    assert!(tilted.pixels[(20 * 40 + 28) * 4] > 250);
}

#[test]
fn failed_mesh_upload_repaints_on_retry_and_applies_opacity() {
    let mut r = common::renderer();
    let mut paints = 0;
    let mut render = |data: &'static [u8]| {
        r.frame(Size::new(40., 40.), 1., &Output::Pixels, |comp| {
            let bounds = Rect::new(0., 0., 40., 40.);
            let spec = LayerSpec::new("retry", bounds).key(1).opacity(0.5);
            comp.meshes().unwrap().mesh_layer(&spec, data, pt(20., 20.), 1., &mut |c| {
                paints += 1;
                c.fill(&Path::rect(bounds), FillRule::NonZero, &Paint::Solid(Color::WHITE));
            });
            true
        })
    };
    assert!(render(&[0]).is_err());
    let Some(Presented::Pixels(img)) = render(TRIANGLE).unwrap() else { panic!("missing retry frame") };
    assert_eq!(paints, 2);
    assert!(centre(&img).iter().all(|v| (126..=129).contains(v)));
}

#[test]
fn mesh_opacity_and_slice_length_survive_overlapping_faces() {
    // Same footprint at z=0 and z=4, far face first.
    static FACES: &[u8] = &[
        6, 0, 0, 0,
        0x18, 0xfc, 0x18, 0xfc, 0, 0, 0, 0,
        0xe8, 3, 0x18, 0xfc, 0, 0, 0, 0,
        0, 0, 0xe8, 3, 0, 0, 0, 0,
        0x18, 0xfc, 0x18, 0xfc, 0x90, 1, 0, 0,
        0xe8, 3, 0x18, 0xfc, 0x90, 1, 0, 0,
        0, 0, 0xe8, 3, 0x90, 1, 0, 0,
        0, 0, 1, 0, 2, 0, 3, 0, 4, 0, 5, 0,
    ];
    let mut r = common::renderer();
    let mut render = |data: &'static [u8]| {
        r.frame(Size::new(40., 40.), 1., &Output::Pixels, |comp| {
            let bounds = Rect::new(0., 0., 40., 40.);
            let spec = LayerSpec::new("faces", bounds).key(1).opacity(0.5);
            comp.meshes().unwrap().mesh_layer(&spec, data, pt(20., 20.), 1., &mut |c| {
                c.fill(&Path::rect(bounds), FillRule::NonZero, &Paint::Solid(Color::WHITE));
            });
            true
        })
    };
    let Some(Presented::Pixels(img)) = render(FACES).unwrap() else { panic!("missing mesh frame") };
    let alpha = centre(&img)[3];
    let invalid = render(&FACES[..FACES.len() - 1]).is_err();
    assert!((126..=129).contains(&alpha) && invalid, "alpha {alpha}, rejected truncated geometry {invalid}");
}

#[cfg(target_os = "macos")]
fn moving_deck(frame: usize) -> Model {
    let mut drift = model(true);
    drift.record = overlay_core::RecordState::MUSIC;
    drift.light = Lighting::default();
    drift.picture_disc = true;
    drift.arm_travel.x = overlay_core::turntable::stylus(0.38);
    drift.arm_lift.x = 0.;
    drift.knob.x = 0.66;
    drift.deck_angle.x = std::f64::consts::FRAC_PI_2;
    drift.t = frame as f64 / 60.;
    drift.disc_angle = overlay_core::Deck::OMEGA * drift.t;
    drift.tilt_x.x = 5. + 1.6 * (drift.t * 0.31).sin() + 0.9 * (drift.t * 0.73 + 1.3).sin();
    drift.tilt_y.x = 7. + 1.6 * (drift.t * 0.27 + 2.1).sin() + 0.9 * (drift.t * 0.61 + 0.4).sin();
    drift
}

#[cfg(target_os = "macos")]
fn surface_differences(first: &overlay_gpu::SurfaceFrame, expected: &Image) -> usize {
    use objc2_io_surface::IOSurfaceLockOptions;

    let s = first.surface();
    let mut pixels = vec![0; expected.pixels.len()];
    let region = first.region;
    // SAFETY: both submissions have finished and the surface remains locked for reading.
    unsafe {
        let flags = IOSurfaceLockOptions::ReadOnly;
        assert_eq!(s.lock(flags, std::ptr::null_mut()), 0);
        let ptr = s.base_address().as_ptr().cast::<u8>();
        for y in 0..s.height() {
            let row = std::slice::from_raw_parts(ptr.add(y * s.bytes_per_row()), s.width() * 4);
            let start = ((y + region.y as usize) * expected.width as usize + region.x as usize) * 4;
            for (out, &[b, g, r, a]) in pixels[start..].as_chunks_mut::<4>().0.iter_mut().zip(row.as_chunks::<4>().0) {
                out.copy_from_slice(&[r, g, b, a]);
            }
        }
        assert_eq!(s.unlock(flags, std::ptr::null_mut()), 0);
    }
    pixels.iter().zip(expected.pixels.iter()).filter(|(a, b)| a != b).count()
}

#[cfg(target_os = "macos")]
#[test]
fn kept_plane_gains_mips_when_it_shrinks_and_reuses_them_when_it_grows() {
    use overlay_draw::Transform3D;

    let mut live = common::renderer();
    let mut reference = common::renderer();
    let size = Size::new(256., 256.);
    let center = pt(128., 128.);
    let bounds = Rect::new(28., 28., 200., 200.);
    let mut paints = 0;
    for (scale, expected_paints) in [(1., 1), (0.95, 1), (0.05, 2), (1., 2)] {
        let spec = LayerSpec::new("pattern", bounds).key(1).transform(Transform3D::scale_about(center, scale));
        let draw = |r: &mut Renderer, output, count: &mut usize| {
            r.frame(size, 2., &output, |comp| {
                comp.layer(&spec, &mut |c| {
                    *count += 1;
                    for x in (28..228).step_by(2) {
                        let stripe = Path::rect(Rect::new(x as f64, 28., 1., 200.));
                        c.fill(&stripe, FillRule::NonZero, &Paint::Solid(Color::WHITE));
                    }
                });
                true
            }).unwrap()
        };
        let Some(Presented::Surface(actual)) = draw(&mut live, Output::Surface, &mut paints) else { panic!("missing surface") };
        let Some(Presented::Pixels(expected)) = draw(&mut reference, Output::Pixels, &mut 0) else { panic!("missing reference") };
        assert_eq!(paints, expected_paints);
        assert_eq!(surface_differences(&actual, &expected), 0, "scale {scale}");
    }
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "offscreen comparison of 900 frames over three complete turns"]
fn shared_surfaces_match_a_full_turn_at_each_scale() {
    // Keep reference textures out of the live layer cache.
    let mut reference = common::renderer();
    let mut live = common::renderer();
    let size = window_size();
    for scale in [1.375, 2., 3.1] {
        for frame in 0..300 {
            let m = moving_deck(frame);
            let draw = |renderer: &mut Renderer, output| {
                renderer.frame(size, scale, &output, |c| {
                    draw_overlay(&m, c, size);
                    true
                }).unwrap()
            };
            let Some(Presented::Pixels(expected)) = draw(&mut reference, Output::Pixels) else { panic!("missing reference") };
            let Some(Presented::Surface(actual)) = draw(&mut live, Output::Surface) else { panic!("missing shared surface") };
            assert_eq!(surface_differences(&actual, &expected), 0, "frame {frame} at {scale}x");
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn shared_surfaces_match_pixel_readback_and_are_not_reused_while_held() {
    let mut renderer = common::renderer();
    let size = window_size();
    let mut tilted = model(true);
    tilted.tilt_x.x = 35.;
    tilted.tilt_y.x = -17.;
    tilted.deck_angle.x = 0.;
    let mut reactive = model(true);
    reactive.scribble.x = 1.;
    reactive.hover_amount.x = 1.;
    reactive.lift.x = 0.75;
    reactive.analyzer.level = 0.84;
    reactive.analyzer.bass = 0.95;
    reactive.analyzer.onset = 1.;
    reactive.analyzer.wave = std::array::from_fn(|i| (i as f32 * 0.33).sin());
    reactive.analyzer.bands = std::array::from_fn(|i| (i as f32 * 0.7).cos().abs());
    let mut picture = model(true);
    picture.picture_disc = true;
    picture.scribble.x = 1.;
    picture.disc_angle = 1.72;
    picture.tilt_x.x = 6.3;
    picture.tilt_y.x = -4.2;
    picture.analyzer.level = 0.42;
    picture.analyzer.wave = std::array::from_fn(|i| (i as f32 * 0.71).cos());
    // Frame 229 of a 12 rpm turn. A separately compiled solid shader
    // rounded the green channel at (1230, 353) down by one on Apple M4.
    let drift = moving_deck(229);
    let mut tab = model(true);
    tab.dock = overlay_core::Dock::Compact;
    tab.stash.x = 1.;
    tab.tab_offset = 105.;
    for (mut m, scale) in [(model(true), 2.), (model(false), 2.), (reactive, 2.), (picture, 3.1), (drift, 3.1), (tilted, 1.375), (tab, 1.5)] {
        let draw = |r: &mut Renderer, m: &Model, output| {
            r.frame(size, scale, &output, |c| {
                draw_overlay(m, c, size);
                true
            }).unwrap()
        };
        let Some(Presented::Pixels(expected)) = draw(&mut renderer, &m, Output::Pixels) else { panic!("missing reference") };
        let Some(Presented::Surface(first)) = draw(&mut renderer, &m, Output::Surface) else { panic!("missing shared surface") };
        let s = first.surface();
        assert!(s.is_in_use());
        assert!(s.width() < expected.width as usize);
        assert!(draw(&mut renderer, &m, Output::Surface).is_none());
        m.disc_angle += 0.1;
        m.tilt_x.x += 0.1;
        let Some(Presented::Surface(next)) = draw(&mut renderer, &m, Output::Surface) else { panic!("missing second frame") };
        assert_ne!(s.id(), next.surface().id());

        // Read the first frame after drawing its replacement. The lease protects the
        // IOSurface even after the renderer has released the hidden window's targets.
        renderer.release_scene();
        assert_eq!(surface_differences(&first, &expected), 0, "vinyl {} at {scale}x, {:?}", m.vinyl, first.region);
        assert!(draw(&mut renderer, &m, Output::Surface).is_some());
    }
}

#[cfg(target_os = "macos")]
#[test]
fn hiding_discards_an_in_flight_scene_and_reopening_redraws_it() {
    let mut renderer = common::renderer();
    let size = window_size();
    let m = model(true);
    let scene = |c: &mut dyn Compositor| {
        draw_overlay(&m, c, size);
        true
    };
    assert!(renderer.submit_frame(size, 2., &Output::Surface, scene).unwrap());
    renderer.release_scene();
    assert!(renderer.presented(true).unwrap().is_none());
    assert!(matches!(renderer.frame(size, 2., &Output::Surface, scene).unwrap(), Some(Presented::Surface(_))));
}

#[cfg(target_os = "macos")]
#[test]
fn fence_notification_allows_blocking_and_nonblocking_collection_and_reuse() {
    use std::sync::OnceLock;
    use std::sync::mpsc::{channel, Sender};
    use std::time::Duration;

    static READY: OnceLock<Sender<()>> = OnceLock::new();
    let (tx, rx) = channel();
    READY.set(tx).unwrap();
    let wake = || READY.get().unwrap().send(()).unwrap();
    let mut renderer = common::renderer();
    let size = window_size();
    let mut m = model(true);
    assert!(!renderer.notify_when_ready(wake));
    for wait in [false, true, false] {
        m.disc_angle += 0.1;
        assert!(renderer.submit_frame(size, 2., &Output::Surface, |c| {
            draw_overlay(&m, c, size);
            true
        }).unwrap());
        assert!(renderer.notify_when_ready(wake));
        assert!(renderer.notify_when_ready(wake));
        if !wait {
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        assert!(matches!(renderer.presented(wait).unwrap(), Some(Presented::Surface(_))));
        if wait {
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        assert!(!renderer.busy());
        assert!(rx.try_recv().is_err());
    }
}

#[test]
fn nested_snapshot_can_sample_a_pending_upload_before_the_outer_frame() {
    let mut renderer = common::renderer();
    // Odd dimensions exercise tightly packed rows. Minification needs the mip
    // chain both inside the snapshot and later in the original submission.
    let pixels = (0..67 * 53).flat_map(|i| {
        let x = (i % 67) as u8;
        let y = (i / 67) as u8;
        [x * 3, y * 4, if (x ^ y) & 1 == 0 { 255 } else { 0 }, 255]
    }).collect();
    let src = Image::from_premultiplied(67, 53, pixels);
    let rect = Rect::new(0., 0., 13., 9.);
    let mut nested = None;
    let outer = renderer.render_image(13., 9., 1., |canvas| {
        canvas.draw_image(&src, rect);
        nested = canvas.snapshot(13., 9., &mut |inner| inner.draw_image(&src, rect));
    }).unwrap();
    let nested = nested.expect("nested snapshot");
    assert_eq!(nested.pixels, outer.pixels);
    // Odd mip extents need not filter a checkerboard to exactly half grey.
    // Compare with an independent upload without any nested submission.
    let reference = common::renderer().render_image(13., 9., 1., |canvas| canvas.draw_image(&src, rect)).unwrap();
    assert_eq!(outer.pixels, reference.pixels);
    let [r, g, _, a] = centre(&reference);
    assert!(r.abs_diff(99) <= 3 && g.abs_diff(104) <= 4 && a == 255);
}

#[test]
fn the_flat_key_row_repaints_only_when_its_keys_change_or_turn() {
    let mut r = common::renderer();
    let mut m = model(true);
    let size = window_size();
    let bed = |drawn: Vec<DrawnLayer>| drawn.into_iter().find(|l| l.spec.id == "deck-keybed").unwrap();
    let first = bed(layers(&mut r, &m, size));
    assert!(first.image.is_some());
    assert!(bed(layers(&mut r, &m, size)).image.is_none());
    // The legends turn against the cabinet to stay upright, so a turned deck repaints its row.
    m.deck_angle.x += 0.3;
    assert!(bed(layers(&mut r, &m, size)).image.is_some());
    m.deck_angle.x -= 0.3;
    layers(&mut r, &m, size);
    m.pressed_deck_button = Some(1);
    let held = bed(layers(&mut r, &m, size));
    assert!(held.image.is_some_and(|i| i.pixels != first.image.unwrap().pixels), "a held key looks the same");
}
