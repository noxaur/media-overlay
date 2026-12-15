//! Rasterize requested AppKit views on the next turn of the main queue.
use crate::bitmap::cg_image;
pub use crate::bitmap::set_contents;
use crate::views::take_views;
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::CGImage;
use overlay_core::geom::Rect;
use overlay_draw::Canvas;
use overlay_raster::RasterCanvas;

pub(crate) fn pump_views() {
    for v in take_views() {
        let b = v.spec.bounds;
        let mut c = RasterCanvas::new(b.width, b.height, v.scale);
        v.view.content().draw(&mut c, v.dark);
        v.view.show(c.into_image());
    }
}

pub fn layer_image(bounds: Rect, scale: f64, draw: &mut dyn FnMut(&mut dyn Canvas)) -> CFRetained<CGImage> {
    let mut c = RasterCanvas::new(bounds.width.ceil().max(1.), bounds.height.ceil().max(1.), scale);
    c.translate(-bounds.x, -bounds.y);
    draw(&mut c);
    cg_image(c.into_image())
}
