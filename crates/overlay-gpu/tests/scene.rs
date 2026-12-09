//! The whole overlay through the GPU renderer: it must look like the reference pictures, and a frame
//! that changes nothing must produce no picture (so an idle overlay costs the desktop nothing).

mod common;

use std::rc::Rc;

use overlay_core::platform::window_size;
use overlay_core::{Model, NullMedia, SilentAudio, Vector};
use overlay_draw::scene::draw_overlay;
use overlay_draw::Image;
use overlay_gpu::{Output, Presented, Renderer};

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
fn the_overlay_matches_the_reference_and_idles() {
    let mut r = common::renderer();
    for vinyl in [true, false] {
        let m = model(vinyl);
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

/// For a system that composites the layers itself: each layer's pixels, drawn in one batch, are what
/// `render_image` draws for it on its own, and a frame that changes nothing hands back no pixels at all.
#[test]
fn layers_are_handed_over_once_and_match() {
    let mut r = common::renderer();
    let m = model(true);
    let size = window_size();
    let first = r.layers(2.0, |c| draw_overlay(&m, c, size)).expect("layers");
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
    let again = r.layers(2.0, |c| draw_overlay(&m, c, size)).expect("layers");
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

/// A batch is submitted without waiting. While it is on the GPU a new batch draws nothing, and what changed
/// meanwhile is drawn by the first batch after it; pixels are handed over once, whoever finished the work.
#[test]
fn batches_run_without_waiting_and_lose_nothing() {
    use overlay_core::geom::Rect;
    use overlay_draw::{Canvas, Color, Compositor, FillRule, LayerSpec, Paint, Path};
    let mut r = common::renderer();
    let dot = |c: &mut dyn Canvas, color: Color| c.fill(&Path::circle(overlay_core::geom::pt(20.0, 20.0), 15.0), FillRule::NonZero, &Paint::Solid(color));
    let spec = |id| LayerSpec::new(id, Rect::new(0.0, 0.0, 40.0, 40.0));
    let a = spec("a");
    let b = spec("b");

    // Both drawn, and submitted: nothing is waited for.
    let mut batch = r.batch();
    batch.set_scale(2.0);
    assert!(batch.drawing());
    batch.layer(&a, &mut |c| dot(c, Color::rgb(1.0, 0.0, 0.0)));
    batch.layer(&b, &mut |c| dot(c, Color::rgb(0.0, 0.0, 1.0)));
    assert_eq!(batch.submit().unwrap().len(), 2);

    // Straight away, while it may still be on the GPU: "a" changes. If the GPU is still busy, nothing is
    // drawn now; either way the change must come through.
    let mut batch = r.batch();
    batch.set_scale(2.0);
    let drew = batch.drawing();
    batch.layer(&a, &mut |c| dot(c, Color::rgb(0.0, 1.0, 0.0)));
    batch.layer(&b, &mut |c| dot(c, Color::rgb(0.0, 0.0, 1.0)));
    batch.submit().unwrap();
    let mut got: Vec<(&str, [u8; 4])> = Vec::new();
    let centre = |img: &overlay_draw::Image| {
        let i = ((img.height / 2 * img.width + img.width / 2) * 4) as usize;
        [img.pixels[i], img.pixels[i + 1], img.pixels[i + 2], img.pixels[i + 3]]
    };
    for d in r.collect(true).unwrap() {
        got.push((d.spec.id, centre(d.image.as_ref().unwrap())));
    }
    if !drew {
        // The change waits for the next batch, which now has the GPU to itself.
        let mut batch = r.batch();
        batch.set_scale(2.0);
        assert!(batch.drawing());
        batch.layer(&a, &mut |c| dot(c, Color::rgb(0.0, 1.0, 0.0)));
        batch.layer(&b, &mut |c| dot(c, Color::rgb(0.0, 0.0, 1.0)));
        batch.submit().unwrap();
        for d in r.collect(true).unwrap() {
            got.push((d.spec.id, centre(d.image.as_ref().unwrap())));
        }
    }
    // "b" drawn once; "a" last handed over green.
    assert_eq!(got.iter().filter(|(id, _)| *id == "b").count(), 1, "{got:?}");
    assert_eq!(got.iter().rev().find(|(id, _)| *id == "a").unwrap().1, [0, 255, 0, 255], "{got:?}");

    // A batch with only "a" keeps "b": asked for again unchanged, it isn't drawn.
    let mut batch = r.batch();
    batch.set_scale(2.0);
    batch.layer(&a, &mut |c| dot(c, Color::rgb(0.0, 1.0, 0.0)));
    batch.submit().unwrap();
    let mut batch = r.batch();
    batch.set_scale(2.0);
    batch.layer(&b, &mut |c| dot(c, Color::rgb(0.0, 0.0, 1.0)));
    batch.submit().unwrap();
    assert!(r.collect(true).unwrap().is_empty(), "unchanged layers were drawn again");

    // Something else using the renderer finishes a batch in flight; its pixels still come through.
    let mut batch = r.batch();
    batch.set_scale(2.0);
    batch.layer(&a, &mut |c| dot(c, Color::rgb(1.0, 1.0, 1.0)));
    batch.submit().unwrap();
    r.render_image(10.0, 10.0, 1.0, |c| dot(c, Color::BLACK)).unwrap();
    let after = r.collect(false).unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(centre(after[0].image.as_ref().unwrap()), [255, 255, 255, 255]);
}
