//! The vinyl turntable, laid out like a wall-mounted linear-tracking deck.
//! The body hangs on the wall behind the record, over its back edge; the arm comes out of a slot in the
//! body's front face and leans down to the grooves; a belt runs from a motor puck beside the body round
//! the platter; a wire handle sticks out of the platter. Shared geometry for drawing and hit testing.
//!
//! Positions are in the deck's own frame, centred on the record:
//!   `out`   distance from the record's centre toward the wall the body hangs on,
//!   `along` distance along the body (to the right when the body sits on top).
//! `angle` is where the body sits around the record, counter-clockwise in screen space (y up):
//! π/2 puts it on top, 0 on the right.

use crate::geom::{vec2, Vector};
use crate::model::metrics;

pub const R: f64 = metrics::DISC_DIAMETER / 2.0;

/// The teak body. Its back is against the wall just past the record's rim; its front overhangs the record.
pub const BODY_OUTER: f64 = R + 3.0;
pub const BODY_THICKNESS: f64 = 22.0;
pub const BODY_INNER: f64 = BODY_OUTER - BODY_THICKNESS;
/// How far the body stands up off the record; drawn as a block with parallax.
pub const BODY_HEIGHT: f64 = 18.0;
pub const BODY_START: f64 = -R * 0.46;
pub const BODY_END: f64 = R * 1.1;
pub const BODY_CORNER: f64 = 0.8;
pub const BODY_MID: f64 = BODY_INNER + BODY_THICKNESS / 2.0;

/// Cross-section: a raised rail along the back that rolls down to a lower shelf in front,
/// running the full length (the cut ends show that profile). Heights are fractions of `BODY_HEIGHT`.
pub const RAIL_DEPTH: f64 = 6.5;
pub const END_CAP: f64 = 0.0;
pub const SHELF_HEIGHT: f64 = 0.8;
pub const POCKET_FLOOR_HEIGHT: f64 = 0.7;

/// The slot in the body's front face that the carriage runs in.
pub const SLOT_OUT: f64 = BODY_INNER;
pub const SLOT_START: f64 = DIAL_ALONG + POCKET_HALF_WIDTH + 4.0;
pub const SLOT_END: f64 = BODY_END - 6.0;
/// Where the carriage parks, against its stop.
pub const CARRIAGE_REST: f64 = REST + ARM_LEAN;

/// The carriage sits this far along from the stylus: the arm leans out of the slot toward the right.
pub const ARM_LEAN: f64 = -R * 0.42;

/// Stylus travel along the radius: outer groove to run-out, and the rest just past the platter.
pub const GROOVE_OUTER: f64 = R * 0.955;
pub const GROOVE_INNER: f64 = R * 0.49;
pub const REST: f64 = R * 1.12;
/// Set down inside this the arm lands on the record; beyond it, on its rest. Halfway from the outer groove to the rim.
pub const DROP_LIMIT: f64 = (GROOVE_OUTER + R) / 2.0;
pub const LABEL_RADIUS: f64 = R * 0.41;
/// The smooth run-out between the last groove and the label.
pub const RUN_OUT: f64 = R * 0.445;

/// The start dial, on the ledge at the body's left end.
pub const DIAL_ALONG: f64 = BODY_START + 14.0;
pub const DIAL_OUT: f64 = BODY_INNER + POCKET_DEPTH - POCKET_HALF_WIDTH;
/// The dial sits in a U-shaped pocket cut down into the top, open to the front.
pub const POCKET_HALF_WIDTH: f64 = DIAL_RADIUS + 2.6;
/// Deep enough for the big knob: the pocket runs on into the rail behind it.
pub const POCKET_DEPTH: f64 = 19.2;

pub const KEY_WIDTH: f64 = 15.0;
pub const KEY_HEIGHT: f64 = 8.0;
/// The keys sit on the raised shelf, so on screen they show about this far back from their footprint.
pub const KEY_LIFT: f64 = BODY_HEIGHT * 0.6 * SHELF_HEIGHT;

/// Previous and next: two small keys set into the shelf's front lip at the right end.
pub fn button_along(i: usize) -> f64 {
    BODY_END - END_CAP - 2.6 - KEY_WIDTH / 2.0 - (KEY_WIDTH + 2.4) * (1.0 - i as f64)
}

/// The volume knob.
pub const DIAL_RADIUS: f64 = 8.0;
/// The knob's top sits at shelf height, so on screen it shows this far back from its footprint.
pub const DIAL_LIFT: f64 = BODY_HEIGHT * 0.6 * SHELF_HEIGHT;
/// Its travel: from -135° (silent) to +135° (full), measured from straight back.
pub const DIAL_SWEEP: f64 = 1.5 * std::f64::consts::PI;

/// The motor puck beside the body's right end; the belt runs from it round the platter.
pub const KNOB_ALONG: f64 = R * 1.2;
pub const KNOB_OUT: f64 = R * 0.47;
pub const KNOB_RADIUS: f64 = 10.5;
/// A thin aluminium lip shows under the record's edge, more of it on the side the tilt reveals.
pub const PLATTER_RADIUS: f64 = R + 1.2;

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

/// Which of the two front buttons is under the pointer (0 previous, 1 next).
pub fn button(rel: Vector, angle: f64) -> Option<usize> {
    let p = local(rel, angle);
    let near = BODY_INNER + 1.8 + KEY_LIFT;
    if p.out < near - 2.5 || p.out > near + KEY_HEIGHT + 2.5 {
        return None;
    }
    (0..2).find(|&i| (p.along - button_along(i)).abs() <= KEY_WIDTH / 2.0 + 1.0)
}

pub fn hits_body(rel: Vector, angle: f64) -> bool {
    let p = local(rel, angle);
    // The raised top shows further back than the footprint, so it counts too.
    p.along >= BODY_START - 2.0
        && p.along <= BODY_END + 2.0
        && p.out >= BODY_INNER - 2.0
        && p.out <= BODY_OUTER + BODY_HEIGHT * 0.6 + 2.0
}

pub fn hits_knob(rel: Vector, angle: f64) -> bool {
    let p = local(rel, angle);
    (p.along - KNOB_ALONG).hypot(p.out - KNOB_OUT) <= KNOB_RADIUS + 3.0
}

/// The knob's angle (0 = pointing straight back, clockwise positive) under a pointer.
pub fn dial_angle(rel: Vector, angle: f64) -> f64 {
    let p = local(rel, angle);
    (p.along - DIAL_ALONG).atan2(p.out - DIAL_OUT - DIAL_LIFT)
}

/// Within a few points of the knob's centre, where the pointer's angle round it is unreliable.
pub fn near_dial_centre(rel: Vector, angle: f64) -> bool {
    let p = local(rel, angle);
    (p.along - DIAL_ALONG).hypot(p.out - DIAL_OUT - DIAL_LIFT) < 3.0
}

pub fn hits_dial(rel: Vector, angle: f64) -> bool {
    let p = local(rel, angle);
    (p.along - DIAL_ALONG).hypot(p.out - DIAL_OUT - DIAL_LIFT) <= DIAL_RADIUS + 3.0
}

/// On the arm or its headshell, with the stylus at `stylus`.
pub fn hits_arm(rel: Vector, angle: f64, stylus: f64) -> bool {
    let p = local(rel, angle);
    let (a0, o0) = (stylus + ARM_LEAN, SLOT_OUT); // carriage
    let (a1, o1) = (stylus, 0.0); // stylus
    let (dx, dy) = (a1 - a0, o1 - o0);
    let t = (((p.along - a0) * dx + (p.out - o0) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    let d = (p.along - (a0 + dx * t)).hypot(p.out - (o0 + dy * t));
    d < if t > 0.8 { 11.0 } else { 7.0 }
}
