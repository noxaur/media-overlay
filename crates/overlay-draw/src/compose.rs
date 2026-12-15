//! Scenes are stacks of layers, back to front. A layer is drawn flat on a `Canvas`, then placed with a
//! 3D transform (SwiftUI's `rotation3DEffect` with perspective, plus offsets and scales).
//!
//! overlay-gpu keeps each layer as a texture and macOS gives each a CALayer, so the tilt is a real
//! perspective transform on the GPU; `FlatCompositor` draws every layer straight onto one canvas,
//! approximating each transform with the affine map that matches it at the layer's centre (for the app
//! icon, which is one picture).

use std::cell::RefCell;
use std::rc::Rc;

use overlay_core::geom::{pt, Point, Rect, Size};
use overlay_core::platform::MenuEntry;

use crate::canvas::{fill, Canvas};
use crate::paint::{Affine, BlendMode, Color, FillRule, Path};

/// A 4×4 transform acting on row vectors `[x y z 1]` (CATransform3D's layout), in scene points (y down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform3D {
    pub m: [[f64; 4]; 4],
}

impl Default for Transform3D {
    fn default() -> Self {
        Transform3D::IDENTITY
    }
}

impl Transform3D {
    pub const IDENTITY: Transform3D =
        Transform3D { m: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]] };

    pub fn translate(x: f64, y: f64, z: f64) -> Transform3D {
        let mut t = Transform3D::IDENTITY;
        t.m[3] = [x, y, z, 1.0];
        t
    }

    pub fn scale(sx: f64, sy: f64) -> Transform3D {
        let mut t = Transform3D::IDENTITY;
        t.m[0][0] = sx;
        t.m[1][1] = sy;
        t
    }

    /// Scale by `s` about `c`.
    pub fn scale_about(c: Point, s: f64) -> Transform3D {
        Transform3D::translate(-c.x, -c.y, 0.0).then(&Transform3D::scale(s, s)).then(&Transform3D::translate(c.x, c.y, 0.0))
    }

    /// Rotation by `angle` about the axis (x, y, z) through the origin (right-handed, as CATransform3DMakeRotation).
    pub fn rotate(angle: f64, x: f64, y: f64, z: f64) -> Transform3D {
        let len = (x * x + y * y + z * z).sqrt();
        if len < 1e-12 || angle.abs() < 1e-12 {
            return Transform3D::IDENTITY;
        }
        let (x, y, z) = (x / len, y / len, z / len);
        let (s, c) = angle.sin_cos();
        let t = 1.0 - c;
        Transform3D {
            m: [
                [t * x * x + c, t * x * y + z * s, t * x * z - y * s, 0.0],
                [t * x * y - z * s, t * y * y + c, t * y * z + x * s, 0.0],
                [t * x * z + y * s, t * y * z - x * s, t * z * z + c, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }

    /// Perspective seen from `distance` points in front of the z = 0 plane.
    pub fn perspective(distance: f64) -> Transform3D {
        let mut t = Transform3D::IDENTITY;
        t.m[2][3] = -1.0 / distance;
        t
    }

    /// SwiftUI's `rotation3DEffect(angle, axis: (x, y, 0), perspective: p)` for a view of `size` centred on `center`.
    /// Calibrated against the app icon rendered by SwiftUI (tilt 9°, -7°): a positive x component of the axis
    /// leans the top edge away, a positive y component leans the right edge away, and SwiftUI's perspective
    /// of 0.45 projects like a camera 168 / (0.45 * 0.778) points away, not 168 / 0.45.
    pub fn swiftui_rotation(angle: f64, axis_x: f64, axis_y: f64, perspective: f64, center: Point, size: Size) -> Transform3D {
        let d = size.width.max(size.height) / (perspective.max(1e-6) * 0.778);
        Transform3D::translate(-center.x, -center.y, 0.0)
            .then(&Transform3D::rotate(angle, axis_x, axis_y, 0.0))
            .then(&Transform3D::perspective(d))
            .then(&Transform3D::translate(center.x, center.y, 0.0))
    }

    /// First `self`, then `then`.
    pub fn then(&self, then: &Transform3D) -> Transform3D {
        let mut out = [[0.0; 4]; 4];
        for (i, row) in out.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                *v = (0..4).map(|k| self.m[i][k] * then.m[k][j]).sum();
            }
        }
        Transform3D { m: out }
    }

    /// Where the scene point `p` (on the z = 0 plane) lands on screen.
    pub fn apply(&self, p: Point) -> Point {
        let m = &self.m;
        let x = p.x * m[0][0] + p.y * m[1][0] + m[3][0];
        let y = p.x * m[0][1] + p.y * m[1][1] + m[3][1];
        let w = p.x * m[0][3] + p.y * m[1][3] + m[3][3];
        let w = if w.abs() < 1e-9 { 1e-9 } else { w };
        pt(x / w, y / w)
    }

    /// The affine map that agrees with this transform at `c` (position and first derivatives).
    pub fn affine_at(&self, c: Point) -> Affine {
        let h = 1.0;
        let o = self.apply(c);
        let px = self.apply(pt(c.x + h, c.y));
        let py = self.apply(pt(c.x, c.y + h));
        let (a, b) = ((px.x - o.x) / h, (px.y - o.y) / h);
        let (cc, d) = ((py.x - o.x) / h, (py.y - o.y) / h);
        // x' = a(x - cx) + c(y - cy) + ox
        Affine { a, b, c: cc, d, tx: o.x - a * c.x - cc * c.y, ty: o.y - b * c.x - d * c.y }
    }

    /// The affine map closest (least squares) to this transform over the disc inscribed in `r`.
    /// Unlike `affine_at` it also catches how perspective makes the near side of a tilted layer bigger, which
    /// shifts the layer's apparent centre; the point at the centre lands slightly off.
    pub fn affine_fit(&self, r: Rect) -> Affine {
        let (c, rad) = (r.center(), r.width.min(r.height) / 2.0);
        // The samples sit symmetrically about the centre, so the normal equations come apart: each of the
        // two axes' slopes is its own ratio, and the offset is the mean.
        let (mut n, mut sxx, mut syy) = (0.0, 0.0, 0.0);
        let (mut sx, mut sy) = ([0.0; 2], [0.0; 2]); // Σx·o and Σy·o for each output axis
        let mut so = [0.0; 2];
        let k = 12;
        for i in 0..=k {
            for j in 0..=k {
                let (x, y) = ((i as f64 / k as f64 * 2.0 - 1.0) * rad, (j as f64 / k as f64 * 2.0 - 1.0) * rad);
                if x.hypot(y) > rad {
                    continue;
                }
                let o = self.apply(pt(c.x + x, c.y + y));
                n += 1.0;
                sxx += x * x;
                syy += y * y;
                for (a, v) in [o.x, o.y].into_iter().enumerate() {
                    sx[a] += x * v;
                    sy[a] += y * v;
                    so[a] += v;
                }
            }
        }
        // x' = a·x + c·y + t about the centre, as absolute coordinates.
        let (a, b, cc, d) = (sx[0] / sxx, sx[1] / sxx, sy[0] / syy, sy[1] / syy);
        Affine { a, b, c: cc, d, tx: so[0] / n - a * c.x - cc * c.y, ty: so[1] / n - b * c.x - d * c.y }
    }

    /// Exactly a 2D affine map (no perspective, nothing out of plane).
    pub fn as_affine(&self) -> Option<Affine> {
        let m = &self.m;
        let flat = m[0][3].abs() < 1e-12 && m[1][3].abs() < 1e-12 && (m[3][3] - 1.0).abs() < 1e-12;
        flat.then(|| Affine { a: m[0][0], b: m[0][1], c: m[1][0], d: m[1][1], tx: m[3][0], ty: m[3][1] })
    }
}

/// One layer of a scene.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerSpec {
    /// Stable name, so a compositor can keep a native layer per id across frames.
    pub id: &'static str,
    /// The part of the scene the layer's drawing covers, in scene points. Drawing outside is clipped.
    pub bounds: Rect,
    /// Places the drawn layer in the scene.
    pub transform: Transform3D,
    pub opacity: f64,
    /// When `Some` and equal to last frame's, the compositor may reuse last frame's drawing.
    pub content_key: Option<u64>,
}

impl LayerSpec {
    pub fn new(id: &'static str, bounds: Rect) -> LayerSpec {
        LayerSpec { id, bounds, transform: Transform3D::IDENTITY, opacity: 1.0, content_key: None }
    }
    pub fn transform(mut self, t: Transform3D) -> LayerSpec {
        self.transform = t;
        self
    }
    pub fn opacity(mut self, o: f64) -> LayerSpec {
        self.opacity = o;
        self
    }
    pub fn key(mut self, k: u64) -> LayerSpec {
        self.content_key = Some(k);
        self
    }
}

/// Indexed solids with an orthographic texture painted in scene coordinates.
/// The first little-endian u32 counts vertices (i16 x, y, z, material), followed
/// by u16 triangle indices. Coordinates are hundredths of a model unit.
pub trait MeshCompositor: Compositor {
    fn mesh_layer(&mut self, spec: &LayerSpec, geometry: &'static [u8], origin: Point, unit: f64, paint: &mut dyn FnMut(&mut dyn Canvas));
}

/// Receives a scene's layers, back to front, once per frame. Layers left out of a frame are hidden.
pub trait Compositor {
    /// Native layer hosts and flat canvases use the scene's planar fallback.
    fn meshes(&mut self) -> Option<&mut dyn MeshCompositor> {
        None
    }

    /// `draw` paints the layer in scene coordinates (not relative to `bounds`).
    fn layer(&mut self, spec: &LayerSpec, draw: &mut dyn FnMut(&mut dyn Canvas));

    /// A steadily turning plane. The regular transform includes the current
    /// rotation, so renderers without a separate animation clock draw it directly.
    fn spinning_layer(&mut self, spec: &LayerSpec, _pose: Transform3D, _angle: f64, _speed: f64, draw: &mut dyn FnMut(&mut dyn Canvas)) {
        self.layer(spec, draw);
    }

    /// A layer that is nothing but solid shapes, filled in order (non-zero winding), in scene coordinates.
    /// Core Animation fills outlines itself, so a compositor built on it can hand them over instead of
    /// drawing pixels and uploading them every frame; the default draws them like any other layer.
    fn shapes(&mut self, spec: &LayerSpec, shapes: &[(Path, Color)]) {
        self.layer(spec, &mut |c| {
            for (path, color) in shapes {
                fill(c, path, *color);
            }
        });
    }
}

/// Composites every layer straight onto one canvas.
pub struct FlatCompositor<'a> {
    pub canvas: &'a mut dyn Canvas,
    /// The last layer's transform and the affine map it was flattened to.
    last: Option<(Transform3D, Affine)>,
}

impl<'a> FlatCompositor<'a> {
    pub fn new(canvas: &'a mut dyn Canvas) -> FlatCompositor<'a> {
        FlatCompositor { canvas, last: None }
    }
}

impl Compositor for FlatCompositor<'_> {
    fn layer(&mut self, spec: &LayerSpec, draw: &mut dyn FnMut(&mut dyn Canvas)) {
        if spec.opacity <= 0.001 || spec.bounds.width <= 0.0 || spec.bounds.height <= 0.0 {
            return;
        }
        let c: &mut dyn Canvas = &mut *self.canvas;
        c.save();
        // A perspective is flattened around the layer's centre. Consecutive layers with the same transform
        // are parts of one rigid thing (the deck's body and its motor cap), so they share one flattening;
        // flattened around their own centres they would drift apart as it tilts.
        let t = match (spec.transform.as_affine(), self.last) {
            (Some(t), _) => t,
            (None, Some((last, t))) if last == spec.transform => t,
            (None, _) => spec.transform.affine_at(spec.bounds.center()),
        };
        self.last = Some((spec.transform, t));
        c.concat(t);
        c.clip(&Path::rect(spec.bounds), FillRule::NonZero);
        let grouped = spec.opacity < 0.999;
        if grouped {
            c.begin_layer_in(spec.opacity, BlendMode::Normal, spec.bounds);
        }
        draw(c);
        if grouped {
            c.end_layer();
        }
        c.restore();
    }
}

// MARK: interactive views

/// Pointer input for a `View`, in its own coordinates (points, origin top left, y down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ViewEvent {
    Down(Point),
    Drag(Point),
    Up(Point),
    /// The host lost the gesture. Release without activating or committing a scrub.
    Cancel,
    /// The pointer moved without a button held, or left (None).
    Hover(Option<Point>),
}

/// What a view wants after an event.
#[derive(Default)]
pub struct Response {
    /// Hide the host window, keeping the view for the next show.
    pub close: bool,
    /// Fit the host to a changed content size.
    pub resize: Option<Size>,
    /// Draw again (beyond the regular frame tick).
    pub redraw: bool,
    /// Show these rows as a native menu at this point in the view.
    pub menu: Option<(Vec<MenuEntry>, Point)>,
    /// Show the record's own context menu (`OverlayInputHandler::context_menu`) at this point in the view.
    pub context_menu_at: Option<Point>,
}

impl Response {
    pub fn redraw() -> Response {
        Response { redraw: true, ..Response::default() }
    }
}

/// A drawn, clickable panel (the menu bar card, the settings page), hosted by a native window per platform.
pub trait View {
    fn size(&self) -> Size;
    fn draw(&mut self, canvas: &mut dyn Canvas, dark: bool);
    fn event(&mut self, e: ViewEvent) -> Response;
}

/// What a native host (an NSView, a GTK widget, a tray icon) draws and how it reacts. Takes `&self`:
/// implementors keep their state in cells, because a redraw can arrive while an event is being handled.
pub trait ViewContent {
    fn size(&self) -> Size;
    fn draw(&self, canvas: &mut dyn Canvas, dark: bool);
    fn event(&self, _e: ViewEvent) -> Response {
        Response::default()
    }
}

pub type ContentRef = Rc<dyn ViewContent>;

/// Hosts any `View` as content.
pub struct ViewOf<V: View>(pub RefCell<V>);

impl<V: View> ViewOf<V> {
    pub fn new(v: V) -> Rc<ViewOf<V>> {
        Rc::new(ViewOf(RefCell::new(v)))
    }
}

impl<V: View> ViewContent for ViewOf<V> {
    fn size(&self) -> Size {
        self.0.borrow().size()
    }
    fn draw(&self, canvas: &mut dyn Canvas, dark: bool) {
        // Skipped (not panicked) when a draw arrives from inside an event.
        if let Ok(mut v) = self.0.try_borrow_mut() {
            v.draw(canvas, dark)
        }
    }
    fn event(&self, e: ViewEvent) -> Response {
        self.0.try_borrow_mut().map(|mut v| v.event(e)).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_about_z_matches_affine() {
        let t = Transform3D::rotate(0.5, 0.0, 0.0, 1.0);
        let a = t.as_affine().unwrap();
        let p = pt(3.0, 1.0);
        let (q, r) = (t.apply(p), Affine::rotate(0.5).apply(p));
        assert!((q.x - r.x).abs() < 1e-9 && (q.y - r.y).abs() < 1e-9);
        assert!((a.apply(p).x - r.x).abs() < 1e-9);
    }

    #[test]
    fn tilt_foreshortens_across_the_axis() {
        // Turning about the vertical axis squeezes width, not height.
        let c = pt(100.0, 100.0);
        let t = Transform3D::swiftui_rotation(0.5, 0.0, 1.0, 0.45, c, Size::new(168.0, 168.0));
        let a = t.affine_at(c);
        assert!(a.a < 0.95 && a.a > 0.8, "{a:?}");
        assert!((a.d - 1.0).abs() < 0.1);
        let o = t.apply(c);
        assert!((o.x - c.x).abs() < 1e-9 && (o.y - c.y).abs() < 1e-9);
    }
}
