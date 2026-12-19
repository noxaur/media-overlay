//! Physical pixel bounds shared by the zero-copy presentation paths.
use crate::irect::IRect;

/// Top-left origin of the exported image and the original full viewport size, in pixels.
#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Bound the actual projected geometry, including depth, texture padding and perspective.
/// A box crossing the eye plane cannot be bounded this way. Use the full window then.
pub(crate) fn crop(cmds: &[crate::frame::Cmd], words: &[u32], width: u32, height: u32, previous: Option<IRect>) -> IRect {
    use crate::frame::Cmd;
    use overlay_core::geom::pt;

    let full = IRect::new(0, 0, width as i32, height as i32);
    let mut area = IRect::EMPTY;
    for cmd in cmds {
        let Cmd::Composite { words: base, mesh, clip, .. } = cmd else { return full };
        if let Some(rect) = clip {
            area = area.union(&rect.outset(2));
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
                    if !h(3).is_finite() || h(3) <= 0.001 {
                        return full;
                    }
                    let scale = f(21) / h(3);
                    let p = pt(h(0) * scale, h(1) * scale);
                    if !p.x.is_finite() || !p.y.is_finite() { return full }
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

// At 1x a 128-pixel block can cost a third of the overlay height.
const STEP: i32 = if cfg!(target_os = "linux") { 64 } else { 128 };

// Keep the exported texture and its placement stable through small changes in
// tilt or audio. Shrink only after a full step inside the smaller size.
fn crop_axis(lo: i32, hi: i32, limit: i32, previous: Option<(i32, i32)>) -> (i32, i32) {
    let required = hi - lo;
    let size = match previous {
        Some((a, b)) if b - a <= limit && (required..required + 2 * STEP).contains(&(b - a)) => {
            if a <= lo && b >= hi && b <= limit {
                return (a, b);
            }
            b - a
        }
        _ => (((required + STEP) / STEP) * STEP).min(limit),
    };
    // Keep the origin on a whole point on Retina displays when possible.
    let start = ((lo + hi - size) / 2).clamp(0, limit - size);
    let start = (start & !1).max(hi - size);
    (start, start + size)
}

// The viewport stays anchored at zero. Grow in blocks and keep a block of
// slack on shrink so motion across a boundary doesn't recreate all attachments.
pub(crate) fn attachment(end: u32, limit: u32, previous: Option<u32>) -> u32 {
    match previous {
        Some(n) if n <= limit && (end..end + 2 * STEP as u32).contains(&n) => n,
        _ => end.next_multiple_of(STEP as u32).min(limit),
    }
}

#[test]
fn crop_tracks_motion_without_reallocating_at_size_boundaries() {
    let old = crop_axis(100, 630, 1000, None);
    assert_eq!(crop_axis(110, 610, 1000, Some(old)), old);
    let moved = crop_axis(470, 999, 1000, Some(old));
    assert_eq!(moved.1 - moved.0, old.1 - old.0);
    assert!(moved.0 <= 470 && moved.1 >= 999 && moved.1 <= 1000);
    assert_eq!(crop_axis(0, 513, 513, Some(moved)), (0, 513));
    let smaller = crop_axis(400, 510, 1000, Some(moved));
    assert!(smaller.1 - smaller.0 < moved.1 - moved.0);
}

#[test]
fn moving_crop_and_attachments_cover_every_pixel_without_thrashing() {
    let mut old = None;
    let mut capacity = None;
    let mut allocations = 0;
    for lo in (0..=640).chain((0..640).rev()) {
        let hi = lo + 257;
        let (a, b) = crop_axis(lo, hi, 897, old);
        assert!(0 <= a && a <= lo && hi <= b && b <= 897);
        if let Some((x, y)) = old {
            assert_eq!(b - a, y - x);
        }
        let next = attachment(b as u32, 897, capacity);
        assert!((b as u32..=897).contains(&next));
        allocations += usize::from(capacity != Some(next));
        old = Some((a, b));
        capacity = Some(next);
    }
    assert!(allocations <= 2 * (897 / STEP as usize + 1));
    assert_eq!(attachment(101, 101, capacity), 101);
}

/// Add transparent padding, never round the texture's placement or stretch its
/// pixels. At 125% scale, for instance, five pixels are four surface units.
#[cfg(target_os = "linux")]
pub(crate) fn align_to_surface(crop: IRect, full: IRect, scale: f64) -> IRect {
    let Some(step) = (1..=32).find(|&n| {
        let points = f64::from(n) / scale;
        points >= 1.0 && (points - points.round()).abs() < 1e-9
    }) else { return crop };
    // GTK checks origin and size individually after multiplying in f32.
    // Even an integral surface coordinate can miss a pixel (195 * 1.2f32).
    let exact = |pixels: i32| (f64::from(pixels) / scale) as f32 * scale as f32 == pixels as f32;
    let axis = |lo: i32, hi: i32, limit: i32| {
        // The nearest valid origin leaves the smallest required extent.
        // At 120%, several consecutive multiples of six can fail the f32 check.
        let start = (0..=lo / step).rev().map(|i| i * step).find(|&n| exact(n))?;
        let min = (hi - start + step - 1) / step;
        let max = (limit - start) / step;
        let width = (min..=max).map(|i| i * step).find(|&n| exact(n))?;
        Some((start, start + width))
    };
    match (axis(crop.x0, crop.x1, full.x1), axis(crop.y0, crop.y1, full.y1)) {
        (Some((x0, x1)), Some((y0, y1))) => IRect::new(x0, y0, x1, y1),
        _ => crop,
    }
}

#[cfg(target_os = "linux")]
#[test]
fn fractional_surface_alignment_only_adds_padding() {
    let full = IRect::new(0, 0, 825, 450);
    let crop = IRect::new(238, 54, 622, 438);
    for scale in [1., 1.25, 1.5, 1.75, 2.] {
        let aligned = align_to_surface(crop, full, scale);
        assert_eq!(aligned.intersect(&crop), crop);
        assert_eq!(aligned.intersect(&full), aligned);
        for n in [aligned.x0, aligned.y0, aligned.width(), aligned.height()] {
            assert_eq!((f64::from(n) / scale).fract(), 0.);
        }
        assert_eq!(align_to_surface(aligned, full, scale), aligned);
    }
    assert_eq!(align_to_surface(crop, full, 1.25), IRect::new(235, 50, 625, 440));
    // Leave the original frame for GTK when it cannot fit or the scale
    // would require excessive padding.
    assert_eq!(align_to_surface(crop, crop, 1.25), crop);
    assert_eq!(align_to_surface(crop, full, 121. / 120.), crop);
}

#[cfg(target_os = "linux")]
#[test]
fn offload_survives_gtk_device_rounding_at_120_percent() {
    let crop = IRect::new(238, 54, 622, 374);
    let aligned = align_to_surface(crop, IRect::new(0, 0, 792, 432), 1.2);
    assert_eq!(aligned.intersect(&crop), crop);
    assert_ne!(195.0_f32 * 1.2, 234.0);
    for pixels in [aligned.x0, aligned.y0, aligned.width(), aligned.height()] {
        let points = (f64::from(pixels) / 1.2) as f32;
        assert_eq!(points.fract(), 0.);
        assert_eq!(points * 1.2, pixels as f32);
    }
}
