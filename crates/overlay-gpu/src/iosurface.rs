//! Shared, premultiplied BGRA frames. The renderer writes the IOSurface directly, then
//! hands it over after the submission fence signals. Core Animation can keep reading a
//! surface after the layer changes, so check its system use count as well as our lease.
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

#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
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

/// Bound the actual projected geometry, including depth, texture padding and perspective.
/// A box crossing the eye plane cannot be bounded this way. Use the full window then.
pub(crate) fn crop(cmds: &[crate::frame::Cmd], words: &[u32], width: u32, height: u32, previous: Option<crate::irect::IRect>) -> crate::irect::IRect {
    use crate::frame::Cmd;
    use crate::irect::IRect;
    use overlay_core::geom::pt;

    let full = IRect::new(0, 0, width as i32, height as i32);
    let mut area = IRect::EMPTY;
    for cmd in cmds {
        let Cmd::Composite { words: base, mesh, clip, .. } = cmd else { return full };
        if let Some(rect) = clip {
            area = area.union(rect);
            continue;
        }
        // Same vertex inputs as mesh.vert and composite.vert.
        let f = |i: usize| f32::from_bits(words[*base as usize + i]) as f64;
        let [xs, ys, zs] = if let Some(m) = mesh {
            let unit = 0.01 * f(24);
            [m.bounds[0].map(|v| f(22) + unit * v as f64), m.bounds[1].map(|v| f(23) + unit * v as f64), m.bounds[2].map(|v| unit * v as f64)]
        } else {
            [[f(16), f(18)], [f(17), f(19)], [0.0; 2]]
        };
        for x in xs {
            for y in ys {
                for z in zs {
                    let h = |i| x * f(i) + y * f(i + 4) + z * f(i + 8) + f(i + 12);
                    if h(3) <= 0.001 {
                        return full;
                    }
                    let scale = f(21) / h(3);
                    let p = pt(h(0) * scale, h(1) * scale);
                    area = area.union(&IRect::covering([p]).outset(2));
                }
            }
        }
    }
    let area = area.intersect(&full);
    if area.is_empty() {
        return full;
    }
    let (x0, x1) = crop_axis(area.x0, area.x1, full.x1, previous.map(|r| (r.x0, r.x1)));
    let (y0, y1) = crop_axis(area.y0, area.y1, full.y1, previous.map(|r| (r.y0, r.y1)));
    IRect::new(x0, y0, x1, y1)
}

// Keep the surface and its CALayer frame stable through small changes in
// tilt or audio. Shrink only after a full step inside the smaller size.
fn crop_axis(lo: i32, hi: i32, limit: i32, previous: Option<(i32, i32)>) -> (i32, i32) {
    let required = hi - lo;
    let size = match previous {
        Some((a, b)) if b - a <= limit && (required..required + 256).contains(&(b - a)) => {
            if a <= lo && b >= hi && b <= limit {
                return (a, b);
            }
            b - a
        }
        _ => (((required + 128) / 128) * 128).min(limit),
    };
    // Keep the origin on a whole point on Retina displays when possible.
    let start = ((lo + hi - size) / 2).clamp(0, limit - size);
    let start = (start & !1).max(hi - size);
    (start, start + size)
}

#[test]
fn crop_tracks_motion_without_reallocating_at_size_boundaries() {
    let old = crop_axis(100, 630, 1000, None);
    assert_eq!(crop_axis(110, 610, 1000, Some(old)), old);
    let moved = crop_axis(420, 999, 1000, Some(old));
    assert_eq!(moved.1 - moved.0, old.1 - old.0);
    assert!(moved.0 <= 420 && moved.1 >= 999 && moved.1 <= 1000);
    assert_eq!(crop_axis(0, 513, 513, Some(moved)), (0, 513));
    let smaller = crop_axis(400, 510, 1000, Some(moved));
    assert!(smaller.1 - smaller.0 < moved.1 - moved.0);
}
