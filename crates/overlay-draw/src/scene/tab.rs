//! What's left on the screen edge when the disc is tucked away, like a stashed Picture in Picture window,
//! with just enough to run the music.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use overlay_core::geom::{pt, Point, Rect};
use overlay_core::math::clock;
use overlay_core::tab_layout::{self, Item};
use overlay_core::{Dock, Model};

use crate::canvas::{Canvas, Font};
use crate::paint::{Color, FillRule, Paint, Path, Shadow, StrokeStyle};
use crate::scene::cover::draw_cover;
use crate::scene::disc::{ring, stroke_border};

/// Room around the tab for its shadow.
pub const MARGIN: f64 = 16.0;

/// Everything the tab's drawing depends on, so a compositor can skip redrawing an unchanged tab.
pub fn content_key(m: &Model) -> u64 {
    let mut h = DefaultHasher::new();
    m.dark.hash(&mut h);
    (m.tab_side == Dock::Right).hash(&mut h);
    m.deck.is_playing().hash(&mut h);
    m.pressed_button.hash(&mut h);
    clock(m.deck.position()).hash(&mut h);
    m.disc_angle.to_bits().hash(&mut h);
    m.info.title.hash(&mut h);
    m.info.artist.hash(&mut h);
    super::cover::art_id(&m.info).hash(&mut h);
    h.finish()
}

/// A polygon with its corners rounded off, like the soft corners of the SF Symbols' play and skip shapes.
fn rounded_polygon(pts: &[Point], radius: f64) -> Path {
    let n = pts.len();
    let mut p = Path::new();
    for i in 0..n {
        let (prev, cur, next) = (pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]);
        let unit = |a: Point, b: Point| {
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            let len = dx.hypot(dy).max(1e-9);
            (dx / len, dy / len, len)
        };
        let (ux, uy, lp) = unit(cur, prev);
        let (vx, vy, ln) = unit(cur, next);
        let t = radius.min(lp * 0.45).min(ln * 0.45);
        let a = pt(cur.x + ux * t, cur.y + uy * t);
        let b = pt(cur.x + vx * t, cur.y + vy * t);
        if i == 0 {
            p.move_to(a);
        } else {
            p.line_to(a);
        }
        p.quad_to(cur, b);
    }
    p.close();
    p
}

/// A triangle pointing left or right whose tip is at `tip_x`, `w` wide and `h` tall, centred on y = 0.
fn triangle(tip_x: f64, w: f64, h: f64, right: bool, radius: f64) -> Path {
    let base = if right { tip_x - w } else { tip_x + w };
    rounded_polygon(&[pt(base, -h / 2.0), pt(tip_x, 0.0), pt(base, h / 2.0)], radius)
}

/// The transport symbols, as paths centred on the origin for a symbol of point size `s`
/// (SF Symbols backward.fill, play.fill, pause.fill and forward.fill, semibold).
fn glyph(item: Item, playing: bool, s: f64) -> Path {
    match item {
        Item::Play if playing => {
            let (w, h, gap) = (0.30 * s, 0.86 * s, 0.24 * s);
            let mut p = Path::rounded_rect(Rect::new(-gap / 2.0 - w, -h / 2.0, w, h), w * 0.3, false);
            p.add_rounded_rect(Rect::new(gap / 2.0, -h / 2.0, w, h), w * 0.3, false);
            p
        }
        Item::Play => {
            // The triangle's centre of mass sits left of its box, so nudge it right a touch.
            triangle(0.43 * s, 0.82 * s, 0.9 * s, true, 0.12 * s)
        }
        Item::Back | Item::Forward => {
            // Two triangles end to end, like the skip symbols without the bar.
            let (w, h) = (0.62 * s, 0.78 * s);
            let right = item == Item::Forward;
            let tips = if right { [0.62 * s, 0.0] } else { [-0.62 * s, 0.0] };
            let mut p = triangle(tips[0], w, h, right, 0.1 * s);
            p.add_path(&triangle(tips[1], w, h, right, 0.1 * s));
            p
        }
        Item::Disc => Path::new(),
    }
}

/// Draws the tab centred on `center`.
pub fn draw_tab(c: &mut dyn Canvas, m: &Model, center: Point) {
    let dark = m.dark;
    let ink = if dark { Color::WHITE } else { Color::white(0.12, 1.0) };
    let right = m.tab_side == Dock::Right;
    let inward = if right { -1.0 } else { 1.0 };
    // Centre of the on-screen strip relative to the tab's centre.
    let shift = inward * (tab_layout::WIDTH / 2.0 - tab_layout::VISIBLE / 2.0 - 4.0);
    let pressed = m.pressed_button.and_then(Item::from_raw);
    let rect = Rect::from_center(center, overlay_core::geom::Size::new(tab_layout::WIDTH, tab_layout::HEIGHT));

    // Frosted and see-through. A canvas can't blur the desktop behind the window, so this stands in for
    // `.ultraThinMaterial`: a translucent sheet that reads on light and dark desktops, plus the same tint.
    let shape = Path::rounded_rect(rect, tab_layout::CORNER, true);
    c.save();
    if !dark {
        c.set_shadow(Some(Shadow { offset: (0.0, 0.0), blur: 6.0, color: Color::BLACK.opacity(0.12) }));
    }
    c.fill(&shape, FillRule::NonZero, &Paint::Solid(if dark { Color::white(0.18, 0.42) } else { Color::white(0.93, 0.48) }));
    c.restore();
    c.fill(
        &shape,
        FillRule::NonZero,
        &Paint::Solid(if dark { Color::rgba(0.01, 0.01, 0.02, 0.38) } else { Color::rgba(0.97, 0.973, 0.98, 0.38) }),
    );

    let (lw, border) = if dark { (1.0, Color::white(1.0, 0.16)) } else { (2.5, Color::white(0.12, 0.55)) };
    let inner = Path::rounded_rect(rect.inset(lw / 2.0, lw / 2.0), tab_layout::CORNER - lw / 2.0, true);
    c.stroke(&inner, &StrokeStyle::new(lw), &Paint::Solid(border));

    c.save();
    c.translate(shift, 0.0);

    // The record itself, spinning, as a little icon.
    let dc = pt(center.x, center.y + tab_layout::y(Item::Disc));
    c.save();
    if pressed == Some(Item::Disc) {
        c.translate(dc.x, dc.y);
        c.scale(0.85, 0.85);
        c.translate(-dc.x, -dc.y);
    }
    c.clip(&ring(dc, 18.0, 0.22), FillRule::EvenOdd);
    c.save();
    c.clip(&Path::circle(dc, 9.0), FillRule::NonZero);
    c.translate(dc.x, dc.y);
    c.rotate(m.disc_angle);
    c.translate(-dc.x, -dc.y);
    draw_cover(c, &m.info, Rect::new(dc.x - 9.0, dc.y - 9.0, 18.0, 18.0), true);
    c.restore();
    stroke_border(c, dc, 18.0, 0.5, &Paint::Solid(ink.opacity(0.25)));
    c.restore();

    let playing = m.deck.is_playing();
    for item in [Item::Back, Item::Play, Item::Forward] {
        let gc = pt(center.x, center.y + tab_layout::y(item));
        let size = if item == Item::Play { 11.0 } else { 9.0 };
        c.save();
        c.translate(gc.x, gc.y);
        if pressed == Some(item) {
            c.scale(0.8, 0.8);
        }
        c.fill(
            &glyph(item, playing, size),
            FillRule::NonZero,
            &Paint::Solid(ink.opacity(if item == Item::Play { 0.95 } else { 0.75 })),
        );
        c.restore();
    }

    // Elapsed time.
    let text = clock(m.deck.position());
    let font = Font::rounded(8.5, 500).mono_digits();
    let tm = c.measure_text(&text, &font);
    let cy = center.y + tab_layout::TIME_Y;
    c.draw_text(&text, &font, pt(center.x - tm.width / 2.0, cy + (tm.ascent - tm.descent) / 2.0), ink.opacity(0.6));
    c.restore();
}
