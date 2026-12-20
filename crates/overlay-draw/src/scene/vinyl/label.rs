//! The paper label, printed like a real one: the cover in the middle, a black ring round it with the
//! song, artist, speed and side set along the edge. Plus the cover with SwiftUI's `.saturation`, and the dust.

use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::sync::Arc;
use std::sync::OnceLock;

use overlay_core::geom::{pt, Rect};
use overlay_core::media::TrackInfo;
use overlay_core::SplitMix;

use super::util::*;
use crate::canvas::{Canvas, Font, Image};
use crate::paint::{BlendMode, Color, FillRule, Path};
use crate::scene::Lru;
use crate::scene::cover::{adjusted_owned, cover_image, default_cover, draw_image_fill};

pub(super) fn tint_bytes(tint: Color) -> [u32; 3] {
    [tint.r, tint.g, tint.b].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u32)
}

// The label and print share adjusted pixels. The tinted print is needed across
// frames only while a fading deck is drawn flat, without reusable layers.
pub(super) struct CoverCache {
    adjusted: Lru<(u64, bool, u64), Image>,
    tinted: Lru<(u64, [u32; 3]), Image>,
}

pub(super) static COVERS: CoverCache = CoverCache::new();

impl CoverCache {
    const fn new() -> Self {
        Self { adjusted: Lru::new(1), tinted: Lru::new(1) }
    }

    pub(super) fn clear(&self) {
        self.adjusted.clear();
        self.tinted.clear();
    }

    pub(super) fn release_tint(&self) {
        self.tinted.clear();
    }

    fn pixels(&self, src: &Image, crop: bool, saturation: f64, tint: Color) -> Image {
        let base = self.adjusted.get_or((src.id, crop, saturation.to_bits()), || {
            let src = if crop { square(src) } else { src.clone() };
            adjusted_owned(src, saturation, 1.0)
        });
        let rgb = tint_bytes(tint);
        if rgb == [255; 3] {
            return base;
        }
        self.tinted.get_or((base.id, rgb), || tinted(base, rgb))
    }
}

pub fn draw_cover_tinted(c: &mut dyn Canvas, info: &TrackInfo, rect: Rect, saturation: f64, tint: Color) {
    let (src, fill_rect) = match cover_image(info) {
        Some(img) => (img, true),
        None => (default_cover().clone(), false),
    };
    let img = COVERS.pixels(&src, fill_rect && rect.width == rect.height, saturation, tint);
    if fill_rect {
        draw_image_fill(c, &img, rect);
    } else {
        c.draw_image(&img, rect);
    }
}

/// The middle square of `img` (all of it when it is square already).
fn square(img: &Image) -> Image {
    let (w, h) = (img.width as usize, img.height as usize);
    if w == h {
        return img.clone();
    }
    let side = w.min(h);
    let (x0, y0) = ((w - side) / 2, (h - side) / 2);
    let mut px = Vec::with_capacity(side * side * 4);
    for y in y0..y0 + side {
        px.extend_from_slice(&img.pixels[(y * w + x0) * 4..(y * w + x0 + side) * 4]);
    }
    Image::from_premultiplied(side as u32, side as u32, px)
}

/// `img` with its colour multiplied by `tint` (0...255 per channel); white leaves it as it is.
fn tinted(img: Image, tint: [u32; 3]) -> Image {
    if tint == [255, 255, 255] {
        return img;
    }
    let mut px = Arc::unwrap_or_clone(img.pixels).into_owned();
    for p in px.as_chunks_mut::<4>().0.iter_mut() {
        for i in 0..3 {
            p[i] = ((p[i] as u32 * tint[i] + 127) / 255) as u8;
        }
    }
    Image::from_premultiplied(img.width, img.height, px)
}

const INK: Color = Color::rgb(0.95, 0.92, 0.86);

struct Glyph {
    text: String,
    weight: u16,
    /// Advance width without the tracking.
    width: f64,
    /// Where its centre sits round the ring (radians, from the +x axis).
    mid: f64,
}

/// Where each character goes: set once per song, since measuring text is the slow part.
struct Ring {
    /// The size the characters were measured and set at, and the (smaller, if it came to that) size of the separators.
    glyph_size: f64,
    font_size: f64,
    ascent: f64,
    descent: f64,
    glyphs: Vec<Glyph>,
    /// The separators between the groups (angles).
    dots: Vec<f64>,
}

fn layout(c: &mut dyn Canvas, info: &TrackInfo, big_r: f64) -> Ring {
    // Groups set tight, with the leftover space shared out evenly between them round the ring.
    let title = if info.title.is_empty() { "Media Overlay" } else { info.title.as_str() };
    let groups: Vec<(&str, u16)> = [(title, 600), (info.artist.as_str(), 500), ("33⅓ RPM", 400), ("Side A", 400)]
        .into_iter()
        .filter(|g| !g.0.is_empty())
        .collect();
    let circ = TAU * big_r;
    let mut fs = 3.4;
    let tracking = 0.35;
    let mut set: Vec<Vec<Glyph>> = Vec::new();
    let mut used = 0.0;
    let (mut ascent, mut descent) = (0.0, 0.0);
    let mut set_fs = fs;
    for _ in 0..8 {
        set_fs = fs;
        set = groups
            .iter()
            .map(|(text, weight)| {
                text.to_uppercase()
                    .chars()
                    .map(|ch| {
                        let s = ch.to_string();
                        let m = c.measure_text(&s, &Font::system(fs, *weight));
                        ascent = m.ascent;
                        descent = m.descent;
                        Glyph { text: s, weight: *weight, width: m.width, mid: 0.0 }
                    })
                    .collect()
            })
            .collect();
        used = set.iter().flatten().map(|g| g.width + tracking).sum();
        if used < circ * 0.82 {
            break;
        }
        fs *= 0.9;
    }
    let gap = (circ - used) / set.len().max(1) as f64;
    let mut a = -FRAC_PI_2;
    let mut glyphs = Vec::new();
    let mut dots = Vec::new();
    for word in set {
        for mut g in word {
            let w = g.width + tracking;
            g.mid = a + (w / 2.0) / big_r;
            a += w / big_r;
            glyphs.push(g);
        }
        dots.push(a + (gap / 2.0) / big_r);
        a += gap / big_r;
    }
    Ring { glyph_size: set_fs, font_size: fs, ascent, descent, glyphs, dots }
}

fn ring_for(c: &mut dyn Canvas, info: &TrackInfo, big_r: f64) -> Arc<Ring> {
    static CACHE: Lru<(String, String), Arc<Ring>> = Lru::new(8);
    CACHE.get_or((info.title.clone(), info.artist.clone()), || Arc::new(layout(c, info, big_r)))
}

/// The label of diameter `d`, around the origin and not yet rotated. On a picture disc the middle is a window
/// onto the one cover printed across the whole record (`picture_diameter` is that print's diameter), not a
/// second, smaller copy of it. `tint` is the light's colour multiplied over all of it.
pub fn draw_printed_label(c: &mut dyn Canvas, info: &TrackInfo, d: f64, picture_diameter: Option<f64>, tint: Color) {
    // The print only changes with the track, so it is drawn once and stamped (turned) every frame;
    // the arc of text alone cost a third of the frame.
    static CACHE: Lru<String, Image> = Lru::new(1);
    let art = crate::scene::cover::art_id(info);
    // The light's tint is baked in (to the nearest 1/256, so it only redraws when that shows), where a
    // multiply over the turning label would be a second pass every frame.
    let tint_q = tint_bytes(tint);
    let key = format!("{}:{}|{}|{art}|{d}|{picture_diameter:?}|{}|{tint_q:?}", info.title.len(), info.title, info.artist, c.pixel_scale());
    let image = CACHE.get(&key).or_else(|| {
        let img = c.snapshot(d, d, &mut |o: &mut dyn Canvas| {
            o.translate(d / 2.0, d / 2.0);
            draw_print(o, info, d, picture_diameter);
        })?;
        let img = tinted(img, tint_q);
        CACHE.put(key, img.clone());
        Some(img)
    });
    c.save();
    c.clip(&circle(0.0, 0.0, d / 2.0), FillRule::NonZero);
    match image {
        Some(img) => c.draw_image(&img, Rect::new(-d / 2.0, -d / 2.0, d, d)),
        None => {
            draw_print(c, info, d, picture_diameter);
            c.set_blend_mode(BlendMode::Multiply);
            fill(c, &circle(0.0, 0.0, d / 2.0), tint);
        }
    }
    c.restore();
}

/// The label's print, untinted, around the origin.
fn draw_print(c: &mut dyn Canvas, info: &TrackInfo, d: f64, picture_diameter: Option<f64>) {
    let art_d = d * 0.70;
    c.save();
    c.clip(&circle(0.0, 0.0, d / 2.0), FillRule::NonZero);
    fill(c, &circle(0.0, 0.0, d / 2.0), Color::hex(0x171717));

    c.save();
    c.clip(&circle(0.0, 0.0, art_d / 2.0), FillRule::NonZero);
    let side = picture_diameter.unwrap_or(art_d);
    draw_cover_tinted(c, info, Rect::new(-side / 2.0, -side / 2.0, side, side), if picture_diameter.is_none() { 1.08 } else { 1.05 }, Color::WHITE);
    c.restore();

    let big_r = d / 2.0 * 0.86;
    let ring = ring_for(c, info, big_r);
    let place = |c: &mut dyn Canvas, s: &str, font: &Font, color: Color, mid: f64, width: f64| {
        c.save();
        c.translate(big_r * mid.cos(), big_r * mid.sin());
        c.rotate(mid + FRAC_PI_2);
        // Centred on the point, like `anchor: .center`.
        c.draw_text(s, font, pt(-width / 2.0, (ring.ascent - ring.descent) / 2.0), color);
        c.restore();
    };
    let dot_font = Font::system(ring.font_size, 700);
    let dot_width = c.measure_text("·", &dot_font).width;
    for g in &ring.glyphs {
        place(c, &g.text, &Font::system(ring.glyph_size, g.weight), INK, g.mid, g.width);
    }
    for &mid in &ring.dots {
        place(c, "·", &dot_font, INK.opacity(0.6), mid, dot_width);
    }
    c.restore();
}

/// A few specks on the record, so you can see it turn.
pub fn draw_dust(c: &mut dyn Canvas, r: f64) {
    static SPECKS: OnceLock<Vec<(Path, f64)>> = OnceLock::new();
    let specks = SPECKS.get_or_init(|| {
        let mut rng = SplitMix::new(19);
        (0..14)
            .map(|_| {
                let a = rng.next() * 2.0 * PI;
                let d = r * (0.5 + 0.45 * rng.next());
                let s = 0.24 + rng.next() * 0.42;
                (ellipse(a.cos() * d, a.sin() * d, s, s), 0.10 + 0.14 * rng.next())
            })
            .collect()
    });
    for (p, a) in specks {
        fill(c, p, white(*a));
    }
}

#[test]
fn tint_does_not_change_the_shared_label_or_reuse_its_gpu_id() {
    let src = Image::from_premultiplied(2, 1, vec![175, 12, 33, 225, 25, 68, 82, 90]);
    let label = COVERS.pixels(&src, false, 1.05, Color::WHITE);
    let print = COVERS.pixels(&src, false, 1.05, Color::rgb(0.25, 0.5, 1.));
    assert_ne!(label.id, print.id);
    let original = crate::scene::cover::adjusted(&src, 1.05, 1.);
    assert_eq!(label.pixels, original.pixels);
    assert_eq!(print.pixels, tinted(original, [64, 128, 255]).pixels);
}

#[test]
fn layered_print_releases_the_fade_buffer() {
    let cache = CoverCache::new();
    let src = default_cover();
    let tint = Color::rgb(0.25, 0.5, 1.);
    let print = cache.pixels(src, false, 1.05, tint);
    let label = cache.pixels(src, false, 1.05, Color::WHITE);
    let buffers = [&label, &print].map(|i| Arc::downgrade(&i.pixels));
    let retained = || buffers.iter().filter_map(|p| p.upgrade()).map(|p| p.len()).sum::<usize>();
    assert_ne!(print.pixels, label.pixels);
    drop((label, print));
    assert_eq!(retained(), 2 * 512 * 512 * 4);
    cache.release_tint();
    assert_eq!(retained(), 512 * 512 * 4);
    cache.clear();
    assert_eq!(retained(), 0);
}

#[test]
fn fade_reuses_the_print_until_the_light_or_artwork_changes() {
    let cache = CoverCache::new();
    let first = Image::from_premultiplied(3, 1, vec![0, 0, 0, 0, 123, 80, 57, 145, 9, 7, 5, 12]);
    let second = Image::from_premultiplied(1, 1, vec![24, 68, 78, 89]);
    let warm = Color::rgb(1., 0.9, 0.8);
    let cool = Color::rgb(0.8, 0.9, 1.);
    let print = cache.pixels(&first, true, 1.05, warm);
    assert_eq!(print.id, cache.pixels(&first, true, 1.05, warm).id);
    let relit = cache.pixels(&first, true, 1.05, cool);
    assert_ne!(print.id, relit.id);
    let expected = crate::scene::cover::adjusted(&square(&first), 1.05, 1.);
    assert_eq!(relit.pixels, tinted(expected, tint_bytes(cool)).pixels);
    let next = cache.pixels(&second, true, 1.05, cool);
    assert_ne!(next.id, relit.id);
    assert_ne!(next.pixels, relit.pixels);
    assert_eq!(cache.pixels(&first, true, 1.05, warm).pixels, print.pixels);
}
