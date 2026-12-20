//! The floating record: shadow on the desk, the tilted disc (CD or vinyl turntable) with its scribble halo,
//! and the tab it leaves on a screen edge.

use std::sync::Mutex;

use overlay_core::geom::{pt, Point, Rect, Size};
use overlay_core::math::smoothstep;
use overlay_core::{metrics, Model};

use crate::compose::{Compositor, LayerSpec, Transform3D};
use crate::paint::{Color, Path};

pub mod cover;
pub mod disc;
pub mod dream;
pub mod halo;
pub mod tab;
pub mod vinyl;

/// Where a view sits: scaled by `pump`, turned by the tilt (`rotation3DEffect` with perspective 0.45 on a view
/// of `view` points), moved by the bob, then scaled about the window centre, in SwiftUI's modifier order.
pub(crate) fn pose(m: &Model, center: Point, view: Size, pump: f64, scale: f64) -> Transform3D {
    let (rx, ry) = (m.tilt_x.x.to_radians(), m.tilt_y.x.to_radians());
    let angle = rx.hypot(ry);
    let mut t = Transform3D::scale_about(center, pump);
    if angle > 1e-9 {
        t = t.then(&Transform3D::swiftui_rotation(angle, rx, ry, 0.45, center, view));
    }
    t.then(&Transform3D::translate(m.bob.width, m.bob.height, 0.0)).then(&Transform3D::scale_about(center, scale))
}

/// Folds `v` into the hash `h`, for keys naming what a layer or a kept picture was drawn from.
pub(crate) fn mix(h: u64, v: u64) -> u64 {
    (h.rotate_left(7) ^ v).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

/// `v` to the nearest `1/per`, as hash input: values closer than that give the same key.
pub(crate) fn snap(v: f64, per: f64) -> u64 {
    (v * per).round() as i64 as u64
}

/// A few kept results (a cover adjusted, a grain), least recently used first.
pub(crate) struct Lru<K, V> {
    cap: usize,
    items: Mutex<Vec<(K, V)>>,
}

impl<K: PartialEq, V: Clone> Lru<K, V> {
    pub const fn new(cap: usize) -> Self {
        Lru { cap, items: Mutex::new(Vec::new()) }
    }

    pub fn get(&self, key: &K) -> Option<V> {
        let mut items = self.items.lock().unwrap();
        let i = items.iter().rposition(|(k, _)| k == key)?;
        items[i..].rotate_left(1);
        Some(items.last().unwrap().1.clone())
    }

    pub fn clear(&self) {
        self.items.lock().unwrap().clear();
    }

    pub fn put(&self, key: K, v: V) {
        let mut items = self.items.lock().unwrap();
        if let Some(i) = items.iter().position(|(k, _)| k == &key) {
            items.remove(i);
        } else if items.len() >= self.cap {
            items.remove(0);
        }
        items.push((key, v));
    }

    pub fn get_or(&self, key: K, make: impl FnOnce() -> V) -> V {
        self.get(&key).unwrap_or_else(|| {
            let v = make();
            self.put(key, v.clone());
            v
        })
    }
}

/// Draws one frame of the overlay window (`size` is `metrics::WINDOW_WIDTH` × `WINDOW_HEIGHT`) as layers, back to front.
pub fn draw_overlay(m: &Model, comp: &mut dyn Compositor, size: Size) {
    dream::begin_frame(m.record, m.t);
    let d = metrics::DISC_DIAMETER;
    let r = d / 2.0;
    let center = pt(size.width / 2.0, size.height / 2.0);
    // Anchor the halo and shadow to the cabinet. Tilt still controls reflections.
    let mounted = m.vinyl && m.dock.is_mounted();
    let n = disc::surface_normal(m.tilt_x.x, m.tilt_y.x);
    let bob = if mounted { Size::ZERO } else { m.bob };
    let l = m.light.direction;
    let lift = m.lift.x;
    let pump = 1.0 + 0.018 * overlay_core::tuning::ENERGY.get() * m.analyzer.bass as f64 + 0.01 * lift;
    let scale = m.disc_scale();
    // Shrinking into the menu bar: the scribble lets go first, then the record hands over to the icon.
    let halo_fade = (1.0 - smoothstep(0.4, 0.75, m.menubar.x)) * m.scribble.x.clamp(0.0, 1.0);
    let shadow_fade = 1.0 - smoothstep(0.4, 0.75, m.menubar.x);
    let disc_fade = 1.0 - smoothstep(0.85, 1.0, m.menubar.x);
    let (away, tab_opacity) = m.dock_opacities();

    // Contact shadow on the desktop, thrown away from the light; longer when the sun is low.
    let shadow_opacity = (0.20 + 0.22 * m.light.intensity) * away * shadow_fade;
    if shadow_opacity > 0.001 {
        let reach = (16.0 + 7.0 * lift) / l.z.max(0.35) * (0.4 + 0.6 * m.light.intensity);
        let sx = (-l.x * reach).clamp(-44.0, 44.0);
        let sy = (l.y * reach).clamp(-44.0, 44.0);
        // In quarter points: a settling spring then stops redrawing (and re-blurring) the shadow long before
        // it stops moving, and no one can see a blur change by less.
        let blur = ((12.0 + 5.0 * lift).max(0.0) * 4.0).round() / 4.0;
        let reach_px = r + 3.0 * blur + 4.0;
        let spec = LayerSpec::new("shadow", Rect::from_center(center, Size::new(2.0 * reach_px, 2.0 * reach_px)))
            .transform(
                Transform3D::translate(sx + bob.width * 0.4, sy - bob.height * 0.6 + 6.0, 0.0)
                    .then(&Transform3D::scale_about(center, scale)),
            )
            .opacity(shadow_opacity)
            // Where it falls, how strongly and how large are all the layer's transform and opacity: its pixels
            // only change with the blur, so they are drawn once per blur, not every frame.
            .key([blur, d, center.x, center.y].iter().fold(0, |h, v| mix(h, v.to_bits())));
        comp.layer(&spec, &mut |c| {
            let ellipse = Path::ellipse(Rect::from_center(center, Size::new(d * 0.96, d * 0.93)));
            c.fill_blurred(&ellipse, Color::rgb(0.02, 0.03, 0.08), blur);
        });
    }

    let halo_opacity = away * halo_fade;
    if halo_fade > 0.005 && halo_opacity > 0.001 {
        let view = Size::new(size.height, size.height);
        // The layer is only as big as the loops can reach (about 1.65 radii at full loudness, see `halo`):
        // it is redrawn and handed to the screen every frame, so every pixel it doesn't need is saved 60 times a second.
        let extra = 0.08 * (overlay_core::tuning::WOBBLE.get() - 1.0).max(0.0)
            + 0.4 * (overlay_core::tuning::ENERGY.get() - 1.0).max(0.0);
        // Keep the layer origin on whole points as the live controls change its extent.
        let reach = (r * (1.75 + extra) + 3.0 * overlay_core::tuning::WEIGHT.get().max(1.0)).ceil().min(size.height / 2.0);
        let spec = LayerSpec::new("halo", Rect::from_center(center, Size::new(2.0 * reach, 2.0 * reach)))
            .transform(if mounted { Transform3D::scale_about(center, pump * scale) } else { pose(m, center, view, pump, scale) })
            .opacity(halo_opacity);
        // Outlines only: a compositor that fills shapes itself takes them as they are, no pixels drawn.
        halo::with_shapes(m, center, r, |paths| comp.shapes(&spec, paths));
    }

    let disc_opacity = away * disc_fade;
    if !m.vinyl || disc_opacity <= 0.001 {
        vinyl::clear_cover_cache();
    }
    if disc_opacity > 0.001 {
        if m.vinyl {
            // No bass pulse here: the record, platter and deck are one rigid machine.
            let view = Size::new(vinyl::ASSEMBLY_SIZE, vinyl::ASSEMBLY_SIZE);
            // The layers' tilt follows the drift smoothly; inside, the lighting and parallax only need to be
            // this exact. Rounding them means consecutive frames draw the same machine, so the renderer
            // reuses nearly everything instead of redrawing it for a change no one could see.
            let q = |v: f64| (v * 256.0).round() / 256.0;
            let nq = overlay_core::v3(q(n.x), q(n.y), q(n.z));
            // Floating drift and tilt would pull a mounted cabinet away from the bezel.
            let still = mounted || m.stash.x > 0.001;
            let t = if still { Transform3D::scale_about(center, scale) } else { pose(m, center, view, 1.0, scale) };
            vinyl::draw_vinyl_layers(comp, m, nq, center, Rect::from_center(center, view), &t, disc_opacity);
        } else {
            let view = Size::new(d, d);
            // A little room for the rim that peeks out behind the face.
            let spec = LayerSpec::new("disc", Rect::from_center(center, Size::new(d + 12.0, d + 12.0)))
                .transform(pose(m, center, view, pump, scale))
                .opacity(disc_opacity);
            let (shown, _) = dream::shown(m);
            comp.layer(&spec, &mut |c| {
                disc::draw_disc(c, m, n, center, d);
                dream::draw_shown(c, &shown, center, d / 2.0);
            });
        }
    }

    if tab_opacity > 0.001 {
        let tab_center = pt(center.x + m.tab_offset, center.y);
        tab::draw_layers(comp, m, tab_center, tab_opacity);
    }
}
