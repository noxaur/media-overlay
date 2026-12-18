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

use crate::paint::{Material, SpanShader, VinylMaterial, VINYL_CHANNELS as CH};
use crate::scene::{mix, snap};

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
        let mut rng = SplitMix::new(seed);
        let mut outer = LEAD_IN;
        for (turns, inner, gap) in TRACKS {
            let inner = inner * t::UNIT;
            band(GROOVED, inner, outer, 1.0);
            // Normalize pitch per track. Loud passages take more room, while
            // the crossover radius stays fixed across albums and display scales.
            let mut level = 0.5;
            let mut total = 0.;
            let pitches: Vec<_> = (0..turns)
                .map(|i| {
                    level = 0.8 * level + 0.2 * rng.next();
                    let fade = (i.min(turns - 1 - i) as f64 / 5.).min(1.);
                    let energy = level * fade;
                    let pitch = 0.46 + 0.96 * energy;
                    total += pitch;
                    (pitch, energy)
                })
                .collect();
            let scale = (outer - inner) / total;
            let mut edge = outer;
            for (pitch, energy) in pitches {
                let width = pitch * scale;
                let lo = edge - width * 0.65;
                band(SHEEN, lo, edge, (0.04 + 0.32 * energy) as f32);
                band(RINGS, lo, edge, (0.012 + 0.068 * energy) as f32);
                edge -= width;
            }
            outer = inner - gap * t::UNIT;
            band(GAP, outer, inner, 1.);
        }
        band(LEAD, LEAD_IN, 197.46 * t::UNIT, 1.0);
        band(GROOVED, LOCK - 0.2, LOCK + 0.2, 1.0);
        band(SHEEN, LOCK - 0.2, LOCK + 0.2, 0.55);
        band(RINGS, LOCK - 0.15, LOCK + 0.15, 0.06);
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
#[derive(Clone)]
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

    pub fn parameters(&self) -> VinylMaterial {
        VinylMaterial {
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
        }
    }
}

impl SpanShader for Vinyl {
    fn key(&self) -> Option<u64> {
        Some(self.key)
    }

    fn material(&self) -> Option<Material> {
        Some(Material::Vinyl(self.parameters()))
    }

    /// Only the GPU draws the vinyl; a renderer without it gets nothing here.
    fn shade(&self, _start: Point, _step: (f64, f64), out: &mut [[f32; 4]]) {
        out.fill([0.0; 4]);
    }
}

// Side A in Blender drawing units. The shader integrates subpixel cuts over
// the pixel footprint. Only the two wide lead-out turns need explicit paths.
pub const LOCK: f64 = 69.82 * t::UNIT;
const LEAD_IN: f64 = 191.5 * t::UNIT;
// (turns, inner radius, crossover width)
const TRACKS: [(usize, f64, f64); 5] =
    [(126, 170.38, 1.44), (96, 154.36, 1.22), (164, 128.72, 1.57), (82, 114.36, 1.31), (165, 86.95, 0.0)];
