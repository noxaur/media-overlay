//! The teak body, its slot, the start dial, and the linear-tracking arm, drawn in the deck's own frame
//! (body on top, along = x) and turned to whichever side it's attached to.

use std::f64::consts::{FRAC_PI_2, PI};

use overlay_core::geom::{pt, vec2, Point, Rect, Vector};
use overlay_core::turntable as t;
use overlay_core::{Model, SplitMix};

use super::util::*;
use super::wood::wood;
use crate::canvas::Canvas;
use crate::paint::{stop, Affine, BlendMode, Color, FillRule, LineCap, LineJoin, Paint, Path};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Pocket,
    Shelf,
    Rail,
}

/// What every part of the deck needs to know: where the light is, and how far raised parts shift.
struct Deck<'a> {
    m: &'a Model,
    to_light: Vector,
    /// Where the light comes from, in the deck's frame.
    la: f64,
    intensity: f64,
    /// Where the very top of the body lands relative to its footprint (parallax).
    lift: Vector,
    pocket: Path,
    rim: Path,
}

/// The deck in parts: all of it at once, or the still body and the spinning puck cap as two layers.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    All,
    /// Everything but the puck's turning cap: it only changes with the tilt, the light, the arm and the controls.
    Body,
    /// Just the puck's cap, which turns with the motor every frame.
    Puck,
}

/// The deck, around the origin (the record's centre), with the body turned to `deck_angle`.
pub fn draw_deck(c: &mut dyn Canvas, m: &Model) {
    draw_deck_part(c, m, Mode::All);
}

/// The turn into the deck's frame, the light in that frame, and the parallax.
fn frame(m: &Model) -> (f64, f64, Vector) {
    // Local frame: y down, body on top (toward the wall). Turn it to the deck's side.
    let rot = FRAC_PI_2 - m.deck_angle.x;
    let l = m.light.direction;
    let la = (-l.y).atan2(l.x) - rot; // where the light comes from, in this frame

    // Parallax. Seen from in front of the deck, raised parts shift back toward the wall, so the body's
    // front face shows; tilting the record shifts them further, and the other walls come and go.
    // Rounded to a thousandth of a radian (a fiftieth of a point of shift): frames that differ by less
    // draw the same deck, which the renderer then reuses.
    let q = |v: f64| (v * 1024.0).round() / 1024.0;
    let rx = q(m.tilt_x.x * PI / 180.0);
    let ry = q(m.tilt_y.x * PI / 180.0);
    let ts = vec2(1.1 * ry.sin(), -1.1 * rx.sin());
    // The shift itself moves in eighths of a point (a quarter pixel on a Retina screen): finer steps can't
    // be seen, and while the record drifts slowly the deck then holds each pose for a few frames, which the
    // renderer keeps as one picture instead of redrawing.
    let q8 = |v: f64| (v * 8.0).round() / 8.0;
    let lift = vec2(
        q8((ts.dx * rot.cos() + ts.dy * rot.sin()) * t::BODY_HEIGHT),
        q8((-ts.dx * rot.sin() + ts.dy * rot.cos() - 0.6).min(-0.45) * t::BODY_HEIGHT),
    );
    (rot, la, lift)
}

pub fn draw_deck_part(c: &mut dyn Canvas, m: &Model, mode: Mode) {
    let (rot, la, lift) = frame(m);
    c.save();
    c.rotate(rot);
    let to_light = vec2(la.cos(), la.sin());
    let d = Deck { m, to_light, la, intensity: m.light.intensity, lift, pocket: pocket(), rim: pocket_rim() };
    // The cap is drawn over the whole body (its shadow and the arm included), as its own layer sits over
    // the body's, so the deck looks the same drawn whole or in layers.
    if mode != Mode::Puck {
        d.draw(c);
    }
    if mode != Mode::Body {
        d.draw_puck_cap(c);
    }
    c.restore();
}

/// Everything the deck's body looks like depends on (`Mode::Body`), each rounded to a step too small to see,
/// so the body is only redrawn when one of them visibly moves.
pub fn body_key(m: &Model) -> u64 {
    let (rot, la, lift) = frame(m);
    let mut h = 0x6A09_E667_F3BC_C908u64;
    let mut f = |v: f64, step: f64| h = (h ^ ((v / step).round() as i64 as u64)).wrapping_mul(0x0100_0000_01B3).rotate_left(7);
    f(rot, 1e-4);
    f(la, 1e-3);
    f(lift.dx, 1e-3);
    f(lift.dy, 1e-3);
    f(m.light.intensity, 1e-3);
    // The arm creeps along with the song: a sixteenth of a point at a time is plenty.
    f(m.arm_travel.x, 1.0 / 16.0);
    f(m.arm_lift.x, 1e-3);
    f(m.knob.x, 1e-3);
    f(m.dial_turn.x, 1e-3);
    f(m.output_level.is_some() as u8 as f64, 1.0);
    f(m.pressed_deck_button.map_or(-1.0, |k| k as f64), 1.0);
    h
}

/// Where the puck's cap is, around the record's centre: a square that holds it at any tilt.
pub fn puck_bounds(m: &Model) -> Rect {
    let (rot, _, lift) = frame(m);
    let k = pt(t::KNOB_ALONG + lift.dx * 0.55, -t::KNOB_OUT + lift.dy * 0.55);
    let (s, cs) = rot.sin_cos();
    let at = pt(k.x * cs - k.y * s, k.x * s + k.y * cs);
    let half = t::KNOB_RADIUS + 3.0;
    Rect::new(at.x - half, at.y - half, 2.0 * half, 2.0 * half)
}

/// The U-shaped pocket the dial sits in, open to the front edge (closed, for clipping).
fn pocket() -> Path {
    let (w, cx, front) = (t::POCKET_HALF_WIDTH, t::DIAL_ALONG, -t::BODY_INNER);
    let mut p = Path::new();
    p.move_to(pt(cx - w, front + 2.0));
    p.line_to(pt(cx - w, -t::DIAL_OUT));
    p.add_arc(pt(cx, -t::DIAL_OUT), w, PI, 2.0 * PI);
    p.line_to(pt(cx + w, front + 2.0));
    p.close();
    p
}

/// The pocket's cut edge, open at the front.
fn pocket_rim() -> Path {
    let (w, cx, front) = (t::POCKET_HALF_WIDTH, t::DIAL_ALONG, -t::BODY_INNER);
    let mut p = Path::new();
    p.move_to(pt(cx - w, front));
    p.line_to(pt(cx - w, -t::DIAL_OUT));
    p.add_arc(pt(cx, -t::DIAL_OUT), w, PI, 2.0 * PI);
    p.line_to(pt(cx + w, front));
    p
}

/// The rim's stroke of `width` as an outline, to blur it.
fn pocket_rim_outline(width: f64) -> Path {
    let (w, cx, front) = (t::POCKET_HALF_WIDTH, t::DIAL_ALONG, -t::BODY_INNER);
    let (o, i) = (w + width / 2.0, w - width / 2.0);
    let mut p = Path::new();
    p.move_to(pt(cx - o, front));
    p.line_to(pt(cx - o, -t::DIAL_OUT));
    p.add_arc(pt(cx, -t::DIAL_OUT), o, PI, 2.0 * PI);
    p.line_to(pt(cx + o, front));
    p.line_to(pt(cx + i, front));
    p.line_to(pt(cx + i, -t::DIAL_OUT));
    p.add_arc(pt(cx, -t::DIAL_OUT), i, 2.0 * PI, PI);
    p.line_to(pt(cx - i, front));
    p.close();
    p
}

fn cream(a: f64) -> Color {
    Color::rgb(0.97, 0.93, 0.85).opacity(a)
}

impl Deck<'_> {
    fn up(&self, p: Point, h: f64) -> Point {
        pt(p.x + self.lift.dx * h, p.y + self.lift.dy * h)
    }

    /// Everything the body's look depends on (its parallax and the light), for `Canvas::cached`.
    fn pose_key(&self, part: u64) -> u64 {
        let mut h = 0xA076_1D64_78BD_642Fu64 ^ part;
        for v in [self.lift.dx, self.lift.dy, self.to_light.dx, self.to_light.dy, self.intensity] {
            h = (h.rotate_left(7) ^ v.to_bits()).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
        h
    }

    /// Everything the lit teak depends on (the light, not the parallax).
    fn light_key(&self, pocket: bool) -> u64 {
        let mut h = 0x2D35_8DCC_AA6C_78A5u64 ^ pocket as u64;
        for v in [self.to_light.dx, self.to_light.dy, self.intensity] {
            h = (h.rotate_left(7) ^ v.to_bits()).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
        h
    }

    /// Room for the body and everything that leans off it as it lifts.
    fn bounds(&self) -> Rect {
        let m = self.lift.dx.abs().max(self.lift.dy.abs()) + 30.0;
        Rect::new(t::BODY_START - m, -t::BODY_OUTER - m, t::BODY_END - t::BODY_START + 2.0 * m, t::BODY_THICKNESS + 2.0 * m)
    }

    fn lit(&self, nx: f64, ny: f64) -> f64 {
        nx * self.to_light.dx + ny * self.to_light.dy
    }

    fn draw(&self, c: &mut dyn Canvas) {
        let (tl, i, lift) = (self.to_light, self.intensity, self.lift);
        self.draw_motor(c);

        let base = Rect::new(t::BODY_START, -t::BODY_OUTER, t::BODY_END - t::BODY_START, t::BODY_THICKNESS);

        // The body hangs above the record: its shadow falls across the record's back edge.
        blurred(
            c,
            &Path::rounded_rect(base, 3.0, false),
            Color::rgb(0.03, 0.02, 0.02).opacity(0.36 + 0.25 * i),
            6.0,
            -tl.dx * 10.0,
            -tl.dy * 10.0 + 4.0,
        );

        // The glossy record mirrors the teak hanging over it, fading as it leaves the body's edge.
        {
            c.save();
            c.clip(&circle(0.0, 0.0, t::R - 1.5), FillRule::NonZero);
            c.set_blend_mode(BlendMode::Screen);
            let (y0, depth) = (-t::BODY_INNER, 5.0);
            let a0 = 0.09 + 0.05 * i;
            let copper = Color::hex(0xB8743E);
            // The ramp from `a0` to nothing over `depth`, blurred: in three steps, since the blur hides them.
            for k in 0..3 {
                let band = depth / 3.0;
                let rect = Rect::new(t::BODY_START + 2.0, y0 + band * k as f64, t::BODY_END - t::BODY_START - 4.0, band);
                c.fill_blurred(&Path::rect(rect), copper.opacity(a0 * (1.0 - (k as f64 + 0.5) / 3.0)), 2.2);
            }
            c.restore();
        }
        // Where the body overhangs the record, the gap under it is dark.
        c.save();
        c.clip(&circle(0.0, 0.0, t::R), FillRule::NonZero);
        c.fill_blurred(&Path::rect(Rect::new(t::BODY_START, -t::BODY_INNER - 1.0, t::BODY_END - t::BODY_START, 3.0)), black(0.75), 1.6);
        c.restore();

        // The wooden body only changes with the parallax and the light, so it is drawn once per pose and
        // stamped after that; the dial, keys and arm move on their own and are drawn every frame.
        let bounds = self.bounds();
        let (shelf_h, floor_h) = (t::SHELF_HEIGHT, t::POCKET_FLOOR_HEIGHT);
        let dial_c = pt(t::DIAL_ALONG, -t::DIAL_OUT);
        let la0 = tl.dy.atan2(tl.dx);
        let wall_shade = vec![
            stop(0.0, Color::hex(0xB8875A)),
            stop(0.25, Color::hex(0x7A4C2A)),
            stop(0.5, Color::hex(0x4E2E18)),
            stop(0.75, Color::hex(0x7A4C2A)),
            stop(1.0, Color::hex(0xB8875A)),
        ];
        c.cached(self.pose_key(1), bounds, &mut |c| {
            // The walls you can see: those facing away from where the top has shifted.
            let corners = [pt(base.min_x(), base.min_y()), pt(base.max_x(), base.min_y()), pt(base.max_x(), base.max_y()), pt(base.min_x(), base.max_y())];
            for k in 0..4 {
                let (p0, p1) = (corners[k], corners[(k + 1) % 4]);
                let (nx, ny) = (p1.y - p0.y, -(p1.x - p0.x));
                let nl = nx.hypot(ny);
                let nu = vec2(nx / nl, ny / nl);
                if nu.dx * lift.dx + nu.dy * lift.dy >= -0.01 {
                    continue;
                }
                self.draw_wall(c, p0, p1, nu);
            }

            // The top, bottom up: the dial's pocket, the shelf, the roll up to the rail, the rail.
            c.save();
            c.translate(lift.dx * floor_h, lift.dy * floor_h);
            self.draw_top(c, 0.0, Part::Pocket);
            c.restore();
            c.save();
            c.translate(lift.dx * floor_h, lift.dy * floor_h);
            c.clip(&self.pocket, FillRule::NonZero);
            c.fill_blurred(&pocket_rim_outline(2.0), black(0.5), 1.0);
            c.restore();

            for k in 0..=4 {
                let h = floor_h + (shelf_h - floor_h) * k as f64 / 4.0;
                // Moved rather than rebuilt, so the outline is the same shape every time (and cached).
                c.save();
                c.translate(lift.dx * h, lift.dy * h);
                stroke(c, &self.rim, 1.0, Paint::Conic { center: dial_c, angle: la0 + PI, stops: wall_shade.clone() });
                c.restore();
            }
        });
        self.draw_dial(c);

        c.save();
        c.translate(lift.dx * shelf_h, lift.dy * shelf_h);
        c.cached(self.pose_key(2), Rect::new(bounds.x - lift.dx * shelf_h, bounds.y - lift.dy * shelf_h, bounds.width, bounds.height), &mut |c| self.draw_top(c, -lift.dx * 5.0, Part::Shelf));
        self.draw_keys(c);
        c.restore();
        c.cached(self.pose_key(3), bounds, &mut |c| {
            // Where the pocket runs on into the rail, its wall carries on up to the rail's top.
            let rail_front = -t::BODY_OUTER + t::RAIL_DEPTH;
            for k in 0..=6 {
                let h = shelf_h + (1.0 - shelf_h) * k as f64 / 6.0;
                c.save();
                c.translate(lift.dx * h, lift.dy * h);
                c.clip(&Path::rect(Rect::new(t::BODY_START, -t::BODY_OUTER - 1.0, t::BODY_END - t::BODY_START, rail_front + t::BODY_OUTER + 1.0)), FillRule::NonZero);
                stroke(c, &self.rim, 1.1, Paint::Conic { center: dial_c, angle: la0 + PI, stops: wall_shade.clone() });
                c.restore();
            }

            // The roll from rail to shelf: the shelf's grain runs under it (the shelf reaches back beneath the
            // rail), so only the light changes: a satin highlight on the shoulder, a darker foot on the shelf.
            self.roll_band(c, 0.05, 0.5, white(0.03 + 0.06 * i));
            self.roll_band(c, 0.7, 1.0, black(0.06));
            c.save();
            c.translate(lift.dx, lift.dy);
            self.draw_top(c, -lift.dx * 5.0, Part::Rail);
            c.restore();
        });

        self.draw_arm(c);
    }

    fn roll_band(&self, c: &mut dyn Canvas, t0: f64, t1: f64, color: Color) {
        let lift = self.lift;
        let rail_front = -t::BODY_OUTER + t::RAIL_DEPTH;
        let (c0, c1) = (t::BODY_START + t::END_CAP, t::BODY_END - t::END_CAP);
        let roll_r = 2.6;
        let mut pts = Vec::new();
        let mut tt = t0;
        while tt <= t1 + 1e-9 {
            let th = tt * FRAC_PI_2;
            let h = 1.0 - (1.0 - t::SHELF_HEIGHT) * (1.0 - th.cos());
            pts.push(pt(lift.dx * h, rail_front + roll_r * th.sin() + lift.dy * h));
            tt += 0.05;
        }
        let mut band = Path::new();
        for (k, p) in pts.iter().enumerate() {
            if k == 0 {
                band.move_to(pt(c0 + p.x, p.y));
            } else {
                band.line_to(pt(c0 + p.x, p.y));
            }
        }
        for p in pts.iter().rev() {
            band.line_to(pt(c1 + p.x, p.y));
        }
        band.close();
        // Tapers into each end cap over the last point.
        let span = c1 - c0;
        c.save();
        c.translate(lift.dx * 0.9, lift.dy * 0.9);
        clip_inverse(c, &self.pocket);
        c.translate(-lift.dx * 0.9, -lift.dy * 0.9);
        let clear = clear_of(color);
        fill(
            c,
            &band,
            lin_stops(
                pt(c0 + lift.dx, 0.0),
                pt(c1 + lift.dx, 0.0),
                vec![stop(0.0, clear), stop(1.0 / span, color), stop(1.0 - 1.0 / span, color), stop(1.0, clear)],
            ),
        );
        c.restore();
    }

    /// One visible wall of the body, from its footprint edge `p0`-`p1` up to the lifted top.
    fn draw_wall(&self, c: &mut dyn Canvas, p0: Point, p1: Point, nu: Vector) {
        let (tl, i, lift) = (self.to_light, self.intensity, self.lift);
        let mut wall = Path::new();
        if nu.dx.abs() > 0.9 {
            // A cut end shows the body's profile: tall at the rail, rolling down to the shelf in front.
            let x = p0.x;
            let rail_front = -t::BODY_OUTER + t::RAIL_DEPTH;
            let mut top = vec![self.up(pt(x, -t::BODY_OUTER), 1.0)];
            for k in 0..=8 {
                let th = k as f64 / 8.0 * FRAC_PI_2;
                let h = 1.0 - (1.0 - t::SHELF_HEIGHT) * (1.0 - th.cos());
                top.push(self.up(pt(x, rail_front + 2.6 * th.sin()), h));
            }
            top.push(self.up(pt(x, -t::BODY_INNER), t::SHELF_HEIGHT));
            let mut pts = vec![pt(x, -t::BODY_OUTER), pt(x, -t::BODY_INNER)];
            pts.extend(top.into_iter().rev());
            wall.add_lines(&pts);
        } else {
            // The front face stops at the shelf.
            let h = if nu.dy > 0.9 { t::SHELF_HEIGHT } else { 1.0 };
            wall.add_lines(&[p0, p1, self.up(p1, h), self.up(p0, h)]);
        }
        wall.close();
        let lit = self.lit(nu.dx, nu.dy);
        fill(c, &wall, Color::hex(0x95653F));
        c.save();
        c.clip(&wall, FillRule::NonZero);
        for g in wood().lines.iter().take(16) {
            stroke(c, &offset(&g.path, 0.0, (p0.y + p1.y) / 2.0 + t::BODY_MID), 0.7 * g.width, Color::hex(0x4E2810).opacity(g.alpha * 0.7));
        }
        fill(c, &wall, lin(p0, self.up(p0, 1.0), &[black(0.32), black(0.04)]));
        fill(c, &wall, if lit > 0.0 { white(0.14 * lit * i) } else { black(-0.2 * lit) });
        c.restore();
        if nu.dx.abs() > 0.9 {
            // The cut ends show end grain: growth rings arcing across, from a heart below the board.
            c.save();
            c.clip(&wall, FillRule::NonZero);
            let heart = pt((p0.x + p1.x) / 2.0 + lift.dx * 0.5, -t::BODY_INNER + 14.0 + lift.dy * 0.5);
            let mut rng = SplitMix::new(if nu.dx > 0.0 { 3 } else { 5 });
            let mut rr = 8.0;
            while rr < 40.0 {
                let a = 0.10 + 0.05 * rng.next();
                stroke(c, &ellipse(heart.x - rr * 0.35, heart.y - rr, rr * 0.7, rr * 2.0), 0.3, Color::hex(0x3E1E0A).opacity(a));
                rr += 2.8 + 3.2 * rng.next();
            }
            c.restore();
        }
        stroke_cap(c, &wall, 0.5, LineCap::Butt, LineJoin::Round, Color::hex(0x3A1E0C).opacity(0.5));
        if nu.dy > 0.9 {
            self.draw_front_face(c);
        }
        let _ = tl;
    }

    /// The belt: from the motor's pulley round the platter's rim.
    fn draw_belt(&self, c: &mut dyn Canvas, c2: Point, r2: f64) {
        let tl = self.to_light;
        let (c1, r1) = (pt(0.0, 0.0), t::PLATTER_RADIUS + 0.6);
        let d = (c2.x - c1.x).hypot(c2.y - c1.y);
        let v = vec2((c2.x - c1.x) / d, (c2.y - c1.y) / d);
        let h = (r1 - r2) / d;
        let q = (1.0 - h * h).sqrt();
        let mut belt = Path::circle(c1, r1);
        for sgn in [-1.0, 1.0] {
            let n = vec2(h * v.dx - sgn * q * v.dy, h * v.dy + sgn * q * v.dx);
            belt.move_to(pt(c1.x + n.dx * r1, c1.y + n.dy * r1));
            belt.line_to(pt(c2.x + n.dx * r2, c2.y + n.dy * r2));
        }
        belt.add_circle(c2, r2);
        // Charcoal rubber with a faint lit edge.
        stroke(c, &belt, 1.0, gray(0.09));
        stroke(c, &offset(&belt, tl.dx * 0.35, tl.dy * 0.35), 0.3, white(0.12));
    }

    /// The motor puck and the aluminium rod that holds it off the wall. Its mark spins with the motor.
    fn draw_motor(&self, c: &mut dyn Canvas) {
        let tl = self.to_light;
        let k = pt(t::KNOB_ALONG, -t::KNOB_OUT);
        let kr = t::KNOB_RADIUS;
        let rod_y = -(t::BODY_OUTER - 7.0);
        let (h_rod, h_knob) = (0.6, 0.55);

        // Rod along the wall from under the body to an end cap, and a strut down to the puck.
        let rod = [self.up(pt(t::BODY_END - 6.0, rod_y), h_rod), self.up(pt(t::KNOB_ALONG + 14.0, rod_y), h_rod)];
        let strut = [self.up(pt(k.x, rod_y), h_rod), self.up(k, h_knob)];
        let rod_path = Path::polyline(&rod);
        let strut_path = Path::polyline(&strut);
        for seg in [&rod, &strut] {
            blurred(c, &line_outline(seg[0], seg[1], 4.0, false), black(0.3), 2.0, -tl.dx * 6.0, -tl.dy * 6.0 + 3.0);
        }
        // The puck's own shadow, close under it.
        blurred(c, &circle(k.x, k.y, kr), black(0.3), 2.0, -tl.dx * 4.0, -tl.dy * 4.0 + 1.0);
        self.chrome(c, &rod_path, 4.2, LineCap::Butt);
        self.chrome(c, &strut_path, 3.6, LineCap::Butt);
        // A machined clamp where the strut meets the rod.
        let jc = self.up(pt(k.x, rod_y), h_rod);
        let clamp = Path::rounded_rect(Rect::new(jc.x - 3.6, jc.y - 3.2, 7.2, 6.4), 1.0, false);
        blurred(c, &clamp, black(0.5), 1.0, -tl.dx * 1.5, -tl.dy * 1.5 + 1.0);
        self.metal(c, &clamp, None);
        fill(c, &circle(jc.x, jc.y, 0.9), gray(0.2));
        // A tight crease where the rod goes into the teak.
        let e = self.up(pt(t::BODY_END + 0.8, rod_y), h_rod);
        c.fill_blurred(&ellipse(e.x - 1.5, e.y - 2.6, 3.0, 5.2), black(0.3), 0.7);
        let cap_c = self.up(pt(t::KNOB_ALONG + 16.0, rod_y), h_rod);
        fill(c, &circle(cap_c.x, cap_c.y, 3.2), radial(pt(cap_c.x + tl.dx * 1.5, cap_c.y + tl.dy * 1.5), 4.0, &[gray(0.35), gray(0.06)]));

        // The puck from the bottom up: a brushed silver shoulder, the pulley groove the belt rides in,
        // then the black cap. Stacked slices, so the parallax shows its sides.
        let steps = 12.0;
        for i in 0..=3 {
            let p = self.up(k, h_knob * i as f64 / steps);
            let rr = kr * 0.86;
            fill(
                c,
                &circle(p.x, p.y, rr),
                lin(pt(p.x + tl.dx * rr, p.y + tl.dy * rr), pt(p.x - tl.dx * rr, p.y - tl.dy * rr), &[gray(0.85), gray(0.45)]),
            );
        }
        let pulley_h = h_knob * 4.5 / steps;
        let pc = self.up(k, pulley_h);
        let pr = kr * 0.6;
        fill(c, &circle(pc.x, pc.y, pr), gray(0.12));
        self.draw_belt(c, pc, pr + 0.4);
        for i in 7..=12 {
            let p = self.up(k, h_knob * i as f64 / steps);
            fill(c, &circle(p.x, p.y, kr), gray(0.06 + 0.03 * (i - 7) as f64 / (steps - 7.0)));
        }
    }

    /// The puck's cap: the knurled sidewall and the spun top with its mark, turning with the motor.
    fn draw_puck_cap(&self, c: &mut dyn Canvas) {
        let (tl, la) = (self.to_light, self.la);
        let k = pt(t::KNOB_ALONG, -t::KNOB_OUT);
        let kr = t::KNOB_RADIUS;
        let (steps, h_knob) = (12.0, 0.55);
        // Knurling on the cap's sidewall, turning with the motor, on the side you can see.
        let spin = self.m.disc_angle * 3.0;
        for n in 0..48 {
            let a = spin + n as f64 / 48.0 * 2.0 * PI;
            let (nx, ny) = (a.cos(), a.sin());
            if nx * self.lift.dx + ny * self.lift.dy >= 0.0 {
                continue;
            }
            let ridge = Path::polyline(&[
                self.up(pt(k.x + nx * kr, k.y + ny * kr), h_knob * 7.5 / steps),
                self.up(pt(k.x + nx * kr, k.y + ny * kr), h_knob * 0.97),
            ]);
            stroke(c, &ridge, 0.35, white(0.05 + 0.14 * self.lit(nx, ny).max(0.0)));
        }
        let top_c = self.up(k, h_knob);
        let top_disc = circle(top_c.x, top_c.y, kr);
        fill(c, &top_disc, radial(pt(top_c.x + tl.dx * kr * 0.4, top_c.y + tl.dy * kr * 0.4), kr * 1.2, &[gray(0.2), gray(0.1)]));
        // Spun finish: faint concentric rings with a bright streak toward the light.
        fill(c, &top_disc, conic(top_c, la - PI / 4.0, &[white(0.0), white(0.16), white(0.0), white(0.08), white(0.0)]));
        let mut rr = kr * 0.3;
        while rr < kr * 0.9 {
            stroke(c, &circle(top_c.x, top_c.y, rr), 0.4, white(0.035));
            rr += 1.4;
        }
        stroke(c, &top_disc, 0.5, white(0.25));
        let mark = Path::polyline(&[
            pt(top_c.x + spin.cos() * kr * 0.45, top_c.y + spin.sin() * kr * 0.45),
            pt(top_c.x + spin.cos() * kr * 0.85, top_c.y + spin.sin() * kr * 0.85),
        ]);
        stroke_cap(c, &mark, 1.0, LineCap::Round, LineJoin::Miter, white(0.75));
    }

    /// The top of the body as one level of the profile: teak with its grain, lit from the light.
    fn draw_top(&self, c: &mut dyn Canvas, glint: f64, part: Part) {
        let (tl, i) = (self.to_light, self.intensity);
        let body = Rect::new(t::BODY_START, -t::BODY_OUTER, t::BODY_END - t::BODY_START, t::BODY_THICKNESS);
        let body_path = Path::rounded_rect(body, t::BODY_CORNER, false);
        let (c0, c1) = (t::BODY_START + t::END_CAP, t::BODY_END - t::END_CAP);
        let rail_front = -t::BODY_OUTER + t::RAIL_DEPTH;
        // The shelf runs back under the whole rail, so no tilt can open a gap between the two levels.
        let shelf_rect = Rect::new(c0 - 1.5, -t::BODY_OUTER, c1 - c0 + 3.0, t::BODY_THICKNESS + 1.0);
        match part {
            Part::Pocket => c.clip(&self.pocket, FillRule::NonZero),
            Part::Shelf => {
                c.clip(&Path::rect(shelf_rect), FillRule::NonZero);
                clip_inverse(c, &self.pocket);
            }
            Part::Rail => {
                clip_inverse(c, &Path::rect(Rect::new(c0, rail_front, c1 - c0, t::BODY_THICKNESS)));
                clip_inverse(c, &self.pocket);
            }
        }

        // The lit slab of teak depends only on the light, so it is one picture, slid under each level's clip.
        c.cached(self.light_key(part == Part::Pocket), body.inset(-1.0, -1.0), &mut |c| {
            let w = wood();
            c.save();
            c.clip(&body_path, FillRule::NonZero);
            fill(c, &body_path, lin(pt(0.0, -t::BODY_OUTER), pt(0.0, -t::BODY_INNER), &[Color::hex(0xA4703F), Color::hex(0x95653F), Color::hex(0x8A5A37)]));
            for g in &w.figure {
                let col = if g.light { Color::hex(0xE0A468).opacity(g.alpha * 1.4) } else { Color::hex(0x5A2C10).opacity(g.alpha * 1.6) };
                c.fill_blurred(&g.outline, col, 2.0);
            }
            for g in &w.lines {
                let col = if g.light { Color::hex(0xD69A5E) } else { Color::hex(0x4E2810) };
                stroke(c, &g.path, g.width * 0.55, col.opacity(g.alpha * 0.45));
            }
            fill(c, &w.pores, Color::hex(0x3E1E0A).opacity(0.09));
            if part == Part::Pocket {
                // The pocket's floor, in the shade of its walls; darkest at the back.
                fill(c, &body_path, lin(pt(0.0, -t::DIAL_OUT - t::POCKET_HALF_WIDTH), pt(0.0, -t::BODY_INNER), &[black(0.4), black(0.12)]));
            }

            // The top is very slightly crowned: brighter along the half that faces the light.
            let crown = if tl.dy < 0.0 { body.min_y() } else { body.max_y() };
            let crown_c = white(0.09 * i * tl.dy.abs() + 0.02);
            fill(c, &body_path, lin(pt(0.0, crown), pt(0.0, body.mid_y()), &[crown_c, clear_of(crown_c)]));

            // A fine edge break round the top.
            let e = 0.4;
            let (o, n) = (body, body.inset(e, e));
            let faces: [([Point; 4], Vector); 4] = [
                ([pt(o.min_x(), o.min_y()), pt(o.max_x(), o.min_y()), pt(n.max_x(), n.min_y()), pt(n.min_x(), n.min_y())], vec2(0.0, -1.0)),
                ([pt(o.min_x(), o.max_y()), pt(o.max_x(), o.max_y()), pt(n.max_x(), n.max_y()), pt(n.min_x(), n.max_y())], vec2(0.0, 1.0)),
                ([pt(o.min_x(), o.min_y()), pt(o.min_x(), o.max_y()), pt(n.min_x(), n.max_y()), pt(n.min_x(), n.min_y())], vec2(-1.0, 0.0)),
                ([pt(o.max_x(), o.min_y()), pt(o.max_x(), o.max_y()), pt(n.max_x(), n.max_y()), pt(n.max_x(), n.min_y())], vec2(1.0, 0.0)),
            ];
            for (pts, nv) in faces {
                let k = self.lit(nv.dx, nv.dy);
                fill(c, &polygon(&pts), if k > 0.0 { white(0.10 + 0.36 * k * i) } else { black(0.08 - 0.28 * k) });
            }
            let mid = pt(body.mid_x(), body.mid_y());
            fill(
                c,
                &body_path,
                lin_stops(
                    pt(mid.x + tl.dx * 40.0, mid.y + tl.dy * 14.0),
                    pt(mid.x - tl.dx * 40.0, mid.y - tl.dy * 14.0),
                    vec![stop(0.0, white(0.10 * i)), stop(0.45, white(0.02)), stop(1.0, black(0.06))],
                ),
            );
            c.restore();
        });

        // Satin lacquer glint: slides along the top as the record tilts.
        if part == Part::Shelf {
            // The shelf sits a touch lower and in the rail's shade, so it reads a shade darker.
            let shelf = Path::rect(shelf_rect);
            fill(c, &shelf, black(0.07));
            // The foot of the rail shades the back of the shelf: a soft 3pt falloff that thins out toward the caps.
            // (SwiftUI erased the ends with a destination-out gradient in a group; a group costs a full-canvas
            // buffer here, so the middle is one fill and the 4pt tapers are 1pt strips.)
            let shade = |c: &mut dyn Canvas, x0: f64, x1: f64, k: f64| {
                let r = Rect::new(x0, shelf_rect.min_y(), x1 - x0, shelf_rect.height);
                fill(c, &Path::rect(r), lin_stops(pt(0.0, rail_front), pt(0.0, rail_front + 3.0), vec![stop(0.0, black(0.12 * k)), stop(1.0, clear_of(Color::BLACK))]));
            };
            shade(c, c0 + 4.0, c1 - 4.0, 1.0);
            for k in 0..4 {
                let f = (k as f64 + 0.5) / 4.0;
                shade(c, c0 + k as f64, c0 + k as f64 + 1.0, f);
                shade(c, c1 - k as f64 - 1.0, c1 - k as f64, f);
            }
        }
        if part != Part::Pocket {
            let gx = body.mid_x() + 18.0 + glint + tl.dx * 20.0;
            let (gy, gh) = if part == Part::Rail { (body.min_y() + 1.0, 5.0) } else { (shelf_rect.min_y() + 4.0, 8.0) };
            c.fill_blurred(&ellipse(gx - 32.0, gy, 64.0, gh), white(0.08 + 0.12 * i), 5.0);
            stroke(c, &body_path, 0.6, Color::hex(0x3A1E0C).opacity(0.55));
        }
        if part == Part::Shelf {
            stroke(c, &self.rim, 0.4, white(0.10 + 0.2 * i));
        }
    }

    /// The front face, drawn on the projected wall up to the shelf: a softly rounded top edge, a dark
    /// shadow where it turns under, and the long slot with its guide, the carriage's stop and a lit lip.
    fn draw_front_face(&self, c: &mut dyn Canvas) {
        let i = self.intensity;
        let y = -t::BODY_INNER;
        let f = |x: f64, v: f64| self.up(pt(x, y), v);
        let quad = |x0: f64, x1: f64, v0: f64, v1: f64| polygon(&[f(x0, v0), f(x1, v0), f(x1, v1), f(x0, v1)]);
        let sh = t::SHELF_HEIGHT;
        let (c0, c1) = (t::BODY_START + t::END_CAP, t::BODY_END - t::END_CAP);
        fill(c, &quad(c0, c1, sh - 0.16, sh), lin(f(0.0, sh - 0.16), f(0.0, sh), &[white(0.03), white(0.05 + 0.18 * i)]));
        fill(c, &quad(t::BODY_START, t::BODY_END, 0.0, 0.1), black(0.25));

        // The slot: a deep mouth, a charcoal guide just behind it, shade under the upper lip.
        let (s0, s1) = (t::SLOT_START, t::SLOT_END);
        fill(c, &quad(s0, s1, 0.33, 0.61), Color::rgb(0.05, 0.03, 0.02));
        fill(c, &quad(s0 + 1.0, s1 - 1.0, 0.42, 0.52), gray(0.15));
        fill(c, &quad(s0, s1, 0.47, 0.61), lin(f(0.0, 0.61), f(0.0, 0.47), &[black(0.85), clear_of(Color::BLACK)]));
        let lip = Path::polyline(&[f(s0, 0.325), f(s1, 0.325)]);
        stroke(c, &lip, 0.4, Color::rgb(0.86, 0.62, 0.40).opacity(0.3 + 0.3 * i));
        // The carriage's stop, seated on the guide where the arm parks.
        let sx = t::CARRIAGE_REST + 5.5;
        let stop_p = Path::polyline(&[f(sx, 0.40), f(sx, 0.54)]);
        self.chrome(c, &stop_p, 1.5, LineCap::Butt);
    }

    /// Previous and next: two warm-charcoal keys set just below the shelf in a shallow recess at its front lip,
    /// big enough to press.
    fn draw_keys(&self, c: &mut dyn Canvas) {
        let i = self.intensity;
        let (kw, kh) = (t::KEY_WIDTH, t::KEY_HEIGHT);
        let r0 = t::button_along(0) - kw / 2.0 - 1.2;
        let r1 = t::button_along(1) + kw / 2.0 + 1.2;
        let top = -t::BODY_INNER - kh - 1.8;
        let recess = Path::rounded_rect(Rect::new(r0, top - 0.6, r1 - r0, kh + 1.8), 1.0, false);
        fill(c, &recess, black(0.24));
        stroke(c, &recess, 0.45, black(0.45));
        for k in 0..2 {
            let bx = t::button_along(k);
            let pressed = self.m.pressed_deck_button == Some(k);
            let y0 = top + if pressed { 0.4 } else { 0.0 };
            let key = Path::rounded_rect(Rect::new(bx - kw / 2.0, y0, kw, kh), 0.9, false);
            fill(
                c,
                &key,
                lin(pt(bx, y0), pt(bx, y0 + kh), &[Color::hex(if pressed { 0x231E1B } else { 0x3D3631 }), Color::hex(0x221D1A)]),
            );
            // A lit top edge, gone when pressed in.
            if !pressed {
                let lip = Path::polyline(&[pt(bx - kw / 2.0 + 0.8, y0 + 0.4), pt(bx + kw / 2.0 - 0.8, y0 + 0.4)]);
                stroke(c, &lip, 0.4, white(0.10 + 0.1 * i));
            }
            stroke(c, &key, 0.3, black(0.5));
            let mid = pt(bx, y0 + kh / 2.0);
            let dir = if k == 0 { -1.0 } else { 1.0 };
            let mut glyph = Path::new();
            for kk in [-1.0, 0.7] {
                let cx = mid.x + kk * 1.5;
                glyph.move_to(pt(cx + dir * 1.5, mid.y));
                glyph.line_to(pt(cx - dir * 1.1, mid.y - 1.35));
                glyph.line_to(pt(cx - dir * 1.1, mid.y + 1.35));
                glyph.close();
            }
            fill(c, &glyph, Color::rgb(0.85, 0.8, 0.74).opacity(0.5));
        }
    }

    /// The volume knob: a teak skirt printed with a scale of dots, a brushed collar, and a knurled charcoal
    /// cap whose white line points at the level. The dots up to the level are lit. Without a system volume to
    /// turn it falls back to a start/stop switch.
    fn draw_dial(&self, c: &mut dyn Canvas) {
        let (tl, la, i) = (self.to_light, self.la, self.intensity);
        let ctr = pt(t::DIAL_ALONG, -t::DIAL_OUT);
        let pr = t::DIAL_RADIUS;
        for k in 0..=4 {
            let h = t::POCKET_FLOOR_HEIGHT + (t::SHELF_HEIGHT - t::POCKET_FLOOR_HEIGHT) * k as f64 / 4.0;
            let p = self.up(ctr, h);
            fill(c, &circle(p.x, p.y, pr), Color::hex(0x6E4426));
        }
        let top = self.up(ctr, t::SHELF_HEIGHT);
        // Its shadow on the pocket floor, then the skirt.
        let skirt = circle(top.x, top.y, pr);
        fill(c, &skirt, radial(pt(top.x + tl.dx * 3.0, top.y + tl.dy * 3.0), pr * 1.3, &[Color::hex(0xA4703F), Color::hex(0x86562F)]));
        stroke(c, &skirt, 0.4, white(0.1 + 0.15 * i));

        let has_volume = self.m.output_level.is_some();
        let level = if has_volume { self.m.knob.x } else { self.m.dial_turn.x };
        let sweep = t::DIAL_SWEEP;
        let dir = |a: f64| vec2(a.sin(), -a.cos()); // 0 = straight back, clockwise
        let pointer = -sweep / 2.0 + sweep * level;
        // The printed scale.
        if has_volume {
            for k in 0..=10 {
                let a = -sweep / 2.0 + sweep * k as f64 / 10.0;
                let d = dir(a);
                let rr = pr - 1.05;
                let lit = k as f64 / 10.0 <= level + 0.001;
                let s = if k == 0 || k == 10 { 1.1 } else { 0.85 };
                fill(c, &ellipse(top.x + d.dx * rr - s / 2.0, top.y + d.dy * rr - s / 2.0, s, s), cream(if lit { 0.9 } else { 0.22 }));
            }
        }
        let cr = pr * 0.68;
        let collar = circle(top.x, top.y, cr + 0.7);
        blurred(c, &collar, black(0.4), 1.0, -tl.dx * 1.2, -tl.dy * 1.2 + 0.4);
        self.metal(c, &collar, Some(top));
        let cap = circle(top.x, top.y, cr);
        fill(c, &cap, radial(pt(top.x + tl.dx * 2.0, top.y + tl.dy * 2.0), cr * 1.2, &[gray(0.25), gray(0.1)]));
        // Knurled edge, turning with the knob.
        for k in 0..40 {
            let a = pointer + k as f64 / 40.0 * 2.0 * PI;
            let d = dir(a);
            let ridge = Path::polyline(&[pt(top.x + d.dx * (cr - 1.1), top.y + d.dy * (cr - 1.1)), pt(top.x + d.dx * cr, top.y + d.dy * cr)]);
            stroke(c, &ridge, 0.35, white(0.05 + 0.16 * self.lit(d.dx, d.dy).max(0.0)));
        }
        let p = dir(pointer);
        let line = Path::polyline(&[pt(top.x + p.dx * cr * 0.25, top.y + p.dy * cr * 0.25), pt(top.x + p.dx * (cr - 1.5), top.y + p.dy * (cr - 1.5))]);
        stroke_cap(c, &line, 1.1, LineCap::Round, LineJoin::Miter, cream(0.92));
        let _ = la;
    }

    /// The arm leans out of the slot in the body's front face down to the record, sharing the parallax.
    fn draw_arm(&self, c: &mut dyn Canvas) {
        let (tl, lift_v) = (self.to_light, self.lift);
        let s = self.m.arm_travel.x;
        let lift = self.m.arm_lift.x.max(0.0);
        let shell_h = 0.06 + 0.6 * lift;
        let carriage = self.up(pt(s + t::ARM_LEAN, -t::SLOT_OUT), 0.47);
        let stylus = self.up(pt(s, 0.0), shell_h);
        let dir = vec2(stylus.x - carriage.x, stylus.y - carriage.y);
        let len = dir.dx.hypot(dir.dy);
        let u = vec2(dir.dx / len, dir.dy / len);
        let angle = u.dy.atan2(u.dx);
        let shell_base = pt(stylus.x - u.dx * 9.0, stylus.y - u.dy * 9.0);
        let arm = Path::polyline(&[carriage, shell_base]);

        // Shadow on the record, cast from the arm's real height: it meets the arm at the stylus.
        let reach = 0.6 + 7.0 * lift;
        // The body stands above the arm, so the arm's shadow can't fall on it: keep it off the body's silhouette.
        let silhouette = Rect::new(
            t::BODY_START.min(t::BODY_START + lift_v.dx),
            -t::BODY_OUTER + 0.0f64.min(lift_v.dy),
            t::BODY_END - t::BODY_START + lift_v.dx.abs(),
            t::BODY_THICKNESS + lift_v.dy.abs(),
        );
        c.save();
        clip_inverse(c, &Path::rect(silhouette));
        let sh = line_outline(
            pt(s + t::ARM_LEAN - tl.dx * 9.0, -t::SLOT_OUT - tl.dy * 9.0),
            pt(s - tl.dx * reach, -tl.dy * reach),
            3.0,
            true,
        );
        c.fill_blurred(&sh, black(0.5 - 0.15 * lift), 1.0 + 2.0 * lift);
        c.restore();

        // The carriage, a dark block riding in the slot.
        let cb = Path::rounded_rect(Rect::new(carriage.x - 4.0, carriage.y - 0.6, 8.0, 2.4), 0.5, false);
        fill(c, &cb, lin(pt(carriage.x, carriage.y - 0.6), pt(carriage.x, carriage.y + 1.8), &[gray(0.06), gray(0.24)]));
        // Dark anodised arm tube.
        self.tube(c, &arm, 3.2, gray(0.07), gray(0.22), white(0.12 + 0.12 * self.m.light.intensity), LineCap::Butt);

        // Touchdown: a tight contact shadow gathers under the stylus on the groove sheen as it sinks in.
        if lift < 0.35 {
            let k = 1.0 - lift / 0.35;
            c.fill_blurred(&ellipse(s - 3.2, -2.0, 6.4, 4.0), black(0.85 * k), 0.5 + 1.2 * lift);
        }

        // Headshell: tapered, dark like the arm, with a brushed plate, two screws, and a wire finger lift.
        let xf = Affine::rotate(angle).then(Affine::translate(stylus.x, stylus.y));
        let poly = |pts: &[(f64, f64)]| {
            let v: Vec<Point> = pts.iter().map(|p| pt(p.0, p.1)).collect();
            polygon(&v).transformed(&xf)
        };
        let cart = poly(&[(-3.0, -3.1), (4.2, -3.1), (4.2, 3.1), (-3.0, 3.1)]);
        let shell = poly(&[(-10.0, -2.2), (2.6, -3.5), (4.6, -3.1), (4.6, 3.1), (2.6, 3.5), (-10.0, 2.2)]);
        let plate = poly(&[(-6.5, -1.5), (2.2, -2.5), (3.4, -2.2), (3.4, 2.2), (2.2, 2.5), (-6.5, 1.5)]);
        let side = 1.0;
        let finger_pts: Vec<Point> = flatten_quad(pt(-1.0, 3.2 * side), pt(1.5, 7.0 * side), pt(-4.0, 9.5 * side), 8).into_iter().map(|p| xf.apply(p)).collect();
        let mut finger_p = Path::new();
        finger_p.move_to(xf.apply(pt(-1.0, 3.2 * side)));
        finger_p.quad_to(xf.apply(pt(1.5, 7.0 * side)), xf.apply(pt(-4.0, 9.5 * side)));
        let (sdx, sdy) = (-tl.dx * reach - (stylus.x - s), -tl.dy * reach - stylus.y);
        let blur = 0.6 + 1.6 * lift;
        blurred(c, &shell, black(0.5 - 0.15 * lift), blur, sdx, sdy);
        blurred(c, &ribbon(&finger_pts, 1.0), black(0.4), blur, sdx, sdy);
        fill(c, &cart, gray(0.06));
        fill(
            c,
            &shell,
            lin(pt(stylus.x + tl.dx * 4.0, stylus.y + tl.dy * 4.0), pt(stylus.x - tl.dx * 4.0, stylus.y - tl.dy * 4.0), &[gray(0.24), gray(0.07)]),
        );
        stroke(c, &shell, 0.35, white(0.22));
        self.metal(c, &plate, None);
        for dy in [-1.4, 1.4] {
            let sp = xf.apply(pt(0.6, dy));
            fill(c, &circle(sp.x, sp.y, 0.65), gray(0.22));
        }
        self.tube(c, &finger_p, 0.8, gray(0.2), gray(0.48), gray(0.75), LineCap::Round);
        // In play, the cantilever reaches from the cartridge's nose down into the groove.
        if lift < 0.2 {
            let cant = Path::polyline(&[xf.apply(pt(4.2, 0.0)), xf.apply(pt(6.2, 0.0))]);
            stroke(c, &cant, 0.45, gray(0.75).opacity(1.0 - lift / 0.2));
        }
    }

    /// A round rod: dark edges, its body, and a line of light along the side facing the light.
    #[allow(clippy::too_many_arguments)]
    fn tube(&self, c: &mut dyn Canvas, p: &Path, w: f64, dark: Color, mid: Color, hi: Color, cap: LineCap) {
        let tl = self.to_light;
        stroke_cap(c, p, w, cap, LineJoin::Round, dark);
        stroke_cap(c, &offset(p, tl.dx * w * 0.1, tl.dy * w * 0.1), w * 0.6, cap, LineJoin::Round, mid);
        stroke_cap(c, &offset(p, tl.dx * w * 0.22, tl.dy * w * 0.22), (w * 0.2).max(0.45), cap, LineJoin::Round, hi);
    }

    fn chrome(&self, c: &mut dyn Canvas, p: &Path, w: f64, cap: LineCap) {
        self.tube(c, p, w, gray(0.24), gray(0.66), gray(1.0), cap);
    }

    /// Brushed aluminium, lit from `la`.
    fn metal(&self, c: &mut dyn Canvas, path: &Path, conic_at: Option<Point>) {
        let la = self.la;
        let b = path.bounds();
        match conic_at {
            Some(center) => fill(c, path, conic(center, la, &[gray(0.92), gray(0.62), gray(0.86), gray(0.58), gray(0.92)])),
            None => fill(
                c,
                path,
                lin(
                    pt(b.mid_x() + la.cos() * b.width / 2.0, b.mid_y() + la.sin() * b.height / 2.0),
                    pt(b.mid_x() - la.cos() * b.width / 2.0, b.mid_y() - la.sin() * b.height / 2.0),
                    &[gray(0.93), gray(0.66)],
                ),
            ),
        }
        stroke(c, path, 0.5, black(0.3));
    }
}
