//! What's left on the screen edge when the disc is tucked away, like a stashed Picture in Picture window,
//! with just enough to run the music.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use overlay_core::geom::{pt, Point, Rect, Size};
use overlay_core::math::clock;
use overlay_core::tab_layout::{self, Item};
use overlay_core::{Model, Side};

use crate::canvas::{fill, Canvas, Font};
use crate::compose::{Compositor, LayerSpec, Transform3D};
use crate::sketch;
use overlay_core::tuning::{WEIGHT, WOBBLE};
use crate::paint::{Color, FillRule, Paint, Path, Shadow};
use crate::scene::cover::draw_cover;
use crate::scene::disc::{ring, stroke_border};

/// Room around the tab for its shadow.
pub const MARGIN: f64 = 16.0;

/// Everything the tab's drawing depends on, so a compositor can skip redrawing an unchanged tab.
pub fn content_key(m: &Model) -> u64 {
    super::mix(panel_key(m), super::mix(disc_key(m), m.disc_angle.to_bits()))
}

fn disc_key(m: &Model) -> u64 {
    let mut h = DefaultHasher::new();
    m.dark.hash(&mut h);
    super::cover::art_id(&m.info).hash(&mut h);
    h.finish()
}

fn panel_key(m: &Model) -> u64 {
    let mut h = DefaultHasher::new();
    m.dark.hash(&mut h);
    WEIGHT.get().to_bits().hash(&mut h);
    WOBBLE.get().to_bits().hash(&mut h);
    (m.tab_side == Side::Right).hash(&mut h);
    m.deck.is_playing().hash(&mut h);
    m.pressed_button.hash(&mut h);
    clock(m.deck.position()).hash(&mut h);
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

fn shift(m: &Model) -> f64 {
    let right = m.tab_side == Side::Right;
    let inward = if right { -1.0 } else { 1.0 };
    // Centre of the on-screen strip relative to the tab's centre.
    inward * (tab_layout::WIDTH / 2.0 - tab_layout::VISIBLE / 2.0 - 4.0)
}

fn disc_center(m: &Model, center: Point) -> Point {
    pt(center.x + shift(m), center.y + tab_layout::y(Item::Disc))
}

fn disc_scale(m: &Model) -> f64 {
    if m.pressed_button == Some(Item::Disc as i32) { 0.85 } else { 1.0 }
}

pub(super) fn draw_layers(comp: &mut dyn Compositor, m: &Model, center: Point, opacity: f64) {
    let bounds = Rect::from_center(center, Size::new(tab_layout::WIDTH + 2.0 * MARGIN, tab_layout::HEIGHT + 2.0 * MARGIN));
    let tab = LayerSpec::new("tab", bounds).opacity(opacity);
    // Fade the assembled tab as one image so the panel doesn't bleed through the disc.
    // The spring approaches one asymptotically. Use the compositor’s precision.
    if (opacity as f32) < 1.0 {
        comp.layer(&tab.key(content_key(m)), &mut |c| draw_tab(c, m, center));
        return;
    }
    comp.layer(&tab.key(panel_key(m)), &mut |c| draw_panel(c, m, center));

    let dc = disc_center(m, center);
    let spin = Transform3D::translate(-dc.x, -dc.y, 0.0)
        .then(&Transform3D::rotate(m.disc_angle, 0.0, 0.0, 1.0))
        .then(&Transform3D::scale(disc_scale(m), disc_scale(m)))
        .then(&Transform3D::translate(dc.x, dc.y, 0.0));
    let disc = LayerSpec::new("tab-disc", Rect::from_center(dc, Size::new(20.0, 20.0))).transform(spin).key(disc_key(m));
    comp.layer(&disc, &mut |c| draw_disc(c, m, dc, 0.0));
}

fn ink(dark: bool) -> Color {
    if dark { Color::WHITE } else { Color::white(0.12, 1.0) }
}

fn draw_disc(c: &mut dyn Canvas, m: &Model, dc: Point, angle: f64) {
    let ink = ink(m.dark);
    c.save();
    c.clip(&ring(dc, 18.0, 0.22), FillRule::EvenOdd);
    c.save();
    c.clip(&Path::circle(dc, 9.0), FillRule::NonZero);
    c.translate(dc.x, dc.y);
    c.rotate(angle);
    c.translate(-dc.x, -dc.y);
    draw_cover(c, &m.info, Rect::new(dc.x - 9.0, dc.y - 9.0, 18.0, 18.0), true);
    c.restore();
    stroke_border(c, dc, 18.0, 0.5, &Paint::Solid(ink.opacity(0.25)));
    c.restore();
}

/// Draws the tab centred on `center`.
pub fn draw_tab(c: &mut dyn Canvas, m: &Model, center: Point) {
    draw_panel(c, m, center);
    let dc = disc_center(m, center);
    c.save();
    c.translate(dc.x, dc.y);
    c.scale(disc_scale(m), disc_scale(m));
    c.translate(-dc.x, -dc.y);
    draw_disc(c, m, dc, m.disc_angle);
    c.restore();
}

fn draw_panel(c: &mut dyn Canvas, m: &Model, center: Point) {
    let dark = m.dark;
    let ink = ink(dark);
    let pressed = m.pressed_button.and_then(Item::from_raw);
    let rect = Rect::from_center(center, Size::new(tab_layout::WIDTH, tab_layout::HEIGHT));

    // Frosted and see-through. A canvas can't blur the desktop behind the window, so this stands in for
    // `.ultraThinMaterial`: a translucent sheet that reads on light and dark desktops, plus the same tint.
    let shape = Path::rounded_rect(rect, tab_layout::CORNER, true);
    c.save();
    if !dark {
        c.set_shadow(Some(Shadow { offset: (0.0, 0.0), blur: 6.0, color: Color::BLACK.opacity(0.12) }));
    }
    fill(c, &shape, if dark { Color::white(0.18, 0.42) } else { Color::white(0.93, 0.48) });
    c.restore();
    fill(c, &shape, if dark { Color::rgba(0.01, 0.01, 0.02, 0.38) } else { Color::rgba(0.97, 0.973, 0.98, 0.38) });

    let (lw, border) = if dark { (1.0, Color::white(1.0, 0.16)) } else { (2.5, Color::white(0.12, 0.55)) };
    let inner = sketch::sketch_box(rect.inset(2.0, 2.0), tab_layout::CORNER - 2.0, 33, 0.7, 1);
    sketch::stroke(c, &inner, lw, border);

    c.save();
    c.translate(shift(m), 0.0);

    let playing = m.deck.is_playing();
    for item in [Item::Back, Item::Play, Item::Forward] {
        let gc = pt(center.x, center.y + tab_layout::y(item));
        let size = if item == Item::Play { 11.0 } else { 9.0 };
        c.save();
        c.translate(gc.x, gc.y);
        if pressed == Some(item) {
            c.scale(0.8, 0.8);
        }
        fill(c, &glyph(item, playing, size * WEIGHT.get().powf(0.16)), ink.opacity(if item == Item::Play { 0.95 } else { 0.75 }));
        c.restore();
    }

    let text = clock(m.deck.position());
    let font = Font::rounded(8.5, 500).mono_digits();
    let tm = c.measure_text(&text, &font);
    let cy = center.y + tab_layout::TIME_Y;
    c.draw_text(&text, &font, pt(center.x - tm.width / 2.0, cy + (tm.ascent - tm.descent) / 2.0), ink.opacity(0.6));
    c.restore();
}
