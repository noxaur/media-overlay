//! Renders sample lines to a PNG with a tiny scanline rasterizer (only for eyeballing glyphs:
//! upright, not mirrored, sensibly spaced, emoji placed).
//! `cargo run -p overlay-text --example render -- [out.png] [scale]`

use overlay_core::geom::{pt, Point};
use overlay_draw::{Font, Path, PathEl};
use overlay_text::{shape, PlacedGlyph};

struct Canvas {
    w: usize,
    h: usize,
    /// Straight RGB, white background.
    rgb: Vec<f32>,
}

impl Canvas {
    fn new(w: usize, h: usize) -> Canvas {
        Canvas { w, h, rgb: vec![1.0; w * h * 3] }
    }

    fn blend(&mut self, x: usize, y: usize, color: [f32; 3], a: f32) {
        if x >= self.w || y >= self.h || a <= 0.0 {
            return;
        }
        let i = (y * self.w + x) * 3;
        for (dst, src) in self.rgb[i..i + 3].iter_mut().zip(color) {
            *dst = *dst * (1.0 - a) + src * a;
        }
    }

    /// Non-zero fill with 4 sub-scanlines per pixel and exact horizontal span coverage.
    fn fill(&mut self, lines: &[(Point, Point)], color: [f32; 3]) {
        let mut cover = vec![0.0f32; self.w * self.h];
        let (mut y0, mut y1) = (f64::MAX, f64::MIN);
        for (a, b) in lines {
            y0 = y0.min(a.y).min(b.y);
            y1 = y1.max(a.y).max(b.y);
        }
        if y0 > y1 {
            return;
        }
        const SUB: usize = 4;
        let start = ((y0.max(0.0)) * SUB as f64) as usize;
        let end = ((y1.min(self.h as f64)) * SUB as f64).ceil() as usize;
        let mut xs: Vec<(f64, i32)> = Vec::new();
        for sy in start..end {
            let y = (sy as f64 + 0.5) / SUB as f64;
            xs.clear();
            for (a, b) in lines {
                if (a.y <= y && b.y > y) || (b.y <= y && a.y > y) {
                    let t = (y - a.y) / (b.y - a.y);
                    xs.push((a.x + t * (b.x - a.x), if b.y > a.y { 1 } else { -1 }));
                }
            }
            xs.sort_by(|p, q| p.0.total_cmp(&q.0));
            let row = (sy / SUB) * self.w;
            let mut wind = 0;
            for k in 0..xs.len() {
                let before = wind;
                wind += xs[k].1;
                if before == 0 && wind != 0 {
                    let x0 = xs[k].0.max(0.0);
                    let x1 = xs[k..].iter().scan(before, |w, e| {
                        *w += e.1;
                        Some((*w, e.0))
                    });
                    let x1 = x1.into_iter().find(|(w, _)| *w == 0).map(|(_, x)| x).unwrap_or(x0).min(self.w as f64);
                    let mut x = x0;
                    while x < x1 {
                        let px = x.floor();
                        let next = (px + 1.0).min(x1);
                        if (px as usize) < self.w {
                            cover[row + px as usize] += ((next - x) / SUB as f64) as f32;
                        }
                        x = next;
                    }
                }
            }
        }
        for y in 0..self.h {
            for x in 0..self.w {
                let a = cover[y * self.w + x].min(1.0);
                self.blend(x, y, color, a);
            }
        }
    }

    fn image(&mut self, img: &overlay_draw::Image, x0: f64, y0: f64, w: f64, h: f64) {
        let px = img.to_straight();
        for y in (y0.floor().max(0.0) as usize)..((y0 + h).ceil().max(0.0) as usize).min(self.h) {
            for x in (x0.floor().max(0.0) as usize)..((x0 + w).ceil().max(0.0) as usize).min(self.w) {
                let u = (((x as f64 + 0.5 - x0) / w) * img.width as f64).clamp(0.0, img.width as f64 - 1.0) as usize;
                let v = (((y as f64 + 0.5 - y0) / h) * img.height as f64).clamp(0.0, img.height as f64 - 1.0) as usize;
                let i = (v * img.width as usize + u) * 4;
                let c = [px[i] as f32 / 255.0, px[i + 1] as f32 / 255.0, px[i + 2] as f32 / 255.0];
                self.blend(x, y, c, px[i + 3] as f32 / 255.0);
            }
        }
    }
}

/// Flattens a path (already in device space) into line segments, closing each contour.
fn flatten(path: &Path) -> Vec<(Point, Point)> {
    let mut out = Vec::new();
    let (mut start, mut cur) = (pt(0.0, 0.0), pt(0.0, 0.0));
    for el in &path.els {
        match *el {
            PathEl::MoveTo(p) => {
                if cur != start {
                    out.push((cur, start));
                }
                start = p;
                cur = p;
            }
            PathEl::LineTo(p) => {
                out.push((cur, p));
                cur = p;
            }
            PathEl::QuadTo(c, p) => {
                let mut last = cur;
                for i in 1..=12 {
                    let t = i as f64 / 12.0;
                    let mt = 1.0 - t;
                    let q = pt(mt * mt * cur.x + 2.0 * mt * t * c.x + t * t * p.x, mt * mt * cur.y + 2.0 * mt * t * c.y + t * t * p.y);
                    out.push((last, q));
                    last = q;
                }
                cur = p;
            }
            PathEl::CubicTo(a, b, p) => {
                let mut last = cur;
                for i in 1..=16 {
                    let t = i as f64 / 16.0;
                    let mt = 1.0 - t;
                    let f = |p0: f64, p1: f64, p2: f64, p3: f64| mt * mt * mt * p0 + 3.0 * mt * mt * t * p1 + 3.0 * mt * t * t * p2 + t * t * t * p3;
                    let q = pt(f(cur.x, a.x, b.x, p.x), f(cur.y, a.y, b.y, p.y));
                    out.push((last, q));
                    last = q;
                }
                cur = p;
            }
            PathEl::Close => {
                if cur != start {
                    out.push((cur, start));
                }
                cur = start;
            }
        }
    }
    if cur != start {
        out.push((cur, start));
    }
    out
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = args.get(1).cloned().unwrap_or_else(|| "/tmp/overlay-text.png".into());
    let scale: f64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(2.0);
    let lines: Vec<(&str, Font)> = vec![
        ("Now Playing — Midnight City", Font::system(20.0, 600)),
        ("0:00 / 3:45  1:23:45", Font::system(20.0, 400).mono_digits()),
        ("AV WA To. Ty Ünïcödé été", Font::rounded(20.0, 500)),
        ("Hand-drawn settings 123", Font::hand(22.0)),
        ("東京事変 - 群青日和 ひらがな 안녕하세요", Font::system(18.0, 400)),
        ("مرحبا بالعالم (2024) שלום עולם", Font::system(18.0, 400)),
        ("🎵 Song 👨\u{200D}👩\u{200D}👧 🇳🇴 ©\u{FE0F} ★ ♫", Font::system(18.0, 400)),
        ("Привет, мир · Ελληνικά · สวัสดี", Font::system(18.0, 700)),
        ("Tiny 9pt caption with emoji 🎧", Font::system(9.0, 400)),
    ];
    let width = 760.0;
    let mut y = 12.0;
    let mut placed = Vec::new();
    let started = std::time::Instant::now();
    for (text, font) in &lines {
        let _ = shape(text, font);
    }
    let cold = started.elapsed();
    let started = std::time::Instant::now();
    for (text, font) in &lines {
        let _ = overlay_text::measure(&format!("{text}."), font);
    }
    let uncached = started.elapsed();
    println!("shaped {} lines: first time {cold:?} (opens fonts), again with new text {uncached:?}", lines.len());
    for (text, font) in &lines {
        let s = shape(text, font);
        y += s.metrics.ascent;
        placed.push((s.clone(), y));
        y += s.metrics.descent + 10.0;
    }
    let mut canvas = Canvas::new((width * scale) as usize, (y * scale) as usize);
    for (s, baseline) in &placed {
        let origin = pt(12.0, *baseline);
        // The advance as a thin red underline, to check widths and placement.
        let mut bar = Path::new();
        bar.add_rect(overlay_core::geom::Rect::new(origin.x * scale, (origin.y + 1.0) * scale, s.metrics.width * scale, 0.5 * scale));
        canvas.fill(&flatten(&bar), [0.9, 0.2, 0.2]);
        for g in &s.glyphs {
            match g {
                PlacedGlyph::Outline { path, pen, size } => {
                    let t = overlay_draw::Affine::scale(*size, *size)
                        .then(overlay_draw::Affine::translate(origin.x + pen.x, origin.y + pen.y))
                        .then(overlay_draw::Affine::scale(scale, scale));
                    canvas.fill(&flatten(&path.transformed(&t)), [0.05, 0.05, 0.1]);
                }
                PlacedGlyph::Bitmap { image, rect } => {
                    canvas.image(image, (origin.x + rect.x) * scale, (origin.y + rect.y) * scale, rect.width * scale, rect.height * scale);
                }
            }
        }
    }
    let bytes: Vec<u8> = canvas.rgb.iter().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).collect();
    image::save_buffer(&out, &bytes, canvas.w as u32, canvas.h as u32, image::ExtendedColorType::Rgb8).expect("write png");
    println!("wrote {out} ({}x{})", canvas.w, canvas.h);
}
