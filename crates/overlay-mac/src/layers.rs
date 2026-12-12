//! The scene on Core Animation: one CALayer per `LayerSpec.id`, placed with a real CATransform3D so the
//! tilt keeps its perspective. Turning and tilting a layer only moves the CALayer, which draws nothing.
//!
//! Its contents are drawn by overlay-gpu at the backing scale (only the layers that changed, in one batch
//! with the views; see `draw`) and arrive when the GPU has finished, a frame or so later, through `show`.
//! Until then a layer keeps its old picture, placed by the bounds that picture was drawn for and the
//! frame's own transform, so it is never stretched to bounds it wasn't drawn for.

use std::collections::HashMap;

use objc2::rc::Retained;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_quartz_core::{CALayer, CATransaction, CATransform3D};
use overlay_core::geom::Rect;
use overlay_draw::{Compositor, LayerSpec, Transform3D};
use overlay_gpu::DrawnLayer;

struct Entry {
    /// A flat, full-size holder for `layer`. Core Animation treats sibling layers with 3D transforms as one
    /// 3D scene, sorted by depth and cut where they cross. The record's layers all lie in one plane, but
    /// turned ones (spin · pose) and still ones (pose) differ by rounding, so they crossed along a line
    /// through the centre: the vinyl's coat over the print on one side, under it on the other. A plain layer
    /// flattens what it holds into its own plane, so each tilted layer is flattened alone (its perspective
    /// intact), and the holders, all flat, simply stack in draw order.
    holder: Retained<CALayer>,
    layer: Retained<CALayer>,
    /// The bounds the picture it shows was drawn for (None until it has one).
    content: Option<Rect>,
    /// How it was last placed.
    spec: LayerSpec,
    /// What the native layer was last set to (its size, transform and opacity), so an unchanged one isn't set again.
    placed: Option<(Rect, Transform3D, f64)>,
    seen: bool,
    hidden: bool,
}

pub struct LayerCompositor {
    /// Scene space is y down, so the container is geometry-flipped: sublayers are placed from its top left.
    pub root: Retained<CALayer>,
    entries: HashMap<&'static str, Entry>,
    /// Layer order of the frame being built, back to front, and of the last frame that was stacked.
    order: Vec<&'static str>,
    stacked: Vec<&'static str>,
}

impl LayerCompositor {
    pub fn new(root: Retained<CALayer>) -> LayerCompositor {
        root.setGeometryFlipped(true);
        LayerCompositor { root, entries: HashMap::new(), order: Vec::new(), stacked: Vec::new() }
    }

    /// Draws one frame: `f` hands layers to the renderer, which draws the ones that changed without waiting;
    /// every one is placed, and whatever `f` left out is hidden. When the GPU can't draw, the frame is skipped.
    pub fn frame(&mut self, scale: f64, zoom: f64, f: impl FnOnce(&mut dyn Compositor)) {
        let Some((visible, drawn)) = crate::draw::frame(scale * zoom, f) else { return };
        self.order.clear();
        for e in self.entries.values_mut() {
            e.seen = false;
        }
        let root = self.root.bounds();
        // Implicit animations would make every property change glide.
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        for mut spec in visible {
            spec.transform = spec.transform.then(&Transform3D::scale(zoom, zoom));
            let entry = self.entry(&spec);
            if entry.holder.frame() != root {
                entry.holder.setFrame(root);
                entry.placed = None;
            }
            entry.spec = spec;
            place(entry, root);
        }
        for e in self.entries.values_mut().filter(|e| !e.seen && !e.hidden) {
            e.holder.setHidden(true);
            e.hidden = true;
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
        self.show_now(drawn);
        CATransaction::commit();
    }

    /// Pictures the GPU finished: each layer shows its own, placed by the bounds it was drawn for.
    pub fn show(&mut self, drawn: Vec<DrawnLayer>) {
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        self.show_now(drawn);
        CATransaction::commit();
    }

    fn show_now(&mut self, drawn: Vec<DrawnLayer>) {
        let root = self.root.bounds();
        for d in drawn {
            // A layer that is gone by now doesn't need its picture.
            let (Some(entry), Some(img)) = (self.entries.get_mut(d.spec.id), d.image) else { continue };
            crate::draw::set_contents(&entry.layer, img, d.spec.bounds);
            entry.content = Some(d.spec.bounds);
            if entry.seen || !entry.hidden {
                place(entry, root);
            }
        }
    }
}

impl LayerCompositor {
    /// The native layer for `spec`, made on first use and marked as part of this frame.
    fn entry(&mut self, spec: &LayerSpec) -> &mut Entry {
        self.order.push(spec.id);
        let entry = self.entries.entry(spec.id).or_insert_with(|| {
            let layer = CALayer::new();
            layer.setAnchorPoint(CGPoint::new(0.5, 0.5));
            // Edges of a tilted layer are smoothed instead of crawling.
            layer.setEdgeAntialiasingMask(objc2_quartz_core::CAEdgeAntialiasingMask::all());
            let holder = CALayer::new();
            // The holder covers the root exactly, so a layer is placed in it as it would be in the root.
            holder.setFrame(self.root.bounds());
            holder.addSublayer(&layer);
            self.root.addSublayer(&holder);
            Entry { holder, layer, content: None, spec: spec.clone(), placed: None, seen: false, hidden: false }
        });
        entry.seen = true;
        entry
    }
}

/// What a layer's drawing covers: its bounds from their corner, rounded up to whole points as the canvas
/// for its pixels is. The layer is given exactly this size, so its pixels are shown 1:1, not squeezed into
/// the unrounded bounds (which would move the middle of a turning label off the spindle).
fn drawn_box(b: Rect) -> Rect {
    Rect::new(b.x, b.y, b.width.ceil().max(1.0), b.height.ceil().max(1.0))
}

/// Places `entry`'s layer where its spec puts it, as big as its picture: by the bounds the picture was drawn
/// for (the spec's own until one has arrived), turned by the spec's transform.
fn place(entry: &mut Entry, root: CGRect) {
    let spec = &entry.spec;
    let b = drawn_box(entry.content.unwrap_or(spec.bounds));
    if entry.hidden {
        entry.holder.setHidden(false);
        entry.hidden = false;
    }
    let now = (b, spec.transform, spec.opacity);
    if entry.placed == Some(now) {
        return;
    }
    entry.placed = Some(now);
    // The layer's own bounds are its size; it turns about its centre `c`, which sits at `c` in the scene.
    // M = translate(c) · T · translate(-c) makes position + M(d) land where T(c + d) does, exactly,
    // perspective included (CA adds the position after the divide).
    let c = b.center();
    let m = Transform3D::translate(c.x, c.y, 0.0)
        .then(&spec.transform)
        .then(&Transform3D::translate(-c.x, -c.y, 0.0));
    // The window's own layer is flipped too, so ours ends up y-up after all (the two flips cancel; it only
    // showed once a layer sat above or below the window's middle). Scene space is y-down: positions are
    // mirrored about the height, and each transform is taken through the same mirror (F·M·F), so a tilt,
    // a bob or a turn goes the way the scene means. The contents themselves already show upright.
    let flip = Transform3D::scale(1.0, -1.0);
    let m = flip.then(&m).then(&flip);
    let height = root.size.height;
    let l = &entry.layer;
    l.setBounds(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(b.width, b.height)));
    l.setPosition(CGPoint::new(c.x, height - c.y));
    l.setOpacity(spec.opacity as f32);
    l.setTransform(ca_transform(&m));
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
