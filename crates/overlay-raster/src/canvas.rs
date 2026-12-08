//! `RasterCanvas`: overlay-draw's `Canvas` on a buffer of premultiplied RGBA pixels.
//!
//! The semantics are Core Graphics': `set_alpha` multiplies, blend modes apply only where the shape is
//! (except `DestinationIn`, which also clears the rest of the clip), a layer starts from alpha 1, normal
//! blending and no shadow and is composited with the alpha, blend mode and shadow of the state outside it,
//! a blur's radius is its standard deviation and a shadow's blur is twice its standard deviation.
//! Shadow offsets are in points but don't turn with the transform.

use std::rc::Rc;

use overlay_core::geom::{pt, Point, Rect};
use overlay_draw::{Affine, BlendMode, Canvas, Color, FillRule, Font, Image, Paint, Path, Shadow, StrokeStyle, TextMetrics};

use crate::blend::blend_cov;
use crate::cache::{self, Dense, Entry, Key, Lookup, Runs, Span};
use crate::blur::gaussian;
use crate::flatten::{flatten, max_scale, Poly};
use crate::raster::{IRect, Rasterizer};
use crate::shade::{self, premul, Rgba, Shader};
use crate::stroke::stroke;

/// How far a flattened curve may stray from the true one, in device pixels.
const TOLERANCE: f64 = 0.15;

/// Pixels covered by one layer of drawing, premultiplied RGBA, at `rect` in device pixels.
/// Premultiplied RGBA pixels covering `rect`.
pub struct Surface {
    pub(crate) rect: IRect,
    pub(crate) px: Vec<u8>,
    /// For a kept picture: where each row has anything, so stamping it skips the transparent rest.
    pub(crate) runs: Option<crate::cache::Runs>,
}

impl Surface {
    fn new(rect: IRect) -> Surface {
        Surface { rect, px: vec![0; rect.width() as usize * rect.height() as usize * 4], runs: None }
    }

    #[inline]
    fn index(&self, x: i32, y: i32) -> usize {
        ((y - self.rect.y0) as usize * self.rect.width() as usize + (x - self.rect.x0) as usize) * 4
    }
}

#[inline]
fn load(p: &[u8]) -> Rgba {
    const K: f32 = 1.0 / 255.0;
    [p[0] as f32 * K, p[1] as f32 * K, p[2] as f32 * K, p[3] as f32 * K]
}

#[inline]
fn store(p: &mut [u8], c: Rgba) {
    let a = c[3].clamp(0.0, 1.0);
    p[3] = (a * 255.0 + 0.5) as u8;
    for i in 0..3 {
        p[i] = (c[i].clamp(0.0, a) * 255.0 + 0.5) as u8;
    }
}

/// One mask of a clip: its own rectangle moved by `dx`, `dy` whole pixels (so a cached mask can be reused
/// wherever its shape lands). An inverted mask keeps what is outside the shape, and is 1 beyond its rectangle.
#[derive(Clone)]
struct MaskRef {
    m: Rc<Dense>,
    dx: i32,
    dy: i32,
    invert: bool,
}

/// What may be drawn on: a rectangle, and within it the product of any number of masks. Masks are never
/// merged into one; a row of the product is worked out only where something is drawn.
#[derive(Clone)]
struct Clip {
    rect: IRect,
    masks: Rc<Vec<MaskRef>>,
}

impl Clip {
    fn new(rect: IRect) -> Clip {
        Clip { rect, masks: Rc::new(Vec::new()) }
    }

    /// The clip's coverage for `x0..x0 + n` of row `y` (inside `rect`), written into `buf`; None when the
    /// clip has no masks (everything in `rect` is fully inside).
    #[inline]
    fn row<'a>(&self, y: i32, x0: i32, n: usize, buf: &'a mut Vec<f32>) -> Option<&'a [f32]> {
        if self.masks.is_empty() {
            return None;
        }
        buf.clear();
        buf.resize(n, 1.0);
        for mr in self.masks.iter() {
            let r = mr.m.rect.offset(mr.dx, mr.dy);
            let inside = y >= r.y0 && y < r.y1;
            let (a, b) = if inside { ((r.x0 - x0).clamp(0, n as i32) as usize, (r.x1 - x0).clamp(0, n as i32) as usize) } else { (0, 0) };
            if mr.invert {
                if b > a {
                    let w = mr.m.rect.width() as usize;
                    let src = &mr.m.a[(y - r.y0) as usize * w + (x0 + a as i32 - r.x0) as usize..][..b - a];
                    for (o, v) in buf[a..b].iter_mut().zip(src) {
                        *o *= 1.0 - v;
                    }
                }
            } else {
                buf[..a].fill(0.0);
                buf[b..].fill(0.0);
                if b > a {
                    let w = mr.m.rect.width() as usize;
                    let src = &mr.m.a[(y - r.y0) as usize * w + (x0 + a as i32 - r.x0) as usize..][..b - a];
                    for (o, v) in buf[a..b].iter_mut().zip(src) {
                        *o *= v;
                    }
                }
            }
        }
        Some(&buf[..n])
    }

    fn with(&self, rect: IRect, m: MaskRef) -> Clip {
        let mut masks = self.masks.as_ref().clone();
        masks.push(m);
        Clip { rect, masks: Rc::new(masks) }
    }
}

/// A shape's coverage: spans in its own pixel grid, moved by `dx`, `dy` whole pixels.
struct Cover {
    spans: Rc<Vec<Span>>,
    dx: i32,
    dy: i32,
    /// What the coverage was cached under, and the transform it was made with (before the whole-pixel move).
    key: u64,
    local: Affine,
    /// The whole shape, not just what the clip let through: the same wherever and however it is clipped.
    whole: bool,
}

impl Cover {
    fn bounds(&self) -> IRect {
        let mut b = IRect::EMPTY;
        for s in self.spans.iter() {
            b = b.union(&IRect::new(s.x0, s.y, s.x1, s.y + 1));
        }
        b.offset(self.dx, self.dy)
    }
}

/// `ctm` split into a whole-pixel move and the rest, with the part within a pixel rounded to 1/16:
/// positions finer than that can't be seen, and rounding lets a shape that slides reuse its coverage.
fn split(ctm: &Affine) -> (Affine, i32, i32) {
    let (fx, fy) = (ctm.tx.floor(), ctm.ty.floor());
    let q = |f: f64| (f * 16.0).round() / 16.0;
    (Affine { tx: q(ctm.tx - fx), ty: q(ctm.ty - fy), ..*ctm }, fx as i32, fy as i32)
}

/// The transform to draw `path` with: `ctm` itself, or, when `path` is a circle and `ctm` only turns and
/// scales it evenly, the same map without the turn. Turning a circle about its centre changes nothing,
/// and leaving the turn out lets a spinning record's circles come from the cache every frame.
fn canonical(path: &Path, ctm: &Affine) -> Affine {
    let similar = (ctm.a - ctm.d).abs() < 1e-9 && (ctm.b + ctm.c).abs() < 1e-9;
    if !similar || ctm.b.abs() < 1e-12 {
        return *ctm;
    }
    let Some(c) = circle_center(path) else { return *ctm };
    let s = (ctm.a * ctm.a + ctm.b * ctm.b).sqrt();
    let at = ctm.apply(c);
    Affine { a: s, b: 0.0, c: 0.0, d: s, tx: at.x - s * c.x, ty: at.y - s * c.y }
}

/// The centre of `path` when it is exactly one circle (as `Path::add_circle` makes them).
fn circle_center(path: &Path) -> Option<Point> {
    use overlay_draw::PathEl::*;
    let [MoveTo(p0), CubicTo(_, _, p1), CubicTo(_, _, p2), CubicTo(_, _, p3), CubicTo(_, _, p4), Close] = path.els[..] else { return None };
    let c = pt((p0.x + p2.x) / 2.0, (p0.y + p2.y) / 2.0);
    let r = p0.distance(c);
    let close = |p: Point| (p.distance(c) - r).abs() < 1e-6 * r.max(1.0);
    (r > 0.0 && close(p1) && close(p3) && p4.distance(p0) < 1e-9 && (p1.distance(p3) - 2.0 * r).abs() < 1e-6 * r.max(1.0)).then_some(c)
}

/// Shapes bigger than this aren't kept whole (only what the clip shows is computed).
const WHOLE: i32 = 4096;

#[derive(Clone)]
struct State {
    /// Scene points to device pixels.
    ctm: Affine,
    alpha: f64,
    blend: BlendMode,
    shadow: Option<Shadow>,
    clip: Clip,
}

/// An open layer: where the state stack stood, and how to composite it when it ends.
struct Frame {
    depth: usize,
    alpha: f64,
    blend: BlendMode,
    shadow: Option<Shadow>,
}

/// A canvas drawing into its own pixels.
pub struct RasterCanvas {
    width: u32,
    height: u32,
    scale: f64,
    surfaces: Vec<Surface>,
    state: State,
    stack: Vec<State>,
    frames: Vec<Frame>,
    raster: Rasterizer,
    row: Vec<Rgba>,
    /// Scratch for a row of the clip's coverage.
    mrow: Vec<f32>,
}

impl RasterCanvas {
    /// A transparent canvas `width × height` points at `scale` pixels per point.
    pub fn new(width: f64, height: f64, scale: f64) -> RasterCanvas {
        let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        let w = (width * scale).ceil().clamp(1.0, 16_384.0) as u32;
        let h = (height * scale).ceil().clamp(1.0, 16_384.0) as u32;
        RasterCanvas::with_pixels(w, h, scale)
    }

    /// A transparent canvas of `width × height` pixels, `scale` pixels per point.
    pub fn with_pixels(width: u32, height: u32, scale: f64) -> RasterCanvas {
        let (width, height) = (width.clamp(1, 16_384), height.clamp(1, 16_384));
        let rect = IRect::new(0, 0, width as i32, height as i32);
        RasterCanvas {
            width,
            height,
            scale,
            surfaces: vec![Surface::new(rect)],
            state: State {
                ctm: Affine::scale(scale, scale),
                alpha: 1.0,
                blend: BlendMode::Normal,
                shadow: None,
                clip: Clip::new(rect),
            },
            stack: Vec::new(),
            frames: Vec::new(),
            raster: Rasterizer::new(),
            row: Vec::new(),
            mrow: Vec::new(),
        }
    }

    /// Runs `f` with this canvas as a `dyn Canvas`.
    pub fn draw<R>(&mut self, f: impl FnOnce(&mut dyn Canvas) -> R) -> R {
        f(self)
    }

    pub fn pixel_width(&self) -> u32 {
        self.width
    }

    pub fn pixel_height(&self) -> u32 {
        self.height
    }

    /// The finished pixels: premultiplied RGBA, rows top to bottom. Open layers aren't included.
    pub fn pixels(&self) -> &[u8] {
        &self.surfaces[0].px
    }

    /// The pixels as BGRA, premultiplied: Cairo's ARGB32 and most native little-endian image formats.
    pub fn pixels_bgra(&self) -> Vec<u8> {
        let mut out = self.surfaces[0].px.clone();
        for p in out.as_chunks_mut::<4>().0.iter_mut() {
            p.swap(0, 2);
        }
        out
    }

    /// The pixels as ARGB, premultiplied (byte order of a big-endian 32-bit ARGB word).
    pub fn pixels_argb(&self) -> Vec<u8> {
        let mut out = self.surfaces[0].px.clone();
        for p in out.as_chunks_mut::<4>().0.iter_mut() {
            p.rotate_right(1);
        }
        out
    }

    pub fn to_image(&self) -> Image {
        Image::from_premultiplied(self.width, self.height, self.surfaces[0].px.clone())
    }

    pub fn into_image(mut self) -> Image {
        let px = std::mem::take(&mut self.surfaces[0].px);
        Image::from_premultiplied(self.width, self.height, px)
    }

    pub fn write_png(&self, path: impl AsRef<std::path::Path>) -> std::io::Result<()> {
        self.to_image().write_png(path.as_ref())
    }

    /// Makes every pixel transparent again and resets the state.
    pub fn clear(&mut self) {
        let (w, h, s) = (self.width, self.height, self.scale);
        let mut fresh = RasterCanvas::with_pixels(w, h, s);
        fresh.raster = std::mem::take(&mut self.raster);
        fresh.row = std::mem::take(&mut self.row);
        *self = fresh;
    }

    // MARK: drawing primitives

    fn device_bounds(polys: &[Poly]) -> IRect {
        let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for p in polys {
            for q in &p.pts {
                x0 = x0.min(q.x);
                y0 = y0.min(q.y);
                x1 = x1.max(q.x);
                y1 = y1.max(q.y);
            }
        }
        if x0 > x1 {
            return IRect::EMPTY;
        }
        IRect::covering(x0, y0, x1, y1)
    }

    fn add_polys(raster: &mut Rasterizer, polys: &[Poly]) {
        for p in polys {
            let n = p.pts.len();
            if n < 2 {
                continue;
            }
            for i in 0..n {
                let (a, b) = (p.pts[i], p.pts[(i + 1) % n]);
                raster.line(a.x as f32, a.y as f32, b.x as f32, b.y as f32);
            }
        }
    }

    /// Runs `draw`, giving whatever it draws the current shadow (as one image) when one is set.
    /// `bounds` is where the drawing lands, in device pixels.
    fn shadowed(&mut self, bounds: IRect, draw: impl FnOnce(&mut RasterCanvas)) {
        match self.state.shadow {
            Some(s) if s.color.a > 0.0 => {
                let blend = self.state.blend;
                self.begin(1.0, blend, Some(bounds));
                draw(self);
                self.end_layer();
            }
            _ => draw(self),
        }
    }

    /// The coverage of a shape. `key` names it (path, rule or pen) without its placement; `ctm` places it,
    /// and `make` flattens it into device polygons under the transform it is given when it has to be computed.
    fn coverage(&mut self, key: &mut Key, ctm: &Affine, rule: FillRule, make: impl FnOnce(&Affine) -> Vec<Poly>) -> Cover {
        let (local, dx, dy) = split(ctm);
        let key = key.affine(&local).rule(rule).finish();
        let keep = match cache::lookup(key) {
            Lookup::Hit(Entry::Spans(spans)) => return Cover { spans, dx, dy, key, local, whole: true },
            Lookup::Hit(_) | Lookup::Pass => false,
            Lookup::Keep => true,
        };
        let polys = make(&local);
        let whole = RasterCanvas::device_bounds(&polys);
        let mut spans = Vec::new();
        // The whole shape when it's a sensible size, so it can be reused wherever it lands; else what can show.
        let entire = whole.width() <= WHOLE && whole.height() <= WHOLE;
        let (area, keep) = if entire {
            (IRect::new(whole.x0, whole.y0, whole.x1 + 1, whole.y1), keep)
        } else {
            let clip = self.state.clip.rect.offset(-dx, -dy);
            let b = whole.intersect(&clip);
            (IRect::new(clip.x0, b.y0, (b.x1 + 1).min(clip.x1), b.y1), false)
        };
        if !area.is_empty() {
            let mut raster = std::mem::take(&mut self.raster);
            raster.reset(area);
            RasterCanvas::add_polys(&mut raster, &polys);
            raster.sweep(rule, |y, x0, x1, cov| spans.push(Span { y, x0, x1, cov }));
            self.raster = raster;
        }
        let spans = Rc::new(spans);
        if keep {
            cache::store(key, Entry::Spans(spans.clone()));
        }
        Cover { spans, dx, dy, key, local, whole: entire }
    }

    /// Paints `paint` through `cover`, with the current alpha, blend mode, clip and shadow.
    fn paint_spans(&mut self, cover: &Cover, paint: &Paint) {
        let bounds = cover.bounds().intersect(&self.state.clip.rect);
        if bounds.is_empty() && self.state.blend != BlendMode::DestinationIn {
            return;
        }
        // A shader that can name its output: shade once, keep the pixels, stamp them while it stays the same.
        if let Paint::Custom(cp) = paint {
            if let Some(k) = cp.0.key() {
                let plain = self.state.blend == BlendMode::Normal && self.state.shadow.is_none_or(|s| s.color.a <= 0.0);
                // Only for a whole shape: a patch shaded for what one clip let through doesn't fit another.
                if plain && cover.whole && split(&self.state.ctm).0 == cover.local {
                    let patch = self.patch(cover, &cp.0, k);
                    self.stamp(cover, &patch);
                    return;
                }
            }
        }
        self.shadowed(bounds, |c| {
            let Some(shader) = Shader::new(paint, &c.state.ctm, c.state.alpha) else { return };
            c.blit_spans(cover, &shader);
        });
    }

    /// A custom shader's pixels over `cover`, coverage included: premultiplied RGBA bytes, span after span.
    fn patch(&mut self, cover: &Cover, shader: &Rc<dyn overlay_draw::SpanShader>, k: u64) -> Patch {
        thread_local! {
            static PATCHES: std::cell::RefCell<Vec<(u64, Patch)>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        let key = Key::new(7).u(k).u(cover.key).finish();
        if let Some(p) = PATCHES.with(|c| c.borrow().iter().find(|(pk, _)| *pk == key).map(|(_, p)| p.clone())) {
            return p;
        }
        let Some(inv) = cover.local.invert() else { return Rc::new(Vec::new()) };
        let mut out = Vec::with_capacity(cover.spans.iter().map(|s| (s.x1 - s.x0) as usize).sum());
        let mut row = std::mem::take(&mut self.row);
        for s in cover.spans.iter() {
            let n = (s.x1 - s.x0) as usize;
            if row.len() < n {
                row.resize(n, [0.0; 4]);
            }
            let (px, py) = (s.x0 as f64 + 0.5, s.y as f64 + 0.5);
            let start = pt(inv.a * px + inv.c * py + inv.tx, inv.b * px + inv.d * py + inv.ty);
            shader.shade(start, (inv.a, inv.b), &mut row[..n]);
            for (i, c) in row[..n].iter().enumerate() {
                let k = s.cov * 255.0;
                // Dithered like any smooth paint; no channel above alpha, so the pixel is valid premultiplied.
                let d = BAYER[((s.y & 3) * 4 + ((s.x0 + i as i32) & 3)) as usize];
                let a = (c[3] * k + d).clamp(0.0, 255.0);
                let ch = |v: f32| (v * k + d).clamp(0.0, a) as u8;
                out.push([ch(c[0]), ch(c[1]), ch(c[2]), a as u8]);
            }
        }
        self.row = row;
        let p = Rc::new(out);
        PATCHES.with(|c| {
            let mut c = c.borrow_mut();
            c.push((key, p.clone()));
            if c.len() > 6 {
                c.remove(0);
            }
        });
        p
    }

    /// Lays a patch from `patch` over the current surface (normal blending, the current alpha and clip).
    fn stamp(&mut self, cover: &Cover, patch: &[[u8; 4]]) {
        let clip = self.state.clip.clone();
        let r = clip.rect;
        let alpha = self.state.alpha.clamp(0.0, 1.0) as f32;
        let mut mrow = std::mem::take(&mut self.mrow);
        let surface = self.surfaces.last_mut().unwrap();
        let mut at = 0usize;
        for s in cover.spans.iter() {
            let n = (s.x1 - s.x0) as usize;
            let src = &patch[at..at + n];
            at += n;
            let y = s.y + cover.dy;
            if y < r.y0 || y >= r.y1 {
                continue;
            }
            let (x0, x1) = ((s.x0 + cover.dx).max(r.x0), (s.x1 + cover.dx).min(r.x1));
            if x1 <= x0 {
                continue;
            }
            let skip = (x0 - s.x0 - cover.dx) as usize;
            let m = (x1 - x0) as usize;
            let src = &src[skip..skip + m];
            let mask = clip.row(y, x0, m, &mut mrow);
            let di = surface.index(x0, y);
            let px = &mut surface.px[di..di + m * 4];
            over_words_sat(px, src.as_flattened(), alpha, mask);
        }
        self.mrow = mrow;
    }

    fn blit_spans(&mut self, cover: &Cover, shader: &Shader) {
        let clip = self.state.clip.clone();
        let blend = self.state.blend;
        let (dx, dy) = (cover.dx, cover.dy);
        if shader.solid().is_some_and(|s| s[3] <= 0.0) && matches!(blend, BlendMode::Normal | BlendMode::Screen | BlendMode::PlusLighter) {
            return;
        }
        if blend == BlendMode::DestinationIn {
            // Also clears what's outside the shape (within the clip).
            let area = clip.rect;
            if area.is_empty() {
                return;
            }
            let w = area.width() as usize;
            let mut cov = vec![0.0f32; w * area.height() as usize];
            for s in cover.spans.iter() {
                let y = s.y + dy;
                if y < area.y0 || y >= area.y1 {
                    continue;
                }
                let (x0, x1) = ((s.x0 + dx).max(area.x0), (s.x1 + dx).min(area.x1));
                if x1 > x0 {
                    let i = (y - area.y0) as usize * w;
                    cov[i + (x0 - area.x0) as usize..i + (x1 - area.x0) as usize].fill(s.cov);
                }
            }
            self.paint_dense(&cov, area, shader, blend);
            return;
        }
        let r = clip.rect;
        let mut row = std::mem::take(&mut self.row);
        let mut mrow = std::mem::take(&mut self.mrow);
        let surface = self.surfaces.last_mut().unwrap();
        for s in cover.spans.iter() {
            let y = s.y + dy;
            if y < r.y0 || y >= r.y1 {
                continue;
            }
            let (x0, x1) = ((s.x0 + dx).max(r.x0), (s.x1 + dx).min(r.x1));
            if x1 > x0 {
                blit(surface, &clip, shader, blend, y, x0, x1, Cov::Const(s.cov), &mut row, &mut mrow);
            }
        }
        self.row = row;
        self.mrow = mrow;
    }

    /// Paints `shader` through a coverage value per pixel of `area` (row by row).
    fn paint_dense(&mut self, cov: &[f32], area: IRect, shader: &Shader, blend: BlendMode) {
        self.paint_dense_runs(cov, area, None, shader, blend);
    }

    /// `paint_dense`, visiting only `runs` (offsets within `area`'s rows) when given.
    fn paint_dense_runs(&mut self, cov: &[f32], area: IRect, runs: Option<&Runs>, shader: &Shader, blend: BlendMode) {
        let clip = self.state.clip.clone();
        let vis = area.intersect(&clip.rect);
        if vis.is_empty() {
            return;
        }
        let mut row = std::mem::take(&mut self.row);
        let mut mrow = std::mem::take(&mut self.mrow);
        let surface = self.surfaces.last_mut().unwrap();
        let w = area.width() as usize;
        let full = [(0u32, w as u32)];
        for y in vis.y0..vis.y1 {
            let ry = (y - area.y0) as usize;
            let segs = runs.map_or(&full[..], |r| r.row(ry));
            for &(a, b) in segs {
                let (x0, x1) = ((area.x0 + a as i32).max(vis.x0), (area.x0 + b as i32).min(vis.x1));
                if x1 <= x0 {
                    continue;
                }
                let i = ry * w + (x0 - area.x0) as usize;
                blit(surface, &clip, shader, blend, y, x0, x1, Cov::Row(&cov[i..i + (x1 - x0) as usize]), &mut row, &mut mrow);
            }
        }
        self.row = row;
        self.mrow = mrow;
    }

    // MARK: layers

    fn begin(&mut self, alpha: f64, blend: BlendMode, bounds: Option<IRect>) {
        let frame = Frame { depth: self.stack.len(), alpha: self.state.alpha * alpha.clamp(0.0, 1.0), blend, shadow: self.state.shadow };
        self.stack.push(self.state.clone());
        let mut rect = self.state.clip.rect;
        if let Some(b) = bounds {
            rect = rect.intersect(&b);
        }
        self.surfaces.push(Surface::new(rect));
        self.state.alpha = 1.0;
        self.state.blend = BlendMode::Normal;
        self.state.shadow = None;
        // The clip's soft edges are applied once, when the layer is composited; inside it only its
        // rectangle limits drawing. (Applied in both places, an edge would count twice.)
        self.state.clip = Clip::new(rect);
        self.frames.push(frame);
    }

    /// Composites a finished layer onto the current surface.
    /// Composites `layer`, moved by whole pixels `(dx, dy)`, onto the current surface.
    fn composite(&mut self, layer: &Surface, dx: i32, dy: i32, alpha: f64, blend: BlendMode, shadow: Option<Shadow>) {
        let lrect = layer.rect.offset(dx, dy);
        if lrect.is_empty() {
            return;
        }
        let clip = self.state.clip.clone();
        if let Some(sh) = shadow.filter(|s| s.color.a > 0.0) {
            let sigma = sh.blur / 2.0 * self.scale;
            let (ox, oy) = ((sh.offset.0 * self.scale).round() as i32, (sh.offset.1 * self.scale).round() as i32);
            let pad = (sigma * 3.0).ceil() as i32 + 1;
            let area = lrect.offset(ox, oy).outset(pad).intersect(&clip.rect.outset(pad));
            if !area.is_empty() {
                let w = area.width() as usize;
                let mut m = vec![0.0f32; w * area.height() as usize];
                let src = lrect.offset(ox, oy).intersect(&area);
                for y in src.y0..src.y1 {
                    for x in src.x0..src.x1 {
                        let p = layer.index(x - ox - dx, y - oy - dy);
                        m[(y - area.y0) as usize * w + (x - area.x0) as usize] = layer.px[p + 3] as f32 / 255.0;
                    }
                }
                gaussian(&mut m, w, area.height() as usize, sigma);
                let shader = Shader::Solid(premul(sh.color, alpha));
                self.paint_dense(&m, area, &shader, blend);
            }
        }
        let vis = lrect.intersect(&clip.rect);
        if vis.is_empty() {
            return;
        }
        let a = alpha as f32;
        let mut mrow = std::mem::take(&mut self.mrow);
        let surface = self.surfaces.last_mut().unwrap();
        let lw = layer.rect.width() as u32;
        let full = [(0u32, lw)];
        let skips_clear = blend != BlendMode::DestinationIn && blend != BlendMode::Copy;
        for y in vis.y0..vis.y1 {
            let ly = (y - dy - layer.rect.y0) as usize;
            let segs = match (&layer.runs, skips_clear) {
                (Some(r), true) => r.row(ly),
                _ => &full[..],
            };
            for &(sa, sb) in segs {
                let (x0, x1) = ((lrect.x0 + sa as i32).max(vis.x0), (lrect.x0 + sb as i32).min(vis.x1));
                if x1 <= x0 {
                    continue;
                }
                let n = (x1 - x0) as usize;
                let mask = clip.row(y, x0, n, &mut mrow);
                let si = layer.index(x0 - dx, y - dy);
                let di = surface.index(x0, y);
                let (src, dst) = (&layer.px[si..si + n * 4], &mut surface.px[di..di + n * 4]);
                if blend == BlendMode::Normal {
                    over_words(dst, src, a, mask);
                    continue;
                }
                for i in 0..n {
                    let s = &src[i * 4..i * 4 + 4];
                    if s[3] == 0 && skips_clear {
                        continue;
                    }
                    let cov = mask.map_or(1.0, |m| m[i]);
                    if cov <= 0.0 {
                        continue;
                    }
                    let s = load(s);
                    let s = [s[0] * a, s[1] * a, s[2] * a, s[3] * a];
                    let d = &mut dst[i * 4..i * 4 + 4];
                    store(d, blend_cov(blend, s, load(d), cov));
                }
            }
        }
        self.mrow = mrow;
    }

    /// The mask of `path` under the current transform, cached and placed by whole pixels. `limit` bounds
    /// what is computed when the shape is too big to keep whole.
    fn mask(&mut self, path: &Path, rule: FillRule, limit: IRect) -> MaskRef {
        let (local, dx, dy) = split(&canonical(path, &self.state.ctm));
        let key = Key::new(4).path(path).affine(&local).rule(rule).finish();
        let keep = match cache::lookup(key) {
            Lookup::Hit(Entry::Dense(m)) => return MaskRef { m, dx, dy, invert: false },
            Lookup::Hit(_) | Lookup::Pass => false,
            Lookup::Keep => true,
        };
        let polys = flatten(path, &local, TOLERANCE);
        let whole = RasterCanvas::device_bounds(&polys);
        let (area, keep) = if whole.width() <= WHOLE && whole.height() <= WHOLE {
            (whole, keep)
        } else {
            (whole.intersect(&limit.offset(-dx, -dy)), false)
        };
        let mut raster = std::mem::take(&mut self.raster);
        raster.reset(area);
        RasterCanvas::add_polys(&mut raster, &polys);
        let a = raster.sweep_dense(rule);
        self.raster = raster;
        let m = Rc::new(Dense::new(area, a));
        if keep {
            cache::store(key, Entry::Dense(m.clone()));
        }
        MaskRef { m, dx, dy, invert: false }
    }

    /// What `draw` draws under `local` (a transform with no whole-pixel move), on its own transparent
    /// pixels: `None` when it would be too big to keep.
    fn picture(&mut self, local: &Affine, bounds: Rect, draw: &mut dyn FnMut(&mut dyn Canvas)) -> Option<Rc<Surface>> {
        let saved = self.state.ctm;
        self.state.ctm = *local;
        // A pixel to spare for antialiasing.
        let area = self.device_rect(bounds).outset(1);
        self.state.ctm = saved;
        if area.is_empty() || area.width() > 2048 || area.height() > 2048 {
            return None;
        }
        let mut sub = RasterCanvas::with_pixels(area.width() as u32, area.height() as u32, self.scale);
        sub.state.ctm = Affine { tx: local.tx - area.x0 as f64, ty: local.ty - area.y0 as f64, ..*local };
        draw(&mut sub);
        let mut pic = sub.surfaces.swap_remove(0);
        pic.rect = area;
        pic.runs = Some(Runs::of(area.width() as usize, area.height() as usize, |i| pic.px[i * 4 + 3] != 0));
        Some(Rc::new(pic))
    }

    fn device_rect(&self, r: Rect) -> IRect {
        let t = &self.state.ctm;
        let ps = [t.apply(pt(r.x, r.y)), t.apply(pt(r.x + r.width, r.y)), t.apply(pt(r.x, r.y + r.height)), t.apply(pt(r.x + r.width, r.y + r.height))];
        let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for p in ps {
            x0 = x0.min(p.x);
            y0 = y0.min(p.y);
            x1 = x1.max(p.x);
            y1 = y1.max(p.y);
        }
        IRect::covering(x0, y0, x1, y1)
    }
}

const RB: u32 = 0x00FF_00FF;

/// Premultiplied `s` times `k`/256, two channels at a time.
#[inline(always)]
fn scale_word(s: u32, k: u32) -> u32 {
    ((((s & RB) * k) >> 8) & RB) | (((((s >> 8) & RB) * k) >> 8) & RB) << 8
}

/// `src` over `dst` (both premultiplied RGBA bytes), at `alpha`, through the clip's coverage `mask`.
fn over_words(dst: &mut [u8], src: &[u8], alpha: f32, mask: Option<&[f32]>) {
    let ka = (alpha.clamp(0.0, 1.0) * 256.0 + 0.5) as u32;
    for (i, (d, s)) in dst.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0.iter()).enumerate() {
        if s[3] == 0 {
            continue;
        }
        let k = match mask {
            None => ka,
            Some(m) => (m[i] * ka as f32) as u32,
        };
        if k == 0 {
            continue;
        }
        let mut sw = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
        if k < 256 {
            sw = scale_word(sw, k);
        }
        let sa = sw >> 24;
        let out = if sa >= 255 {
            sw
        } else {
            let dw = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
            sw + scale_word(dw, 256 - (sa + (sa >> 7)))
        };
        d.copy_from_slice(&out.to_le_bytes());
    }
}

/// `over_words` for sources that may be brighter than their alpha (light added over a translucent coat):
/// each channel saturates at 255 instead of carrying into the next.
fn over_words_sat(dst: &mut [u8], src: &[u8], alpha: f32, mask: Option<&[f32]>) {
    #[inline(always)]
    fn add_sat(a: u32, b: u32) -> u32 {
        // Two lanes of up to 9 bits each; a lane that went past 255 is filled back to 255.
        let sum = a + b;
        let over = sum & 0x0100_0100;
        (sum | (over - (over >> 8))) & RB
    }
    let ka = (alpha.clamp(0.0, 1.0) * 256.0 + 0.5) as u32;
    for (i, (d, s)) in dst.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0.iter()).enumerate() {
        let k = match mask {
            None => ka,
            Some(m) => (m[i] * ka as f32) as u32,
        };
        if k == 0 {
            continue;
        }
        let mut sw = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
        if sw == 0 {
            continue;
        }
        if k < 256 {
            sw = scale_word(sw, k);
        }
        let sa = sw >> 24;
        let out = if sa >= 255 {
            sw
        } else {
            let dw = scale_word(u32::from_le_bytes([d[0], d[1], d[2], d[3]]), 256 - (sa + (sa >> 7)));
            add_sat(sw & RB, dw & RB) | (add_sat((sw >> 8) & RB, (dw >> 8) & RB) << 8)
        };
        d.copy_from_slice(&out.to_le_bytes());
    }
}

/// `img` drawn over `px` (row `y` from column `x0`), sampled bilinearly through `inv` (device to image
/// pixels) and composited normally, all in integers: two channels at a time in one word.
#[allow(clippy::too_many_arguments)]
fn image_span(px: &mut [u8], img: &shade::Level, inv: &Affine, alpha: f32, y: i32, x0: i32, cov: &Cov, mask: Option<&[f32]>) {
    const M: u32 = 0x00FF_00FF;
    #[inline(always)]
    fn lerp(a: u32, b: u32, f: u32) -> u32 {
        let rb = (((a & M) * (256 - f) + (b & M) * f) >> 8) & M;
        let ga = ((((a >> 8) & M) * (256 - f) + ((b >> 8) & M) * f) >> 8) & M;
        rb | (ga << 8)
    }
    #[inline(always)]
    fn scale(s: u32, k: u32) -> u32 {
        ((((s & M) * k) >> 8) & M) | (((((s >> 8) & M) * k) >> 8) & M) << 8
    }
    let (w, h) = (img.w as i64, img.h as i64);
    // The image as words, one per pixel (an unaligned load is free on the CPUs this runs on).
    let src = |i: usize| u32::from_le_bytes(img.px[i * 4..i * 4 + 4].try_into().unwrap());
    let (cx, cy) = (x0 as f64 + 0.5, y as f64 + 0.5);
    // Positions in 16.16, already moved back half a pixel so the four nearest centres are (x, y)..(x+1, y+1).
    let fix = |v: f64| (v * 65536.0).round() as i64;
    let mut u = fix(inv.a * cx + inv.c * cy + inv.tx - 0.5);
    let mut v = fix(inv.b * cx + inv.d * cy + inv.ty - 0.5);
    let (du, dv) = (fix(inv.a), fix(inv.b));
    let ka = (alpha.clamp(0.0, 1.0) * 256.0) as u32;
    for (i, p) in px.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let k = match (cov, mask) {
            (Cov::Const(c), None) if *c >= 1.0 => ka,
            _ => {
                let mut k = match cov {
                    Cov::Const(k) => *k,
                    Cov::Row(r) => r[i],
                } * alpha;
                if let Some(m) = mask {
                    k *= m[i];
                }
                (k.min(1.0) * 256.0) as u32
            }
        };
        let (x, yy) = (u >> 16, v >> 16);
        let (fx, fy) = (((u >> 8) & 255) as u32, ((v >> 8) & 255) as u32);
        u += du;
        v += dv;
        if k == 0 {
            continue;
        }
        let (p00, p10, p01, p11) = if x >= 0 && yy >= 0 && x + 1 < w && yy + 1 < h {
            let o = (yy * w + x) as usize;
            (src(o), src(o + 1), src(o + w as usize), src(o + w as usize + 1))
        } else {
            let at = |x: i64, y: i64| src((y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) as usize);
            (at(x, yy), at(x + 1, yy), at(x, yy + 1), at(x + 1, yy + 1))
        };
        let mut s = lerp(lerp(p00, p10, fx), lerp(p01, p11, fx), fy);
        if k < 256 {
            s = scale(s, k);
        }
        let sa = s >> 24;
        if sa == 0 {
            continue;
        }
        let d = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
        let out = if sa == 255 { s } else { s + scale(d, 256 - (sa + (sa >> 7))) };
        p.copy_from_slice(&out.to_le_bytes());
    }
}

/// `pic` moved right and down by `fx`, `fy` (each in [0, 1)) of a pixel, bilinearly, a whole pixel at a time.
fn shift(pic: &Surface, fx: f32, fy: f32) -> Surface {
    #[inline(always)]
    fn lerp(a: u32, b: u32, f: u32) -> u32 {
        let rb = (((a & RB) * (256 - f) + (b & RB) * f) >> 8) & RB;
        let ga = ((((a >> 8) & RB) * (256 - f) + ((b >> 8) & RB) * f) >> 8) & RB;
        rb | (ga << 8)
    }
    let r = pic.rect;
    let mut out = Surface::new(IRect::new(r.x0, r.y0, r.x1 + 1, r.y1 + 1));
    let (wx, wy) = ((fx * 256.0).round().min(255.0) as u32, (fy * 256.0).round().min(255.0) as u32);
    let (w, h) = (r.width() as usize, r.height() as usize);
    let ow = w + 1;
    let word = |p: &[u8], i: usize| u32::from_le_bytes([p[i * 4], p[i * 4 + 1], p[i * 4 + 2], p[i * 4 + 3]]);
    // Source row y moved right: output column x mixes source x (by 1 - fx) and x - 1 (by fx).
    let across = |y: usize, row: &mut [u32]| {
        let src = &pic.px[y * w * 4..(y + 1) * w * 4];
        let mut prev = 0u32;
        for (x, out) in row[..ow].iter_mut().enumerate() {
            let cur = if x < w { word(src, x) } else { 0 };
            *out = if (cur | prev) == 0 { 0 } else { lerp(cur, prev, wx) };
            prev = cur;
        }
    };
    let (mut above, mut here) = (vec![0u32; ow], vec![0u32; ow]);
    for y in 0..=h {
        if y < h {
            across(y, &mut here);
        } else {
            here.fill(0);
        }
        let o = &mut out.px[y * ow * 4..(y + 1) * ow * 4];
        for x in 0..ow {
            let (a, b) = (here[x], above[x]);
            if (a | b) != 0 {
                o[x * 4..x * 4 + 4].copy_from_slice(&lerp(a, b, wy).to_le_bytes());
            }
        }
        std::mem::swap(&mut above, &mut here);
    }
    out
}

/// A 4×4 ordered-dither pattern of rounding thresholds.
const BAYER: [f32; 16] = {
    const M: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
    let mut out = [0.0f32; 16];
    let mut i = 0;
    while i < 16 {
        out[i] = (M[i] as f32 + 0.5) / 16.0;
        i += 1;
    }
    out
};

/// Coverage for a run of pixels.
enum Cov<'a> {
    Const(f32),
    Row(&'a [f32]),
}

/// Blends `shader` into `x0..x1` of row `y`, through the clip mask.
#[allow(clippy::too_many_arguments)]
#[inline]
fn blit(surface: &mut Surface, clip: &Clip, shader: &Shader, blend: BlendMode, y: i32, x0: i32, x1: i32, cov: Cov, row: &mut Vec<Rgba>, mrow: &mut Vec<f32>) {
    let n = (x1 - x0) as usize;
    if n == 0 {
        return;
    }
    let mask = clip.row(y, x0, n, mrow);
    let di = surface.index(x0, y);
    let px = &mut surface.px[di..di + n * 4];
    // The common case: a solid colour, drawn normally, no mask.
    if let (Some(c), BlendMode::Normal, None, Cov::Const(k)) = (shader.solid(), blend, mask, &cov) {
        let s = [c[0] * k, c[1] * k, c[2] * k, c[3] * k];
        if s[3] >= 1.0 {
            let b = [(s[0] * 255.0 + 0.5) as u8, (s[1] * 255.0 + 0.5) as u8, (s[2] * 255.0 + 0.5) as u8, 255];
            for p in px.as_chunks_mut::<4>().0.iter_mut() {
                p.copy_from_slice(&b);
            }
            return;
        }
        let keep = 1.0 - s[3];
        for p in px.as_chunks_mut::<4>().0.iter_mut() {
            let d = load(p);
            store(p, [s[0] + d[0] * keep, s[1] + d[1] * keep, s[2] + d[2] * keep, s[3] + d[3] * keep]);
        }
        return;
    }
    // Pictures (cover art, spinning on a picture disc): sampled and composited in 8-bit fixed point.
    if let (Shader::Image { mips, level, inv, alpha }, BlendMode::Normal) = (shader, blend) {
        image_span(px, &mips.levels[*level], inv, *alpha, y, x0, &cov, mask);
        return;
    }
    let colors: &[Rgba] = match shader.solid() {
        Some(_) => &[],
        None => {
            if row.len() < n {
                row.resize(n, [0.0; 4]);
            }
            shader.shade(y, x0, &mut row[..n]);
            &row[..n]
        }
    };
    let solid = shader.solid();
    if matches!(blend, BlendMode::Normal | BlendMode::Screen) {
        // The blend modes nearly everything uses, straight on the bytes: no conversions in and out.
        let screen = blend == BlendMode::Screen;
        // Gradients are smooth: round with an ordered pattern instead of to nearest, so a soft ramp across a
        // few levels of 8 bits doesn't show its steps.
        let bayer = &BAYER[((y & 3) * 4) as usize..((y & 3) * 4 + 4) as usize];
        for (i, p) in px.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let round = if solid.is_some() { 0.5 } else { bayer[(x0 as usize + i) & 3] };
            let mut k = match cov {
                Cov::Const(k) => k,
                Cov::Row(r) => r[i],
            };
            if let Some(m) = mask {
                k *= m[i];
            }
            let s = match solid {
                Some(c) => c,
                None => colors[i],
            };
            let k = k.min(1.0) * 255.0;
            let sa = s[3] * k;
            if sa <= 0.0 {
                continue;
            }
            let (s0, s1, s2) = (s[0] * k, s[1] * k, s[2] * k);
            let d = [p[0] as f32, p[1] as f32, p[2] as f32, p[3] as f32];
            if screen {
                // s + d − s·d, per channel (alpha included).
                const K: f32 = 1.0 / 255.0;
                p[0] = (s0 + d[0] - s0 * d[0] * K + round) as u8;
                p[1] = (s1 + d[1] - s1 * d[1] * K + round) as u8;
                p[2] = (s2 + d[2] - s2 * d[2] * K + round) as u8;
                p[3] = (sa + d[3] - sa * d[3] * K + round) as u8;
            } else {
                let keep = 1.0 - sa * (1.0 / 255.0);
                p[0] = (s0 + d[0] * keep + round) as u8;
                p[1] = (s1 + d[1] * keep + round) as u8;
                p[2] = (s2 + d[2] * keep + round) as u8;
                p[3] = (sa + d[3] * keep + round) as u8;
            }
        }
        return;
    }
    for (i, p) in px.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let shape = match cov {
            Cov::Const(k) => k,
            Cov::Row(r) => r[i],
        };
        let k = mask.map_or(shape, |m| shape * m[i]);
        if k <= 0.0 && blend != BlendMode::DestinationIn {
            continue;
        }
        let s = match solid {
            Some(c) => c,
            None => colors[i],
        };
        if blend == BlendMode::DestinationIn {
            // Unbounded: inside the clip, uncovered pixels count as transparent source. The shape's
            // coverage makes the source; the clip then mixes the result in once.
            let m = mask.map_or(1.0, |m| m[i]);
            let s = [s[0] * shape, s[1] * shape, s[2] * shape, s[3] * shape];
            let d = load(p);
            store(p, blend_cov(blend, s, d, m));
            continue;
        }
        let d = load(p);
        store(p, blend_cov(blend, s, d, k.min(1.0)));
    }
}

/// A keyed custom shader's pixels over a cover: premultiplied RGBA, span after span.
type Patch = Rc<Vec<[u8; 4]>>;

impl Canvas for RasterCanvas {
    fn save(&mut self) {
        self.stack.push(self.state.clone());
    }

    fn restore(&mut self) {
        // Never below an open layer's own save.
        let floor = self.frames.last().map_or(0, |f| f.depth + 1);
        if self.stack.len() > floor {
            self.state = self.stack.pop().unwrap();
        }
    }

    fn concat(&mut self, t: Affine) {
        let mut m = t.then(self.state.ctm);
        // Positions finer than 1/64 of a pixel can't be seen; snapping them lets a shape that is still
        // settling (a spring a hair from rest) reuse its coverage.
        let snap = |v: f64| (v * 64.0).round() / 64.0;
        m.tx = snap(m.tx);
        m.ty = snap(m.ty);
        self.state.ctm = m;
    }

    fn clip(&mut self, path: &Path, rule: FillRule) {
        let old = self.state.clip.clone();
        // Rectangles on whole pixels just shrink the clip rectangle.
        if path.els.len() <= 6 {
            if let Some(r) = pixel_rect(&flatten(path, &self.state.ctm, TOLERANCE)) {
                self.state.clip.rect = old.rect.intersect(&r);
                return;
            }
        }
        let m = self.mask(path, rule, old.rect);
        let rect = m.m.rect.offset(m.dx, m.dy).intersect(&old.rect);
        self.state.clip = if rect.is_empty() { Clip::new(IRect::EMPTY) } else { old.with(rect, m) };
    }

    fn clip_out(&mut self, path: &Path, rule: FillRule) {
        let old = self.state.clip.clone();
        if old.rect.is_empty() {
            return;
        }
        let mut m = self.mask(path, rule, old.rect);
        m.invert = true;
        self.state.clip = old.with(old.rect, m);
    }

    fn fill(&mut self, path: &Path, rule: FillRule, paint: &Paint) {
        // A keyed shader's pixels are kept with the coverage, which must then carry the real transform.
        let keyed = matches!(paint, Paint::Custom(c) if c.0.key().is_some());
        let ctm = if keyed { self.state.ctm } else { canonical(path, &self.state.ctm) };
        let cover = self.coverage(Key::new(1).path(path), &ctm, rule, |t| flatten(path, t, TOLERANCE));
        self.paint_spans(&cover, paint);
    }

    fn stroke(&mut self, path: &Path, style: &StrokeStyle, paint: &Paint) {
        // A dashed circle does turn; a plain one doesn't.
        let ctm = if style.dash.is_none() { canonical(path, &self.state.ctm) } else { self.state.ctm };
        let cover = self.coverage(Key::new(2).path(path).pen(style), &ctm, FillRule::NonZero, |ctm| {
            let tol = TOLERANCE / max_scale(ctm).max(1e-9);
            let user = flatten(path, &Affine::IDENTITY, tol);
            let mut outline = stroke(&user, style, tol);
            for p in &mut outline {
                for q in &mut p.pts {
                    *q = ctm.apply(*q);
                }
            }
            outline
        });
        self.paint_spans(&cover, paint);
    }

    fn set_alpha(&mut self, alpha: f64) {
        self.state.alpha *= alpha.clamp(0.0, 1.0);
    }

    fn set_blend_mode(&mut self, mode: BlendMode) {
        self.state.blend = mode;
    }

    fn set_shadow(&mut self, shadow: Option<Shadow>) {
        self.state.shadow = shadow;
    }

    fn begin_layer(&mut self, alpha: f64, blend: BlendMode) {
        self.begin(alpha, blend, None);
    }

    fn begin_layer_in(&mut self, alpha: f64, blend: BlendMode, bounds: Rect) {
        let r = self.device_rect(bounds);
        self.begin(alpha, blend, Some(r));
    }

    fn end_layer(&mut self) {
        let Some(frame) = self.frames.pop() else { return };
        self.stack.truncate(frame.depth + 1);
        self.state = self.stack.pop().unwrap();
        let layer = self.surfaces.pop().unwrap();
        self.composite(&layer, 0, 0, frame.alpha, frame.blend, frame.shadow);
    }

    fn cached(&mut self, key: u64, bounds: Rect, draw: &mut dyn FnMut(&mut dyn Canvas)) {
        let (local, dx, dy) = split(&self.state.ctm);
        let tag = |t: &Affine| Key::new(8).u(key).affine(t).f(bounds.x).f(bounds.y).f(bounds.width).f(bounds.height).finish();
        let k = tag(&local);
        let (alpha, blend, shadow) = (self.state.alpha, self.state.blend, self.state.shadow);
        let keep = match cache::lookup(k) {
            Lookup::Hit(Entry::Picture(p)) => {
                self.composite(&p, dx, dy, alpha, blend, shadow);
                return;
            }
            Lookup::Hit(_) | Lookup::Pass => false,
            Lookup::Keep => true,
        };
        // A picture that slides (parallax, a settling spring) lands at a new fraction of a pixel nearly every
        // frame. It is drawn once on the pixel grid and moved the rest of the way by resampling, as a
        // compositor moves a layer, so a moving picture costs one pass over its pixels, not a redraw.
        let whole = Affine { tx: 0.0, ty: 0.0, ..local };
        let moved = local.tx != 0.0 || local.ty != 0.0;
        let bk = tag(&whole);
        let base = match if moved { cache::lookup(bk) } else if keep { Lookup::Keep } else { Lookup::Pass } {
            Lookup::Hit(Entry::Picture(p)) => Some(p),
            Lookup::Keep => self.picture(&whole, bounds, draw),
            Lookup::Hit(_) | Lookup::Pass => None,
        };
        let Some(base) = base else {
            // Not kept (yet), but composited the way the picture will be from now on: drawn on its own, as
            // one image, so a soft clip edge, the alpha, the blend and the shadow apply to the whole, and
            // what is drawn inside (an erasing blend, say) only sees itself, not what lies beneath.
            let area = self.device_rect(bounds).outset(1);
            self.begin(1.0, blend, Some(area));
            draw(self);
            self.end_layer();
            return;
        };
        if !moved {
            self.composite(&base, dx, dy, alpha, blend, shadow);
            cache::store(k, Entry::Picture(base));
            return;
        }
        cache::store(bk, Entry::Picture(base.clone()));
        let mut pic = shift(&base, local.tx as f32, local.ty as f32);
        if keep {
            let w = pic.rect.width() as usize;
            pic.runs = Some(Runs::of(w, pic.rect.height() as usize, |i| pic.px[i * 4 + 3] != 0));
        }
        let pic = Rc::new(pic);
        self.composite(&pic, dx, dy, alpha, blend, shadow);
        if keep {
            cache::store(k, Entry::Picture(pic));
        }
    }

    fn fill_blurred(&mut self, path: &Path, color: Color, radius: f64) {
        let t = self.state.ctm;
        let sigma = radius * (t.a * t.d - t.b * t.c).abs().sqrt();
        if sigma < 0.2 {
            self.fill(path, FillRule::NonZero, &Paint::Solid(color));
            return;
        }
        let clip = self.state.clip.rect;
        if clip.is_empty() {
            return;
        }
        let pad = (sigma * 3.0).ceil() as i32 + 1;
        // A blur is smooth, so where it sits within a pixel only matters to an eighth of one: the mask is
        // made for the shape's position within its pixel and reused wherever the whole-pixel part puts it.
        // Shapes that drift (springs settling, a deck sliding in) then still come from the cache.
        let (fx, fy) = (t.tx.floor(), t.ty.floor());
        let q = |f: f64| (f * 8.0).round() / 8.0;
        let local = Affine { tx: q(t.tx - fx), ty: q(t.ty - fy), ..t };
        let (ix, iy) = (fx as i32, fy as i32);
        let key = Key::new(5).path(path).affine(&local).f(sigma).finish();
        let shader = Shader::Solid(premul(color, self.state.alpha));
        let blend = self.state.blend;
        let keep = match cache::lookup(key) {
            Lookup::Hit(Entry::Dense(d)) => {
                self.paint_dense_runs(&d.a, d.rect.offset(ix, iy), Some(&d.runs), &shader, blend);
                return;
            }
            Lookup::Hit(_) | Lookup::Pass => false,
            Lookup::Keep => true,
        };
        let polys = flatten(path, &local, TOLERANCE);
        let whole = RasterCanvas::device_bounds(&polys).outset(pad);
        // The whole blur when it is a sensible size (so it can be reused anywhere), else only what can show.
        let (area, keep) = if whole.width() <= 2048 && whole.height() <= 2048 {
            (whole, keep)
        } else {
            (whole.intersect(&clip.offset(-ix, -iy).outset(pad)), false)
        };
        if area.is_empty() || area.width() > 8192 || area.height() > 8192 {
            return;
        }
        let mut raster = std::mem::take(&mut self.raster);
        raster.reset(area);
        RasterCanvas::add_polys(&mut raster, &polys);
        let mut cov = raster.sweep_dense(FillRule::NonZero);
        self.raster = raster;
        gaussian(&mut cov, area.width() as usize, area.height() as usize, sigma);
        self.paint_dense(&cov, area.offset(ix, iy), &shader, blend);
        if keep {
            cache::store(key, Entry::Dense(Rc::new(Dense::new(area, cov))));
        }
    }

    fn draw_image(&mut self, image: &Image, dst: Rect) {
        if dst.width.abs() < 1e-9 || dst.height.abs() < 1e-9 {
            return;
        }
        let Some(mips) = shade::mips(image) else { return };
        let (iw, ih) = (image.width as f64, image.height as f64);
        let to_image = Affine::translate(-dst.x, -dst.y).then(Affine::scale(iw / dst.width, ih / dst.height));
        let ctm = self.state.ctm;
        let Some(inv) = ctm.invert() else { return };
        let dev_to_img = inv.then(to_image);
        // Image pixels per device pixel: pick the halving that is just sharper than the screen.
        let s = (dev_to_img.a * dev_to_img.d - dev_to_img.b * dev_to_img.c).abs().sqrt();
        let level = if s > 1.0 { (s.log2().floor() as usize).min(mips.levels.len() - 1) } else { 0 };
        let l = &mips.levels[level];
        let to_level = dev_to_img.then(Affine::scale(l.w as f64 / iw, l.h as f64 / ih));
        let rect = Path::rect(dst);
        let cover = self.coverage(Key::new(6).path(&rect), &ctm, FillRule::NonZero, |t| flatten(&rect, t, TOLERANCE));
        let b = cover.bounds().intersect(&self.state.clip.rect);
        if b.is_empty() {
            return;
        }
        self.shadowed(b, |c| {
            let shader = Shader::Image { mips, level, inv: to_level, alpha: c.state.alpha as f32 };
            c.blit_spans(&cover, &shader);
        });
    }

    fn measure_text(&mut self, text: &str, font: &Font) -> TextMetrics {
        crate::text::measure(text, font)
    }

    fn draw_text(&mut self, text: &str, font: &Font, origin: Point, color: Color) {
        if text.is_empty() || color.a <= 0.0 {
            return;
        }
        let run = crate::text::layout(text, font);
        if run.outline.is_empty() && run.bitmaps.is_empty() {
            return;
        }
        let at = Affine::translate(origin.x, origin.y).then(self.state.ctm);
        let mut key = Key::new(3);
        let family = match font.family {
            overlay_draw::FontFamily::System => 1,
            overlay_draw::FontFamily::Rounded => 2,
            overlay_draw::FontFamily::Hand => 3,
        };
        key.f(font.size).u(font.weight as u64).u(font.monospaced_digits as u64).u(family);
        for b in text.bytes() {
            key.u(b as u64);
        }
        let cover = self.coverage(&mut key, &at, FillRule::NonZero, |t| flatten(&run.outline, t, TOLERANCE));
        let mut bounds = cover.bounds();
        for (_, r) in &run.bitmaps {
            bounds = bounds.union(&self.device_rect(Rect::new(r.x + origin.x, r.y + origin.y, r.width, r.height)));
        }
        let bounds = bounds.intersect(&self.state.clip.rect);
        if bounds.is_empty() {
            return;
        }
        self.shadowed(bounds, |c| {
            let shader = Shader::Solid(premul(color, c.state.alpha));
            c.blit_spans(&cover, &shader);
            for (img, r) in &run.bitmaps {
                c.draw_image(img, Rect::new(r.x + origin.x, r.y + origin.y, r.width, r.height));
            }
        });
    }

    fn snapshot(&mut self, width: f64, height: f64, draw: &mut dyn FnMut(&mut dyn Canvas)) -> Option<Image> {
        let mut c = RasterCanvas::new(width, height, self.scale);
        draw(&mut c);
        Some(c.into_image())
    }

    fn pixel_scale(&self) -> f64 {
        self.scale
    }
}

/// The rectangle of whole pixels `polys` covers exactly, when they are one pixel-aligned rectangle.
fn pixel_rect(polys: &[Poly]) -> Option<IRect> {
    let [p] = polys else { return None };
    let mut pts: Vec<Point> = p.pts.clone();
    if pts.len() == 5 && pts[0] == pts[4] {
        pts.pop();
    }
    if pts.len() != 4 {
        return None;
    }
    let whole = |v: f64| (v - v.round()).abs() < 1e-3;
    if !pts.iter().all(|q| whole(q.x) && whole(q.y)) {
        return None;
    }
    for i in 0..4 {
        let (a, b) = (pts[i], pts[(i + 1) % 4]);
        if (a.x - b.x).abs() > 1e-3 && (a.y - b.y).abs() > 1e-3 {
            return None;
        }
    }
    let xs = pts.iter().map(|q| q.x.round() as i32);
    let ys = pts.iter().map(|q| q.y.round() as i32);
    let r = IRect::new(xs.clone().min()?, ys.clone().min()?, xs.max()?, ys.max()?);
    Some(r)
}

/// Draws `f` into a new `width × height` point canvas at `scale` and writes it to `path` as a PNG.
pub fn render_png(
    path: impl AsRef<std::path::Path>,
    width: f64,
    height: f64,
    scale: f64,
    f: impl FnOnce(&mut dyn Canvas),
) -> std::io::Result<()> {
    let mut c = RasterCanvas::new(width, height, scale);
    f(&mut c);
    c.write_png(path)
}
