//! Blender hardware. Each rigid mesh shares its top projection with the flat fallback.
//! Pose lives outside the pixel cache, so a moving arm reuses the same texture.
use std::f64::consts::FRAC_PI_2;
use std::sync::LazyLock;

use overlay_core::geom::{pt, Point, Rect};
use overlay_core::turntable::{self as t, UNIT as U};
use overlay_core::Model;

use super::util::*;
use crate::canvas::{Canvas, Image};
use crate::compose::{Compositor, LayerSpec, Transform3D};
use crate::paint::{Color, Path};
use crate::scene::{mix, snap};

struct Plate {
    image: Image,
    rect: Rect,
}

impl Plate {
    // Three texels per Blender drawing unit. Origin is relative to the spindle.
    fn new(bytes: &'static [u8], left: f64, top: f64) -> Self {
        let width = u32::from_le_bytes(bytes[..4].try_into().unwrap());
        let height = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        let image = Image::with_pixels(width, height, std::borrow::Cow::Borrowed(&bytes[8..]));
        let rect = Rect::new(left * U, -top * U, image.width as f64 * U / 3.0, image.height as f64 * U / 3.0);
        Self { image, rect }
    }
}

static DRIVE: LazyLock<Plate> = LazyLock::new(|| Plate::new(include_bytes!(concat!(env!("OUT_DIR"), "/drive.rgba")), -225., 242.));
static CRADLE: LazyLock<Plate> = LazyLock::new(|| Plate::new(include_bytes!(concat!(env!("OUT_DIR"), "/cradle.rgba")), -144., 263.));
static CABINET: LazyLock<Plate> = LazyLock::new(|| Plate::new(include_bytes!(concat!(env!("OUT_DIR"), "/cabinet.rgba")), -144., 263.));
static HUB: LazyLock<Plate> = LazyLock::new(|| {
    Plate::new(include_bytes!(concat!(env!("OUT_DIR"), "/hub.rgba")), t::PULLEY_ALONG / U - 7., t::PULLEY_OUT / U + 7.)
});
static ARM: LazyLock<Plate> = LazyLock::new(|| Plate::new(include_bytes!(concat!(env!("OUT_DIR"), "/arm.rgba")), -120., 225.));

#[derive(Clone, Copy)]
pub enum Part {
    Drive,
    Hub,
    Cradle,
    Arm,
    Cabinet,
}

pub const BELOW: &[Part] = &[Part::Drive, Part::Hub];
// The beam rides above the felt but passes underneath the walnut shoulder.
pub const ABOVE: &[Part] = &[Part::Cradle, Part::Arm, Part::Cabinet];

/// Counter-rotate the heart at each mounting position without invalidating
/// the cabinet texture on every frame of a spring animation.
fn heart_turn(m: &Model) -> Option<u64> {
    m.show_spotify_heart().then(|| {
        ((m.deck_angle.x / FRAC_PI_2).round() as i64 - 1).rem_euclid(4) as u64
    })
}

fn keys(c: &mut dyn Canvas, m: &Model) {
    let heart = heart_turn(m);
    for i in 0..if heart.is_some() { 3 } else { 2 } {
        c.save();
        c.translate(t::button_along(i), -t::DIAL_OUT);
        c.scale(U, U);
        let face = Path::rounded_rect(Rect::new(-16., -8., 32., 16.), 2., false);
        if i == t::HEART {
            fill(c, &Path::rounded_rect(Rect::new(-17.5, -9.5, 35., 19.), 3.5, false), black(0.91));
        }
        // Replace the fixed legends on the baked keycaps, preserving their bezels.
        fill(c, &face, lin(pt(-12., -8.), pt(12., 8.), &[gray(0.81), gray(0.67)]));
        if m.pressed_deck_button == Some(i) {
            fill(c, &face, black(0.34));
        }
        if i == t::HEART {
            c.rotate(heart.unwrap_or_default() as f64 * FRAC_PI_2);
            let mut p = Path::new();
            p.move_to(pt(0., 5.))
                .curve_to(pt(-11., -2.), pt(-4., -8.), pt(0., -3.))
                .curve_to(pt(4., -8.), pt(11., -2.), pt(0., 5.))
                .close();
            fill(c, &p, Color::rgb(0.68, 0.09, 0.13));
        } else {
            // Point away from the seam. The controller maps the leading key to previous.
            if i == 0 {
                c.scale(-1., 1.);
            }
            let mut p = Path::new();
            p.move_to(pt(-4.5, -4.5)).line_to(pt(2., 0.)).line_to(pt(-4.5, 4.5)).close();
            fill(c, &p, gray(0.08));
            fill(c, &Path::rect(Rect::new(2.7, -4.5, 1.8, 9.)), gray(0.08));
        }
        c.restore();
    }
}

impl Part {
    pub fn opacity(self, m: &Model) -> f64 {
        match self {
            Self::Arm if m.dock != overlay_core::Dock::Menubar => 1.0,
            _ => m.deck_presence.x.clamp(0.0, 1.0),
        }
    }

    fn plate(self) -> &'static Plate {
        match self {
            Self::Drive => &DRIVE,
            Self::Hub => &HUB,
            Self::Cradle => &CRADLE,
            Self::Cabinet => &CABINET,
            Self::Arm => &ARM,
        }
    }

    fn hinge(self, m: &Model) -> (Point, f64) {
        match self {
            Self::Hub => (pt(t::PULLEY_ALONG, -t::PULLEY_OUT), m.disc_angle * t::R / t::PULLEY_RADIUS),
            Self::Arm => (pt(t::PIVOT.along, -t::PIVOT.out), t::arm_angle(m.arm_travel.x)),
            _ => (pt(0., 0.), 0.),
        }
    }

    fn shadow(c: &mut dyn Canvas, m: &Model) {
        let lift = m.arm_lift.x.clamp(0., 1.);
        let a = pt(t::PIVOT.along, -t::PIVOT.out);
        let b = pt(a.x + t::REACH, a.y);
        c.save();
        c.translate(0.5, 0.9 + 1.8 * lift);
        c.fill_blurred(&line_outline(a, b, 3.7, true), black(0.66 - 0.25 * lift), 0.65 + lift);
        c.fill_blurred(&circle(b.x, b.y, 4.5), black(0.6), 0.75 + lift);
        c.restore();
    }

    fn paint(self, c: &mut dyn Canvas, m: &Model) {
        let plate = self.plate();
        c.draw_image(&plate.image, plate.rect);
        if matches!(self, Self::Cabinet) {
            if m.output_level.is_some() {
                c.save();
                c.translate(t::DIAL_ALONG, -t::DIAL_OUT);
                c.rotate((m.knob.x - 0.5) * t::DIAL_SWEEP);
                fill(c, &Path::rounded_rect(Rect::new(-0.47, -4.9, 0.94, 2.6), 0.4, false), white(0.95));
                c.restore();
            }
            keys(c, m);
        }
    }

    pub fn flat(self, c: &mut dyn Canvas, m: &Model) {
        let (pivot, angle) = self.hinge(m);
        c.save();
        c.rotate(FRAC_PI_2 - m.deck_angle.x);
        c.translate(pivot.x, pivot.y);
        c.rotate(angle);
        c.translate(-pivot.x, -pivot.y);
        if matches!(self, Self::Arm) {
            Self::shadow(c, m);
        }
        self.paint(c, m);
        c.restore();
    }

    pub fn layer(self, comp: &mut dyn Compositor, m: &Model, center: Point, pose: &Transform3D, opacity: f64) {
        let (id, key) = match self {
            Self::Drive => ("deck-drive", 0),
            Self::Hub => ("deck-hub", 0),
            Self::Cradle => ("deck-cradle", 0),
            Self::Cabinet => {
                let level = if m.output_level.is_some() { snap(m.knob.x, 1024.) + 1 } else { 0 };
                let pressed = m.pressed_deck_button.map_or(0, |i| i as u64 + 1);
                ("deck-body", mix(mix(level, pressed), heart_turn(m).map_or(0, |turn| turn + 1)))
            }
            Self::Arm => ("deck-arm", snap(m.arm_lift.x, 64.)),
        };
        let rotate = |p: Point, a| {
            Transform3D::translate(-p.x, -p.y, 0.).then(&Transform3D::rotate(a, 0., 0., 1.)).then(&Transform3D::translate(p.x, p.y, 0.))
        };
        let (pivot, angle) = self.hinge(m);
        let transform =
            rotate(pt(center.x + pivot.x, center.y + pivot.y), angle).then(&rotate(center, FRAC_PI_2 - m.deck_angle.x)).then(pose);
        let r = self.plate().rect;
        let pad = if matches!(self, Self::Arm) { 6. } else { 0. };
        let bounds = Rect::new(center.x + r.x - pad, center.y + r.y - pad, r.width + pad * 2., r.height + pad * 2.);
        let spec = LayerSpec { id, bounds, transform, opacity, content_key: Some(key) };
        let Some(renderer) = comp.meshes() else {
            comp.layer(&spec, &mut |c| super::at_center(c, center, |c| {
                if matches!(self, Self::Arm) {
                    Self::shadow(c, m);
                }
                self.paint(c, m);
            }));
            return;
        };
        let mut solid = spec;
        let geometry: &[u8] = match self {
            Self::Drive => include_bytes!("../../../../../assets/solstice/drive.mesh"),
            Self::Hub => include_bytes!("../../../../../assets/solstice/hub.mesh"),
            Self::Cradle => include_bytes!("../../../../../assets/solstice/cradle.mesh"),
            Self::Cabinet => include_bytes!("../../../../../assets/solstice/cabinet.mesh"),
            Self::Arm => {
                let shadow = LayerSpec { id: "pickup-shadow", ..solid.clone() };
                renderer.layer(&shadow, &mut |c| super::at_center(c, center, |c| Self::shadow(c, m)));
                // Raise the cartridge about the bearing, leaving its shadow on the record.
                let x = center.x + pivot.x;
                let pitch = -2.5 * m.arm_lift.x.clamp(0., 1.) / t::REACH;
                solid.transform = Transform3D::translate(-x, 0., -3.)
                    .then(&Transform3D::rotate(pitch, 0., 1., 0.))
                    .then(&Transform3D::translate(x, 0., 3.))
                    .then(&transform);
                solid.content_key = Some(0);
                include_bytes!("../../../../../assets/solstice/arm.mesh")
            }
        };
        renderer.mesh_layer(&solid, geometry, center, U, &mut |c| super::at_center(c, center, |c| self.paint(c, m)));
    }
}

#[cfg(test)]
#[test]
fn embedded_plates_match_the_original_png_pixels() {
    for (plate, png) in [
        (&*DRIVE, &include_bytes!("../../../../../assets/solstice/drive.png")[..]),
        (&*CRADLE, &include_bytes!("../../../../../assets/solstice/cradle.png")[..]),
        (&*CABINET, &include_bytes!("../../../../../assets/solstice/cabinet.png")[..]),
        (&*HUB, &include_bytes!("../../../../../assets/solstice/hub.png")[..]),
        (&*ARM, &include_bytes!("../../../../../assets/solstice/arm.png")[..]),
    ] {
        let expected = Image::decode(png).unwrap();
        assert_eq!((plate.image.width, plate.image.height), (expected.width, expected.height));
        assert!(plate.image.pixels == expected.pixels);
    }
}
