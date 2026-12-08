// The 6.28s are the Swift seeds and coefficients, kept exact so the drawing matches; they are not τ.
#![allow(clippy::approx_constant)]
//! Concentric grooves, laid out like a real side: a handful of songs, each its own width and loudness
//! (loud passages are cut wider and catch more light), with smooth gaps between them. The layout comes
//! from the album, so every record looks a little different.
//! The rings themselves are drawn per pixel by `surface`, from this layout.



use overlay_core::turntable as t;
use overlay_core::SplitMix;


pub struct Band {
    pub start: f64,
    pub end: f64,
    pub loud: f64,
    pub swell: f64,
}

/// Songs from the outer edge inward, as fractions of the radius.
pub fn bands(seed: u64) -> Vec<Band> {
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
