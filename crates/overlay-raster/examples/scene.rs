//! Renders the overlay for a few model states: `cargo run -p overlay-raster --example scene -- /tmp/mo-scene`.
use overlay_core::geom::{pt, Rect, Size};
use overlay_core::{metrics, Dock, Model, Spring, TrackInfo};
use overlay_draw::icon::draw_app_icon;
use overlay_draw::scene::draw_overlay;
use overlay_draw::*;

const W: f64 = metrics::WINDOW_WIDTH;
const H: f64 = metrics::WINDOW_HEIGHT;

/// A desktop-ish backdrop, so translucent parts have something to show through.
fn backdrop(c: &mut dyn Canvas, dark: bool) {
    let (a, b) = if dark { (Color::rgb(0.05, 0.05, 0.08), Color::rgb(0.16, 0.12, 0.22)) } else { (Color::rgb(0.90, 0.91, 0.93), Color::rgb(0.74, 0.80, 0.90)) };
    c.fill(&Path::rect(Rect::new(0.0, 0.0, W, H)), FillRule::NonZero, &Paint::Linear { start: pt(0.0, 0.0), end: pt(W, H), stops: even_stops(&[a, b]) });
    for i in 0..6 {
        let x = 20.0 + i as f64 * 120.0;
        c.fill(&Path::rounded_rect(Rect::new(x, 40.0, 90.0, 60.0), 8.0, true), FillRule::NonZero, &Paint::Solid(if dark { Color::white(0.3, 0.35) } else { Color::white(0.2, 0.18) }));
    }
}

fn model(dark: bool) -> Model {
    let mut m = Model::default();
    m.vinyl = false;
    m.dark = dark;
    m.info = TrackInfo::new("Interstellar", "Hans Zimmer", None);
    m.disc_angle = 0.6;
    m
}

fn loud(m: &mut Model) {
    for (i, b) in m.analyzer.bands.iter_mut().enumerate() {
        let x = i as f32 / 40.0;
        *b = (0.85 - 0.6 * x + 0.25 * (i as f32 * 1.3).sin()).clamp(0.05, 1.0);
    }
    for (i, w) in m.analyzer.wave.iter_mut().enumerate() {
        *w = (i as f32 * 0.55).sin() * 0.7 * ((i as f32 * 0.07).cos());
    }
    m.analyzer.level = 0.8;
    m.analyzer.bass = 0.9;
    m.analyzer.onset = 0.5;
    m.t = 12.3;
}

fn snap(dir: &str, name: &str, m: &Model) {
    let path = format!("{dir}/{name}.png");
    overlay_raster::render_png(&path, W, H, 2.0, |c| {
        backdrop(c, m.dark);
        let mut comp = FlatCompositor::new(c);
        draw_overlay(m, &mut comp, Size::new(W, H));
    })
    .unwrap();
    println!("wrote {path}");
}

fn main() {
    let dir = std::env::args().nth(1).unwrap_or("/tmp/mo-scene".into());
    std::fs::create_dir_all(&dir).unwrap();

    let m = model(false);
    snap(&dir, "cd_on", &m);

    let mut m = model(false);
    m.tilt_x = Spring::new(9.0);
    m.tilt_y = Spring::new(-7.0);
    m.lift = Spring::new(0.5);
    m.bob = Size::new(3.0, -4.0);
    snap(&dir, "cd_tilted", &m);

    let mut m = model(true);
    m.tilt_x = Spring::new(-8.0);
    m.tilt_y = Spring::new(12.0);
    snap(&dir, "cd_tilted_dark", &m);

    for (side, sname) in [(Dock::Right, "right"), (Dock::Left, "left")] {
        for dark in [false, true] {
            let mut m = model(dark);
            m.stash = Spring::new(1.0);
            m.tab_side = side;
            snap(&dir, &format!("tab_{sname}_{}", if dark { "dark" } else { "light" }), &m);
        }
    }

    let mut m = model(false);
    m.menubar = Spring::new(0.552);
    snap(&dir, "menubar_half", &m);

    let mut m = model(false);
    loud(&mut m);
    snap(&dir, "halo_loud", &m);
    let mut m = model(true);
    loud(&mut m);
    snap(&dir, "halo_loud_dark", &m);

    let path = format!("{dir}/icon.png");
    overlay_raster::render_png(&path, 1024.0, 1024.0, 1.0, |c| draw_app_icon(c, 1024.0)).unwrap();
    println!("wrote {path}");
    let _ = Rect::ZERO;
}
