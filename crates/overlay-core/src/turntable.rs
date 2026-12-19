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

/// A front key on the cabinet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeckKey {
    /// Brings the Spotify app to the front.
    Spotify,
    /// Toggles the current song in Spotify's Liked Songs.
    Heart,
    Previous,
    Next,
}

/// The front keys in screen reading order (left to right, or top to bottom). Optional keys stack
/// before Previous and Next, which are always last. To add a key, add a `DeckKey`, decide when it
/// shows in `Model::deck_keys`, print its legend in `scene::vinyl::deck` and handle it in the
/// controller. Rows longer than `MAX_KEYS` need a longer bed baked (`scripts/solstice_parts.py`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyRow {
    keys: [DeckKey; MAX_KEYS],
    len: usize,
}

impl KeyRow {
    pub fn new(extras: &[DeckKey]) -> KeyRow {
        assert!(extras.len() + 2 <= MAX_KEYS, "the cabinet has room for {MAX_KEYS} keys");
        let mut keys = [DeckKey::Next; MAX_KEYS];
        keys[..extras.len()].copy_from_slice(extras);
        keys[extras.len()] = DeckKey::Previous;
        KeyRow { keys, len: extras.len() + 2 }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn keys(&self) -> &[DeckKey] {
        &self.keys[..self.len]
    }

    pub fn contains(&self, key: DeckKey) -> bool {
        self.keys().contains(&key)
    }

    /// The key in physical slot `slot` (see `slot_along`) with the cabinet at `angle`.
    pub fn key_in_slot(&self, slot: usize, angle: f64) -> DeckKey {
        self.keys[reading_index(slot, self.len, angle)]
    }

    /// The physical slot of `key` with the cabinet at `angle`.
    pub fn slot_of(&self, key: DeckKey, angle: f64) -> Option<usize> {
        let i = self.keys().iter().position(|&k| k == key)?;
        Some(reading_index(i, self.len, angle))
    }

    /// Each occupied slot with its key, in slot order.
    pub fn slots(&self, angle: f64) -> impl Iterator<Item = (usize, DeckKey)> + '_ {
        (0..self.len).map(move |slot| (slot, self.key_in_slot(slot, angle)))
    }
}

/// Reading order runs toward higher slots while the cabinet is upright or on the right, and toward
/// lower slots when it is inverted. The map is its own inverse.
fn reading_index(i: usize, len: usize, angle: f64) -> usize {
    if reads_up_the_deck(angle) { i } else { len - 1 - i }
}

/// Whether screen reading order runs toward the dial (decreasing "along"), as it does with the cabinet on the
/// left or bottom.
fn reads_up_the_deck(angle: f64) -> bool {
    legend_turn(angle) >= 2
}

/// Quarter turns needed to keep the legends upright at the nearest mounting position.
pub fn legend_turn(angle: f64) -> u8 {
    ((angle / std::f64::consts::FRAC_PI_2).round() as i64).rem_euclid(4) as u8
}

/// Where a physical key slot sits along the deck. Slots 0 and 1 are where the rig models Next and
/// Previous; extra slots continue toward the volume dial at the same pitch, where the bed is stretched.
pub fn slot_along(slot: usize) -> f64 {
    KEYS[1] - KEY_PITCH * slot as f64
}

/// The turn, in the deck's frame, that keeps a key's legend upright on screen at any deck angle. Back
/// always points left and forward right, however the cabinet is turned.
pub fn upright(angle: f64) -> f64 {
    angle - std::f64::consts::FRAC_PI_2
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

/// The physical slot and key under a screen offset from the record's centre.
pub fn button(rel: Vector, angle: f64, row: &KeyRow) -> Option<(usize, DeckKey)> {
    let p = local(rel, angle);
    if (p.out - DIAL_OUT).abs() > KEY_HEIGHT / 2.0 + 3.0 {
        return None;
    }
    let slot = ((KEYS[1] - p.along) / KEY_PITCH).round();
    if !(0.0..row.len() as f64).contains(&slot) {
        return None;
    }
    let slot = slot as usize;
    ((p.along - slot_along(slot)).abs() <= KEY_WIDTH / 2.0 + 2.0).then(|| (slot, row.key_in_slot(slot, angle)))
}

pub fn hits_body(rel: Vector, angle: f64) -> bool {
    body_contains(local(rel, angle))
}

fn body_contains(p: Local) -> bool {
    (BODY_START..=BODY_END).contains(&p.along) && (BODY_INNER..=BODY_OUTER).contains(&p.out)
}

pub fn hits_loop(rel: Vector, angle: f64) -> bool {
    let p = local(rel, angle);
    (R..=225.0 * UNIT).contains(&-p.along) && p.out.abs() <= 25.0 * UNIT
}

pub fn hits_pulley(rel: Vector, angle: f64) -> bool {
    pulley_contains(local(rel, angle))
}

fn pulley_contains(p: Local) -> bool {
    (p.along - PULLEY_ALONG).hypot(p.out - PULLEY_OUT) <= PULLEY_RADIUS + 3.0
}

pub fn hits_dial(rel: Vector, angle: f64) -> bool {
    let p = local(rel, angle);
    (p.along - DIAL_ALONG).hypot(p.out - DIAL_OUT) <= DIAL_RADIUS + 2.0
}

const HEAD_RADIUS: f64 = 8.0;

/// Prepare the hardware that extends outside the disc hit radius once per grid.
/// In cabinet modes the disc covers the loop and the body covers the keys and dial.
/// Hidden mode has only the arm.
pub(crate) fn hardware_hit_test(angle: f64, radius: f64, cabinet: bool) -> impl Fn(Vector) -> (bool, bool) {
    let (sin, cos) = angle.sin_cos();
    let head = pickup(arm_angle(radius));
    let left = BODY_START.min(PIVOT.along - HEAD_RADIUS);
    let right = BODY_END.max(PIVOT.along + REACH + HEAD_RADIUS).max(PULLEY_ALONG + PULLEY_RADIUS + 3.0);
    move |rel| {
        let out = rel.dx * cos + rel.dy * sin;
        let along = rel.dx * sin - rel.dy * cos;
        if !(PIVOT.out - REACH - HEAD_RADIUS..=BODY_OUTER).contains(&out) || !(left..=right).contains(&along) {
            return (false, false);
        }
        let p = Local { along, out };
        if cabinet && (body_contains(p) || pulley_contains(p)) {
            return (true, false);
        }
        // Only these samples can change when the arm moves.
        (arm_contains(p, head), true)
    }
}

pub fn hits_arm(rel: Vector, angle: f64, radius: f64) -> bool {
    arm_contains(local(rel, angle), pickup(arm_angle(radius)))
}

fn arm_contains(p: Local, head: Local) -> bool {
    // Grabbing the solid shoulder should rotate the deck, never lift the hidden bearing.
    if p.out >= BODY_INNER && p.along < PIVOT.along + 16.0 * UNIT {
        return false;
    }
    let dx = head.along - PIVOT.along;
    let dy = head.out - PIVOT.out;
    let x = p.along - PIVOT.along;
    let y = p.out - PIVOT.out;
    let t = ((x * dx + y * dy) / (REACH * REACH)).clamp(0.0, 1.0);
    (x - dx * t).hypot(y - dy * t) < if t > 0.9 { HEAD_RADIUS } else { 5.0 }
}
