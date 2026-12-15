//! What colour each pixel gets: solid colours, gradients and images, evaluated a span at a time.
//! Colours here are premultiplied RGBA in 0...1.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use overlay_draw::{Affine, Color, Image, Paint, SpanShader, Stop};

/// A small cache: entries by key, and the keys oldest first.
type Lru<T> = (HashMap<u64, T>, Vec<u64>);

pub type Rgba = [f32; 4];

pub fn premul(c: Color, alpha: f64) -> Rgba {
    let a = (c.a * alpha).clamp(0.0, 1.0) as f32;
    [c.r.clamp(0.0, 1.0) as f32 * a, c.g.clamp(0.0, 1.0) as f32 * a, c.b.clamp(0.0, 1.0) as f32 * a, a]
}

const LUT: usize = 1024;

pub enum Shader {
    Solid(Rgba),
    /// `lut` is premultiplied at full opacity; `alpha` scales it.
    Gradient { kind: Kind, lut: Rc<Vec<Rgba>>, alpha: f32, inv: Affine },
    Image { mips: Rc<Mips>, level: usize, inv: Affine, alpha: f32 },
    Custom { shader: Rc<dyn SpanShader>, inv: Affine, alpha: f32 },
}

pub enum Kind {
    Linear { x0: f64, y0: f64, dx: f64, dy: f64 },
    Radial { cx: f64, cy: f64, r0: f64, inv_dr: f64 },
    Conic { cx: f64, cy: f64, angle: f64 },
}

impl Shader {
    /// `ctm` maps the paint's space to device pixels.
    pub fn new(paint: &Paint, ctm: &Affine, alpha: f64) -> Option<Shader> {
        let (stops, kind) = match paint {
            Paint::Solid(c) => return Some(Shader::Solid(premul(*c, alpha))),
            Paint::Linear { start, end, stops } => {
                let (dx, dy) = (end.x - start.x, end.y - start.y);
                let l2 = dx * dx + dy * dy;
                if l2 < 1e-18 {
                    return Some(Shader::Solid(premul(stops.last().map(|s| s.color).unwrap_or(Color::CLEAR), alpha)));
                }
                (stops, Kind::Linear { x0: start.x, y0: start.y, dx: dx / l2, dy: dy / l2 })
            }
            Paint::Radial { center, start_radius, end_radius, stops } => {
                let dr = end_radius - start_radius;
                let inv_dr = if dr.abs() < 1e-12 { 1e12 } else { 1.0 / dr };
                (stops, Kind::Radial { cx: center.x, cy: center.y, r0: *start_radius, inv_dr })
            }
            Paint::Conic { center, angle, stops } => (stops, Kind::Conic { cx: center.x, cy: center.y, angle: *angle }),
            Paint::Custom(c) => {
                return Some(Shader::Custom { shader: c.0.clone(), inv: ctm.invert()?, alpha: alpha.clamp(0.0, 1.0) as f32 })
            }
        };
        let inv = ctm.invert()?;
        Some(Shader::Gradient { kind, lut: lut(stops), alpha: alpha.clamp(0.0, 1.0) as f32, inv })
    }

    pub fn solid(&self) -> Option<Rgba> {
        match self {
            Shader::Solid(c) => Some(*c),
            _ => None,
        }
    }

    /// Colours for pixels `x0..x0 + out.len()` of row `y`, sampled at pixel centres.
    pub fn shade(&self, y: i32, x0: i32, out: &mut [Rgba]) {
        match self {
            Shader::Solid(c) => out.fill(*c),
            Shader::Gradient { kind, lut, alpha, inv } => {
                let (px, py) = (x0 as f64 + 0.5, y as f64 + 0.5);
                // Paint-space position of the first pixel, and the step per pixel.
                let ux = inv.a * px + inv.c * py + inv.tx;
                let uy = inv.b * px + inv.d * py + inv.ty;
                let (sx, sy) = (inv.a, inv.b);
                let last = (LUT - 1) as f64;
                match *kind {
                    Kind::Linear { x0, y0, dx, dy } => {
                        // t moves by a fixed step per pixel.
                        let mut t = ((ux - x0) * dx + (uy - y0) * dy) as f32;
                        let step = (sx * dx + sy * dy) as f32;
                        let last = last as f32;
                        for o in out.iter_mut() {
                            *o = at(lut, t.clamp(0.0, 1.0) * last);
                            t += step;
                        }
                    }
                    Kind::Radial { cx, cy, r0, inv_dr } => {
                        // Relative to the centre, in single precision: plenty for a screen's worth of pixels.
                        let (mut x, mut y) = ((ux - cx) as f32, (uy - cy) as f32);
                        let (sx, sy, r0, inv_dr, last) = (sx as f32, sy as f32, r0 as f32, inv_dr as f32, last as f32);
                        for o in out.iter_mut() {
                            let d = (x * x + y * y).sqrt();
                            let t = ((d - r0) * inv_dr).clamp(0.0, 1.0);
                            *o = at(lut, t * last);
                            x += sx;
                            y += sy;
                        }
                    }
                    Kind::Conic { cx, cy, angle } => {
                        let turn = std::f32::consts::TAU;
                        let a0 = angle.rem_euclid(std::f64::consts::TAU) as f32;
                        let last = last as f32;
                        let (mut x, mut y, sx, sy) = ((ux - cx) as f32, (uy - cy) as f32, sx as f32, sy as f32);
                        for o in out.iter_mut() {
                            let a = fast_atan2(y, x) - a0;
                            let a = if a < 0.0 { a + turn } else { a };
                            let a = if a < 0.0 { a + turn } else { a };
                            *o = at(lut, (a / turn).min(1.0) * last);
                            x += sx;
                            y += sy;
                        }
                    }
                }
                if *alpha < 1.0 {
                    let a = *alpha;
                    for o in out.iter_mut() {
                        *o = [o[0] * a, o[1] * a, o[2] * a, o[3] * a];
                    }
                }
            }
            Shader::Custom { shader, inv, alpha } => {
                let (px, py) = (x0 as f64 + 0.5, y as f64 + 0.5);
                let start = overlay_core::geom::pt(inv.a * px + inv.c * py + inv.tx, inv.b * px + inv.d * py + inv.ty);
                shader.shade(start, (inv.a, inv.b), out);
                if *alpha < 1.0 {
                    let a = *alpha;
                    for o in out.iter_mut() {
                        *o = [o[0] * a, o[1] * a, o[2] * a, o[3] * a];
                    }
                }
            }
            Shader::Image { mips, level, inv, alpha } => {
                let img = &mips.levels[*level];
                let (px, py) = (x0 as f64 + 0.5, y as f64 + 0.5);
                let mut ux = inv.a * px + inv.c * py + inv.tx;
                let mut uy = inv.b * px + inv.d * py + inv.ty;
                for o in out.iter_mut() {
                    let c = img.bilinear(ux as f32, uy as f32);
                    *o = [c[0] * alpha, c[1] * alpha, c[2] * alpha, c[3] * alpha];
                    ux += inv.a;
                    uy += inv.b;
                }
            }
        }
    }
}

/// The table at fractional index `f`, blending the two nearest entries so a gradient has no steps.
#[inline]
fn at(lut: &[Rgba], f: f32) -> Rgba {
    let i = (f as usize).min(LUT - 2);
    let t = f - i as f32;
    let (a, b) = (lut[i], lut[i + 1]);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t, a[3] + (b[3] - a[3]) * t]
}

/// A table of the gradient's colours, premultiplied, evenly spaced over 0...1. Tables are kept for the
/// most recent stop lists, since the same gradients come back every frame.
fn lut(stops: &[Stop]) -> Rc<Vec<Rgba>> {
    thread_local! {
        static CACHE: RefCell<Lru<Rc<Vec<Rgba>>>> = RefCell::new((HashMap::new(), Vec::new()));
    }
    let mut k = crate::cache::Key::new(9);
    for s in stops {
        k.f(s.offset).f(s.color.r).f(s.color.g).f(s.color.b).f(s.color.a);
    }
    let key = k.finish();
    if let Some(hit) = CACHE.with(|c| c.borrow().0.get(&key).cloned()) {
        return hit;
    }
    // Walk the stops once alongside the table.
    let mut out = Vec::with_capacity(LUT);
    let mut j = 0;
    for i in 0..LUT {
        let t = i as f64 / (LUT - 1) as f64;
        while j + 1 < stops.len() && stops[j + 1].offset < t {
            j += 1;
        }
        let c = match stops.len() {
            0 => Color::CLEAR,
            _ if t <= stops[0].offset => stops[0].color,
            _ if j + 1 >= stops.len() => stops[stops.len() - 1].color,
            _ => {
                let (a, b) = (stops[j], stops[j + 1]);
                a.color.mix(b.color, ((t - a.offset) / (b.offset - a.offset).max(1e-9)).clamp(0.0, 1.0))
            }
        };
        out.push(premul(c, 1.0));
    }
    let out = Rc::new(out);
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        c.0.insert(key, out.clone());
        c.1.push(key);
        while c.1.len() > 128 {
            let old = c.1.remove(0);
            c.0.remove(&old);
        }
    });
    out
}

/// atan2 to within about 1e-5 radians, in −π...π.
#[inline]
pub fn fast_atan2(y: f32, x: f32) -> f32 {
    let (ax, ay) = (x.abs(), y.abs());
    let mx = ax.max(ay);
    if mx == 0.0 {
        return 0.0;
    }
    let a = ax.min(ay) / mx;
    let s = a * a;
    let mut r = a
        * (0.999_977_26
            + s * (-0.332_623_47 + s * (0.193_543_46 + s * (-0.116_432_87 + s * (0.052_653_32 + s * -0.011_721_2)))));
    if ay > ax {
        r = std::f32::consts::FRAC_PI_2 - r;
    }
    if x < 0.0 {
        r = std::f32::consts::PI - r;
    }
    if y < 0.0 {
        -r
    } else {
        r
    }
}

// MARK: images

/// One size of an image: premultiplied RGBA bytes.
pub struct Level {
    pub w: usize,
    pub h: usize,
    /// Shared with the image itself at full size, so keeping mipmaps doesn't keep a second copy of it.
    pub px: Arc<std::borrow::Cow<'static,[u8]>>,
}

impl Level {
    #[inline]
    fn at(&self, x: isize, y: isize) -> [f32; 4] {
        let x = x.clamp(0, self.w as isize - 1) as usize;
        let y = y.clamp(0, self.h as isize - 1) as usize;
        let i = (y * self.w + x) * 4;
        let p = &self.px[i..i + 4];
        [p[0] as f32, p[1] as f32, p[2] as f32, p[3] as f32]
    }

    /// The colour at `(u, v)` in pixels, blending the four nearest pixel centres; edges extend.
    #[inline]
    pub fn bilinear(&self, u: f32, v: f32) -> Rgba {
        let (u, v) = (u - 0.5, v - 0.5);
        let (fx, fy) = (u.floor(), v.floor());
        let (tx, ty) = (u - fx, v - fy);
        let (x, y) = (fx as isize, fy as isize);
        let (a, b, c, d) = (self.at(x, y), self.at(x + 1, y), self.at(x, y + 1), self.at(x + 1, y + 1));
        let k = 1.0 / 255.0;
        let mut o = [0.0; 4];
        for i in 0..4 {
            let top = a[i] + (b[i] - a[i]) * tx;
            let bot = c[i] + (d[i] - c[i]) * tx;
            o[i] = (top + (bot - top) * ty) * k;
        }
        o
    }

    fn half(&self) -> Level {
        let (w, h) = ((self.w / 2).max(1), (self.h / 2).max(1));
        let mut px = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let (x0, y0) = ((x * 2).min(self.w - 1), (y * 2).min(self.h - 1));
                let (x1, y1) = ((x * 2 + 1).min(self.w - 1), (y * 2 + 1).min(self.h - 1));
                for c in 0..4 {
                    let s = self.px[(y0 * self.w + x0) * 4 + c] as u32
                        + self.px[(y0 * self.w + x1) * 4 + c] as u32
                        + self.px[(y1 * self.w + x0) * 4 + c] as u32
                        + self.px[(y1 * self.w + x1) * 4 + c] as u32;
                    px[(y * w + x) * 4 + c] = ((s + 2) / 4) as u8;
                }
            }
        }
        Level { w, h, px: Arc::new(px.into()) }
    }
}

/// An image and its halvings down to a pixel, so shrinking it averages instead of skipping pixels.
pub struct Mips {
    pub levels: Vec<Level>,
}

impl Mips {
    fn new(image: &Image) -> Mips {
        let mut levels = vec![Level { w: image.width as usize, h: image.height as usize, px: image.pixels.clone() }];
        while {
            let l = levels.last().unwrap();
            l.w > 1 || l.h > 1
        } {
            let next = levels.last().unwrap().half();
            levels.push(next);
            if levels.len() > 14 {
                break;
            }
        }
        Mips { levels }
    }

    /// What keeping these mipmaps costs: the halvings (the full size belongs to the image).
    fn bytes(&self) -> usize {
        self.levels.iter().skip(1).map(|l| l.px.len()).sum()
    }
}

/// How much the mipmap cache may hold: a few dozen covers at screen sizes, not a handful of huge ones.
const MIPS_BUDGET: usize = 64 << 20;

/// Mipmaps for an image, made once per image id and kept for the most recent images (up to 32, and
/// `MIPS_BUDGET` bytes; the newest is always kept, as it is the one being drawn).
pub fn mips(image: &Image) -> Option<Rc<Mips>> {
    thread_local! {
        static CACHE: RefCell<Lru<Rc<Mips>>> = RefCell::new((HashMap::new(), Vec::new()));
    }
    if image.width == 0 || image.height == 0 || image.pixels.len() < (image.width * image.height * 4) as usize {
        return None;
    }
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if let Some(m) = c.0.get(&image.id).cloned() {
            // Most recently used last.
            if let Some(i) = c.1.iter().position(|id| *id == image.id) {
                let id = c.1.remove(i);
                c.1.push(id);
            }
            return Some(m);
        }
        let m = Rc::new(Mips::new(image));
        c.0.insert(image.id, m.clone());
        c.1.push(image.id);
        let mut bytes: usize = c.0.values().map(|m| m.bytes()).sum();
        while c.1.len() > 1 && (c.1.len() > 32 || bytes > MIPS_BUDGET) {
            let old = c.1.remove(0);
            if let Some(m) = c.0.remove(&old) {
                bytes -= m.bytes();
            }
        }
        Some(m)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_atan2_is_close() {
        for i in 0..1000 {
            let a = i as f32 / 1000.0 * std::f32::consts::TAU - std::f32::consts::PI;
            let (y, x) = (a.sin() * 3.0, a.cos() * 3.0);
            assert!((fast_atan2(y, x) - y.atan2(x)).abs() < 2e-5, "{a}");
        }
    }

    #[test]
    fn mips_average() {
        let img = Image::from_premultiplied(2, 2, vec![255, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255]);
        let m = mips(&img).unwrap();
        assert_eq!(m.levels.len(), 2);
        assert_eq!(*m.levels[1].px, vec![128, 128, 128, 128]);
    }
}
