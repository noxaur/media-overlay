//! The record as vinyl on a compact teak linear-tracking deck.
//! Geometry lives in `overlay_core::turntable` so hit testing matches the drawing.

mod deck;
mod grooves;
mod label;
mod record;
mod surface;
mod util;
mod wood;

pub mod snapshot;

use overlay_core::geom::{Point, Rect};
use overlay_core::{Model, Vec3};

use crate::canvas::Canvas;
use crate::compose::{Compositor, LayerSpec, Transform3D};
use crate::paint::BlendMode;

/// The record and its deck are drawn in one square this many points wide, centred on the record.
pub const ASSEMBLY_SIZE: f64 = 400.0;

/// Record and deck together (SwiftUI's `VinylAssembly`), flat, centred on `center` in scene coordinates.
/// `n` is the disc's surface normal for lighting. The caller tilts, bobs, fades and scales the result as one layer.
pub fn draw_vinyl_assembly(c: &mut dyn Canvas, m: &Model, n: Vec3, center: Point) {
    c.save();
    c.translate(center.x, center.y);
    // No bass pulse here: the record, platter and deck are one rigid machine (the scribble still pulses).
    record::draw_record(c, m, n);
    // The deck folds away when it isn't shown with the record.
    let presence = m.deck_presence.x.clamp(0.0, 1.0);
    if presence > 0.001 {
        let grouped = presence < 0.999;
        if grouped {
            c.begin_layer(presence, BlendMode::Normal);
        }
        deck::draw_deck(c, m);
        if grouped {
            c.end_layer();
        }
    }
    c.restore();
}

/// The record and deck as separate layers, placed by `pose` over `bounds` (the assembly's square in the
/// scene), at `opacity`. Each layer names what its pixels depend on, so a compositor redraws only the ones
/// that changed; the print and the label are drawn once and turned by their layer, as the record spins.
/// While the whole machine fades, its parts would show through one another, so it is one layer then.
pub fn draw_vinyl_layers(comp: &mut dyn Compositor, m: &Model, n: Vec3, center: Point, bounds: Rect, pose: &Transform3D, opacity: f64) {
    if opacity < 0.999 {
        let spec = LayerSpec { id: "disc", bounds, transform: *pose, opacity, content_key: None };
        comp.layer(&spec, &mut |c| draw_vinyl_assembly(c, m, n, center));
        return;
    }
    // The record's turn, about its centre, before the pose.
    let spin = Transform3D::translate(-center.x, -center.y, 0.0)
        .then(&Transform3D::rotate(m.disc_angle, 0.0, 0.0, 1.0))
        .then(&Transform3D::translate(center.x, center.y, 0.0))
        .then(pose);
    // An error record, when something keeps the music away: it covers the print, grooves and label, and
    // turns itself (its shader knows how far), so its layer only follows the pose.
    let (shown, opaque) = crate::scene::dream::shown(m);
    for part in record::Part::ALL {
        if part == record::Part::Print && !m.picture_disc {
            continue;
        }
        if opaque && matches!(part, record::Part::Print | record::Part::Surface | record::Part::Label) {
            continue;
        }
        if part == record::Part::Top && !shown.is_empty() {
            let reach = overlay_core::turntable::PLATTER_RADIUS + 1.0;
            let own = Rect::new(center.x - reach, center.y - reach, 2.0 * reach, 2.0 * reach);
            let spec = LayerSpec { id: "record-dream", bounds: own, transform: *pose, opacity, content_key: None };
            comp.layer(&spec, &mut |c| crate::scene::dream::draw_shown(c, &shown, center, overlay_core::turntable::R));
        }
        let id = match part {
            record::Part::Base => "record-base",
            record::Part::Print => "record-print",
            record::Part::Surface => "record-surface",
            record::Part::Label => "record-label",
            record::Part::Top => "record-top",
        };
        let transform = if part.spins() { spin } else { *pose };
        // Only as big as the part: the platter with its shadow and the record's edge as it tilts, or just
        // the record. A smaller layer is less to clear and hand to the screen each time it changes.
        let reach = match part {
            record::Part::Base => overlay_core::turntable::PLATTER_RADIUS + 8.0,
            _ => overlay_core::turntable::PLATTER_RADIUS + 1.0,
        };
        let own = Rect::new(center.x - reach, center.y - reach, 2.0 * reach, 2.0 * reach);
        let spec = LayerSpec { id, bounds: own, transform, opacity, content_key: Some(record::part_key(m, n, part)) };
        comp.layer(&spec, &mut |c| {
            c.save();
            c.translate(center.x, center.y);
            record::draw_part(c, m, n, part);
            c.restore();
        });
    }
    let presence = m.deck_presence.x.clamp(0.0, 1.0);
    if presence <= 0.001 {
        return;
    }
    if presence < 0.999 {
        // Fading in or out: one layer, so the motor's cap isn't faded a second time over the body.
        let spec = LayerSpec { id: "deck-body", bounds, transform: *pose, opacity: opacity * presence, content_key: None };
        comp.layer(&spec, &mut |c| {
            c.save();
            c.translate(center.x, center.y);
            deck::draw_deck_part(c, m, deck::Mode::All);
            c.restore();
        });
        return;
    }
    let body = LayerSpec { id: "deck-body", bounds, transform: *pose, opacity, content_key: Some(deck::body_key(m)) };
    comp.layer(&body, &mut |c| {
        c.save();
        c.translate(center.x, center.y);
        deck::draw_deck_part(c, m, deck::Mode::Body);
        c.restore();
    });
    // The puck's cap turns with the motor: a small layer, redrawn every frame.
    let pb = deck::puck_bounds(m);
    let puck = LayerSpec {
        id: "deck-puck",
        bounds: Rect::new(center.x + pb.x, center.y + pb.y, pb.width, pb.height),
        transform: *pose,
        opacity,
        content_key: None,
    };
    comp.layer(&puck, &mut |c| {
        c.save();
        c.translate(center.x, center.y);
        deck::draw_deck_part(c, m, deck::Mode::Puck);
        c.restore();
    });
}