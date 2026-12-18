//! The cover printed on the record: the track's artwork, or a warm, grainy default in the spirit of a film-score CD.

use std::cell::OnceCell;
use std::sync::{Arc, OnceLock};

use overlay_core::geom::Rect;
use overlay_core::media::{Artwork, TrackInfo};
use overlay_core::SplitMix;

use crate::canvas::{Canvas, Image};
use crate::paint::{FillRule, Path};
use crate::scene::Lru;

/// Derived pixels expire with the artwork, even if the next track uses another style.
pub(super) struct Cover {
    pub source: Image,
    pub printed: OnceCell<Image>,
}

pub(super) fn decoded(art: &Artwork) -> Option<&Cover> {
    art.decode_once(|bytes| Image::decode(bytes).map(|source| Cover { source, printed: OnceCell::new() })).as_ref()
}

pub fn artwork_image(art: &Artwork) -> Option<Image> {
    decoded(art).map(|cover| cover.source.clone())
}

/// The track's cover, when it has one that decodes.
pub fn cover_image(info: &TrackInfo) -> Option<Image> {
    info.artwork.as_ref().and_then(|a| artwork_image(a))
}

/// Names the track's cover for keys of what is drawn from it (0 for none). Not its address: once a cover
/// is let go, the next one can land at the same address.
pub fn art_id(info: &TrackInfo) -> u64 {
    info.artwork.as_deref().and_then(decoded).map_or(0, |cover| cover.source.id)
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

/// A still frame of the sbrf shader: sunlit yellow and gold, a soft mauve fold, a violet corner.
/// The build script rasterizes the 4×4 mesh once for all launches.
pub fn default_cover() -> &'static Image {
    static COVER: OnceLock<Image> = OnceLock::new();
    let pixels: &'static [u8; 512 * 512 * 4] = include_bytes!(concat!(env!("OUT_DIR"), "/cover.rgba"));
    COVER.get_or_init(|| Image::with_pixels(512, 512, std::borrow::Cow::Borrowed(pixels)))
}

/// The default cover's film grain for a cover `w`×`h` points big: 2600 one-point specks, white or black at 5%.
pub fn grain_image(w: f64, h: f64, scale: f64) -> Image {
    static CACHE: Lru<(u32, u32, u32), Image> = Lru::new(9);
    let key = ((w * 10.0) as u32, (h * 10.0) as u32, (scale * 10.0) as u32);
    if let Some(img) = CACHE.get(&key) {
        return img;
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
    CACHE.put(key, img.clone());
    img
}

/// A copy of `img` with SwiftUI's `.saturation(s)` and `.contrast(k)` applied (for printing covers on the disc).
pub fn adjusted(img: &Image, saturation: f64, contrast: f64) -> Image {
    adjusted_owned(img.clone(), saturation, contrast)
}

/// Reuse the allocation when the input was freshly box-filtered.
pub(super) fn adjusted_owned(img: Image, saturation: f64, contrast: f64) -> Image {
    let mut out = Arc::unwrap_or_clone(img.pixels).into_owned();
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
