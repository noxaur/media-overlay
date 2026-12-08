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

use super::grooves::bands;
use crate::paint::{Material, SpanShader, VinylMaterial, VINYL_CHANNELS};

const _: () = assert!(CH == VINYL_CHANNELS);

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
const CH: usize = 6;

/// The record's surface as running sums over the radius.
pub struct Profile {
    /// The album it was cut for: names it in the caches that outlive it (an address can be reused).
    seed: u64,
    sums: Vec<[f32; CH]>,
    /// The same sums, flat, for a GPU renderer (see `VinylMaterial`).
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
        let mut sums = Vec::with_capacity(n + 1);
        let mut acc = [0.0f32; CH];
        sums.push(acc);
        for s in &v {
            for c in 0..CH {
                acc[c] += s[c].clamp(-1.0, 1.0).max(0.0);
            }
            sums.push(acc);
        }
        let flat = Arc::new(sums.iter().flatten().copied().collect());
        Profile { seed, sums, flat }
    }

    /// The average of every channel over radii `lo..hi` (points), to the table's resolution.
    #[inline]
    fn average(&self, lo: f32, hi: f32) -> [f32; CH] {
        let last = self.sums.len() - 1;
        let i0 = ((lo * PER_PT) as usize).min(last);
        let i1 = ((hi * PER_PT) as usize).min(last).max(i0 + 1).min(last);
        let (a, b) = (&self.sums[i0], &self.sums[i1]);
        let k = 1.0 / ((i1 - i0).max(1) as f32);
        let mut o = [0.0; CH];
        for c in 0..CH {
            o[c] = (b[c] - a[c]) * k;
        }
        o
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

/// The vinyl, ready to shade.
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
    /// The light by direction from the centre (see `Spoke`), built once per lighting.
    spokes: Vec<Spoke>,
    /// The same light, for a GPU renderer that works the spokes out per pixel.
    half: [f32; 2],
    half_dir: [f32; 2],
    light_dir: [f32; 2],
    intensity: f32,
}

/// Everything about the light that depends only on which way a pixel lies from the centre: the spoke runs
/// along a direction, the near side faces the light, the bead is lit on one side. Kept per direction, so a
/// pixel looks it up instead of working it out.
#[derive(Clone, Copy, Default)]
struct Spoke {
    /// The spoke's brightness, and how much of it the music's wiggle moves.
    s0: f32,
    s1: f32,
    /// The soft glow's own mirror reflection.
    glow: f32,
    /// The narrow core (it turns the light whiter).
    core: f32,
    /// The rainbow's strength and side.
    fringe: f32,
    /// The rim bead's shade.
    bead: f32,
}

/// Directions in the spoke table.
const SPOKES: usize = 4096;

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
        let (hx, hy, hz) = (lx / len, ly / len, (lz + 1.0) / len);
        // Tilting the record moves its normal; relative to the record the half-way vector moves the other way.
        let (hx, hy) = (hx - n.x as f32, hy + n.y as f32);
        let hl = (hx * hx + hy * hy).sqrt();
        let hdir = if hl > 1e-4 { [hx / hl, hy / hl] } else { [0.0, 0.0] };
        let ll = (lx * lx + ly * ly).sqrt().max(1e-6);
        let i = l.intensity as f32;
        // The soft reflection follows the half-way vector across the record (as the CD's gloss does).
        let r = t::R as f32;
        let _ = hz;
        let mut key = profile.seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (l.picture as u64) << 63;
        for v in [d.x, d.y, d.z, n.x, n.y, n.z, l.color.x, l.color.y, l.color.z, l.intensity, l.ambient] {
            key = (key.rotate_left(7) ^ ((v * 4096.0).round() as i64 as u64)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
        Vinyl {
            profile,
            key,
            light: [l.color.x as f32, l.color.y as f32, l.color.z as f32],
            ambient: l.ambient as f32,
            picture: l.picture,
            gloss_at: [hx * r * 2.2, hy * r * 2.2],
            gloss: spec,
            half: [hx, hy],
            half_dir: hdir,
            light_dir: [lx / ll, ly / ll],
            intensity: i,
            spokes: (0..SPOKES)
                .map(|k| {
                    let th = (k as f32 + 0.5) / SPOKES as f32 * std::f32::consts::TAU - std::f32::consts::PI;
                    let (ry, rx) = th.sin_cos();
                    // Along the groove here.
                    let (tx, ty) = (-ry, rx);
                    // The spoke: grooves glint where they run square to the light. Narrow core, softer glow.
                    let a = hx * tx + hy * ty;
                    let glow = fexp(-a * a * 30.0);
                    // The core is the glow to the 14th power (e^-420a² = (e^-30a²)^14).
                    let g2 = glow * glow;
                    let g4 = g2 * g2;
                    let core = g4 * g4 * g4 * g2;
                    // The near side faces the light a little more than the far side.
                    let side = rx * hdir[0] + ry * hdir[1];
                    let sidef = 0.62 + 0.38 * side.max(0.0);
                    let s0 = (0.9 * core + 0.26 * glow) * sidef * i;
                    let lit = (rx * lx / ll + ry * ly / ll).max(0.0);
                    Spoke {
                        s0,
                        s1: s0 * (1.0 - core * 0.5),
                        glow: 0.07 * glow * i,
                        core,
                        fringe: 0.05 * glow * (1.0 - core) * a.signum(),
                        bead: 0.16 + 0.18 * lit * lit * i,
                    }
                })
                .collect(),
        }
    }
}

/// sin(x) to within about 0.001, without a libm call: folded into [-π, π], then a parabola refined once.
#[inline]
fn fsin(x: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    let x = x - TAU * (x * (1.0 / TAU) + 0.5).floor();
    let y = (4.0 / PI) * x - (4.0 / (PI * PI)) * x * x.abs();
    0.225 * (y * y.abs() - y) + y
}

/// e^x for x ≤ 0, to within a fraction of a percent: plenty for light falloff.
#[inline]
fn fexp(x: f32) -> f32 {
    if x < -16.0 {
        return 0.0;
    }
    // (1 + x/256)^256
    let mut y = 1.0 + x * (1.0 / 256.0);
    for _ in 0..8 {
        y *= y;
    }
    y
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

    fn shade(&self, start: Point, step: (f64, f64), out: &mut [[f32; 4]]) {
        let geo = geometry(&self.profile, start, step, out.len());
        let r = t::R as f32;
        let [lc_r, lc_g, lc_b] = self.light;
        let room_k = 0.6 + 0.4 * self.ambient;
        let inv_gloss = 0.8 / (r * r * 0.64);
        let (mut x, y) = (start.x as f32, start.y as f32);
        let (sx, sy) = (step.0 as f32, step.1 as f32);
        let mut y = y;
        for (o, g) in out.iter_mut().zip(geo.iter()) {
            let (px, py) = (x, y);
            x += sx;
            y += sy;
            let sp = &self.spokes[g.dir as usize];
            let core = sp.core;
            // Grooves wiggle with the music, so the glint along the spoke is a little uneven.
            let spoke = sp.s0 + sp.s1 * (unfix(g.wobble) - 1.0);
            let grooves = unfix(g.grooves);
            let catch = spoke * (0.22 * grooves + 1.7 * unfix(g.sheen)) + spoke * 0.55 * unfix(g.lead);

            // Smooth vinyl mirrors the light softly; grooves scatter most of it.
            let (gx, gy) = (px - self.gloss_at[0], py - self.gloss_at[1]);
            let wide = fexp(-(gx * gx + gy * gy) * inv_gloss);
            let w2 = wide * wide;
            let blob = self.gloss * (0.20 * w2 * w2 + 0.05 * wide);
            let smooth = 1.0 - grooves.min(1.0);
            // The room: glossy vinyl mirrors a lighter ceiling above and the darker room below, more at
            // grazing angles toward the rim (Fresnel).
            let room = unfix(g.room) * room_k;
            let reflect = blob * (0.7 + 0.9 * smooth) + sp.glow + room * (0.5 + 0.8 * smooth);

            // The light is nearly white where it is strongest; elsewhere its own colour shows more.
            let warm = 0.3 + 0.3 * (1.0 - core);
            let (cr, cg, cb) = (1.0 + (lc_r - 1.0) * warm, 1.0 + (lc_g - 1.0) * warm, 1.0 + (lc_b - 1.0) * warm);
            let light = catch + reflect;
            // A faint rainbow where the glow fades: the grooves split light like a grating.
            let fringe = sp.fringe * catch.min(1.0);
            let rings = unfix(g.rings);
            let add_r = light * cr + rings + fringe;
            let add_g = light * cg + rings;
            let add_b = light * cb + rings - fringe;

            // The rim bead: rounded, so lit on the side toward the light, with a crease inside it.
            let bead = unfix(g.bead);
            let bead_v = sp.bead;

            if self.picture {
                // Clear vinyl over the print: a smoky coat, the grooves and the light on top.
                let coat = 0.18 + 0.16 * ((px * px + py * py).sqrt() / r).min(1.0);
                let coat = coat * (1.0 - bead) + bead;
                let base = bead_v * bead;
                let rgb = [base + add_r * 0.85, base + add_g * 0.85, base + add_b * 0.85];
                // Premultiplied colour can't outshine its coverage: where the light is brighter than the
                // coat, the coat is as opaque as the light is bright.
                let coat = coat.max(rgb[0]).max(rgb[1]).max(rgb[2]).min(1.0);
                *o = [rgb[0], rgb[1], rgb[2], coat];
            } else {
                // Black vinyl: a touch lighter toward the middle, darker in the song gaps.
                let v = unfix(g.black);
                let base = v + (bead_v - v) * bead;
                *o = [base + add_r, base + add_g, base + add_b, 1.0];
            }
        }
    }
}

/// What a pixel of the record is, apart from how it is lit: where it is, which way is out from the
/// centre, and the surface there. Spans land in the same places frame after frame (only the light and the
/// tilt move), so this is worked out once per span and kept: each frame then only does the lighting.
struct Texel {
    /// Which way it lies from the centre, as an index into the spoke table.
    dir: u16,
    // The rest in 16-bit fixed point (see `fix`): a texel is read every frame, so it is kept small.
    grooves: u16,
    sheen: u16,
    lead: u16,
    rings: u16,
    bead: u16,
    /// The music's wiggle in the spoke, as a fraction (offset by one, to keep it positive).
    wobble: u16,
    /// The room's reflection before the ambient light: sky above, Fresnel toward the rim.
    room: u16,
    /// Black vinyl's own shade here.
    black: u16,
}

/// Fixed point for texels: 0...4 in steps of 1/16384, far finer than 8-bit colour.
const FIX: f32 = 16384.0;

#[inline]
fn fix(v: f32) -> u16 {
    (v * FIX).round().clamp(0.0, 65535.0) as u16
}

#[inline]
fn unfix(v: u16) -> f32 {
    v as f32 * (1.0 / FIX)
}

/// The texels for a span of `n` pixels from `start`, `step` apart, cached.
fn geometry(profile: &Rc<Profile>, start: Point, step: (f64, f64), n: usize) -> Rc<Vec<Texel>> {
    thread_local! {
        static SPANS: RefCell<HashMap<u64, Rc<Vec<Texel>>>> = RefCell::new(HashMap::new());
    }
    let mut key = profile.seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ n as u64;
    for v in [start.x, start.y, step.0, step.1] {
        key = (key.rotate_left(13) ^ v.to_bits()).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
    if let Some(g) = SPANS.with(|c| c.borrow().get(&key).cloned()) {
        return g;
    }
    let (mut x, mut y) = (start.x as f32, start.y as f32);
    let (sx, sy) = (step.0 as f32, step.1 as f32);
    // How much radius one pixel spans.
    let foot = (sx * sx + sy * sy).sqrt().max(1.0 / PER_PT) * 0.5;
    let r = t::R as f32;
    let rz = t::PLATTER_RADIUS as f32;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let rho = (x * x + y * y).sqrt().max(1e-3);
        let p = profile.average(rho - foot, rho + foot);
        let (rx, ry) = (x / rho, y / rho);
        let th = ry.atan2(rx) + std::f32::consts::PI;
        let dir = ((th / std::f32::consts::TAU * SPOKES as f32) as usize).min(SPOKES - 1) as u32;
        out.push(Texel {
            dir: dir as u16,
            grooves: fix(p[GROOVED]),
            sheen: fix(p[SHEEN]),
            lead: fix(p[LEAD]),
            rings: fix(p[RINGS] * 0.65),
            bead: fix(p[BEAD]),
            wobble: fix(1.0 + 0.16 * fsin(9.0 * rx + 13.0 * ry + rho * 0.9)),
            room: fix(0.018 * (1.0 - y / rz).clamp(0.0, 2.0) * (1.0 + 1.5 * (rho / rz).powi(6))),
            black: fix((0.085 - 0.035 * (rho / r).min(1.0)) * (1.0 - 0.3 * p[GAP])),
        });
        x += sx;
        y += sy;
    }
    let g = Rc::new(out);
    SPANS.with(|c| {
        let mut c = c.borrow_mut();
        // A record's worth of spans at a few sizes; past that, start over.
        if c.len() > 8192 {
            c.clear();
        }
        c.insert(key, g.clone());
    });
    g
}

