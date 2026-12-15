//! Blender hardware. Each rigid mesh shares its top projection with the flat fallback.
//! Pose lives outside the pixel cache, so a moving arm reuses the same texture.
use std::f64::consts::FRAC_PI_2;
use std::sync::LazyLock;

use overlay_core::geom::{pt, Point, Rect};
use overlay_core::turntable::{self as t, DeckKey, UNIT as U};
use overlay_core::Model;

use super::util::*;
use crate::canvas::{Canvas, Image};
use crate::compose::{Compositor, LayerSpec, Transform3D};
use crate::paint::{Color, Path, StrokeStyle};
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
/// The cabinet for each key row length (2, 3, 4): its pocket is carved to fit the row's bed.
static CABINET: [LazyLock<Plate>; 3] = [
    LazyLock::new(|| Plate::new(include_bytes!(concat!(env!("OUT_DIR"), "/cabinet2.rgba")), -144., 263.)),
    LazyLock::new(|| Plate::new(include_bytes!(concat!(env!("OUT_DIR"), "/cabinet3.rgba")), -144., 263.)),
    LazyLock::new(|| Plate::new(include_bytes!(concat!(env!("OUT_DIR"), "/cabinet4.rgba")), -144., 263.)),
];
static CABINET_MESH: [&[u8]; 3] = [
    include_bytes!("../../../../../assets/solstice/cabinet2.mesh"),
    include_bytes!("../../../../../assets/solstice/cabinet3.mesh"),
    include_bytes!("../../../../../assets/solstice/cabinet4.mesh"),
];
/// The black bed the keys sit in, stretched toward the dial for longer rows.
static KEYBED: [LazyLock<Plate>; 3] = [
    LazyLock::new(|| Plate::new(include_bytes!(concat!(env!("OUT_DIR"), "/keybed2.rgba")), bed_left(2), bed_top())),
    LazyLock::new(|| Plate::new(include_bytes!(concat!(env!("OUT_DIR"), "/keybed3.rgba")), bed_left(3), bed_top())),
    LazyLock::new(|| Plate::new(include_bytes!(concat!(env!("OUT_DIR"), "/keybed4.rgba")), bed_left(4), bed_top())),
];
static KEYBED_MESH: [&[u8]; 3] = [
    include_bytes!("../../../../../assets/solstice/keybed2.mesh"),
    include_bytes!("../../../../../assets/solstice/keybed3.mesh"),
    include_bytes!("../../../../../assets/solstice/keybed4.mesh"),
];
/// A blank keycap, modelled at the Previous slot (`KEYS[0]`) and moved to each slot it fills. Only the
/// row's two ends are rounded: the dial end, the pulley end, and square caps between.
struct Keycap {
    plate: LazyLock<Plate>,
    mesh: &'static [u8],
}

fn key_plate(bytes: &'static [u8]) -> Plate {
    Plate::new(bytes, t::KEYS[0] / U - 18., t::DIAL_OUT / U + 10.)
}

static DIAL_CAP: Keycap = Keycap {
    plate: LazyLock::new(|| key_plate(include_bytes!(concat!(env!("OUT_DIR"), "/key-dial.rgba")))),
    mesh: include_bytes!("../../../../../assets/solstice/key-dial.mesh"),
};
static MIDDLE_CAP: Keycap = Keycap {
    plate: LazyLock::new(|| key_plate(include_bytes!(concat!(env!("OUT_DIR"), "/key-middle.rgba")))),
    mesh: include_bytes!("../../../../../assets/solstice/key-middle.mesh"),
};
static PULLEY_CAP: Keycap = Keycap {
    plate: LazyLock::new(|| key_plate(include_bytes!(concat!(env!("OUT_DIR"), "/key-pulley.rgba")))),
    mesh: include_bytes!("../../../../../assets/solstice/key-pulley.mesh"),
};

/// The cap for a slot in a row of `len`: slot 0 ends the row at the pulley, the last slot at the dial.
fn keycap(slot: usize, len: usize) -> &'static Keycap {
    match slot {
        0 => &PULLEY_CAP,
        s if s + 1 == len => &DIAL_CAP,
        _ => &MIDDLE_CAP,
    }
}

/// Where a keycap's face sits in its plate, for shading it.
fn cap_face() -> Rect {
    Rect::new(t::KEYS[0] - t::KEY_WIDTH / 2., -t::DIAL_OUT - t::KEY_HEIGHT / 2., t::KEY_WIDTH, t::KEY_HEIGHT)
}

// The bake frames, in drawing units (`scripts/bake_solstice.py`).
fn bed_left(count: usize) -> f64 {
    (t::KEYS[0] - 19. * U - t::KEY_PITCH * (count - 2) as f64) / U
}
fn bed_top() -> f64 {
    t::DIAL_OUT / U + 11.
}

/// How far a held key sinks into its bed: about two thirds of what stands above it.
const KEY_TRAVEL: f64 = 1.8 * U;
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
    /// The key bed and the keys in it, one mesh per key, built from `Model::deck_keys`.
    Keys,
}

pub const BELOW: &[Part] = &[Part::Drive, Part::Hub];
// The beam rides above the felt but passes underneath the walnut shoulder.
pub const ABOVE: &[Part] = &[Part::Cradle, Part::Arm, Part::Cabinet, Part::Keys];

fn row_index(m: &Model) -> usize {
    m.deck_keys().len() - 2
}

/// Skip arrow pointing toward +x: a triangle against a bar.
fn arrow(c: &mut dyn Canvas) {
    let mut p = Path::new();
    p.move_to(pt(-4.5, -4.5)).line_to(pt(2., 0.)).line_to(pt(-4.5, 4.5)).close();
    fill(c, &p, gray(0.08));
    fill(c, &Path::rect(Rect::new(2.7, -4.5, 1.8, 9.)), gray(0.08));
}

/// The heart, printed like the arrows: Spotify doesn't tell other apps whether a song is in Liked Songs.
fn heart(c: &mut dyn Canvas) {
    let mut p = Path::new();
    p.move_to(pt(0., 5.))
        .curve_to(pt(-11., -2.), pt(-4., -8.), pt(0., -3.))
        .curve_to(pt(4., -8.), pt(11., -2.), pt(0., 5.))
        .close();
    fill(c, &p, gray(0.08));
}

/// A green disc with three dark sound waves, read as "open Spotify".
fn spotify(c: &mut dyn Canvas) {
    fill(c, &circle(0., 0., 6.2), Color::rgb(0.11, 0.73, 0.33));
    for (apex, r, span, width) in [(-2.4, 8.0, 0.44, 1.45), (0.25, 7.0, 0.41, 1.25), (2.65, 6.0, 0.38, 1.05)] {
        let mut p = Path::new();
        let up = -std::f64::consts::FRAC_PI_2;
        p.add_arc(pt(0., apex + r), r, up - span, up + span);
        c.stroke(&p, &StrokeStyle::round(width), &gray(0.07).into());
    }
}

/// One keycap at the Previous slot's position, with its legend printed on top. Every legend turns against
/// the cabinet to stay upright on screen: back points left and forward right at any angle.
fn key(c: &mut dyn Canvas, cap: &Keycap, key: DeckKey, angle: f64) {
    c.draw_image(&cap.plate.image, cap.plate.rect);
    c.save();
    c.translate(t::KEYS[0], -t::DIAL_OUT);
    c.scale(U, U);
    c.rotate(t::upright(angle));
    match key {
        DeckKey::Previous => {
            c.scale(-1., 1.);
            arrow(c);
        }
        DeckKey::Next => arrow(c),
        DeckKey::Heart => heart(c),
        DeckKey::Spotify => spotify(c),
    }
    c.restore();
}

/// What a key's printed face depends on: the legend and how far it is turned to stay upright.
fn key_print(key: DeckKey, angle: f64) -> u64 {
    mix(key as u64 + 1, snap(angle.rem_euclid(std::f64::consts::TAU), 512.))
}

/// A held key's face, sunk out of the light.
fn shade(c: &mut dyn Canvas) {
    fill(c, &Path::rounded_rect(cap_face(), 0.6 * U, false), black(0.3));
}

/// The bed and its keys in the deck's frame, seen from straight above: a held key only darkens as it sinks
/// out of the light.
fn flat_keys(c: &mut dyn Canvas, m: &Model) {
    let bed = &KEYBED[row_index(m)];
    c.draw_image(&bed.image, bed.rect);
    let row = m.deck_keys();
    for (slot, k) in row.slots(m.deck_angle.x) {
        c.save();
        c.translate(t::slot_along(slot) - t::KEYS[0], 0.);
        key(c, keycap(slot, row.len()), k, m.deck_angle.x);
        if m.pressed_deck_button == Some(slot) {
            shade(c);
        }
        c.restore();
    }
}

/// Each slot's own layer, so a key's texture is drawn once and its mesh moves.
const KEY_IDS: [&str; t::MAX_KEYS] = ["deck-key-0", "deck-key-1", "deck-key-2", "deck-key-3"];

impl Part {
    pub fn opacity(self, m: &Model) -> f64 {
        match self {
            Self::Arm if m.dock != overlay_core::Dock::Menubar => 1.0,
            _ => m.deck_presence.x.clamp(0.0, 1.0),
        }
    }

    fn plate(self, m: &Model) -> &'static Plate {
        match self {
            Self::Drive => &DRIVE,
            Self::Hub => &HUB,
            Self::Cradle => &CRADLE,
            Self::Cabinet => &CABINET[row_index(m)],
            Self::Keys => &KEYBED[row_index(m)],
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
        let plate = self.plate(m);
        c.draw_image(&plate.image, plate.rect);
        if matches!(self, Self::Cabinet) && m.output_level.is_some() {
            c.save();
            c.translate(t::DIAL_ALONG, -t::DIAL_OUT);
            c.rotate((m.knob.x - 0.5) * t::DIAL_SWEEP);
            fill(c, &Path::rounded_rect(Rect::new(-0.47, -4.9, 0.94, 2.6), 0.4, false), white(0.95));
            c.restore();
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
        if matches!(self, Self::Keys) {
            flat_keys(c, m);
        } else {
            self.paint(c, m);
        }
        c.restore();
    }

    pub fn layer(self, comp: &mut dyn Compositor, m: &Model, center: Point, pose: &Transform3D, opacity: f64) {
        let rows = row_index(m) as u64;
        let (id, content) = match self {
            Self::Drive => ("deck-drive", 0),
            Self::Hub => ("deck-hub", 0),
            Self::Cradle => ("deck-cradle", 0),
            Self::Cabinet => {
                let level = if m.output_level.is_some() { snap(m.knob.x, 1024.) + 1 } else { 0 };
                ("deck-body", mix(level, rows))
            }
            Self::Keys => ("deck-keybed", rows),
            Self::Arm => ("deck-arm", snap(m.arm_lift.x, 64.)),
        };
        let rotate = |p: Point, a| {
            Transform3D::translate(-p.x, -p.y, 0.).then(&Transform3D::rotate(a, 0., 0., 1.)).then(&Transform3D::translate(p.x, p.y, 0.))
        };
        let (pivot, angle) = self.hinge(m);
        let deck = rotate(center, FRAC_PI_2 - m.deck_angle.x).then(pose);
        let transform = rotate(pt(center.x + pivot.x, center.y + pivot.y), angle).then(&deck);
        let placed = |r: Rect, pad: f64| Rect::new(center.x + r.x - pad, center.y + r.y - pad, r.width + pad * 2., r.height + pad * 2.);
        let pad = if matches!(self, Self::Arm) { 6. } else { 0. };
        let spec = LayerSpec { id, bounds: placed(self.plate(m).rect, pad), transform, opacity, content_key: Some(content) };
        let Some(renderer) = comp.meshes() else {
            if matches!(self, Self::Keys) {
                // Without meshes the bed and its keys are one flat picture, like the rest of the deck.
                let a = m.deck_angle.x;
                let prints = m.deck_keys().slots(a).fold(rows, |h, (_, k)| mix(h, key_print(k, a)));
                let pressed = m.pressed_deck_button.map_or(0, |s| s as u64 + 1);
                let spec = LayerSpec { content_key: Some(mix(prints, pressed)), ..spec };
                comp.layer(&spec, &mut |c| super::at_center(c, center, |c| flat_keys(c, m)));
                return;
            }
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
            Self::Cabinet => CABINET_MESH[row_index(m)],
            Self::Keys => KEYBED_MESH[row_index(m)],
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
        if !matches!(self, Self::Keys) {
            return;
        }
        // Every key is a keycap mesh for its place in the row, slid along the rail to its slot and sunk while held.
        let a = m.deck_angle.x;
        let row = m.deck_keys();
        for (slot, k) in row.slots(a) {
            let cap = keycap(slot, row.len());
            let held = m.pressed_deck_button == Some(slot);
            let travel = if held { -KEY_TRAVEL } else { 0. };
            let spec = LayerSpec {
                id: KEY_IDS[slot],
                bounds: placed(cap.plate.rect, 0.),
                transform: Transform3D::translate(t::slot_along(slot) - t::KEYS[0], 0., travel).then(&deck),
                opacity,
                content_key: Some(mix(mix(key_print(k, a), held as u64), cap.mesh.as_ptr() as u64)),
            };
            // Seen head-on, sinking alone doesn't show: the held face also falls into the bed's shade.
            renderer.mesh_layer(&spec, cap.mesh, center, U, &mut |c| {
                super::at_center(c, center, |c| {
                    key(c, cap, k, a);
                    if held {
                        shade(c);
                    }
                })
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use overlay_core::{Model, NullMedia, SilentAudio, Vector};

    use super::*;
    use crate::compose::MeshCompositor;

    /// Keeps each mesh layer's spec and the geometry it was given, without drawing anything.
    #[derive(Default)]
    struct Meshes(Vec<(LayerSpec, usize)>);

    impl Compositor for Meshes {
        fn meshes(&mut self) -> Option<&mut dyn MeshCompositor> {
            Some(self)
        }
        fn layer(&mut self, _: &LayerSpec, _: &mut dyn FnMut(&mut dyn Canvas)) {}
    }

    impl MeshCompositor for Meshes {
        fn mesh_layer(&mut self, spec: &LayerSpec, geometry: &'static [u8], _: Point, _: f64, _: &mut dyn FnMut(&mut dyn Canvas)) {
            self.0.push((spec.clone(), geometry.as_ptr() as usize));
        }
    }

    fn keys(m: &Model) -> Vec<(LayerSpec, usize)> {
        let mut comp = Meshes::default();
        Part::Keys.layer(&mut comp, m, pt(0., 0.), &Transform3D::IDENTITY, 1.);
        comp.0
    }

    #[test]
    fn the_row_ends_are_rounded_keycaps_slid_to_their_slots() {
        let mut m = Model::new(Rc::new(NullMedia), Rc::new(SilentAudio));
        m.tick(0., Vector::ZERO, None, None);
        let drawn = keys(&m);
        let ids: Vec<_> = drawn.iter().map(|(s, _)| s.id).collect();
        assert_eq!(ids, ["deck-keybed", "deck-key-0", "deck-key-1"]);
        assert_eq!(drawn[0].1, KEYBED_MESH[0].as_ptr() as usize);
        assert_eq!(drawn[1].1, PULLEY_CAP.mesh.as_ptr() as usize);
        assert_eq!(drawn[2].1, DIAL_CAP.mesh.as_ptr() as usize);
        assert_eq!(drawn[1].0.bounds, drawn[2].0.bounds, "the keycap's texture is drawn where it was modelled");
        // The deck is upright, so slots run left (screen x) toward the dial, one pitch apart.
        let x = |i: usize| drawn[i].0.transform.apply(pt(0., 0.)).x;
        assert!((x(1) - x(2) - t::KEY_PITCH).abs() < 1e-9);
    }

    #[test]
    fn only_the_ends_of_a_longer_row_are_rounded() {
        let caps: Vec<_> = (0..4).map(|slot| keycap(slot, 4).mesh.as_ptr()).collect();
        assert_eq!(caps, [PULLEY_CAP.mesh.as_ptr(), MIDDLE_CAP.mesh.as_ptr(), MIDDLE_CAP.mesh.as_ptr(), DIAL_CAP.mesh.as_ptr()]);
    }

    #[test]
    fn a_held_key_sinks_and_darkens_alone() {
        let mut m = Model::new(Rc::new(NullMedia), Rc::new(SilentAudio));
        m.tick(0., Vector::ZERO, None, None);
        let up = keys(&m);
        m.pressed_deck_button = Some(1);
        let down = keys(&m);
        assert!(up[2].0.content_key != down[2].0.content_key, "the held key's face did not darken");
        assert!(up[2].0.transform != down[2].0.transform, "the held key did not move");
        assert_eq!(up[1].0.content_key, down[1].0.content_key, "the other key repainted");
        assert_eq!(up[1].0.transform, down[1].0.transform, "the other key moved");
    }

    #[test]
    fn legends_stay_upright_on_screen_at_every_angle() {
        for step in -40..40 {
            let angle = step as f64 * 0.157;
            // The deck's frame is turned by π/2 - angle on screen; the legend's own turn cancels it.
            assert!((t::upright(angle) + FRAC_PI_2 - angle).abs() < 1e-12);
            assert_ne!(key_print(DeckKey::Previous, angle), key_print(DeckKey::Next, angle));
            assert_ne!(key_print(DeckKey::Next, angle), key_print(DeckKey::Next, angle + 0.01), "a turning legend kept its print");
        }
    }
}

#[cfg(test)]
#[test]
fn embedded_plates_match_the_original_png_pixels() {
    for (plate, png) in [
        (&*DRIVE, &include_bytes!("../../../../../assets/solstice/drive.png")[..]),
        (&*CRADLE, &include_bytes!("../../../../../assets/solstice/cradle.png")[..]),
        (&*CABINET[0], &include_bytes!("../../../../../assets/solstice/cabinet2.png")[..]),
        (&*CABINET[1], &include_bytes!("../../../../../assets/solstice/cabinet3.png")[..]),
        (&*CABINET[2], &include_bytes!("../../../../../assets/solstice/cabinet4.png")[..]),
        (&*KEYBED[0], &include_bytes!("../../../../../assets/solstice/keybed2.png")[..]),
        (&*KEYBED[1], &include_bytes!("../../../../../assets/solstice/keybed3.png")[..]),
        (&*KEYBED[2], &include_bytes!("../../../../../assets/solstice/keybed4.png")[..]),
        (&*DIAL_CAP.plate, &include_bytes!("../../../../../assets/solstice/key-dial.png")[..]),
        (&*MIDDLE_CAP.plate, &include_bytes!("../../../../../assets/solstice/key-middle.png")[..]),
        (&*PULLEY_CAP.plate, &include_bytes!("../../../../../assets/solstice/key-pulley.png")[..]),
        (&*HUB, &include_bytes!("../../../../../assets/solstice/hub.png")[..]),
        (&*ARM, &include_bytes!("../../../../../assets/solstice/arm.png")[..]),
    ] {
        let expected = Image::decode(png).unwrap();
        assert_eq!((plate.image.width, plate.image.height), (expected.width, expected.height));
        assert!(plate.image.pixels == expected.pixels);
    }
}
