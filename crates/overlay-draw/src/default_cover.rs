//! Bake the fixed mesh gradient at build time, keeping its f64 accumulator out of playback.
const MESH_POINTS: [[f64; 2]; 16] = [
    [0.0, 0.0], [0.30, 0.0], [0.68, 0.0], [1.0, 0.0],
    [0.0, 0.34], [0.30, 0.36], [0.62, 0.26], [1.0, 0.34],
    [0.0, 0.66], [0.40, 0.70], [0.74, 0.58], [1.0, 0.70],
    [0.0, 1.0], [0.34, 1.0], [0.70, 1.0], [1.0, 1.0],
];

const MESH_COLORS: [u32; 16] = [
    0x9F7EA0, 0xCFA575, 0xFDE604, 0xFCFC00,
    0xAF8B8E, 0xDDA844, 0xFCFC00, 0xFDE604,
    0xEEB94E, 0xFDD419, 0xFCC41B, 0x9F7EA0,
    0xCFA575, 0xEEB94E, 0x8F72A0, 0x4834F3,
];

/// Catmull-Rom weights for a point `t` (0...1) between the 2nd and 3rd of four samples.
fn catmull(t: f64) -> [f64; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [
        0.5 * (-t3 + 2.0 * t2 - t),
        0.5 * (3.0 * t3 - 5.0 * t2 + 2.0),
        0.5 * (-3.0 * t3 + 4.0 * t2 + t),
        0.5 * (t3 - t2),
    ]
}

/// A smooth surface through a 4×4 grid: position and colour both follow Catmull-Rom splines,
/// so the colours blend smoothly across patch edges (`smoothsColors: true`).
pub fn pixels() -> Vec<u8> {
    let size = 512;
    let points = &MESH_POINTS;
    let colors = MESH_COLORS.map(|v| [16, 8, 0].map(|shift| ((v >> shift) & 255) as f64 / 255.));
    let at = |r: i64, c: i64| -> usize { (r.clamp(0, 3) * 4 + c.clamp(0, 3)) as usize };
    // Accumulate colour per pixel from a dense forward sampling of the (u, v) parameter space.
    let mut acc = vec![[0f64; 4]; size * size];
    let density = size * 3;
    for vi in 0..=density {
        let v = vi as f64 / density as f64 * 3.0;
        let row = (v.floor() as i64).min(2);
        let wv = catmull(v - row as f64);
        for ui in 0..=density {
            let u = ui as f64 / density as f64 * 3.0;
            let colm = (u.floor() as i64).min(2);
            let wu = catmull(u - colm as f64);
            let (mut x, mut y) = (0.0, 0.0);
            let mut rgb = [0.0; 3];
            for (j, wj) in wv.iter().enumerate() {
                for (i, wi) in wu.iter().enumerate() {
                    let k = at(row - 1 + j as i64, colm - 1 + i as i64);
                    let w = wj * wi;
                    x += points[k][0] * w;
                    y += points[k][1] * w;
                    let cc = colors[k];
                    rgb[0] += cc[0] * w;
                    rgb[1] += cc[1] * w;
                    rgb[2] += cc[2] * w;
                }
            }
            let px = ((x * size as f64) as i64).clamp(0, size as i64 - 1) as usize;
            let py = ((y * size as f64) as i64).clamp(0, size as i64 - 1) as usize;
            let a = &mut acc[py * size + px];
            a[0] += rgb[0];
            a[1] += rgb[1];
            a[2] += rgb[2];
            a[3] += 1.0;
        }
    }
    // Fill any pixel the sampling skipped from its nearest filled neighbour on the row.
    let mut pixels = vec![0u8; size * size * 4];
    for y in 0..size {
        let mut last = [0.0; 3];
        for x in 0..size {
            let a = acc[y * size + x];
            let rgb = if a[3] > 0.0 { [a[0] / a[3], a[1] / a[3], a[2] / a[3]] } else { last };
            last = rgb;
            let o = (y * size + x) * 4;
            for c in 0..3 {
                pixels[o + c] = (rgb[c].clamp(0.0, 1.0) * 255.0).round() as u8;
            }
            pixels[o + 3] = 255;
        }
    }
    pixels
}
