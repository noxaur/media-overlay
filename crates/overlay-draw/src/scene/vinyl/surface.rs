// The 6.28s in the grooves' layout are the Swift seeds and coefficients, kept exact so the drawing matches.
#![allow(clippy::approx_constant)]
//! The record's surface, worked out per pixel: black (or clear) vinyl cut with grooves, lit by the sky.
//!
//! A record is the same all the way round, so everything about its surface is a function of the radius:
//! where the grooves are, how loud (wide, bright) each one is, the smooth gaps between songs, the lead-in,
//! the run-out and the raised bead at the rim. That is built once per album as a table over the radius,
//! kept as running sums, so a pixel can take the average over exactly the band of radius it covers: rings
//! finer than a pixel blend smoothly instead of flickering, and get sharp again when zoomed in.
//!
//! The light is worked out from the geometry. A groove is a tiny V-shaped channel running round the
//! record; its walls only face along the radius, never along the groove. So a light glints off the grooves
//! only where they run square to it: a narrow spoke through the centre toward the light and away from it
//! (the "bowtie" every record shows), whose width comes from how big the light is. The smooth lands (song
//! gaps, lead-in, run-out) are mirror-flat and show a soft reflection of the light instead.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use overlay_core::geom::Point;
use overlay_core::turntable as t;
use overlay_core::{SplitMix, Vec3};

use crate::scene::{mix, snap};
use crate::paint::{Material, SpanShader, VinylMaterial, VINYL_CHANNELS as CH};

/// Table samples per point of radius.
const PER_PT: f32 = 32.0;

/// Channels of the radius table.
const GROOVED: usize = 0;
/// The faint texture of the individual rings.
const RINGS: usize = 1;
/// How strongly each ring catches the light (louder passages are cut wider and catch more).
const SHEEN: usize = 2;
/// The smooth gaps between songs.
const GAP: usize = 3;
/// The raised bead at the rim.
const BEAD: usize = 4;
/// The smooth, wide lead-in groove by the edge.
const LEAD: usize = 5;

/// The record's surface as running sums over the radius, flat, `CH` per sample (see `VinylMaterial`).
pub struct Profile {
    /// The album it was cut for: names it in the caches that outlive it (an address can be reused).
    seed: u64,
    flat: Arc<Vec<f32>>,
}

impl Profile {
    fn build(seed: u64) -> Profile {
        let r = t::R;
        let rz = t::PLATTER_RADIUS;
        let n = ((rz + 2.0) as f32 * PER_PT) as usize;
        let mut v = vec![[0.0f32; CH]; n];
        // Adds `amount` over the radii a..b, partly to the samples it only partly covers.
        let mut band = |ch: usize, a: f64, b: f64, amount: f32| {
            let (a, b) = (a as f32 * PER_PT, b as f32 * PER_PT);
            let (i0, i1) = (a.floor().max(0.0) as usize, (b.ceil() as usize).min(n));
            for (i, s) in v.iter_mut().enumerate().take(i1).skip(i0) {
                let lo = a.max(i as f32);
                let hi = b.min(i as f32 + 1.0);
                if hi > lo {
                    s[ch] += amount * (hi - lo);
                }
            }
        };
        // Grooves fill the side between the run-out and the lead-in; the gaps and the lead-in are cut smooth.
        let outer = 0.972;
        band(GROOVED, t::RUN_OUT, r * outer, 1.0);
        let mut rng = SplitMix::new(seed);
        let inner_edge = t::RUN_OUT / r;
        for b in bands(seed) {
            let mut rad = b.start * r;
            while rad < b.end * r {
                // Loudness drifts within a song: quiet intro, louder chorus.
                let u = (rad / r - b.start) / (b.end - b.start);
                let loud = b.loud * (0.75 + 0.25 * (u * 9.0 + b.swell).sin()) * (0.6 + 0.4 * (u * 6.0).min(1.0));
                let k = rng.next();
                // Outer grooves are cut faster and wider and catch more of the light than those by the label.
                let reach = 0.55 + 0.45 * ((rad / r - inner_edge) / (0.97 - inner_edge)).clamp(0.0, 1.0).powf(0.8);
                band(SHEEN, rad - 0.16, rad + 0.16, (((0.17 + 0.4 * k) * (0.5 + loud) * reach).min(1.0)) as f32);
                band(RINGS, rad - 0.14, rad + 0.14, ((0.009 + 0.02 * k) * (0.6 + loud)) as f32);
                rad += 0.7 + 0.45 * loud + 0.2 * rng.next() + 0.15 * (u * 23.0 + b.swell).sin();
            }
            let gap = b.start * r - 0.9;
            band(GAP, gap - 0.45, gap + 0.45, 1.0);
            band(GROOVED, gap - 0.45, gap + 0.45, -1.0);
        }
        band(LEAD, r * 0.975, r * 0.995, 1.0);
        // The run-out: smooth, except the locked groove the stylus ends up circling, and the lead-out into it.
        let locked = t::LABEL_RADIUS + 1.6;
        band(GROOVED, locked - 0.2, locked + 0.2, 1.0);
        band(SHEEN, locked - 0.2, locked + 0.2, 0.55);
        band(RINGS, locked - 0.15, locked + 0.15, 0.06);
        for k in 0..3 {
            let rad = t::RUN_OUT - 2.2 - k as f64 * 1.9;
            band(GROOVED, rad - 0.15, rad + 0.15, 1.0);
            band(SHEEN, rad - 0.15, rad + 0.15, 0.3);
        }
        band(BEAD, rz - 0.55, rz, 1.0);
        let mut flat = Vec::with_capacity((n + 1) * CH);
        let mut acc = [0.0f32; CH];
        flat.extend(acc);
        for s in &v {
            for c in 0..CH {
                acc[c] += s[c].clamp(-1.0, 1.0).max(0.0);
            }
            flat.extend(acc);
        }
        Profile { seed, flat: Arc::new(flat) }
    }
}

/// The surface table for an album, built once.
pub fn profile(seed: u64) -> Rc<Profile> {
    thread_local! {
        static CACHE: RefCell<HashMap<u64, Rc<Profile>>> = RefCell::new(HashMap::new());
    }
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if let Some(p) = c.get(&seed) {
            return p.clone();
        }
        if c.len() >= 8 {
            c.clear();
        }
        let p = Rc::new(Profile::build(seed));
        c.insert(seed, p.clone());
        p
    })
}

/// What lights the record this frame.
#[derive(Clone, Copy)]
pub struct Lighting {
    /// Toward the light, y up (the model's convention).
    pub direction: Vec3,
    /// The record's normal as it tilts, y up.
    pub normal: Vec3,
    pub color: Vec3,
    pub intensity: f64,
    /// How much light comes from everywhere else (the room).
    pub ambient: f64,
    /// Clear vinyl over a printed picture, instead of black.
    pub picture: bool,
}

/// The vinyl, ready to shade: the GPU runs the surface itself (see `VinylMaterial`), so this only works out
/// the light the way the shader wants it.
pub struct Vinyl {
    profile: Rc<Profile>,
    /// Everything the shading depends on, rounded finer than can be seen.
    key: u64,
    light: [f32; 3],
    ambient: f32,
    picture: bool,
    /// Where the soft reflection of the light sits, and how strong it is.
    gloss_at: [f32; 2],
    gloss: f32,
    half: [f32; 2],
    half_dir: [f32; 2],
    light_dir: [f32; 2],
    intensity: f32,
}

impl Vinyl {
    pub fn new(profile: Rc<Profile>, l: &Lighting) -> Vinyl {
        let d = l.direction.normalized();
        let n = l.normal;
        // How squarely the record faces the half-way vector (y up, as the model has it): the reflection's strength.
        let hu = (d + overlay_core::v3(0.0, 0.0, 1.0)).normalized();
        let spec = n.dot(hu).max(0.0).powi(6) as f32 * l.intensity as f32;
        // Screen axes, y down.
        let (lx, ly, lz) = (d.x as f32, -d.y as f32, d.z as f32);
        let len = (lx * lx + ly * ly + (lz + 1.0) * (lz + 1.0)).sqrt().max(1e-6);
        // Tilting the record moves its normal; relative to the record the half-way vector moves the other way.
        let (hx, hy) = (lx / len - n.x as f32, ly / len + n.y as f32);
        let hl = (hx * hx + hy * hy).sqrt();
        let ll = (lx * lx + ly * ly).sqrt().max(1e-6);
        // The soft reflection follows the half-way vector across the record (as the CD's gloss does).
        let r = t::R as f32;
        let key = [d.x, d.y, d.z, n.x, n.y, n.z, l.color.x, l.color.y, l.color.z, l.intensity, l.ambient]
            .iter()
            .fold(mix(profile.seed, l.picture as u64), |h, v| mix(h, snap(*v, 4096.0)));
        Vinyl {
            profile,
            key,
            light: [l.color.x as f32, l.color.y as f32, l.color.z as f32],
            ambient: l.ambient as f32,
            picture: l.picture,
            gloss_at: [hx * r * 2.2, hy * r * 2.2],
            gloss: spec,
            half: [hx, hy],
            half_dir: if hl > 1e-4 { [hx / hl, hy / hl] } else { [0.0, 0.0] },
            light_dir: [lx / ll, ly / ll],
            intensity: l.intensity as f32,
        }
    }
}

impl SpanShader for Vinyl {
    fn key(&self) -> Option<u64> {
        Some(self.key)
    }

    fn material(&self) -> Option<Material> {
        Some(Material::Vinyl(VinylMaterial {
            table_id: self.profile.seed,
            sums: self.profile.flat.clone(),
            per_pt: PER_PT,
            radius: t::R as f32,
            platter_radius: t::PLATTER_RADIUS as f32,
            light_color: self.light,
            ambient: self.ambient,
            intensity: self.intensity,
            picture: self.picture,
            half: self.half,
            half_dir: self.half_dir,
            light_dir: self.light_dir,
            gloss_at: self.gloss_at,
            gloss: self.gloss,
        }))
    }

    /// Only the GPU draws the vinyl; a renderer without it gets nothing here.
    fn shade(&self, _start: Point, _step: (f64, f64), out: &mut [[f32; 4]]) {
        out.fill([0.0; 4]);
    }
}

// MARK: the grooves' layout

// Concentric grooves, laid out like a real side: a handful of songs, each its own width and loudness
// (loud passages are cut wider and catch more light), with smooth gaps between them. The layout comes
// from the album, so every record looks a little different.

/// One song's stretch of grooves, as fractions of the radius.
struct Band {
    start: f64,
    end: f64,
    loud: f64,
    swell: f64,
}

/// Songs from the outer edge inward, as fractions of the radius.
fn bands(seed: u64) -> Vec<Band> {
    let mut rng = SplitMix::new(seed.wrapping_mul(2654435761).wrapping_add(17));
    let inner = t::RUN_OUT / t::R + 0.01;
    let outer = 0.972;
    let count = 4 + (rng.next() * 3.0) as usize;
    let weights: Vec<f64> = (0..count).map(|_| 0.6 + rng.next()).collect();
    let total: f64 = weights.iter().sum();
    let mut out = Vec::new();
    let mut edge = outer;
    for w in weights {
        let width = (outer - inner) * w / total;
        out.push(Band { start: edge - width + 0.008, end: edge, loud: 0.55 + 0.6 * rng.next(), swell: rng.next() * 6.28 });
        edge -= width;
    }
    out
}
