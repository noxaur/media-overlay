//! `Compositor` for Core Animation: one CALayer per `LayerSpec.id`, its contents a CGImage drawn at the
//! backing scale, placed with a real CATransform3D so the tilt keeps its perspective on the GPU. Layers of
//! plain shapes are handed over as outlines (CAShapeLayer), with no pixels drawn or uploaded.

use std::collections::HashMap;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGColor, CGImage, CGMutablePath};
use objc2_foundation::{ns_string, NSNumber};
use objc2_quartz_core::{
    kCAMediaTimingFunctionLinear, CABasicAnimation, CACurrentMediaTime, CALayer, CAMediaTiming,
    CAMediaTimingFunction, CAShapeLayer, CATransaction, CATransform3D,
};
use overlay_core::geom::Rect;
use overlay_draw::{Canvas, Color, Compositor, LayerSpec, Path, PathEl, Transform3D};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Spin {
    start: f64,
    angle: f64,
    speed: f64,
}

impl Spin {
    fn follows(self, next: Self) -> bool {
        let expected = self.angle + (next.start - self.start) * self.speed;
        // Re-anchor after a sleep or a long skipped frame. Display-link
        // scheduling jitter within a frame should not restart the animation.
        self.speed == next.speed && (next.angle - expected).abs() <= self.speed.abs() / 60.
    }

    fn install(self, layer: &CALayer) {
        let turn = CABasicAnimation::animationWithKeyPath(Some(ns_string!("transform.rotation.z")));
        let angle = -self.angle.rem_euclid(std::f64::consts::TAU);
        // SAFETY: rotation.z takes NSNumber values, and the timing function is a system constant.
        unsafe {
            turn.setFromValue(Some(&NSNumber::new_f64(angle)));
            turn.setToValue(Some(&NSNumber::new_f64(angle - std::f64::consts::TAU)));
            turn.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(
                kCAMediaTimingFunctionLinear,
            )));
        }
        turn.setBeginTime(self.start);
        turn.setDuration(std::f64::consts::TAU / self.speed);
        turn.setRepeatCount(f32::INFINITY);
        layer.addAnimation_forKey(&turn, Some(ns_string!("disc-spin")));
    }
}

struct Entry {
    /// A flat, full-size holder for `layer`. Core Animation treats sibling layers with 3D transforms as one
    /// 3D scene, sorted by depth and cut where they cross. The record's layers all lie in one plane, but
    /// turned ones (spin · pose) and still ones (pose) differ by rounding, so they crossed along a line
    /// through the centre: the vinyl's coat over the print on one side, under it on the other. A plain layer
    /// flattens what it holds into its own plane, so each tilted layer is flattened alone (its perspective
    /// intact), and the holders, all flat, simply stack in draw order.
    holder: Retained<CALayer>,
    layer: Retained<CALayer>,
    /// For a layer of shapes: one shape layer per shape, inside `layer`.
    shapes: Vec<Retained<CAShapeLayer>>,
    points: Vec<CGPoint>,
    key: Option<u64>,
    /// Size and scale the current contents were drawn for.
    drawn_for: (f64, f64, f64),
    seen: bool,
    spin: Option<Spin>,
}

pub struct LayerCompositor {
    /// Scene space is y down, so the container is geometry-flipped: sublayers are placed from its top left.
    pub root: Retained<CALayer>,
    entries: HashMap<&'static str, Entry>,
    /// Layer order of the frame being built, back to front, and of the last frame that was stacked.
    order: Vec<&'static str>,
    stacked: Vec<&'static str>,
    scale: f64,
    solids: crate::solids::Solids,
    live: bool,
    frame_time: f64,
    spin: Option<Spin>,
}

fn scene_bounds() -> CGRect {
    let size = overlay_core::platform::window_size();
    CGRect::new(CGPoint::ZERO, CGSize::new(size.width, size.height))
}
impl LayerCompositor {
    pub fn new(root: Retained<CALayer>) -> LayerCompositor {
        root.setGeometryFlipped(true);
        LayerCompositor {
            root,
            entries: HashMap::new(),
            order: Vec::new(),
            stacked: Vec::new(),
            scale: 2.0,
            solids: Default::default(),
            live: true,
            frame_time: 0.,
            spin: None,
        }
    }

    /// Draws one frame: `f` hands layers to the compositor, then whatever it left out is hidden.
    pub fn clear(&mut self) {
        for e in self.entries.values() {
            e.holder.removeFromSuperlayer();
        }
        self.solids = Default::default();
        self.spin = None;
        self.entries.clear();
        self.stacked.clear();
    }
    pub fn frame(&mut self, scale: f64, zoom: f64, f: impl FnOnce(&mut dyn Compositor)) {
        thread_local! { static STATS:bool=std::env::var_os("MO_FRAME_STATS").is_some(); }
        if STATS.with(|v| *v) {
            let now = std::time::Instant::now();
            thread_local! { static RATE:std::cell::Cell<(std::time::Instant,u64)>=std::cell::Cell::new((std::time::Instant::now(),0)); }
            RATE.with(|rate| {
                let (at, n) = rate.get();
                if now.duration_since(at).as_secs_f64() >= 2. {
                    eprintln!(
                        "Native frames {:.2}/s",
                        n as f64 / now.duration_since(at).as_secs_f64()
                    );
                    rate.set((now, 1));
                } else {
                    rate.set((at, n + 1));
                }
            });
        }
        self.frame_time = CACurrentMediaTime();
        self.scale = scale * zoom;
        self.solids.begin(self.scale);

        self.order.clear();
        for e in self.entries.values_mut() {
            e.seen = false;
        }
        // Implicit animations would make every property change glide.
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        // The host scales around its centre. Translate each holder to centre the logical scene.
        self.root
            .setSublayerTransform(ca_transform(&Transform3D::scale(zoom, zoom)));
        let bounds = self.root.bounds();
        let scene = scene_bounds();
        f(self);
        for e in self.entries.values_mut() {
            if e.seen {
                let offset = CGPoint::new(
                    (bounds.size.width - scene.size.width) * 0.5,
                    (bounds.size.height - scene.size.height) * 0.5,
                );
                e.holder.setFrame(CGRect::new(offset, scene.size));
            } else {
                e.stop_spin();
                e.holder.setHidden(true);
            }
        }
        if !self.entries.values().any(|entry| entry.spin.is_some()) {
            self.spin = None;
        }
        // Stack by draw order. zPosition would move layers in depth and change how the tilt projects.
        if self.stacked != self.order {
            for id in &self.order {
                let l = &self.entries[id].holder;
                l.removeFromSuperlayer();
                self.root.addSublayer(l);
            }
            self.stacked = self.order.clone();
        }
        CATransaction::commit();
    }
}

impl LayerCompositor {
    /// The native layer for `spec`, made on first use and marked as part of this frame; `None` when there is
    /// nothing to show.
    fn entry(&mut self, spec: &LayerSpec) -> Option<&mut Entry> {
        let b = spec.bounds;
        if spec.opacity <= 0.001 || b.width <= 0.0 || b.height <= 0.0 {
            return None;
        }
        let scale = self.scale;
        self.order.push(spec.id);
        let entry = self.entries.entry(spec.id).or_insert_with(|| {
            let layer = CALayer::new();
            layer.setAnchorPoint(CGPoint::new(0.5, 0.5));
            layer.setContentsScale(scale);
            // Edges of a tilted layer are smoothed instead of crawling.
            layer.setEdgeAntialiasingMask(objc2_quartz_core::CAEdgeAntialiasingMask::all());
            let holder = CALayer::new();
            holder.addSublayer(&layer);
            self.root.addSublayer(&holder);
            Entry {
                holder,
                layer,
                shapes: Vec::new(),
                points: Vec::new(),
                key: None,
                drawn_for: (0.0, 0.0, 0.0),
                seen: false,
                spin: None,
            }
        });
        entry.seen = true;
        Some(entry)
    }
}

use overlay_draw::compose::MeshCompositor;
impl MeshCompositor for LayerCompositor {
    fn mesh_layer(
        &mut self,
        s: &LayerSpec,
        g: &'static [u8],
        origin: overlay_core::geom::Point,
        unit: f64,
        paint: &mut dyn FnMut(&mut dyn Canvas),
    ) {
        let scale = self.scale;
        let Some(projected) = self.solids.project(s, g, origin, unit, scale, paint) else {
            return;
        };
        let root = scene_bounds();
        let Some(entry) = self.entry(s) else { return };
        entry.holder.setHidden(false);
        let crate::solids::Projection::Draw(img, b) = projected else {
            return;
        };
        let layer = &entry.layer;
        crate::draw::set_contents(layer, img, b);
        layer.setContentsScale(scale);
        layer.setTransform(ca_transform(&Transform3D::IDENTITY));
        layer.setFrame(CGRect::new(
            CGPoint::new(b.x, root.size.height - b.y - b.height),
            CGSize::new(b.width, b.height),
        ));
        layer.setOpacity(s.opacity as f32);
    }
}
impl Entry {
    fn stop_spin(&mut self) {
        if self.spin.take().is_some() {
            self.layer.removeAnimationForKey(ns_string!("disc-spin"));
            self.layer.setAnchorPoint(CGPoint::new(0.5, 0.5));
            self.holder
                .setSublayerTransform(ca_transform(&Transform3D::IDENTITY));
        }
    }
}

impl Compositor for LayerCompositor {
    fn meshes(&mut self) -> Option<&mut dyn MeshCompositor> {
        Some(self)
    }

    fn layer(&mut self, spec: &LayerSpec, draw: &mut dyn FnMut(&mut dyn Canvas)) {
        self.paint(spec, draw, None);
    }

    fn spinning_layer(
        &mut self,
        spec: &LayerSpec,
        pose: Transform3D,
        angle: f64,
        speed: f64,
        draw: &mut dyn FnMut(&mut dyn Canvas),
    ) {
        if !self.live || speed <= 0. {
            return self.layer(spec, draw);
        }
        let next = Spin {
            start: self.frame_time,
            angle,
            speed,
        };
        let spin = self.spin.filter(|s| s.follows(next)).unwrap_or(next);
        self.spin = Some(spin);
        self.paint(spec, draw, Some((spin, pose)));
    }

    fn shapes(&mut self, spec: &LayerSpec, shapes: &[(Path, Color)]) {
        let (b, scale, root) = (drawn_box(spec.bounds), self.scale, scene_bounds());
        let Some(entry) = self.entry(spec) else {
            return;
        };
        if entry.key.is_some() || entry.drawn_for != (0.0, 0.0, 0.0) {
            unsafe { entry.layer.setContents(None) };
            (entry.key, entry.drawn_for) = (None, (0.0, 0.0, 0.0));
        }
        while entry.shapes.len() < shapes.len() {
            let s = CAShapeLayer::new();
            s.setContentsScale(scale);
            entry.layer.addSublayer(&s);
            entry.shapes.push(s);
        }
        let frame = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(b.width, b.height));
        for (i, s) in entry.shapes.iter().enumerate() {
            let Some((path, color)) = shapes.get(i) else {
                s.setHidden(true);
                continue;
            };
            s.setHidden(false);
            s.setFrame(frame);
            s.setContentsScale(scale);
            s.setPath(Some(&cg_path(path, b, &mut entry.points)));
            s.setFillColor(Some(&CGColor::new_srgb(color.r, color.g, color.b, color.a)));
        }
        place(entry, spec, root);
    }
}

impl LayerCompositor {
    fn paint(
        &mut self,
        spec: &LayerSpec,
        draw: &mut dyn FnMut(&mut dyn Canvas),
        motion: Option<(Spin, Transform3D)>,
    ) {
        let (b, scale, root) = (
            spec.bounds,
            self.scale * if spec.content_key.is_some() { 1.5 } else { 1. },
            scene_bounds(),
        );
        let Some(entry) = self.entry(spec) else {
            return;
        };
        // A layer that held shapes before shows pixels now.
        for s in entry.shapes.drain(..) {
            s.removeFromSuperlayer();
        }
        let drawn_for = (b.width, b.height, scale);
        let reuse = spec.content_key.is_some()
            && entry.key == spec.content_key
            && entry.drawn_for == drawn_for;
        if !reuse {
            let t0 = std::time::Instant::now();
            let image: CFRetained<CGImage> = crate::draw::layer_image(b, scale, draw);
            layer_stats(spec.id, t0.elapsed(), b, scale);
            // SAFETY: a CGImage is a valid CALayer contents object (CF types are toll-free bridged).
            let obj: &AnyObject = unsafe { &*(&*image as *const CGImage as *const AnyObject) };
            unsafe { entry.layer.setContents(Some(obj)) };
            entry.layer.setContentsScale(scale);
            entry.key = spec.content_key;
            entry.drawn_for = drawn_for;
        }
        if let Some((spin, pose)) = motion {
            // The flat holder supplies perspective to its child. The child can
            // rotate about the spindle without flattening or rotating the light.
            let center = spec.bounds.center();
            let h = root.size.height;
            let b = drawn_box(spec.bounds);
            if entry.spin != Some(spin)
                || !reuse
                || entry.layer.position() != CGPoint::new(center.x, h - center.y)
            {
                let layer = &entry.layer;
                layer.setBounds(CGRect::new(CGPoint::ZERO, CGSize::new(b.width, b.height)));
                layer.setAnchorPoint(CGPoint::new(
                    (center.x - b.x) / b.width,
                    1. - (center.y - b.y) / b.height,
                ));
                layer.setPosition(CGPoint::new(center.x, h - center.y));
                layer.setTransform(ca_transform(&Transform3D::IDENTITY));
                spin.install(layer);
                entry.spin = Some(spin);
            }
            entry.holder.setHidden(false);
            entry.layer.setOpacity(spec.opacity as f32);
            entry.holder.setSublayerTransform(centered_transform(
                pose,
                root.size.width / 2.,
                h / 2.,
            ));
        } else {
            entry.stop_spin();
            place(entry, spec, root);
        }
    }
}

/// `path` (scene points, y down) in a layer showing `bounds`: from its corner, y up like the layer itself.
fn cg_path(path: &Path, bounds: Rect, points: &mut Vec<CGPoint>) -> CFRetained<CGMutablePath> {
    let cg = CGMutablePath::new();
    let at = |p: overlay_core::geom::Point| (p.x - bounds.x, bounds.height - (p.y - bounds.y));
    let null = std::ptr::null();
    // A ribbon is a single closed polygon. Submit its vertices in one call.
    if let [PathEl::MoveTo(first), lines @ .., PathEl::Close] = &path.els[..] {
        let point = |p| {
            let (x, y) = at(p);
            CGPoint::new(x, y)
        };
        points.clear();
        points.push(point(*first));
        for el in lines {
            let PathEl::LineTo(p) = el else { break };
            points.push(point(*p));
        }
        if points.len() == lines.len() + 1 && !lines.is_empty() {
            // SAFETY: Core Graphics copies the initialized points during this call.
            unsafe {
                CGMutablePath::add_lines(Some(&cg), null, points.as_ptr(), points.len());
                CGMutablePath::close_subpath(Some(&cg));
            }
            return cg;
        }
    }
    for el in &path.els {
        // SAFETY: a null transform is allowed and means none.
        unsafe {
            match *el {
                PathEl::MoveTo(p) => {
                    let (x, y) = at(p);
                    CGMutablePath::move_to_point(Some(&cg), null, x, y);
                }
                PathEl::LineTo(p) => {
                    let (x, y) = at(p);
                    CGMutablePath::add_line_to_point(Some(&cg), null, x, y);
                }
                PathEl::QuadTo(c, p) => {
                    let ((cx, cy), (x, y)) = (at(c), at(p));
                    CGMutablePath::add_quad_curve_to_point(Some(&cg), null, cx, cy, x, y);
                }
                PathEl::CubicTo(c1, c2, p) => {
                    let ((ax, ay), (bx, by), (x, y)) = (at(c1), at(c2), at(p));
                    CGMutablePath::add_curve_to_point(Some(&cg), null, ax, ay, bx, by, x, y);
                }
                PathEl::Close => CGMutablePath::close_subpath(Some(&cg)),
            }
        }
    }
    cg
}

/// What a layer's drawing covers: its bounds from their corner, rounded up to whole points as the canvas
/// for its pixels is. The layer is given exactly this size, so its pixels are shown 1:1, not squeezed into
/// the unrounded bounds (which would move the middle of a turning label off the spindle).
fn drawn_box(b: Rect) -> Rect {
    Rect::new(b.x, b.y, b.width.ceil().max(1.0), b.height.ceil().max(1.0))
}

/// Places `entry`'s layer where `spec` puts it, as big as its drawing.
fn place(entry: &mut Entry, spec: &LayerSpec, root: CGRect) {
    let b = drawn_box(spec.bounds);
    // The layer's own bounds are its size; it turns about its centre `c`, which sits at `c` in the scene.
    // M = translate(c) · T · translate(-c) makes position + M(d) land where T(c + d) does, exactly,
    // perspective included (CA adds the position after the divide).
    let c = b.center();
    let height = root.size.height;
    // The holder covers the root exactly, so the layer is placed in it as it was in the root.
    entry.holder.setHidden(false);
    let l = &entry.layer;
    l.setBounds(CGRect::new(
        CGPoint::new(0.0, 0.0),
        CGSize::new(b.width, b.height),
    ));
    l.setPosition(CGPoint::new(c.x, height - c.y));
    l.setOpacity(spec.opacity as f32);
    l.setTransform(centered_transform(spec.transform, c.x, c.y));
}

fn centered_transform(pose: Transform3D, x: f64, y: f64) -> CATransform3D {
    let m = Transform3D::translate(x, y, 0.0)
        .then(&pose)
        .then(&Transform3D::translate(-x, -y, 0.0));
    // The window's own layer is flipped too, so ours ends up y-up after all (the two flips cancel; it only
    // showed once a layer sat above or below the window's middle). Scene space is y-down: positions are
    // mirrored about the height, and each transform is taken through the same mirror (F·M·F), so a tilt,
    // a bob or a turn goes the way the scene means. The contents themselves already show upright.
    let flip = Transform3D::scale(1.0, -1.0);
    let m = flip.then(&m).then(&flip);
    ca_transform(&m)
}

fn ca_transform(t: &Transform3D) -> CATransform3D {
    let m = &t.m;
    CATransform3D {
        m11: m[0][0],
        m12: m[0][1],
        m13: m[0][2],
        m14: m[0][3],
        m21: m[1][0],
        m22: m[1][1],
        m23: m[1][2],
        m24: m[1][3],
        m31: m[2][0],
        m32: m[2][1],
        m33: m[2][2],
        m34: m[2][3],
        m41: m[3][0],
        m42: m[3][1],
        m43: m[3][2],
        m44: m[3][3],
    }
}

/// With `MO_FRAME_STATS` set: how long each layer takes to draw, and how big it is, every two seconds.
fn layer_stats(
    id: &'static str,
    took: std::time::Duration,
    b: overlay_core::geom::Rect,
    scale: f64,
) {
    use std::cell::RefCell;
    /// Since when, and per layer: redraws, milliseconds spent, and its size.
    type Seen = (
        Option<std::time::Instant>,
        HashMap<&'static str, (u32, f64, String)>,
    );
    thread_local! {
        static ON: bool = std::env::var_os("MO_FRAME_STATS").is_some();
        static SEEN: RefCell<Seen> = RefCell::new((None, HashMap::new()));
    }
    if !ON.with(|on| *on) {
        return;
    }
    SEEN.with(|s| {
        let mut s = s.borrow_mut();
        let start = *s.0.get_or_insert_with(std::time::Instant::now);
        let e = s.1.entry(id).or_insert((0, 0.0, String::new()));
        e.0 += 1;
        e.1 += took.as_secs_f64() * 1000.0;
        e.2 = format!("{:.0}x{:.0}px", b.width * scale, b.height * scale);
        if start.elapsed().as_secs_f64() >= 2.0 {
            let span = start.elapsed().as_secs_f64();
            let mut line = String::new();
            for (id, (n, ms, size)) in s.1.iter() {
                line += &format!(
                    "  {id}: {:.0}/s {:.2} ms ({size})",
                    *n as f64 / span,
                    ms / *n as f64
                );
            }
            eprintln!("layers{line}");
            s.0 = Some(std::time::Instant::now());
            s.1.clear();
        }
    });
}

pub fn snapshot(model: &overlay_core::Model, scale: f64) -> overlay_draw::Image {
    use objc2_core_graphics::{kCGColorSpaceSRGB, CGColorSpace, CGContext, CGImageAlphaInfo};
    use std::ptr::NonNull;
    extern "C" {
        fn CGBitmapContextCreate(
            data: *mut u8,
            width: usize,
            height: usize,
            bits: usize,
            row: usize,
            space: *const CGColorSpace,
            info: u32,
        ) -> *mut CGContext;
    }
    let size = overlay_core::platform::window_size();
    let root = CALayer::new();
    root.setFrame(scene_bounds());
    let mut layers = LayerCompositor::new(root);
    layers.live = false;
    layers.root.setGeometryFlipped(false);
    layers.frame(scale, 1., |comp| {
        overlay_draw::scene::draw_overlay(model, comp, size)
    });
    let w = (size.width * scale).ceil() as usize;
    let h = (size.height * scale).ceil() as usize;
    let mut data = vec![0u8; w * h * 4];
    // SAFETY: The context has one RGBA byte quartet per pixel and is released before data moves.
    unsafe {
        let space = CGColorSpace::with_name(Some(kCGColorSpaceSRGB)).unwrap();
        let ctx = CFRetained::from_raw(
            NonNull::new(CGBitmapContextCreate(
                data.as_mut_ptr(),
                w,
                h,
                8,
                w * 4,
                &*space,
                CGImageAlphaInfo::PremultipliedLast.0,
            ))
            .unwrap(),
        );
        CGContext::scale_ctm(Some(&ctx), scale, scale);
        layers.root.renderInContext(&ctx);
    }
    overlay_draw::Image::from_premultiplied(w as u32, h as u32, data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_jitter_keeps_phase_but_seek_and_clock_discontinuities_reset_it() {
        let spin = Spin {
            start: 1.,
            angle: 3.,
            speed: overlay_core::Deck::OMEGA,
        };
        let next = Spin {
            start: 6.,
            angle: 3. + std::f64::consts::TAU,
            ..spin
        };
        assert!(spin.follows(Spin {
            start: 6.002,
            ..next
        }));
        assert!(!spin.follows(Spin {
            angle: next.angle - 0.4,
            ..next
        }));
        assert!(!spin.follows(Spin { start: 7., ..next }));
    }

    #[test]
    fn rotating_layers_share_time_and_return_to_model_on_grab_or_hide() {
        let root = CALayer::new();
        root.setFrame(scene_bounds());
        let mut layers = LayerCompositor::new(root);
        let spec = |id| LayerSpec::new(id, Rect::new(22., 21., 16.3, 16.3)).key(1);
        let speed = overlay_core::Deck::OMEGA;
        let draw = |layers: &mut LayerCompositor, pose| {
            layers.frame(2., 1., |comp| {
                for id in ["print", "label"] {
                    comp.spinning_layer(&spec(id), pose, 1.2, speed, &mut |_| {});
                }
            });
        };
        draw(&mut layers, Transform3D::IDENTITY);
        let pose = Transform3D::rotate(0.3, 1., 0., 0.).then(&Transform3D::perspective(450.));
        draw(&mut layers, pose);
        let epoch = layers.spin.unwrap();
        for entry in layers.entries.values() {
            // SAFETY: the key identifies the basic animation installed on this layer.
            let animation =
                unsafe { entry.layer.animationForKey(ns_string!("disc-spin")) }.unwrap();
            assert_eq!(animation.beginTime(), epoch.start);
            assert_eq!(animation.duration(), 5.);
        }
        layers.frame(2., 1., |comp| {
            comp.layer(&spec("label").transform(pose), &mut |_| {})
        });
        assert!(layers.spin.is_none());
        for entry in layers.entries.values() {
            assert!(entry.spin.is_none());
            assert_eq!(entry.layer.anchorPoint(), CGPoint::new(0.5, 0.5));
            assert!(unsafe { entry.layer.animationForKey(ns_string!("disc-spin")) }.is_none());
        }
        assert!(layers.entries["print"].holder.isHidden());
        layers.live = false;
        draw(&mut layers, pose);
        assert!(layers.spin.is_none());
    }
}
