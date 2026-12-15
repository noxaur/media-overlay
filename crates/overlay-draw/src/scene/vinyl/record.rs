//! The record on its platter: polished aluminium lip, black vinyl with grooves and the streak of light
//! across them, the spinning label, and the spindle. Drawn around the origin, which is the record's centre.

use std::f64::consts::TAU;

use overlay_core::geom::{pt, Rect};
use overlay_core::math::remainder;
use overlay_core::turntable as t;
use overlay_core::{v3, Model, Vec3};

use super::surface::{profile, Lighting as SurfaceLight, Vinyl};
use super::label::{draw_cover_tinted, draw_dust, draw_printed_label};
use super::util::*;
use crate::scene::{mix, snap};
use crate::canvas::Canvas;
use crate::paint::{sampled_stops, BlendMode, Color, CustomPaint, FillRule, Paint, Path, Stop};
use std::rc::Rc;

/// The disc's diameter in points.
const D: f64 = t::R * 2.0;

/// The record's layers, bottom up. Each changes for its own reasons, so a compositor can keep each one's
/// pixels and redraw only those that changed; the two that turn with the record are drawn unturned and
/// spun by their layer's transform (`Part::spins`), so turning costs no drawing at all.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    /// The platter's lip, the record's shadow on it and its edge: move with the tilt and the light.
    Base,
    /// A picture disc's print (nothing on black vinyl).
    Print,
    /// The vinyl itself: grooves and how they catch the light.
    Surface,
    /// The paper label and the dust riding on the record.
    Label,
    /// What sits still over the label: its inner shadow and sheen, and the spindle.
    Top,
}

impl Part {
    pub const ALL: [Part; 5] = [Part::Base, Part::Print, Part::Surface, Part::Label, Part::Top];

    /// Whether the part turns with the record.
    pub fn spins(self) -> bool {
        matches!(self, Part::Print | Part::Label)
    }
}

pub fn draw_record(c: &mut dyn Canvas, m: &Model, n: Vec3) {
    let (shown, opaque) = crate::scene::dream::shown(m);
    for part in Part::ALL {
        if opaque && matches!(part, Part::Print | Part::Surface | Part::Label) {
            continue;
        }
        if part == Part::Top {
            crate::scene::dream::draw_shown(c, &shown, pt(0.0, 0.0), t::R);
        }
        let spin = part.spins();
        if spin {
            c.save();
            c.rotate(m.disc_angle);
        }
        draw_part(c, m, n, part);
        if spin {
            c.restore();
        }
    }
}

fn print_tint(m: &Model) -> Color {
    let light = &m.light;
    let tint_v = v3(1.0, 1.0, 1.0).mix(light.color, 0.11) * (light.ambient + 0.45 + light.intensity * 0.4).clamp(0.8, 1.0);
    Color::from_vec(tint_v)
}

/// Everything `part` looks like depends on, so its pixels can be kept while this stays the same. (The
/// record's turn is left out of the spinning parts: their layers turn them.)
pub fn part_key(m: &Model, n: Vec3, part: Part) -> u64 {
    let light = &m.light;
    let (d, col) = (light.direction, light.color);
    let mut h = mix(0, part as u64);
    let mut f = |v: f64, per: f64| h = mix(h, snap(v, per));
    f(m.picture_disc as u8 as f64, 1.);
    if part.spins() {
        // The printed layers see the quantized tint alone. Directional
        // reflections and grooves are painted on the stationary surface.
        for v in super::label::tint_bytes(print_tint(m)) {
            f(v as f64, 1.);
        }
    } else {
        for v in [d.x, d.y, d.z, col.x, col.y, col.z, light.intensity, light.ambient] {
            f(v, 4096.0);
        }
    }
    f(if part == Part::Top { crate::scene::dream::cover(m) } else { 0.0 }, 64.0);
    // The platter and the record's edge only slide with the tilt (by three points at most), so a
    // sixty-fourth of the normal (a twentieth of a point) is as fine as anyone could see.
    let (tilt, per): (&[f64], f64) = match part {
        Part::Base => (&[n.x, n.y], 64.0),
        Part::Surface => (&[n.x, n.y, n.z], 4096.0),
        _ => (&[], 1.0),
    };
    for v in tilt {
        f(*v, per);
    }
    if matches!(part, Part::Surface | Part::Print | Part::Label) {
        // The track: its words, its cover and the grooves cut for it. Hashed as two fields with a strong hash:
        // the label shows both, so no two tracks may look alike here.
        use std::hash::{Hash, Hasher};
        let mut s = std::collections::hash_map::DefaultHasher::new();
        (&m.info.artist, &m.info.title).hash(&mut s);
        h = mix(mix(h, s.finish()), crate::scene::cover::art_id(&m.info));
    }
    h
}

/// One part of the record, around the origin, unturned.
pub fn draw_part(c: &mut dyn Canvas, m: &Model, n: Vec3, part: Part) {
    let r = t::R;
    // The record's ZStack is as wide as the platter, so its greedy circles (vinyl, grooves, sheen, rim) fill that, not the disc's 168.
    let rz = t::PLATTER_RADIUS;
    let light = &m.light;
    let l = light.direction;
    let light_angle = (-l.y).atan2(l.x);
    let (lc, ls) = (light_angle.cos(), light_angle.sin());
    let label_d = t::LABEL_RADIUS * 2.0;
    let tint = print_tint(m);
    let i = light.intensity;
    let disc = circle(0.0, 0.0, rz);

    match part {
        Part::Base => {
            // The platter: polished aluminium, a lip showing round the record, catching the light in two arcs.
            let pr = t::PLATTER_RADIUS;
            c.save();
            c.translate(-n.x * 3.0, n.y * 3.0);
            // (The conic gradient is slow on the CPU, so the lip is painted as short arcs of solid colour.)
            let stops = metal_stops(light_angle, 0.4 + 0.6 * i, tint);
            arcs_of_gradient(c, pr - 2.2, 4.4, 60, &stops);
            let rim = lin(pt(lc * pr, ls * pr), pt(-lc * pr, -ls * pr), &[white(0.7).multiply(tint), black(0.5).multiply(tint)]);
            stroke(c, &circle(0.0, 0.0, pr - 0.4), 0.8, rim);
            stroke(c, &circle(0.0, 0.0, pr + 0.15), 0.5, black(0.55));
            c.restore();
            // The record's own shadow on the platter.
            c.fill_blurred(&annulus(0.0, 0.0, rz - 0.4, rz + 1.2), black(0.6), 0.9);
            // Edge of the record, seen as you tilt it.
            fill(c, &circle(-n.x * 2.5, n.y * 2.5, rz), gray(0.13));
            if m.picture_disc {
                // Under the print: the clear vinyl's own smoky body.
                fill(c, &disc, gray(0.06));
            }
        }
        Part::Print => {
            if m.picture_disc {
                // Picture disc: the cover printed across the whole side, under clear vinyl that carries the grooves.
                // Lit by the room: the light's tint is baked into the kept picture rather than multiplied over it.
                c.save();
                c.clip(&circle(0.0, 0.0, r), FillRule::NonZero);
                draw_cover_tinted(c, &m.info, Rect::new(-r, -r, D, D), 1.05, tint);
                c.restore();
            }
        }
        Part::Surface => {
            // The vinyl: grooves, the light glinting off them and the rim bead, worked out per pixel (see `surface`).
            let album_seed = format!("{}|{}", m.info.artist, m.info.title)
                .bytes()
                .fold(5381u64, |h, b| (h << 5).wrapping_add(h).wrapping_add(b as u64));
            let vinyl = Vinyl::new(
                profile(album_seed),
                &SurfaceLight { direction: l, normal: n, color: light.color, intensity: i, ambient: light.ambient, picture: m.picture_disc },
            );
            fill(c, &disc, Paint::Custom(CustomPaint(Rc::new(vinyl))));
        }
        Part::Label => {
            // Two fast lead-out turns belong to the rotating pressing, not the stationary highlight.
            let mut lead = Path::new();
            for k in 0..=256 {
                let u = k as f64 / 256.;
                let rad = t::RUN_OUT + (super::surface::LOCK - t::RUN_OUT) * u;
                let (sin, cos) = (-2. * TAU * u).sin_cos();
                let p = pt(rad * cos, rad * sin);
                if k == 0 {
                    lead.move_to(p);
                } else {
                    lead.line_to(p);
                }
            }
            stroke(c, &lead, 0.24, white(0.16));
            // The label, and a few specks of dust that ride along.
            draw_printed_label(c, &m.info, label_d, m.picture_disc.then_some(D), tint);
            draw_dust(c, r);
        }
        Part::Top => {
            // Paper sits a touch below the vinyl: a soft inner shadow round its edge, and a matte sheen. An
            // error record has no paper label, so this fades as one covers the record.
            let paper = 1.0 - ((crate::scene::dream::cover(m) * 64.0).round() / 64.0);
            if paper < 0.001 {
                draw_spindle(c, lc, ls, i);
                return;
            }
            c.save();
            c.set_alpha(paper);
            c.save();
            c.clip(&circle(0.0, 0.0, label_d / 2.0), FillRule::NonZero);
            c.fill_blurred(&annulus(0.0, 0.0, label_d / 2.0 - 2.5, label_d / 2.0), black(0.5), 1.2);
            c.restore();
            c.save();
            c.set_blend_mode(BlendMode::Screen);
            fill(
                c,
                &circle(0.0, 0.0, label_d / 2.0),
                radial(pt(lc * 0.3 * label_d, ls * 0.3 * label_d), label_d * 0.6, &[white(0.14 * i), clear_of(Color::WHITE)]),
            );
            c.restore();
            c.restore();

            draw_spindle(c, lc, ls, i);
        }
    }
}

/// The spindle: a satin steel pin, its shadow tucked close on the side away from the light.
fn draw_spindle(c: &mut dyn Canvas, lc: f64, ls: f64, i: f64) {
    c.fill_blurred(&circle(-lc * 0.5, -ls * 0.5, 2.4), black(0.5), 0.6);
    fill(c, &circle(0.0, 0.0, 2.25), radial(pt(lc * 0.9, ls * 0.9), 2.6, &[gray(0.78), gray(0.6), gray(0.42)]));
    stroke(c, &circle(0.0, 0.0, 2.25 - 0.15), 0.3, black(0.35));
    fill(c, &circle(lc * 1.4, ls * 1.4, 0.3), white(0.55 + 0.35 * i));
}

/// Polished aluminium: bright arcs facing the light and opposite it, darker between.
fn metal_stops(center: f64, strength: f64, tint: Color) -> Vec<Stop> {
    sampled_stops(72, |u| {
        let a = u * TAU;
        let near = remainder(a - center, TAU);
        let far = remainder(a - center - std::f64::consts::PI, TAU);
        let w = (-near * near / 0.12).exp() + 0.65 * (-far * far / 0.12).exp();
        gray((0.30 + 0.30 * w * strength + 0.02 * (a * 9.0).sin()).min(1.0)).multiply(tint)
    })
}

/// A ring round the origin painted like a conic gradient from angle 0, as `n` short arcs of solid colour.
/// Looks the same for smooth gradients, and costs a fraction of a real conic fill.
fn arcs_of_gradient(c: &mut dyn Canvas, radius: f64, width: f64, n: usize, stops: &[Stop]) {
    let o = pt(0.0, 0.0);
    for k in 0..n {
        let (a0, a1) = (k as f64 / n as f64 * TAU, (k + 1) as f64 / n as f64 * TAU);
        let mut p = Path::new();
        p.add_arc(o, radius, a0 - 0.004, a1 + 0.004);
        let col = Paint::sample(stops, (k as f64 + 0.5) / n as f64);
        stroke(c, &p, width, col);
    }
}
