//! Isolate the live visualizer on Core Animation, without a Vulkan device or a deck.
//! The same audio tap, FFT, outline generator and display clock as the app drive two shape layers.
#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    use std::rc::Rc;

    use objc2::MainThreadOnly;
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSColor, NSPanel, NSWindowStyleMask};
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_core_graphics::{CGColor, CGMutablePath};
    use objc2_quartz_core::{CALayer, CAShapeLayer, CATransaction, CATransform3D};
    use overlay_core::{Model, Platform, Vector};
    use overlay_draw::{Canvas, Color, Compositor, LayerSpec, Path, PathEl};
    use overlay_mac::{MacPlatform, MediaRemoteMedia, ProcessTapAudio};

    struct Outlines {
        layers: [objc2::rc::Retained<CAShapeLayer>; 2],
        points: Vec<CGPoint>,
    }

    impl Compositor for Outlines {
        fn layer(&mut self, _: &LayerSpec, _: &mut dyn FnMut(&mut dyn Canvas)) {}

        fn shapes(&mut self, spec: &LayerSpec, shapes: &[(Path, Color)]) {
            let [[m11, m12, m13, m14], [m21, m22, m23, m24], [m31, m32, m33, m34], [m41, m42, m43, m44]] = spec.transform.m;
            let transform = CATransform3D { m11, m12, m13, m14, m21, m22, m23, m24, m31, m32, m33, m34, m41, m42, m43, m44 };
            for (layer, (path, _)) in self.layers.iter().zip(shapes) {
                self.points.clear();
                for el in &path.els {
                    match el {
                        PathEl::MoveTo(p) | PathEl::LineTo(p) => self.points.push(CGPoint::new(p.x, p.y)),
                        PathEl::Close => {}
                        _ => panic!("expected a polygonal ribbon"),
                    }
                }
                let outline = CGMutablePath::new();
                // SAFETY: Core Graphics copies the points immediately. A null transform means identity.
                unsafe { CGMutablePath::add_lines(Some(&outline), std::ptr::null(), self.points.as_ptr(), self.points.len()) };
                CGMutablePath::close_subpath(Some(&outline));
                layer.setTransform(transform);
                layer.setOpacity(spec.opacity as f32);
                layer.setPath(Some(&outline));
            }
        }
    }

    let mtm = objc2::MainThreadMarker::new().unwrap();
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let platform = MacPlatform::new();
    let mut model = Model::new(Rc::new(MediaRemoteMedia::new()), Rc::new(ProcessTapAudio::new()));
    let size = overlay_core::platform::window_size();
    let bounds = CGRect::new(CGPoint::ZERO, CGSize::new(size.width, size.height));
    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
        NSPanel::alloc(mtm), bounds, NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel, NSBackingStoreType::Buffered, false,
    );
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    panel.setHasShadow(false);
    panel.setIgnoresMouseEvents(true);
    let root = CALayer::new();
    root.setGeometryFlipped(true);
    root.setFrame(bounds);
    let view = panel.contentView().unwrap();
    view.setLayer(Some(&root));
    view.setWantsLayer(true);
    let layers = [1., 0.75].map(|alpha| {
        let layer = CAShapeLayer::new();
        layer.setBounds(bounds);
        layer.setAnchorPoint(CGPoint::ZERO);
        layer.setContentsScale(panel.backingScaleFactor());
        layer.setFillColor(Some(&CGColor::new_generic_rgb(0.07, 0.07, 0.07, alpha)));
        root.addSublayer(&layer);
        layer
    });
    panel.orderFrontRegardless();
    let mut outlines = Outlines { layers, points: Vec::new() };
    let mut last = None;
    let mut frames = 0;
    platform.start_frame_clock(Box::new(move |time| {
        let dt = last.replace(time).map_or(1. / 60., |t| time - t);
        model.tick(dt, Vector::ZERO, None, None);
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        overlay_draw::scene::draw_overlay(&model, &mut outlines, size);
        CATransaction::commit();
        frames += 1;
        if frames % 600 == 0 {
            eprintln!("{frames} updates, audio level {}", model.analyzer.level);
        }
    }));
    app.run();
}
