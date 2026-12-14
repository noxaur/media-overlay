//! Solstice's mechanical layout, shared by the renderer and pointer controller.
//! The deck frame is centred on the record. "out" points toward the cabinet,
//! "along" runs from the volume knob to the pulley. Screen coordinates are y up.

use crate::geom::{vec2, Vector};
use crate::model::metrics;

mod solstice;
pub use solstice::*;

pub const R: f64 = metrics::DISC_RADIUS;
/// Blender's overhead drawing uses a 200-unit radius.
pub const UNIT: f64 = R / 200.0;
pub const PLATTER_RADIUS: f64 = R + 1.2;
pub const LABEL_RADIUS: f64 = 65.82 * UNIT;
pub const RUN_OUT: f64 = 86.95 * UNIT;
pub const GROOVE_OUTER: f64 = 188.0 * UNIT;
pub const GROOVE_INNER: f64 = 89.0 * UNIT;
pub const DROP_LIMIT: f64 = (GROOVE_OUTER + R) / 2.0;

pub const BODY_INNER: f64 = 205.0 * UNIT;
pub const BODY_OUTER: f64 = 260.0 * UNIT;
pub const BODY_MID: f64 = (BODY_INNER + BODY_OUTER) / 2.0;
pub const BODY_START: f64 = -141.0 * UNIT;
pub const BODY_END: f64 = 138.0 * UNIT;
pub const DIAL_RADIUS: f64 = 13.5 * UNIT;
pub const DIAL_SWEEP: f64 = 1.5 * std::f64::consts::PI;
pub const KEY_WIDTH: f64 = 32.0 * UNIT;
pub const KEY_HEIGHT: f64 = 16.0 * UNIT;
pub const PULLEY_RADIUS: f64 = 22.0 * UNIT;

pub const HEART: usize = 2;

/// Quarter turns needed to keep the legends upright at the nearest mounting position.
pub fn legend_turn(angle: f64) -> u8 {
    ((angle / std::f64::consts::FRAC_PI_2).round() as i64).rem_euclid(4) as u8
}

/// The first key in reading order is previous, even when the cabinet is inverted.
pub fn previous_key(angle: f64) -> usize {
    usize::from(legend_turn(angle) >= 2)
}

pub fn button_along(i: usize) -> f64 {
    if i == HEART { 3.5 * UNIT } else { KEYS[i] }
}

/// A point in the deck frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Local {
    pub along: f64,
    pub out: f64,
}

/// Stylus position for a point in the song (0...1).
pub fn stylus(progress: f64) -> f64 {
    GROOVE_OUTER + (GROOVE_INNER - GROOVE_OUTER) * progress.clamp(0.0, 1.0)
}

pub fn progress(stylus: f64) -> f64 {
    (stylus - GROOVE_OUTER) / (GROOVE_INNER - GROOVE_OUTER)
}

/// Screen offset (y up) from the record's centre for a point in the deck frame.
pub fn screen(along: f64, out: f64, angle: f64) -> Vector {
    let u = vec2(angle.cos(), angle.sin()); // toward the body
    let v = vec2(angle.sin(), -angle.cos()); // along the body
    vec2(u.dx * out + v.dx * along, u.dy * out + v.dy * along)
}

/// The deck frame point under a screen offset (y up) from the record's centre.
pub fn local(rel: Vector, angle: f64) -> Local {
    let out = rel.dx * angle.cos() + rel.dy * angle.sin();
    let along = rel.dx * angle.sin() - rel.dy * angle.cos();
    Local { along, out }
}

/// Clockwise from the parked beam. The pivot, spindle and stylus form a triangle.
pub fn arm_angle(radius: f64) -> f64 {
    let d = PIVOT.along.hypot(PIVOT.out);
    let cos = (d * d + REACH * REACH - radius.clamp(GROOVE_INNER, REST).powi(2)) / (2.0 * d * REACH);
    (PIVOT.out.atan2(-PIVOT.along) - cos.clamp(-1.0, 1.0).acos()).max(0.0)
}

pub fn pickup(angle: f64) -> Local {
    Local { along: PIVOT.along + REACH * angle.cos(), out: PIVOT.out - REACH * angle.sin() }
}

/// Apply pointer displacement at the *head*, even for a grab near the pivot.
/// This preserves the grab offset without amplifying small shaft movements.
pub fn cue_radius(start: f64, delta: Vector, deck_angle: f64) -> f64 {
    let head = pickup(arm_angle(start));
    let d = local(delta, deck_angle);
    let angle = (PIVOT.out - head.out - d.out).atan2(head.along + d.along - PIVOT.along);
    let point = pickup(angle.clamp(0.0, arm_angle(GROOVE_INNER)));
    point.along.hypot(point.out).clamp(GROOVE_INNER, REST)
}

pub fn button(rel: Vector, angle: f64, heart: bool) -> Option<usize> {
    let p = local(rel, angle);
    if (p.out - DIAL_OUT).abs() > KEY_HEIGHT / 2.0 + 3.0 {
        return None;
    }
    if heart && (p.along - button_along(HEART)).abs() <= 18.0 * UNIT {
        return Some(HEART);
    }
    let i = usize::from(p.along >= (button_along(0) + button_along(1)) / 2.0);
    ((p.along - button_along(i)).abs() <= KEY_WIDTH / 2.0 + 2.0).then_some(i)
}

pub fn hits_body(rel: Vector, angle: f64) -> bool {
    let p = local(rel, angle);
    (BODY_START..=BODY_END).contains(&p.along) && (BODY_INNER..=BODY_OUTER).contains(&p.out)
}

pub fn hits_loop(rel: Vector, angle: f64) -> bool {
    let p = local(rel, angle);
    (R..=225.0 * UNIT).contains(&-p.along) && p.out.abs() <= 25.0 * UNIT
}

pub fn hits_pulley(rel: Vector, angle: f64) -> bool {
    let p = local(rel, angle);
    (p.along - PULLEY_ALONG).hypot(p.out - PULLEY_OUT) <= PULLEY_RADIUS + 3.0
}

pub fn hits_dial(rel: Vector, angle: f64) -> bool {
    let p = local(rel, angle);
    (p.along - DIAL_ALONG).hypot(p.out - DIAL_OUT) <= DIAL_RADIUS + 2.0
}

pub fn hits_arm(rel: Vector, angle: f64, radius: f64) -> bool {
    let p = local(rel, angle);
    // Grabbing the solid shoulder should rotate the deck, never lift the hidden bearing.
    if p.out >= BODY_INNER && p.along < PIVOT.along + 16.0 * UNIT {
        return false;
    }
    let head = pickup(arm_angle(radius));
    let dx = head.along - PIVOT.along;
    let dy = head.out - PIVOT.out;
    let x = p.along - PIVOT.along;
    let y = p.out - PIVOT.out;
    let t = ((x * dx + y * dy) / (REACH * REACH)).clamp(0.0, 1.0);
    (x - dx * t).hypot(y - dy * t) < if t > 0.9 { 8.0 } else { 5.0 }
}
