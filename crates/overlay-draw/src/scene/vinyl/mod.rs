//! The record as vinyl on a compact walnut deck.
//! Geometry lives in `overlay_core::turntable` so hit testing matches the drawing.

mod deck;
mod label;
mod record;
mod surface;
mod util;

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
    let hardware = |c: &mut dyn Canvas, parts: &[deck::Part]| {
        for &part in parts {
            let alpha = part.opacity(m);
            if alpha <= 0.001 {
                continue;
            }
            if alpha < 0.999 {
                c.begin_layer(alpha, BlendMode::Normal);
            }
            part.flat(c, m);
            if alpha < 0.999 {
                c.end_layer();
            }
        }
    };
    hardware(c, deck::BELOW);
    record::draw_record(c, m, n);
    hardware(c, deck::ABOVE);
    c.restore();
}

/// Draws around `center`, which the parts below are drawn around the origin of.
fn at_center(c: &mut dyn Canvas, center: Point, draw: impl FnOnce(&mut dyn Canvas)) {
    c.save();
    c.translate(center.x, center.y);
    draw(c);
    c.restore();
}

pub(super) fn clear_cover_cache() {
    label::COVERS.clear();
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
    for &part in deck::BELOW {
        let alpha = opacity * part.opacity(m);
        if alpha > 0.001 {
            part.layer(comp, m, center, pose, alpha);
        }
    }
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
        if part == record::Part::Surface {
            use crate::paint::SpanShader;
            let vinyl = record::surface(m, n);
            // Native hosts cache the fully lit fill. The GPU compositor can
            // keep the unlit coefficients and change only the lighting.
            let spec = LayerSpec { id, bounds: own, transform, opacity, content_key: vinyl.key() };
            let material = vinyl.parameters();
            comp.vinyl_layer(&spec, &material, &mut |c| {
                at_center(c, center, |c| record::draw_surface(c, std::rc::Rc::new(vinyl.clone())));
            });
            continue;
        }
        if part == record::Part::Base {
            if let Some(renderer) = comp.meshes() {
                let mesh = include_bytes!("../../../../../assets/solstice/platter.mesh");
                // The rim is shaded entirely by the mesh shader. Keep only a tiny
                // placeholder texture for the shared layer descriptor.
                let base = LayerSpec::new(id, Rect::new(center.x, center.y, 1., 1.)).transform(transform).key(0);
                renderer.mesh_layer(&base, mesh, center, overlay_core::turntable::UNIT, &mut |_| {});
                continue;
            }
        }
        let spec = LayerSpec { id, bounds: own, transform, opacity, content_key: Some(record::part_key(m, n, part)) };
        comp.layer(&spec, &mut |c| at_center(c, center, |c| record::draw_part(c, m, n, part)));
    }
    // The compositor now owns the rotating print.
    label::COVERS.release_tint();
    for &part in deck::ABOVE {
        let alpha = opacity * part.opacity(m);
        if alpha > 0.001 {
            part.layer(comp, m, center, pose, alpha);
        }
    }
}
