//! The cover printed on the record: the track's artwork, or a warm, grainy default in the spirit of a film-score CD.

use std::rc::Rc;
use std::sync::{Mutex, OnceLock};

use overlay_core::geom::Rect;
use overlay_core::media::{Artwork, TrackInfo};
use overlay_core::SplitMix;

use crate::canvas::{Canvas, Image};
use crate::paint::{Color, FillRule, Path};

/// The artwork as pixels, decoded once and kept on the `Artwork`.
pub fn artwork_image(art: &Artwork) -> Option<Image> {
    if let Some(any) = art.decoded.borrow().as_ref() {
        return any.downcast_ref::<Option<Image>>().cloned().flatten();
    }
    let img = Image::decode(&art.data);
    *art.decoded.borrow_mut() = Some(Rc::new(img.clone()));
    img
}

/// The track's cover, when it has one that decodes.
pub fn cover_image(info: &TrackInfo) -> Option<Image> {
    info.artwork.as_ref().and_then(|a| artwork_image(a))
}

/// Names the track's cover for keys of what is drawn from it (0 for none). Not its address: once a cover
/// is let go, the next one can land at the same address.
pub fn art_id(info: &TrackInfo) -> u64 {
    cover_image(info).map_or(0, |img| img.id)
}

/// Draws the cover scaled to fill `rect` (cropping the long side), like `.resizable().scaledToFill()`.
/// The caller clips (usually to a circle). `grain` adds the default cover's film grain.
pub fn draw_cover(c: &mut dyn Canvas, info: &TrackInfo, rect: Rect, grain: bool) {
    match cover_image(info) {
        Some(img) => draw_image_fill(c, &img, rect),
        None => {
            c.draw_image(default_cover(), rect);
            if grain {
                let scale = c.pixel_scale();
                c.draw_image(&grain_image(rect.width, rect.height, scale), rect);
            }
        }
    }
}

/// `img` scaled to fill `rect`, centred, overflow cropped.
pub fn draw_image_fill(c: &mut dyn Canvas, img: &Image, rect: Rect) {
    let (iw, ih) = (img.width as f64, img.height as f64);
    if iw <= 0.0 || ih <= 0.0 {
        return;
    }
    let k = (rect.width / iw).max(rect.height / ih);
    let (w, h) = (iw * k, ih * k);
    let dst = Rect::new(rect.mid_x() - w / 2.0, rect.mid_y() - h / 2.0, w, h);
    // A square cover in a square: nothing overhangs, so no clip (a turning clip is a new mask every frame).
    if (w - rect.width).abs() < 1e-6 && (h - rect.height).abs() < 1e-6 {
        c.draw_image(img, dst);
        return;
    }
    c.save();
    c.clip(&Path::rect(rect), FillRule::NonZero);
    c.draw_image(img, dst);
    c.restore();
}

// MARK: the default cover

/// A still frame of the sbrf shader: sunlit yellow and gold, a soft mauve fold, a violet corner.
/// SwiftUI drew it as a 4×4 `MeshGradient`; here the same mesh is rendered once into pixels.
pub fn default_cover() -> &'static Image {
    static COVER: OnceLock<Image> = OnceLock::new();
    COVER.get_or_init(|| render_mesh(512, &MESH_POINTS, &MESH_COLORS))
}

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
fn render_mesh(size: usize, points: &[[f64; 2]; 16], colors: &[u32; 16]) -> Image {
    let col = |i: usize| Color::hex(colors[i]);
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
                    let cc = col(k);
                    rgb[0] += cc.r * w;
                    rgb[1] += cc.g * w;
                    rgb[2] += cc.b * w;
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
    Image::from_premultiplied(size as u32, size as u32, pixels)
}

/// The default cover's film grain for a cover `w`×`h` points big: 2600 one-point specks, white or black at 5%.
pub fn grain_image(w: f64, h: f64, scale: f64) -> Image {
    type Grains = Vec<((u32, u32, u32), Image)>;
    static CACHE: OnceLock<Mutex<Grains>> = OnceLock::new();
    let key = ((w * 10.0) as u32, (h * 10.0) as u32, (scale * 10.0) as u32);
    let cache = CACHE.get_or_init(|| Mutex::new(Vec::new()));
    if let Some((_, img)) = cache.lock().unwrap().iter().find(|(k, _)| *k == key) {
        return img.clone();
    }
    let (pw, ph) = ((w * scale).ceil().max(1.0) as usize, (h * scale).ceil().max(1.0) as usize);
    let mut px = vec![0u8; pw * ph * 4];
    let mut rng = SplitMix::new(42);
    let speck = scale.max(1.0) as usize;
    for _ in 0..2600 {
        let x = rng.next() * w;
        let y = rng.next() * h;
        let v = rng.next();
        // Premultiplied white or black at 5%.
        let (c, a) = if v > 0.5 { (13u8, 13u8) } else { (0u8, 13u8) };
        let (x0, y0) = ((x * scale) as usize, (y * scale) as usize);
        for yy in y0..(y0 + speck).min(ph) {
            for xx in x0..(x0 + speck).min(pw) {
                let o = (yy * pw + xx) * 4;
                px[o] = c;
                px[o + 1] = c;
                px[o + 2] = c;
                px[o + 3] = a;
            }
        }
    }
    let img = Image::from_premultiplied(pw as u32, ph as u32, px);
    let mut c = cache.lock().unwrap();
    if c.len() > 8 {
        c.remove(0);
    }
    c.push((key, img.clone()));
    img
}

/// A copy of `img` with SwiftUI's `.saturation(s)` and `.contrast(k)` applied (for printing covers on the disc).
pub fn adjusted(img: &Image, saturation: f64, contrast: f64) -> Image {
    let mut out = img.pixels.as_ref().clone();
    for px in out.as_chunks_mut::<4>().0.iter_mut() {
        let a = px[3] as f64 / 255.0;
        if a <= 0.0 {
            continue;
        }
        let mut c = [px[0] as f64 / 255.0 / a, px[1] as f64 / 255.0 / a, px[2] as f64 / 255.0 / a];
        let luma = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        for v in &mut c {
            *v = luma + (*v - luma) * saturation;
            *v = (*v - 0.5) * contrast + 0.5;
        }
        for i in 0..3 {
            px[i] = (c[i].clamp(0.0, 1.0) * a * 255.0).round() as u8;
        }
    }
    Image::from_premultiplied(img.width, img.height, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_cover_hits_its_corner_colours() {
        let img = default_cover();
        let px = |x: usize, y: usize| {
            let o = (y * img.width as usize + x) * 4;
            (img.pixels[o], img.pixels[o + 1], img.pixels[o + 2])
        };
        // Bottom-right corner is the violet 0x4834F3, top-right the yellow 0xFCFC00.
        let (r, g, b) = px(img.width as usize - 1, img.height as usize - 1);
        assert!(b > 200 && r < 110 && g < 90, "{r} {g} {b}");
        let (r, g, b) = px(img.width as usize - 1, 0);
        assert!(r > 240 && g > 240 && b < 30, "{r} {g} {b}");
    }
}
