//! Colours, paths, paints and transforms: the vocabulary the scenes draw with.
//!
//! Scene coordinates are points with the origin at the top left and y growing downward (like SwiftUI and Cairo).
//! Angles are radians, measured clockwise on screen from the +x axis (because y points down).

use overlay_core::geom::{pt, Point, Rect};
use overlay_core::Vec3;

/// Straight (not premultiplied) sRGB with alpha, each 0...1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Color {
    pub const CLEAR: Color = Color::rgba(0.0, 0.0, 0.0, 0.0);
    pub const BLACK: Color = Color::rgba(0.0, 0.0, 0.0, 1.0);
    pub const WHITE: Color = Color::rgba(1.0, 1.0, 1.0, 1.0);

    pub const fn rgba(r: f64, g: f64, b: f64, a: f64) -> Color {
        Color { r, g, b, a }
    }

    pub const fn rgb(r: f64, g: f64, b: f64) -> Color {
        Color { r, g, b, a: 1.0 }
    }

    /// `Color(white:opacity:)`.
    pub const fn white(w: f64, a: f64) -> Color {
        Color { r: w, g: w, b: w, a }
    }

    /// 0xRRGGBB.
    pub const fn hex(v: u32) -> Color {
        Color::rgb(((v >> 16) & 0xFF) as f64 / 255.0, ((v >> 8) & 0xFF) as f64 / 255.0, (v & 0xFF) as f64 / 255.0)
    }

    pub fn from_vec(v: Vec3) -> Color {
        Color::rgb(v.x, v.y, v.z)
    }

    /// `Color(hue:saturation:brightness:)`, hue 0...1.
    pub fn hsb(h: f64, s: f64, v: f64) -> Color {
        let h = (h.rem_euclid(1.0)) * 6.0;
        let i = h.floor();
        let f = h - i;
        let p = v * (1.0 - s);
        let q = v * (1.0 - s * f);
        let t = v * (1.0 - s * (1.0 - f));
        let (r, g, b) = match i as i32 % 6 {
            0 => (v, t, p),
            1 => (q, v, p),
            2 => (p, v, t),
            3 => (p, q, v),
            4 => (t, p, v),
            _ => (v, p, q),
        };
        Color::rgb(r, g, b)
    }

    /// The same colour at `opacity` times its alpha (`.opacity()` in SwiftUI).
    pub fn opacity(self, opacity: f64) -> Color {
        Color { a: self.a * opacity.clamp(0.0, 1.0), ..self }
    }

    /// Multiplies the channels (SwiftUI's `colorMultiply`).
    pub fn multiply(self, o: Color) -> Color {
        Color::rgba(self.r * o.r, self.g * o.g, self.b * o.b, self.a * o.a)
    }

    pub fn mix(self, o: Color, t: f64) -> Color {
        let m = |a: f64, b: f64| a + (b - a) * t;
        Color::rgba(m(self.r, o.r), m(self.g, o.g), m(self.b, o.b), m(self.a, o.a))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    /// 0...1 along the gradient.
    pub offset: f64,
    pub color: Color,
}

pub fn stop(offset: f64, color: Color) -> Stop {
    Stop { offset, color }
}

/// Evenly spaced stops, like `Gradient(colors:)`.
pub fn even_stops(colors: &[Color]) -> Vec<Stop> {
    let n = colors.len().max(2) - 1;
    colors.iter().enumerate().map(|(i, c)| stop(i as f64 / n as f64, *c)).collect()
}

/// `count + 1` evenly spaced stops whose colour comes from `f(u)`, `u` the offset (0...1): a ring's colours
/// sampled at angle `u` of a turn.
pub fn sampled_stops(count: usize, f: impl Fn(f64) -> Color) -> Vec<Stop> {
    (0..=count).map(|i| stop(i as f64 / count as f64, f(i as f64 / count as f64))).collect()
}

/// Colour worked out per pixel by scene code, for surfaces no gradient can describe (a record's grooves
/// catching the light, brushed metal). The renderer calls it once per run of pixels it fills.
pub trait SpanShader {
    /// Premultiplied RGBA (0...1) for a run of pixels: the first pixel's centre is at `start` in the
    /// coordinates the shape was drawn in, and each next pixel is `step` further along.
    fn shade(&self, start: Point, step: (f64, f64), out: &mut [[f32; 4]]);

    /// Names what this shader would draw (everything it depends on), when it can say: two shaders with
    /// the same key give the same pixels, so the renderer may keep the result and reuse it.
    fn key(&self) -> Option<u64> {
        None
    }

    /// The same surface as a program a GPU renderer runs itself, when there is one. A renderer that can
    /// run it never calls `shade`; one that can't ignores it.
    fn material(&self) -> Option<Material> {
        None
    }
}

/// Surfaces a GPU renderer knows how to draw per pixel itself, with what each needs. They describe the
/// same picture as their `SpanShader::shade`, worked out on the GPU instead of the CPU.
#[derive(Clone, Debug)]
pub enum Material {
    Vinyl(VinylMaterial),
    Dream(DreamMaterial),
}

/// The record's vinyl (`scene::vinyl::surface`): grooves from a table over the radius, lit by the sky.
/// Positions are in points around the record's centre, y down; directions are unit vectors in that space.
#[derive(Clone, Debug)]
pub struct VinylMaterial {
    /// Names `sums`: equal ids, equal tables.
    pub table_id: u64,
    /// Running sums over the radius, `VINYL_CHANNELS` per sample, `per_pt` samples per point.
    pub sums: std::sync::Arc<Vec<f32>>,
    pub per_pt: f32,
    /// The disc's radius and the platter's (the record's greedy circles fill the platter).
    pub radius: f32,
    pub platter_radius: f32,
    pub light_color: [f32; 3],
    pub ambient: f32,
    pub intensity: f32,
    /// Clear vinyl over a printed picture, instead of black.
    pub picture: bool,
    /// The half-way vector as the record sees it (screen x, y), and its direction.
    pub half: [f32; 2],
    pub half_dir: [f32; 2],
    /// Toward the light across the record (screen x, y), unit length.
    pub light_dir: [f32; 2],
    /// Where the soft reflection sits, and how strong it is.
    pub gloss_at: [f32; 2],
    pub gloss: f32,
}

/// Channels per sample of `VinylMaterial::sums`: grooved, rings, sheen, gap, bead, lead-in.
pub const VINYL_CHANNELS: usize = 6;

/// A dream pressing (`scene::dream`): a record's raster run through its style's own shader. The renderer
/// draws the whole disc in a pass of its own and fills the shape with the result.
/// Positions are in the coordinates the shape is drawn in (y down); `pointer` is in disc units, y up.
#[derive(Clone, Debug)]
pub struct DreamMaterial {
    /// Which shader: the style's place in `scene::dream::STYLES`.
    pub style: usize,
    /// The record's raster; with `atlas`, the record being changed to sits beside it (twice as wide).
    pub record: crate::canvas::Image,
    pub atlas: bool,
    pub center: [f32; 2],
    pub radius: f32,
    /// Seconds, for the shader's own motion.
    pub time: f32,
    /// How far a transition to the second record has got (0...1), and which transition.
    pub mix: f32,
    pub transition: u32,
    /// How far the record has turned and how fast it turns: radians, clockwise on screen.
    pub spin: f32,
    pub spin_velocity: f32,
    /// The disc's tilt in radians (about y, about x), so the shader can aim its view ray.
    pub tilt: [f32; 2],
    /// Toward the light across the record (screen x, y), unit length.
    pub light_dir: [f32; 2],
    /// The state's colour, straight RGB.
    pub accent: [f32; 3],
    /// How much the pointer is over the record (0...1), and where.
    pub hover: f32,
    pub pointer: [f32; 2],
    /// A per-style constant some shaders vary by.
    pub seed: f32,
}

/// A `SpanShader` as a paint.
#[derive(Clone)]
pub struct CustomPaint(pub std::rc::Rc<dyn SpanShader>);

impl std::fmt::Debug for CustomPaint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CustomPaint")
    }
}

impl PartialEq for CustomPaint {
    fn eq(&self, o: &CustomPaint) -> bool {
        std::rc::Rc::ptr_eq(&self.0, &o.0)
    }
}

/// What a shape is filled or stroked with.
#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    Solid(Color),
    /// Extends with the end colours past `start` and `end`.
    Linear { start: Point, end: Point, stops: Vec<Stop> },
    /// Circles around `center` from `start_radius` to `end_radius`; extends with the end colours.
    Radial { center: Point, start_radius: f64, end_radius: f64, stops: Vec<Stop> },
    /// Sweeps once round `center`, starting at `angle` and going clockwise on screen (SwiftUI's AngularGradient).
    Conic { center: Point, angle: f64, stops: Vec<Stop> },
    /// Per-pixel colour from scene code.
    Custom(CustomPaint),
}

impl From<Color> for Paint {
    fn from(c: Color) -> Paint {
        Paint::Solid(c)
    }
}

impl Paint {
    /// The colour at `t` (0...1) along a list of stops.
    pub fn sample(stops: &[Stop], t: f64) -> Color {
        let Some(first) = stops.first() else { return Color::CLEAR };
        if t <= first.offset {
            return first.color;
        }
        for w in stops.windows(2) {
            if t <= w[1].offset {
                let span = (w[1].offset - w[0].offset).max(1e-9);
                return w[0].color.mix(w[1].color, (t - w[0].offset) / span);
            }
        }
        stops.last().unwrap().color
    }
}

/// An opaque grey.
pub fn gray(w: f64) -> Color {
    Color::white(w, 1.0)
}

pub fn black(a: f64) -> Color {
    Color::BLACK.opacity(a)
}

pub fn white(a: f64) -> Color {
    Color::WHITE.opacity(a)
}

/// SwiftUI's `.clear` is transparent black, but the gradients here fade a colour out; fading to the same
/// colour at zero alpha keeps the middle of the ramp from going grey.
pub fn clear_of(c: Color) -> Color {
    Color { a: 0.0, ..c }
}

/// A gradient of `colors` evenly spaced from `start` to `end`.
pub fn lin(start: Point, end: Point, colors: &[Color]) -> Paint {
    Paint::Linear { start, end, stops: even_stops(colors) }
}

/// Evenly spaced `colors` from the centre out to `end_radius`.
pub fn radial(center: Point, end_radius: f64, colors: &[Color]) -> Paint {
    Paint::Radial { center, start_radius: 0.0, end_radius, stops: even_stops(colors) }
}

pub fn conic(center: Point, angle: f64, colors: &[Color]) -> Paint {
    Paint::Conic { center, angle, stops: even_stops(colors) }
}

pub fn circle(cx: f64, cy: f64, r: f64) -> Path {
    Path::circle(pt(cx, cy), r)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlendMode {
    Normal,
    Multiply,
    Screen,
    /// Adds the colours (SwiftUI's `.plusLighter`).
    PlusLighter,
    /// Keeps what's underneath only where the new drawing is (alpha masks).
    DestinationIn,
    /// Erases what's underneath where the new drawing is.
    DestinationOut,
    /// Draws only where something already is.
    SourceAtop,
    /// Replaces what's underneath.
    Copy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillRule {
    NonZero,
    EvenOdd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineCap {
    Butt,
    Round,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineJoin {
    Miter,
    Round,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StrokeStyle {
    pub width: f64,
    pub cap: LineCap,
    pub join: LineJoin,
}

impl StrokeStyle {
    pub fn new(width: f64) -> StrokeStyle {
        StrokeStyle { width, cap: LineCap::Butt, join: LineJoin::Miter }
    }
    pub fn round(width: f64) -> StrokeStyle {
        StrokeStyle { width, cap: LineCap::Round, join: LineJoin::Round }
    }
}

/// A drop shadow under whatever is drawn next (`set_shadow`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    /// In scene points, y down.
    pub offset: (f64, f64),
    /// Blur radius in points, as in SwiftUI's `.shadow(radius:)`.
    pub blur: f64,
    pub color: Color,
}

/// `x' = a·x + c·y + tx`, `y' = b·x + d·y + ty` (CGAffineTransform's layout).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub tx: f64,
    pub ty: f64,
}

impl Default for Affine {
    fn default() -> Self {
        Affine::IDENTITY
    }
}

impl Affine {
    pub const IDENTITY: Affine = Affine { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx: 0.0, ty: 0.0 };

    pub fn translate(x: f64, y: f64) -> Affine {
        Affine { tx: x, ty: y, ..Affine::IDENTITY }
    }
    pub fn scale(sx: f64, sy: f64) -> Affine {
        Affine { a: sx, d: sy, ..Affine::IDENTITY }
    }
    /// Clockwise on screen (y down).
    pub fn rotate(angle: f64) -> Affine {
        let (s, c) = angle.sin_cos();
        Affine { a: c, b: s, c: -s, d: c, tx: 0.0, ty: 0.0 }
    }

    /// First `self`, then `then`.
    pub fn then(self, then: Affine) -> Affine {
        Affine {
            a: self.a * then.a + self.b * then.c,
            b: self.a * then.b + self.b * then.d,
            c: self.c * then.a + self.d * then.c,
            d: self.c * then.b + self.d * then.d,
            tx: self.tx * then.a + self.ty * then.c + then.tx,
            ty: self.tx * then.b + self.ty * then.d + then.ty,
        }
    }

    pub fn apply(&self, p: Point) -> Point {
        pt(self.a * p.x + self.c * p.y + self.tx, self.b * p.x + self.d * p.y + self.ty)
    }

    pub fn invert(&self) -> Option<Affine> {
        let det = self.a * self.d - self.b * self.c;
        if det.abs() < 1e-12 {
            return None;
        }
        let (a, b, c, d) = (self.d / det, -self.b / det, -self.c / det, self.a / det);
        Some(Affine { a, b, c, d, tx: -(self.tx * a + self.ty * c), ty: -(self.tx * b + self.ty * d) })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathEl {
    MoveTo(Point),
    LineTo(Point),
    QuadTo(Point, Point),
    CubicTo(Point, Point, Point),
    Close,
}

/// A shape outline, in scene coordinates.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    pub els: Vec<PathEl>,
}

/// Bézier handle length for a quarter circle.
const KAPPA: f64 = 0.552_284_749_830_793_4;

impl Path {
    pub fn new() -> Path {
        Path::default()
    }

    pub fn is_empty(&self) -> bool {
        self.els.is_empty()
    }

    pub fn move_to(&mut self, p: Point) -> &mut Self {
        self.els.push(PathEl::MoveTo(p));
        self
    }
    pub fn line_to(&mut self, p: Point) -> &mut Self {
        self.els.push(PathEl::LineTo(p));
        self
    }
    pub fn quad_to(&mut self, c: Point, p: Point) -> &mut Self {
        self.els.push(PathEl::QuadTo(c, p));
        self
    }
    pub fn curve_to(&mut self, c1: Point, c2: Point, p: Point) -> &mut Self {
        self.els.push(PathEl::CubicTo(c1, c2, p));
        self
    }
    pub fn close(&mut self) -> &mut Self {
        self.els.push(PathEl::Close);
        self
    }

    /// A polyline through `pts` (starts a new subpath).
    pub fn add_lines(&mut self, pts: &[Point]) -> &mut Self {
        if let Some((first, rest)) = pts.split_first() {
            self.els.reserve(pts.len());
            self.move_to(*first);
            for p in rest {
                self.line_to(*p);
            }
        }
        self
    }

    pub fn add_rect(&mut self, r: Rect) -> &mut Self {
        self.els.reserve(5);
        self.move_to(pt(r.min_x(), r.min_y()))
            .line_to(pt(r.max_x(), r.min_y()))
            .line_to(pt(r.max_x(), r.max_y()))
            .line_to(pt(r.min_x(), r.max_y()))
            .close()
    }

    /// An ellipse filling `r`, drawn clockwise on screen from its right-most point.
    pub fn add_ellipse(&mut self, r: Rect) -> &mut Self {
        let (cx, cy) = (r.mid_x(), r.mid_y());
        let (rx, ry) = (r.width / 2.0, r.height / 2.0);
        let (kx, ky) = (rx * KAPPA, ry * KAPPA);
        self.els.reserve(6);
        self.move_to(pt(cx + rx, cy))
            .curve_to(pt(cx + rx, cy + ky), pt(cx + kx, cy + ry), pt(cx, cy + ry))
            .curve_to(pt(cx - kx, cy + ry), pt(cx - rx, cy + ky), pt(cx - rx, cy))
            .curve_to(pt(cx - rx, cy - ky), pt(cx - kx, cy - ry), pt(cx, cy - ry))
            .curve_to(pt(cx + kx, cy - ry), pt(cx + rx, cy - ky), pt(cx + rx, cy))
            .close()
    }

    pub fn add_circle(&mut self, c: Point, r: f64) -> &mut Self {
        self.add_ellipse(Rect::new(c.x - r, c.y - r, 2.0 * r, 2.0 * r))
    }

    /// A rounded rectangle; `continuous` gives the squircle-ish corners SwiftUI's `.continuous` style draws.
    pub fn add_rounded_rect(&mut self, r: Rect, radius: f64, continuous: bool) -> &mut Self {
        let rad = radius.min(r.width / 2.0).min(r.height / 2.0).max(0.0);
        if rad <= 0.0 {
            return self.add_rect(r);
        }
        // Continuous corners start earlier and use longer handles.
        let (lead, k) = if continuous { ((rad * 1.28).min(r.width / 2.0).min(r.height / 2.0), 0.64) } else { (rad, KAPPA) };
        let h = lead * k;
        let (x0, y0, x1, y1) = (r.min_x(), r.min_y(), r.max_x(), r.max_y());
        self.els.reserve(10);
        self.move_to(pt(x0 + lead, y0))
            .line_to(pt(x1 - lead, y0))
            .curve_to(pt(x1 - lead + h, y0), pt(x1, y0 + lead - h), pt(x1, y0 + lead))
            .line_to(pt(x1, y1 - lead))
            .curve_to(pt(x1, y1 - lead + h), pt(x1 - lead + h, y1), pt(x1 - lead, y1))
            .line_to(pt(x0 + lead, y1))
            .curve_to(pt(x0 + lead - h, y1), pt(x0, y1 - lead + h), pt(x0, y1 - lead))
            .line_to(pt(x0, y0 + lead))
            .curve_to(pt(x0, y0 + lead - h), pt(x0 + lead - h, y0), pt(x0 + lead, y0))
            .close()
    }

    /// An arc round `c` from `start` to `end` (radians, clockwise on screen when `end > start`),
    /// joined to the current point with a line (or starting a subpath when there is none).
    pub fn add_arc(&mut self, c: Point, r: f64, start: f64, end: f64) -> &mut Self {
        let sweep = end - start;
        let n = ((sweep.abs() / (std::f64::consts::FRAC_PI_2)).ceil() as usize).max(1);
        let step = sweep / n as f64;
        let at = |a: f64| pt(c.x + r * a.cos(), c.y + r * a.sin());
        let first = at(start);
        if matches!(self.els.last(), None | Some(PathEl::Close)) {
            self.move_to(first);
        } else {
            self.line_to(first);
        }
        let k = 4.0 / 3.0 * (step / 4.0).tan();
        for i in 0..n {
            let a0 = start + step * i as f64;
            let a1 = a0 + step;
            let (p0, p1) = (at(a0), at(a1));
            let c1 = pt(p0.x - k * r * a0.sin(), p0.y + k * r * a0.cos());
            let c2 = pt(p1.x + k * r * a1.sin(), p1.y - k * r * a1.cos());
            self.curve_to(c1, c2, p1);
        }
        self
    }

    pub fn add_path(&mut self, other: &Path) -> &mut Self {
        self.els.extend_from_slice(&other.els);
        self
    }

    pub fn transformed(&self, t: &Affine) -> Path {
        let f = |p: &Point| t.apply(*p);
        Path {
            els: self
                .els
                .iter()
                .map(|e| match e {
                    PathEl::MoveTo(p) => PathEl::MoveTo(f(p)),
                    PathEl::LineTo(p) => PathEl::LineTo(f(p)),
                    PathEl::QuadTo(c, p) => PathEl::QuadTo(f(c), f(p)),
                    PathEl::CubicTo(a, b, p) => PathEl::CubicTo(f(a), f(b), f(p)),
                    PathEl::Close => PathEl::Close,
                })
                .collect(),
        }
    }

    pub fn circle(c: Point, r: f64) -> Path {
        std::mem::take(Path::new().add_circle(c, r))
    }
    pub fn ellipse(r: Rect) -> Path {
        std::mem::take(Path::new().add_ellipse(r))
    }
    pub fn rect(r: Rect) -> Path {
        std::mem::take(Path::new().add_rect(r))
    }
    pub fn rounded_rect(r: Rect, radius: f64, continuous: bool) -> Path {
        std::mem::take(Path::new().add_rounded_rect(r, radius, continuous))
    }
    pub fn polyline(pts: &[Point]) -> Path {
        std::mem::take(Path::new().add_lines(pts))
    }

    /// A polyline's outline as a closed shape, to fill (or blur): `half(i)` is half its width at point `i`,
    /// and the ends are butt.
    pub fn ribbon(pts: &[Point], half: impl Fn(usize) -> f64) -> Path {
        let mut path = Path::new();
        path.set_ribbon(pts, half);
        path
    }

    /// Write both edges directly into the finished outline, in opposite directions.
    pub(crate) fn set_ribbon(&mut self, pts: &[Point], half: impl Fn(usize) -> f64) {
        let n = pts.len();
        self.els.resize(2 * n + 1, PathEl::Close);
        self.els[2 * n] = PathEl::Close;
        for i in 0..n {
            let (a, b) = (pts[i.saturating_sub(1)], pts[(i + 1).min(n - 1)]);
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            let scale = half(i) / (dx * dx + dy * dy).sqrt().max(1e-9);
            let (nx, ny) = (-dy * scale, dx * scale);
            let left = pt(pts[i].x + nx, pts[i].y + ny);
            self.els[i] = if i == 0 { PathEl::MoveTo(left) } else { PathEl::LineTo(left) };
            self.els[2 * n - 1 - i] = PathEl::LineTo(pt(pts[i].x - nx, pts[i].y - ny));
        }
    }
    /// A filled ring: fill it with `FillRule::EvenOdd`. `inner` is the inner radius as a fraction of `r`.
    pub fn ring(c: Point, r: f64, inner: f64) -> Path {
        std::mem::take(Path::circle(c, r).add_circle(c, r * inner))
    }

    /// Rough bounds (control points included).
    pub fn bounds(&self) -> Rect {
        let mut min = pt(f64::INFINITY, f64::INFINITY);
        let mut max = pt(f64::NEG_INFINITY, f64::NEG_INFINITY);
        let mut grow = |p: &Point| {
            min.x = min.x.min(p.x);
            min.y = min.y.min(p.y);
            max.x = max.x.max(p.x);
            max.y = max.y.max(p.y);
        };
        for e in &self.els {
            match e {
                PathEl::MoveTo(p) | PathEl::LineTo(p) => grow(p),
                PathEl::QuadTo(c, p) => {
                    grow(c);
                    grow(p)
                }
                PathEl::CubicTo(a, b, p) => {
                    grow(a);
                    grow(b);
                    grow(p)
                }
                PathEl::Close => {}
            }
        }
        if min.x > max.x {
            return Rect::ZERO;
        }
        Rect::new(min.x, min.y, max.x - min.x, max.y - min.y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn affine_round_trip() {
        let t = Affine::rotate(0.7).then(Affine::scale(2.0, 3.0)).then(Affine::translate(5.0, -1.0));
        let p = pt(3.0, 4.0);
        let q = t.invert().unwrap().apply(t.apply(p));
        assert!((q.x - p.x).abs() < 1e-9 && (q.y - p.y).abs() < 1e-9);
    }

    #[test]
    fn rotation_is_clockwise_on_screen() {
        let p = Affine::rotate(std::f64::consts::FRAC_PI_2).apply(pt(1.0, 0.0));
        assert!((p.x).abs() < 1e-9 && (p.y - 1.0).abs() < 1e-9); // +x turns to +y (down)
    }

    #[test]
    fn hsb_primaries() {
        assert_eq!(Color::hsb(0.0, 1.0, 1.0), Color::rgb(1.0, 0.0, 0.0));
        let g = Color::hsb(1.0 / 3.0, 1.0, 1.0);
        assert!((g.g - 1.0).abs() < 1e-9 && g.r.abs() < 1e-9);
    }

    #[test]
    fn stops_sample() {
        let s = even_stops(&[Color::BLACK, Color::WHITE]);
        assert!((Paint::sample(&s, 0.5).r - 0.5).abs() < 1e-9);
    }
}
