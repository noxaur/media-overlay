//! The CD: clear polycarbonate with a metallised band, the cover printed on it, and the light playing over it.
//!

use std::f64::consts::PI;
use std::sync::OnceLock;

use overlay_core::geom::{pt, Point, Rect};
use overlay_core::math::{remainder, v3};
use overlay_core::{Model, Vec3};

use crate::canvas::{Canvas, Font, Image};
use crate::paint::{sampled_stops, stop, BlendMode, Color, FillRule, Paint, Path, Shadow, Stop, StrokeStyle};
use crate::scene::cover::{self, adjusted_owned, draw_image_fill, grain_image};

/// The disc's surface normal for a tilt (degrees about each axis), for lighting.
pub fn surface_normal(tilt_x_deg: f64, tilt_y_deg: f64) -> Vec3 {
    let (rx, ry) = (tilt_x_deg.to_radians(), tilt_y_deg.to_radians());
    v3(ry.sin(), rx.sin(), rx.cos() * ry.cos()).normalized()
}

/// A circle stroked inside its frame, like `Circle().strokeBorder`.
pub fn stroke_border(c: &mut dyn Canvas, ctr: Point, diameter: f64, width: f64, paint: &Paint) {
    c.stroke(&Path::circle(ctr, diameter / 2.0 - width / 2.0), &StrokeStyle::new(width), paint);
}

/// A ring of outer diameter `d` whose inner radius is `inner` times the outer; fill it even-odd.
pub fn ring(ctr: Point, d: f64, inner: f64) -> Path {
    Path::ring(ctr, d / 2.0, inner)
}

/// What stays after a mask hole is cut: everything outside a circle of this diameter at `ctr`.
fn outside_circle(ctr: Point, d: f64) -> Path {
    let mut p = Path::rect(Rect::new(ctr.x - 2000.0, ctr.y - 2000.0, 4000.0, 4000.0));
    p.add_circle(ctr, d / 2.0);
    p
}

/// `.saturation(1.25).contrast(1.08)` on one colour, as `cover::adjusted` does for pixels.
fn adjust_color(col: Color, saturation: f64, contrast: f64) -> Color {
    let luma = 0.2126 * col.r + 0.7152 * col.g + 0.0722 * col.b;
    let f = |v: f64| ((luma + (v - luma) * saturation) - 0.5) * contrast + 0.5;
    Color::rgba(f(col.r).clamp(0.0, 1.0), f(col.g).clamp(0.0, 1.0), f(col.b).clamp(0.0, 1.0), col.a)
}

fn printed(cover: &cover::Cover) -> &Image {
    cover.printed.get_or_init(|| adjusted_owned(shrunk(&cover.source, 768), 1.25, 1.08))
}

/// Box-filters a big cover down so its longest side is at most `max` pixels.
fn shrunk(img: &Image, max: u32) -> Image {
    let longest = img.width.max(img.height);
    if longest <= max {
        return img.clone();
    }
    let k = longest as f64 / max as f64;
    let (w, h) = (((img.width as f64 / k).round() as usize).max(1), ((img.height as f64 / k).round() as usize).max(1));
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        let (y0, y1) = ((y as f64 * k) as usize, (((y + 1) as f64 * k) as usize).clamp(1, img.height as usize));
        for x in 0..w {
            let (x0, x1) = ((x as f64 * k) as usize, (((x + 1) as f64 * k) as usize).clamp(1, img.width as usize));
            let mut acc = [0u32; 4];
            let mut n = 0;
            for yy in y0..y1.max(y0 + 1).min(img.height as usize) {
                for xx in x0..x1.max(x0 + 1).min(img.width as usize) {
                    let o = (yy * img.width as usize + xx) * 4;
                    for (i, a) in acc.iter_mut().enumerate() {
                        *a += img.pixels[o + i] as u32;
                    }
                    n += 1;
                }
            }
            let o = (y * w + x) * 4;
            for (i, a) in acc.iter().enumerate() {
                out[o + i] = (a / n.max(1)) as u8;
            }
        }
    }
    Image::from_premultiplied(w as u32, h as u32, out)
}

/// The cover as printed on the disc: adjusted pixels, plus the default cover's grain.
fn draw_print_cover(c: &mut dyn Canvas, m: &Model, rect: Rect) {
    match m.info.artwork.as_deref().and_then(cover::decoded) {
        Some(cover) => draw_image_fill(c, printed(cover), rect),
        None => {
            static DEFAULT: OnceLock<Image> = OnceLock::new();
            c.draw_image(DEFAULT.get_or_init(|| cover::adjusted(cover::default_cover(), 1.25, 1.08)), rect);
            let scale = c.pixel_scale();
            c.draw_image(&grain_image(rect.width, rect.height, scale), rect);
        }
    }
}

/// The title on the label (white on a real cover, warm brown ink on the yellow default).
fn draw_label(c: &mut dyn Canvas, m: &Model, ctr: Point, d: f64) {
    if m.info.title.is_empty() {
        return;
    }
    let has_art = m.info.artwork.is_some();
    let font = Font::system(d * 0.10, 700);
    let (text, font) = crate::canvas::fit_text(c, &m.info.title, &font, d * 0.6, 0.4);
    let tm = c.measure_text(&text, &font);
    let ink = if has_art { Color::white(1.0, 0.62) } else { Color::hex(0x5A3A12).opacity(0.6) };
    let ink = adjust_color(ink, 1.25, 1.08);
    let origin = pt(ctr.x - tm.width / 2.0, ctr.y - d * 0.30 + (tm.ascent - tm.descent) / 2.0);
    c.save();
    if has_art {
        c.set_shadow(Some(Shadow { offset: (0.0, 0.5), blur: 1.0, color: Color::BLACK.opacity(0.25) }));
    }
    c.draw_text(&text, &font, origin, ink);
    c.restore();
}

fn rainbow_stops(center: f64, phase: f64, strength: f64) -> Vec<Stop> {
    let width = 0.42;
    sampled_stops(64, |u| {
        let a = u * 2.0 * PI;
        let (mut best, mut hue) = (0.0, 0.0);
        for cc in [center, center + PI] {
            let d = remainder(a - cc, 2.0 * PI);
            let w = (-(d * d) / (2.0 * width * width)).exp();
            if w > best {
                best = w;
                hue = (d / width * 0.35 + 0.5 + phase) % 1.0;
            }
        }
        if hue < 0.0 {
            hue += 1.0;
        }
        Color::hsb(hue, 0.75, 1.0).opacity(best * strength)
    })
}

fn rim_stops(center: f64, color: Color, strength: f64) -> Vec<Stop> {
    sampled_stops(48, |u| {
        let d = remainder(u * 2.0 * PI - center, 2.0 * PI);
        let w = (-(d * d) / 0.5).exp();
        if w > 0.08 { color.opacity(0.95 * w * strength) } else { Color::BLACK.opacity(0.18 * (1.0 - w)) }
    })
}

/// Draws the CD, `d` points across, centred on `ctr`. `n` is its surface normal (see `surface_normal`).
/// Flat: the caller tilts and scales it as a layer.
pub fn draw_disc(c: &mut dyn Canvas, m: &Model, n: Vec3, ctr: Point, d: f64) {
    let r = d / 2.0;
    let light = &m.light;
    let l = light.direction;
    let h = (l + v3(0.0, 0.0, 1.0)).normalized();
    let diffuse = n.dot(v3(l.x, l.y, l.z.max(0.2)).normalized()).max(0.0);
    let brightness = (light.ambient + 0.45 + light.intensity * diffuse * 0.5).clamp(0.80, 1.0);
    let tint = v3(1.0, 1.0, 1.0).mix(light.color, 0.11) * brightness;
    let tint_color = Color::from_vec(tint);
    let spec = n.dot(h).max(0.0).powi(6) * light.intensity;
    let light_angle = (-l.y).atan2(l.x); // SwiftUI angle (y down) the light comes from
    let tilt_phase = (m.tilt_x.x - m.tilt_y.x) * 0.035;
    let light_color = Color::from_vec(light.color);
    let grey = |w: f64| Color::rgb(w * tint.x, w * tint.y, w * tint.z);

    // The hub hole is cut out of the whole stack at the end.
    c.save();
    c.clip(&outside_circle(ctr, d * 0.09), FillRule::EvenOdd);
    c.begin_layer_in(1.0, BlendMode::Normal, Rect::new(ctr.x - d * 0.6, ctr.y - d * 0.6, d * 1.2, d * 1.2));

    // Edge thickness: the rim side turned toward you peeks out behind the face.
    let edge = pt(ctr.x - n.x * 4.0, ctr.y + n.y * 4.0);
    c.fill(
        &Path::circle(edge, r),
        FillRule::NonZero,
        &Paint::Linear {
            start: pt(edge.x, edge.y - r),
            end: pt(edge.x, edge.y + r),
            stops: vec![stop(0.0, Color::white(0.72, 0.9)), stop(1.0, Color::white(0.42, 0.9))],
        },
    );

    // Clear polycarbonate base.
    c.fill(
        &Path::circle(ctr, r),
        FillRule::NonZero,
        &Paint::Radial {
            center: ctr,
            start_radius: 0.0,
            end_radius: r,
            stops: vec![stop(0.0, Color::white(0.94, 0.55)), stop(1.0, Color::white(0.80, 0.75))],
        },
    );

    // Metallised band between the hub and the print.
    c.fill(
        &ring(ctr, d * 0.285, 0.22 / 0.285),
        FillRule::EvenOdd,
        &Paint::Conic {
            center: ctr,
            angle: light_angle,
            stops: [0.70, 0.84, 0.66, 0.82, 0.70].iter().enumerate().map(|(i, w)| stop(i as f64 / 4.0, grey(*w))).collect(),
        },
    );

    // Stacking ring and inner lip of the hub.
    stroke_border(c, ctr, d * 0.20, 0.8, &Paint::Solid(Color::WHITE.opacity(0.35)));
    stroke_border(c, ctr, d * 0.19, 0.6, &Paint::Solid(Color::BLACK.opacity(0.07)));
    stroke_border(c, ctr, d * 0.21, d * 0.015, &Paint::Solid(Color::white(0.6, 1.0).opacity(0.3)));

    let pd = d * 0.975;
    c.save();
    c.clip(&ring(ctr, pd, 0.27 / 0.975), FillRule::EvenOdd);
    c.begin_layer_in(1.0, BlendMode::Normal, Rect::new(ctr.x - pd / 2.0, ctr.y - pd / 2.0, pd, pd));
    c.save();
    c.translate(ctr.x, ctr.y);
    c.rotate(m.disc_angle);
    c.translate(-ctr.x, -ctr.y);
    draw_print_cover(c, m, Rect::new(ctr.x - pd / 2.0, ctr.y - pd / 2.0, pd, pd));
    draw_label(c, m, ctr, d);
    c.restore();
    c.save();
    c.set_blend_mode(BlendMode::Multiply);
    c.fill(&ring(ctr, pd, 0.27 / 0.975), FillRule::EvenOdd, &Paint::Solid(tint_color));
    c.restore();
    c.end_layer();
    c.restore();

    // Diffraction rainbow, aligned with the light; slides through hues as you tilt.
    // Its mask: the outer band and the hub band at full strength, the rest barely there.
    {
        let paint = Paint::Conic { center: ctr, angle: 0.0, stops: rainbow_stops(light_angle, tilt_phase, 0.75 * light.intensity) };
        let (hub_o, hub_i) = (d * 0.285 / 2.0, d * 0.285 / 2.0 * (0.22 / 0.285));
        c.save();
        c.set_blend_mode(BlendMode::PlusLighter);
        let mut bands = Path::circle(ctr, r);
        bands.add_circle(ctr, r * 0.955).add_circle(ctr, hub_o).add_circle(ctr, hub_i);
        c.fill(&bands, FillRule::EvenOdd, &paint);
        let mut rest = Path::circle(ctr, r * 0.955);
        rest.add_circle(ctr, hub_o).add_circle(ctr, hub_i);
        c.set_alpha(0.04);
        c.fill(&rest, FillRule::EvenOdd, &paint);
        c.restore();
    }

    // Specular sheen: stays put while the record turns underneath.
    let off = (h.x - n.x) * r * 2.2;
    let off_y = -(h.y - n.y) * r * 2.2;
    c.save();
    c.set_blend_mode(BlendMode::Screen);
    c.fill(
        &Path::circle(ctr, r),
        FillRule::NonZero,
        &Paint::Radial {
            center: pt(ctr.x + off, ctr.y + off_y),
            start_radius: 0.0,
            end_radius: r * 1.05,
            stops: vec![
                stop(0.0, light_color.opacity(0.32 * spec)),
                stop(0.5, light_color.opacity(0.06 * spec)),
                stop(1.0, light_color.opacity(0.0)),
            ],
        },
    );

    // Glossy glare band, drifting with the tilt.
    let (ca, sa) = (light_angle.cos(), light_angle.sin());
    let s1 = (0.47 + tilt_phase * 0.6).clamp(0.0, 0.99);
    let s2 = (0.53 + tilt_phase * 0.6).clamp(s1 + 0.001, 1.0);
    c.fill(
        &Path::circle(ctr, r),
        FillRule::NonZero,
        &Paint::Linear {
            start: pt(ctr.x + ca * 0.5 * d, ctr.y + sa * 0.5 * d),
            end: pt(ctr.x - ca * 0.5 * d, ctr.y - sa * 0.5 * d),
            stops: vec![
                stop(0.0, Color::white(1.0, 0.0)),
                stop(s1, Color::white(1.0, 0.06 * light.intensity)),
                stop(s2, Color::white(1.0, 0.02)),
                stop(1.0, Color::white(1.0, 0.0)),
            ],
        },
    );
    c.restore();

    // Rim: a crisp lit edge toward the light, darker away from it.
    stroke_border(
        c,
        ctr,
        d,
        1.6,
        &Paint::Conic { center: ctr, angle: 0.0, stops: rim_stops(light_angle, light_color, light.intensity) },
    );
    stroke_border(c, ctr, d, 0.6, &Paint::Solid(Color::BLACK.opacity(0.22)));
    stroke_border(c, ctr, d * 0.18, 0.6, &Paint::Solid(Color::WHITE.opacity(0.3)));

    c.end_layer();
    c.restore();
}

#[test]
fn printed_pixels_follow_artwork_identity_and_lifetime() {
    use overlay_core::{Artwork, TrackInfo};
    use std::sync::Arc;

    let mut info = TrackInfo::nothing();
    let mut last_id = 0;
    for i in 0..32 {
        let mut bytes = Vec::new();
        let encoder = image::codecs::png::PngEncoder::new(&mut bytes);
        image::ImageEncoder::write_image(encoder, &[i, 100, 200, 255], 1, 1, image::ExtendedColorType::Rgba8).unwrap();
        info.artwork = Some(Artwork::new(bytes));
        let cover = cover::decoded(info.artwork.as_deref().unwrap()).unwrap();
        assert_ne!(cover.source.id, last_id);
        last_id = cover.source.id;
        let print = printed(cover);
        assert_eq!(print.pixels, cover::adjusted(&cover.source, 1.25, 1.08).pixels);
        assert_eq!(cover.source.pixels[0], i);
        for _ in 0..60 {
            assert_eq!(cover::art_id(&info), last_id);
            assert_eq!(printed(cover).id, print.id);
        }
        let pixels = [Arc::downgrade(&cover.source.pixels), Arc::downgrade(&print.pixels)];
        info.artwork = None;
        assert!(pixels.iter().all(|p| p.upgrade().is_none()));
        assert_eq!(cover::art_id(&info), 0);
    }
}

#[test]
fn large_print_reuses_the_filtered_buffer_without_changing_pixels() {
    let source = Image::from_straight(1536, 12, [160, 80, 30, 210, 48, 0, 70, 100].repeat(768 * 12));
    let filtered = shrunk(&source, 768);
    assert_eq!((filtered.width, filtered.height), (768, 6));
    let expected = cover::adjusted(&filtered, 1.25, 1.08);
    let allocation = filtered.pixels.as_ptr();
    let print = adjusted_owned(filtered, 1.25, 1.08);
    assert_eq!(allocation, print.pixels.as_ptr());
    assert_eq!(print.pixels, expected.pixels);
}
