//! The drawing cases the GPU renderer is checked against, one feature at a time. Their reference pictures
//! in `tests/reference/` were drawn by the CPU renderer the GPU one replaced, which followed the same
//! semantics with exact-area coverage (text uses the bundled hand font, which is the same on every system).

#![allow(dead_code)]

use std::rc::Rc;

use overlay_core::geom::{pt, Rect};
use overlay_draw::{even_stops, BlendMode, Canvas, Color, CustomPaint, FillRule, Font, Image, Paint, Path, Shadow, SpanShader, StrokeStyle};

pub const W: f64 = 120.0;
pub const H: f64 = 90.0;
pub const SCALE: f64 = 2.0;

pub type Draw = Box<dyn Fn(&mut dyn Canvas)>;

pub struct Case {
    pub name: String,
    /// The mean difference allowed, in 8-bit levels.
    pub mean_limit: f64,
    pub draw: Draw,
}

pub fn cases() -> Vec<Case> {
    let mut cases = Vec::new();
    let mut add = |name: &str, mean_limit: f64, draw: Draw| cases.push(Case { name: name.into(), mean_limit, draw });
    add(
        "fill",
        0.3,
        Box::new(move |c: &mut dyn Canvas| {
            c.fill(&Path::circle(pt(40.0, 45.0), 30.0), FillRule::NonZero, &Paint::Solid(Color::rgb(0.9, 0.3, 0.1)));
            c.fill(&Path::rounded_rect(Rect::new(60.0, 20.0, 50.0, 50.0), 12.0, true), FillRule::NonZero, &Paint::Solid(Color::rgba(0.1, 0.4, 0.9, 0.6)));
        }),
    );
    add(
        "even-odd",
        0.3,
        Box::new(move |c: &mut dyn Canvas| {
            c.fill(&Path::ring(pt(60.0, 45.0), 40.0, 0.5), FillRule::EvenOdd, &Paint::Solid(Color::BLACK));
        }),
    );
    add(
        "stroke",
        0.4,
        Box::new(move |c: &mut dyn Canvas| {
            let mut p = Path::new();
            p.move_to(pt(10.0, 80.0)).curve_to(pt(30.0, 0.0), pt(90.0, 100.0), pt(110.0, 10.0));
            c.stroke(&p, &StrokeStyle::round(3.0), &Paint::Solid(Color::rgb(0.2, 0.2, 0.2)));
            c.stroke(&Path::circle(pt(60.0, 45.0), 30.0), &StrokeStyle::new(0.5), &Paint::Solid(Color::BLACK));
        }),
    );
    add(
        "linear",
        0.6,
        Box::new(move |c: &mut dyn Canvas| {
            let paint =
                Paint::Linear { start: pt(10.0, 10.0), end: pt(110.0, 80.0), stops: even_stops(&[Color::rgb(1.0, 0.8, 0.0), Color::rgba(0.0, 0.2, 1.0, 0.4)]) };
            c.fill(&Path::rect(Rect::new(5.0, 5.0, 110.0, 80.0)), FillRule::NonZero, &paint);
        }),
    );
    add(
        "radial",
        0.6,
        Box::new(move |c: &mut dyn Canvas| {
            let paint = Paint::Radial {
                center: pt(60.0, 45.0),
                start_radius: 5.0,
                end_radius: 40.0,
                stops: even_stops(&[Color::WHITE, Color::rgb(0.3, 0.0, 0.4), Color::BLACK]),
            };
            c.fill(&Path::circle(pt(60.0, 45.0), 42.0), FillRule::NonZero, &paint);
        }),
    );
    add(
        "conic",
        0.8,
        Box::new(move |c: &mut dyn Canvas| {
            let paint = Paint::Conic {
                center: pt(60.0, 45.0),
                angle: 0.7,
                stops: even_stops(&[Color::rgb(1.0, 0.0, 0.0), Color::rgb(0.0, 1.0, 0.0), Color::rgb(0.0, 0.0, 1.0), Color::rgb(1.0, 0.0, 0.0)]),
            };
            c.fill(&Path::circle(pt(60.0, 45.0), 40.0), FillRule::NonZero, &paint);
        }),
    );
    add(
        "clip",
        0.4,
        Box::new(move |c: &mut dyn Canvas| {
            c.save();
            c.clip(&Path::circle(pt(60.0, 45.0), 30.0), FillRule::NonZero);
            c.fill(&Path::rect(Rect::new(0.0, 0.0, 80.0, 90.0)), FillRule::NonZero, &Paint::Solid(Color::rgb(0.0, 0.5, 0.3)));
            c.clip(&Path::rect(Rect::new(40.3, 10.0, 60.0, 50.0)), FillRule::NonZero);
            c.fill(&Path::rect(Rect::new(0.0, 0.0, 120.0, 90.0)), FillRule::NonZero, &Paint::Solid(Color::rgba(1.0, 1.0, 0.0, 0.7)));
            c.restore();
        }),
    );
    add(
        "clip-out",
        0.4,
        Box::new(move |c: &mut dyn Canvas| {
            c.save();
            c.clip_out(&Path::circle(pt(60.0, 45.0), 20.0), FillRule::EvenOdd);
            c.fill(&Path::circle(pt(60.0, 45.0), 40.0), FillRule::NonZero, &Paint::Solid(Color::BLACK));
            c.restore();
        }),
    );
    add(
        "layer",
        0.4,
        Box::new(move |c: &mut dyn Canvas| {
            c.begin_layer(0.5, BlendMode::Normal);
            c.fill(&Path::circle(pt(50.0, 45.0), 30.0), FillRule::NonZero, &Paint::Solid(Color::rgb(1.0, 0.0, 0.0)));
            c.fill(&Path::circle(pt(70.0, 45.0), 30.0), FillRule::NonZero, &Paint::Solid(Color::rgb(0.0, 0.0, 1.0)));
            c.end_layer();
        }),
    );
    for (name, mode) in [
        ("screen", BlendMode::Screen),
        ("multiply", BlendMode::Multiply),
        ("plus", BlendMode::PlusLighter),
        ("dest-in", BlendMode::DestinationIn),
        ("dest-out", BlendMode::DestinationOut),
        ("source-atop", BlendMode::SourceAtop),
    ] {
        add(
            name,
            0.5,
            Box::new(move |c: &mut dyn Canvas| {
                c.fill(&Path::rect(Rect::new(10.0, 10.0, 70.0, 60.0)), FillRule::NonZero, &Paint::Solid(Color::rgba(0.2, 0.6, 0.9, 0.8)));
                c.save();
                c.set_blend_mode(mode);
                c.fill(&Path::circle(pt(70.0, 50.0), 30.0), FillRule::NonZero, &Paint::Solid(Color::rgba(0.9, 0.5, 0.1, 0.7)));
                c.restore();
            }),
        );
    }
    add(
        "blur",
        0.6,
        Box::new(move |c: &mut dyn Canvas| {
            c.fill_blurred(&Path::ellipse(Rect::new(20.0, 20.0, 80.0, 50.0)), Color::rgba(0.0, 0.0, 0.1, 0.8), 4.0);
            c.fill_blurred(&Path::circle(pt(30.0, 30.0), 8.0), Color::WHITE, 1.2);
        }),
    );
    add(
        "blur-in-clip",
        0.6,
        Box::new(move |c: &mut dyn Canvas| {
            c.fill(&Path::circle(pt(60.0, 45.0), 35.0), FillRule::NonZero, &Paint::Solid(Color::rgb(0.9, 0.8, 0.3)));
            c.save();
            c.clip(&Path::circle(pt(60.0, 45.0), 35.0), FillRule::NonZero);
            let mut ring = Path::circle(pt(60.0, 45.0), 35.0);
            ring.add_circle(pt(60.0, 45.0), 32.5);
            c.fill_blurred(&ring, Color::rgba(0.0, 0.0, 0.0, 0.5), 1.2);
            c.restore();
        }),
    );
    add(
        "shadow",
        0.6,
        Box::new(move |c: &mut dyn Canvas| {
            c.save();
            c.set_shadow(Some(Shadow { offset: (2.0, 3.0), blur: 6.0, color: Color::rgba(0.0, 0.0, 0.0, 0.5) }));
            c.fill(&Path::rounded_rect(Rect::new(30.0, 20.0, 60.0, 40.0), 8.0, false), FillRule::NonZero, &Paint::Solid(Color::WHITE));
            c.restore();
        }),
    );
    add(
        "cached",
        0.4,
        Box::new(move |c: &mut dyn Canvas| {
            for (i, x) in [20.0, 50.25, 80.5].into_iter().enumerate() {
                c.save();
                c.translate(x, 30.0 + i as f64 * 10.0);
                c.cached(42, Rect::new(-12.0, -12.0, 24.0, 24.0), &mut |c| {
                    c.fill(&Path::circle(pt(0.0, 0.0), 10.0), FillRule::NonZero, &Paint::Solid(Color::rgb(0.5, 0.1, 0.6)));
                    c.stroke(&Path::circle(pt(0.0, 0.0), 10.0), &StrokeStyle::new(1.0), &Paint::Solid(Color::WHITE));
                });
                c.restore();
            }
        }),
    );
    add(
        "image",
        1.0,
        Box::new(move |c: &mut dyn Canvas| {
            let (w, h) = (64u32, 48u32);
            let mut px = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h {
                for x in 0..w {
                    let a = if (x / 8 + y / 8) % 2 == 0 { 255 } else { 160 };
                    let k = |v: u32| (v * a / 255) as u8;
                    px.extend_from_slice(&[k(x * 4), k(y * 5), k(128), a as u8]);
                }
            }
            let img = Image::from_premultiplied(w, h, px);
            c.draw_image(&img, Rect::new(10.0, 10.0, 96.0, 72.0));
        }),
    );
    add(
        "text",
        0.6,
        Box::new(move |c: &mut dyn Canvas| {
            c.draw_text("Nothing Playing 33⅓", &Font::hand(15.0), pt(6.0, 30.0), Color::BLACK);
            c.draw_text("Side A", &Font::hand(18.0), pt(10.0, 70.0), Color::rgb(0.6, 0.1, 0.1));
        }),
    );
    add(
        "transform",
        0.4,
        Box::new(move |c: &mut dyn Canvas| {
            c.translate(60.0, 45.0);
            c.rotate(0.4);
            c.scale(1.3, 0.8);
            c.fill(&Path::rect(Rect::new(-30.0, -20.0, 60.0, 40.0)), FillRule::NonZero, &Paint::Solid(Color::rgb(0.1, 0.1, 0.1)));
        }),
    );

    /// A shader with no GPU program: the GPU renderer shades it on the CPU and draws the result.
    struct Stripes;
    impl SpanShader for Stripes {
        fn shade(&self, start: overlay_core::geom::Point, step: (f64, f64), out: &mut [[f32; 4]]) {
            for (i, o) in out.iter_mut().enumerate() {
                let x = start.x + step.0 * i as f64;
                let v = if (x / 6.0).floor() as i64 % 2 == 0 { 0.9 } else { 0.2 };
                *o = [v as f32, 0.3, 0.3, 1.0];
            }
        }
    }
    add(
        "custom",
        0.6,
        Box::new(move |c: &mut dyn Canvas| {
            c.fill(&Path::circle(pt(60.0, 45.0), 35.0), FillRule::NonZero, &Paint::Custom(CustomPaint(Rc::new(Stripes))));
        }),
    );
    cases
}
