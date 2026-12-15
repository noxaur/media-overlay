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

    /// Integrate the groove profile once per fixed span. The normal and sky
    /// can then change without resampling the record or changing the light key.
    fn shade(&self, start: Point, step: (f64, f64), out: &mut [[f32; 4]]) {
        let r = t::R as f32;
        let rz = t::PLATTER_RADIUS as f32;
        let foot = (step.0.hypot(step.1) as f32 * PER_PT).max(1.) * 0.5;
        let sums = self.profile.flat.as_chunks::<CH>().0;
        let sum = |pos: f32| -> [f32; CH] {
            let p = pos.clamp(0., (sums.len() - 1) as f32);
            let j = (p as usize).min(sums.len() - 2);
            let f = p - j as f32;
            std::array::from_fn(|k| sums[j][k] * (1. - f) + sums[j + 1][k] * f)
        };
        let sample = |i: usize| {
            let x = (start.x + i as f64 * step.0) as f32;
            let y = (start.y + i as f64 * step.1) as f32;
            let rho = (x * x + y * y).sqrt().max(1e-3);
            let (dx, dy) = (x / rho, y / rho);
            let (lo, hi) = (rho * PER_PT - foot, rho * PER_PT + foot);
            let (l, h) = (sum(lo), sum(hi));
            let avg = |k: usize| (h[k] - l[k]) / (hi - lo);
            let grooves = avg(GROOVED);
            let bead = avg(BEAD);
            let wobble = 0.16 * (9. * dx + 13. * dy + rho * 0.9).sin();
            let smooth = 1. - grooves.min(1.);
            let room = 0.018 * (1. - y / rz).clamp(0., 2.) * (1. + 1.5 * (rho / rz).powi(6));
            let radial = (rho / r).min(1.);
            let black = (0.085 - 0.035 * radial) * (1. - 0.3 * avg(GAP));
            Groove {
                x, y, dx, dy, bead, wobble, smooth, room, black,
                catch_gain: 0.22 * grooves + 1.7 * avg(SHEEN),
                lead: avg(LEAD), rings: 0.65 * avg(RINGS),
                clear: (0.18 + 0.16 * radial) * (1. - bead) + bead,
            }
        };
        let relight = |g: Groove, o: &mut [f32; 4]| {
            let Groove { x, y, dx, dy, bead, wobble, smooth, room, black, catch_gain, lead, rings, clear } = g;
            let a = self.half[1] * dx - self.half[0] * dy;
            let glow = (-a * a * 30.).exp();
            let core = glow.powi(14);
            let lit = |dir: [f32; 2]| (dx * dir[0] + dy * dir[1]).max(0.);
            let s0 = (0.9 * core + 0.26 * glow) * (0.62 + 0.38 * lit(self.half_dir)) * self.intensity;
            let spoke = s0 + s0 * (1. - core * 0.5) * wobble;
            let catch = spoke * catch_gain + spoke * 0.55 * lead;
            let (gx, gy) = (x - self.gloss_at[0], y - self.gloss_at[1]);
            let wide = (-(gx * gx + gy * gy) * 0.8 / (r * r * 0.64)).exp();
            let blob = self.gloss * (0.20 * wide.powi(4) + 0.05 * wide);
            let reflect = blob * (0.7 + 0.9 * smooth) + 0.07 * glow * self.intensity
                + room * (0.6 + 0.4 * self.ambient) * (0.5 + 0.8 * smooth);
            let fringe = 0.05 * glow * (1. - core) * (if a == 0. { 0. } else { a.signum() }) * catch.min(1.);
            let warm = 0.3 + 0.3 * (1. - core);
            let rim = 0.16 + 0.18 * lit(self.light_dir).powi(2) * self.intensity;
            let mut alpha = if self.picture { clear } else { 1. };
            for k in 0..3 {
                let add = (catch + reflect) * (1. + (self.light[k] - 1.) * warm) + rings + [fringe, 0., -fringe][k];
                o[k] = if self.picture { rim * bead + 0.85 * add } else { black + (rim - black) * bead + add };
                alpha = alpha.max(o[k]);
            }
            o[3] = alpha.min(1.);
        };

        let uncached = |out: &mut [[f32; 4]]| {
            for (i, o) in out.iter_mut().enumerate() {
                relight(sample(i), o);
            }
        };
        // Short edge runs and transient rotated draws do not amortize a lookup.
        if out.len() < 32 || out.len() > 2048 || step.1 != 0. {
            return uncached(out);
        }
        thread_local! {
            static ROWS: RefCell<GrooveRows> = RefCell::new(GrooveRows::default());
        }
        ROWS.with(|rows| {
            let mut rows = rows.borrow_mut();
            let grid = (self.profile.seed, step.0.to_bits());
            let key = (start.x.to_bits(), start.y.to_bits(), out.len());
            if rows.grid != grid {
                rows.spans.clear();
                rows.pixels = 0;
                rows.grid = grid;
            }
            // A large zoom may exceed the cache. Keep the rows already
            // covered so each pass cannot evict the start of the next one.
            if rows.pixels + out.len() > 262_144 && !rows.spans.contains_key(&key) {
                return uncached(out);
            }
            let GrooveRows { pixels, spans, .. } = &mut *rows;
            let row = spans.entry(key).or_insert_with(|| {
                *pixels += out.len();
                (0..out.len()).map(sample).collect()
            });
            for (&g, o) in row.iter().zip(out) {
                relight(g, o);
            }
        });
    }
}

// One album and pixel scale per drawing thread, at most 13 MiB of samples.
#[derive(Default)]
struct GrooveRows {
    grid: (u64, u64),
    pixels: usize,
    spans: HashMap<(u64, u64, usize), Box<[Groove]>>,
}

#[derive(Clone, Copy)]
struct Groove {
    x: f32, y: f32, dx: f32, dy: f32,
    bead: f32, wobble: f32, smooth: f32, room: f32, black: f32,
    catch_gain: f32, lead: f32, rings: f32, clear: f32,
}

// Side A in Blender drawing units. The shader integrates subpixel cuts over
// the pixel footprint. Only the two wide lead-out turns need explicit paths.
pub const LOCK: f64 = 69.82 * t::UNIT;
const LEAD_IN: f64 = 191.5 * t::UNIT;
// (turns, inner radius, crossover width)
const TRACKS: [(usize, f64, f64); 5] =
    [(126, 170.38, 1.44), (96, 154.36, 1.22), (164, 128.72, 1.57), (82, 114.36, 1.31), (165, 86.95, 0.0)];

#[cfg(test)]
#[test]
fn software_grooves_are_finite_and_independent_of_span_boundaries() {
    use overlay_core::{geom::pt, v3};
    let mut lighting = Lighting {
        direction: v3(0.4, 0.6, 0.8), normal: v3(0., 0., 1.),
        color: v3(1., 0.9, 0.8), intensity: 1., ambient: 0.5, picture: false,
    };
    let mut row = [[0.; 4]; 256];
    let mut split = row;
    for picture in [false, true] {
        lighting.picture = picture;
        let vinyl = Vinyl::new(profile(17), &lighting);
        vinyl.shade(pt(-64., 0.), (0.5, 0.), &mut row);
        vinyl.shade(pt(-64., 0.), (0.5, 0.), &mut split[..128]);
        vinyl.shade(pt(0., 0.), (0.5, 0.), &mut split[128..]);
        assert_eq!(row, split);
        assert!(row.iter().flatten().all(|c| c.is_finite()));
        assert_eq!(row.iter().any(|p| p[3] < 1.), picture);
        assert!(row.windows(2).any(|p| (p[0][0] - p[1][0]).abs() > 0.001));
    }
}

#[test]
fn cached_grooves_match_short_uncached_runs_when_light_album_or_grid_changes() {
    use overlay_core::{geom::pt, v3};
    for seed in [17, 18, 17] {
        for step in [0.5, 0.25] {
            for i in 0..8 {
                let lighting = Lighting {
                    direction: v3(0.4, 0.6, 0.8), normal: v3(0.03 * i as f64, 0., 1.).normalized(),
                    color: v3(1., 0.9, 0.8), intensity: 1., ambient: 0.5, picture: i % 2 == 0,
                };
                let vinyl = Vinyl::new(profile(seed), &lighting);
                let mut row = [[0.; 4]; 351];
                let mut short = row;
                for y in [0., 3.75, 22.5] {
                    vinyl.shade(pt(-88., y), (step, 0.), &mut row);
                    for (j, run) in short.chunks_mut(17).enumerate() {
                        vinyl.shade(pt(-88. + (j * 17) as f64 * step, y), (step, 0.), run);
                    }
                    assert_eq!(row, short);
                }
            }
        }
    }
}
