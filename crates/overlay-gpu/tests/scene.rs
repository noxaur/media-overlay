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
    // The model lights the record from the real sky, here and now, so the picture would depend on when and
    // where the test runs. Pin it to when the references were made: night in Oslo (any night looks alike).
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
        // The reference flattened tilted layers where the GPU places them with true perspective, so edges
        // move a little, and the label's text is set in whatever the system font is; on average the
        // pictures agree to well under one level.
        assert!(mean < 1.0, "vinyl {vinyl}: mean difference {mean:.3}");
        assert!(frame(&mut r, &m).is_none(), "vinyl {vinyl}: an unchanged frame produced a picture");
    }
}

/// Draws the overlay's layers in one batch at 2x and waits: every visible layer in order, with pixels for
/// those that changed.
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

/// For a system that composites the layers itself: each layer's pixels, drawn in one batch, are what
/// `render_image` draws for it on its own, and a frame that changes nothing hands back no pixels at all.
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

/// Draws one layer of a scene with `render_image`, the way a layer's contents are drawn.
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

/// Sends a batch of these layers, each a dot of its colour, at 2x. Returns whether the batch could draw (the GPU
/// was free) and how many layers it handed over.
fn send(r: &mut Renderer, layers: &[(&LayerSpec, Color)]) -> (bool, usize) {
    let mut batch = r.batch();
    batch.set_scale(2.0);
    let drew = batch.drawing();
    for (spec, color) in layers {
        batch.layer(spec, &mut |c| c.fill(&Path::circle(pt(20.0, 20.0), 15.0), FillRule::NonZero, &Paint::Solid(*color)));
    }
    (drew, batch.submit().unwrap().len())
}

/// The middle pixel of a layer's picture.
fn centre(img: &Image) -> [u8; 4] {
    let i = ((img.height / 2 * img.width + img.width / 2) * 4) as usize;
    [img.pixels[i], img.pixels[i + 1], img.pixels[i + 2], img.pixels[i + 3]]
}

/// A batch is submitted without waiting. While it is on the GPU a new batch draws nothing, and what changed
/// meanwhile is drawn by the first batch after it; pixels are handed over once, whoever finished the work.
#[test]
fn batches_run_without_waiting_and_lose_nothing() {
    let mut r = common::renderer();
    let spec = |id| LayerSpec::new(id, Rect::new(0.0, 0.0, 40.0, 40.0));
    let (a, b) = (spec("a"), spec("b"));
    let (red, green, blue, white) = (Color::rgb(1.0, 0.0, 0.0), Color::rgb(0.0, 1.0, 0.0), Color::rgb(0.0, 0.0, 1.0), Color::WHITE);

    // Both drawn, and submitted: nothing is waited for.
    assert_eq!(send(&mut r, &[(&a, red), (&b, blue)]), (true, 2));

    // Straight away, while it may still be on the GPU: "a" changes. If the GPU is still busy, nothing is
    // drawn now; either way the change must come through.
    let (drew, _) = send(&mut r, &[(&a, green), (&b, blue)]);
    let mut got: Vec<(&str, [u8; 4])> = Vec::new();
    let mut collect = |r: &mut Renderer| {
        for d in r.collect(true).unwrap() {
            got.push((d.spec.id, centre(d.image.as_ref().unwrap())));
        }
    };
    collect(&mut r);
    if !drew {
        // The change waits for the next batch, which now has the GPU to itself.
        assert!(send(&mut r, &[(&a, green), (&b, blue)]).0);
        collect(&mut r);
    }
    // "b" drawn once; "a" last handed over green.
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

/// Frames sent without waiting come out as the waited-for ones do; a frame that changes nothing isn't
/// sent; and a change made while the GPU is still busy comes through with the next frame sent.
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

    // Changed twice in a row: the second may find the GPU busy and not be sent, but once the GPU is free
    // the latest scene is what is drawn.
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

/// A composited frame and a view's layer can go in one batch: both come out, as they do on their own.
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
    let views = r.collect(true).unwrap();
    assert_eq!(views.len(), 1);
    let img = views[0].image.as_ref().unwrap();
    assert_eq!((img.width, img.height), (60, 40));
    assert_eq!(&img.pixels[..4], &[0, 0, 255, 255]);
    let Some(Presented::Pixels(got)) = r.presented(false).unwrap() else { panic!("no frame") };
    let (mean, max, _) = common::compare(&got, &want, 24);
    assert!(mean == 0.0 && max == 0, "mean {mean:.3}, max {max}");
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

#[test]
fn the_flat_key_row_repaints_only_when_its_keys_change() {
    let mut r = common::renderer();
    let mut m = model(true);
    let size = window_size();
    let bed = |drawn: Vec<DrawnLayer>| drawn.into_iter().find(|l| l.spec.id == "deck-keybed").unwrap();
    let first = bed(layers(&mut r, &m, size));
    assert!(first.image.is_some());
    // Previous and Next trade slots when reading order flips, and each slot's arrow still points outward.
    for quarter in [1, 0, 3, 2] {
        m.deck_angle.x = quarter as f64 * std::f64::consts::FRAC_PI_2;
        let again = bed(layers(&mut r, &m, size));
        if let Some(image) = again.image {
            assert!(image.pixels == first.image.as_ref().unwrap().pixels, "quarter {quarter}");
        }
    }
    m.pressed_deck_button = Some(1);
    let held = bed(layers(&mut r, &m, size));
    assert!(held.image.is_some_and(|i| i.pixels != first.image.unwrap().pixels), "a held key looks the same");
}
