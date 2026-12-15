//! Vulkan composites the entire overlay, including the depth-tested deck, into one image.
//! Keep the current frame leased until its replacement is installed. WindowServer's own
//! IOSurface use count protects older frames that are still being displayed.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_quartz_core::{CALayer, CATransaction};
use overlay_core::geom::Rect;
use overlay_core::platform::window_size;
use overlay_draw::Compositor;
use overlay_gpu::{Presented, SurfaceFrame};

pub struct LayerCompositor {
    pub root: Retained<CALayer>,
    layer: Retained<CALayer>,
    current: Option<SurfaceFrame>,
}

impl LayerCompositor {
    pub fn new(root: Retained<CALayer>) -> Self {
        let layer = CALayer::new();
        layer.setFrame(root.bounds());
        root.addSublayer(&layer);
        Self { root, layer, current: None }
    }

    pub fn frame(&mut self, scale: f64, zoom: f64, f: impl FnOnce(&mut dyn Compositor)) {
        if let Some(frame) = crate::draw::frame(scale * zoom, f) {
            self.show(frame);
        }
    }

    pub fn clear(&mut self) {
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        unsafe { self.layer.setContents(None) };
        self.current = None;
        CATransaction::commit();
    }

    pub fn show(&mut self, frame: Presented) {
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        let bounds = self.root.bounds();

        let size = window_size();
        self.current = match frame {
            Presented::Surface(frame) => {
                let surface = frame.surface();
                let region = frame.region;
                let dx = bounds.size.width / region.width as f64;
                let dy = bounds.size.height / region.height as f64;
                let bottom = region.height - region.y - surface.height() as u32;
                let rect = CGRect::new(
                    CGPoint::new(region.x as f64 * dx, bottom as f64 * dy),
                    CGSize::new(surface.width() as f64 * dx, surface.height() as f64 * dy),
                );
                if self.layer.frame() != rect {
                    self.layer.setFrame(rect);
                }
                // SAFETY: IOSurface is toll-free bridged to an Objective-C object accepted
                // by CALayer.contents. The lease and the layer both retain it.
                unsafe {
                    let obj = &*std::ptr::from_ref(surface).cast::<AnyObject>();
                    self.layer.setContents(Some(obj));
                }
                let scale = region.width as f64 / size.width;
                if self.layer.contentsScale() != scale {
                    self.layer.setContentsScale(scale);
                }
                Some(frame)
            }
            Presented::Pixels(img) => {
                self.layer.setFrame(bounds);
                crate::draw::set_contents(&self.layer, img, Rect::new(0.0, 0.0, size.width, size.height));
                None
            }
        };
        CATransaction::commit();
    }
}
