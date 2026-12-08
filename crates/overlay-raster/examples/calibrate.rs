//! Draws a calibration sheet: `cargo run -p overlay-raster --example calibrate -- out.png`.
use overlay_core::geom::{pt, Rect};
use overlay_draw::scene::cover;
use overlay_draw::*;

fn main() {
    let out = std::env::args().nth(1).unwrap_or("/tmp/calibrate.png".into());
    overlay_raster::render_png(&out, 400.0, 300.0, 2.0, |c| {
        c.fill(&Path::rect(Rect::new(0.0, 0.0, 400.0, 300.0)), FillRule::NonZero, &Paint::Solid(Color::WHITE));
        // Conic: red at angle 0 (right), then going clockwise on screen should reach green at the bottom.
        let stops = vec![stop(0.0, Color::rgb(1.0, 0.0, 0.0)), stop(0.25, Color::rgb(0.0, 1.0, 0.0)), stop(0.5, Color::rgb(0.0, 0.0, 1.0)), stop(1.0, Color::rgb(1.0, 0.0, 0.0))];
        c.fill(&Path::circle(pt(60.0, 60.0), 50.0), FillRule::NonZero, &Paint::Conic { center: pt(60.0, 60.0), angle: 0.0, stops });
        // Linear top (red) to bottom (blue).
        c.fill(&Path::rect(Rect::new(130.0, 10.0, 40.0, 100.0)), FillRule::NonZero, &Paint::Linear { start: pt(150.0, 10.0), end: pt(150.0, 110.0), stops: even_stops(&[Color::rgb(1.0,0.0,0.0), Color::rgb(0.0,0.0,1.0)]) });
        // Blur: a black disc blurred 9pt next to a sharp one.
        c.fill_blurred(&Path::circle(pt(230.0, 60.0), 30.0), Color::BLACK.opacity(0.6), 9.0);
        c.stroke(&Path::circle(pt(230.0, 60.0), 30.0), &StrokeStyle::new(1.0), &Paint::Solid(Color::rgb(1.0, 0.0, 0.0)));
        // Ring with even-odd and a dash.
        c.fill(&Path::ring(pt(330.0, 60.0), 40.0, 0.5), FillRule::EvenOdd, &Paint::Solid(Color::hex(0x4834F3)));
        let mut s = StrokeStyle::round(3.0); s.dash = Some((vec![6.0, 6.0], 0.0));
        c.stroke(&Path::circle(pt(330.0, 60.0), 46.0), &s, &Paint::Solid(Color::BLACK));
        // Text: baseline at y = 160; system bold, rounded mono, hand, and Japanese fallback.
        let f = Font::system(18.0, 700);
        let m = c.measure_text("Nothing playing", &f);
        c.fill(&Path::rect(Rect::new(10.0, 160.0 - m.ascent, m.width, m.ascent + m.descent)), FillRule::NonZero, &Paint::Solid(Color::rgb(1.0, 1.0, 0.6)));
        c.draw_text("Nothing playing", &f, pt(10.0, 160.0), Color::BLACK);
        c.draw_text("3:07 -1:11", &Font::rounded(14.0, 500).mono_digits(), pt(200.0, 160.0), Color::BLACK);
        c.draw_text("Scribble halo ✓", &Font::hand(20.0), pt(10.0, 195.0), Color::BLACK);
        c.draw_text("夜に駆ける", &Font::system(16.0, 600), pt(200.0, 195.0), Color::BLACK);
        // Default cover (yellow top right, violet bottom right) clipped round, with grain; then a shadowed tab.
        c.save();
        c.clip(&Path::circle(pt(60.0, 250.0), 40.0), FillRule::NonZero);
        cover::draw_cover(c, &overlay_core::TrackInfo::new("", "", None), Rect::new(20.0, 210.0, 80.0, 80.0), true);
        c.restore();
        c.save();
        c.set_shadow(Some(Shadow { offset: (0.0, 4.0), blur: 6.0, color: Color::BLACK.opacity(0.4) }));
        c.fill(&Path::rounded_rect(Rect::new(130.0, 215.0, 60.0, 60.0), 12.0, true), FillRule::NonZero, &Paint::Solid(Color::white(0.97, 1.0)));
        c.restore();
        // Layer with alpha 0.5 holding two overlapping squares: the overlap must not get darker.
        c.begin_layer(0.5, BlendMode::Normal);
        c.fill(&Path::rect(Rect::new(220.0, 220.0, 40.0, 40.0)), FillRule::NonZero, &Paint::Solid(Color::BLACK));
        c.fill(&Path::rect(Rect::new(240.0, 240.0, 40.0, 40.0)), FillRule::NonZero, &Paint::Solid(Color::BLACK));
        c.end_layer();
        // Plus-lighter: two 50% grey squares add to near white.
        c.fill(&Path::rect(Rect::new(310.0, 220.0, 70.0, 60.0)), FillRule::NonZero, &Paint::Solid(Color::white(0.0, 1.0)));
        c.save(); c.set_blend_mode(BlendMode::PlusLighter);
        c.fill(&Path::rect(Rect::new(320.0, 230.0, 30.0, 40.0)), FillRule::NonZero, &Paint::Solid(Color::white(0.5, 1.0)));
        c.fill(&Path::rect(Rect::new(335.0, 230.0, 30.0, 40.0)), FillRule::NonZero, &Paint::Solid(Color::white(0.5, 1.0)));
        c.restore();
    }).unwrap();
    println!("wrote {out}");
}
