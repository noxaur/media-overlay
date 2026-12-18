//! Shared, premultiplied BGRA frames. The renderer writes the IOSurface directly, then
//! hands it over after the submission fence signals. Core Animation can keep reading a
//! surface after the layer changes, so check its system use count as well as our lease.
use crate::Region;
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained};
use objc2_core_graphics::{kCGColorSpaceSRGB, CGColorSpace};
use objc2_io_surface::{kIOSurfaceBytesPerElement, kIOSurfaceColorSpace, kIOSurfaceHeight, kIOSurfacePixelFormat, kIOSurfaceWidth, IOSurfaceRef};

pub(crate) fn allocate(w: u32, h: u32) -> Result<CFRetained<IOSurfaceRef>, String> {
    let values = [w as i32, h as i32, 4, i32::from_be_bytes(*b"BGRA")].map(CFNumber::new_i32);
    // SAFETY: the global IOSurface property keys take CFNumber values.
    unsafe {
        let keys = [kIOSurfaceWidth, kIOSurfaceHeight, kIOSurfaceBytesPerElement, kIOSurfacePixelFormat];
        let props = CFDictionary::from_slices(&keys, &values.each_ref().map(|n| &**n));
        let surface = IOSurfaceRef::new(props.as_opaque()).ok_or("cannot allocate IOSurface")?;
        let space = CGColorSpace::with_name(Some(kCGColorSpaceSRGB)).and_then(|s| s.property_list()).ok_or("cannot tag sRGB")?;
        surface.set_value(kIOSurfaceColorSpace, &space);
        Ok(surface)
    }
}

pub struct SurfaceFrame {
    surface: CFRetained<IOSurfaceRef>,
    /// Origin in pixels from the top left, and the full window size in pixels.
    pub region: Region,
}

impl SurfaceFrame {
    pub(crate) fn new(surface: &CFRetained<IOSurfaceRef>, region: Region) -> Self {
        surface.increment_use_count();
        Self { surface: surface.clone(), region }
    }

    pub fn surface(&self) -> &IOSurfaceRef {
        &self.surface
    }
}

impl Drop for SurfaceFrame {
    fn drop(&mut self) {
        self.surface.decrement_use_count();
    }
}
