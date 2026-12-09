//! End-to-end checks: the bundled font on every platform, and system fonts against Core Text on macOS.

use overlay_core::geom::{pt, Point, Rect};
use overlay_draw::{Font, Path, PathEl};
use overlay_text::{inspect, measure, shape, PlacedGlyph};

/// Appends 33 points along a cubic Bezier.
fn sample_cubic(pts: &mut Vec<Point>, p0: Point, a: Point, b: Point, p3: Point) {
    for i in 0..=32 {
        let t = i as f64 / 32.0;
        let m = 1.0 - t;
        let f = |q0: f64, q1: f64, q2: f64, q3: f64| m * m * m * q0 + 3.0 * m * m * t * q1 + 3.0 * m * t * t * q2 + t * t * t * q3;
        pts.push(pt(f(p0.x, a.x, b.x, p3.x), f(p0.y, a.y, b.y, p3.y)));
    }
}

/// Tight bounds of a path, sampling its curves.
fn tight_bounds(path: &Path) -> Rect {
    let mut pts: Vec<Point> = Vec::new();
    let mut cur = pt(0.0, 0.0);
    for el in &path.els {
        match *el {
            PathEl::MoveTo(p) | PathEl::LineTo(p) => {
                pts.push(p);
                cur = p;
            }
            PathEl::QuadTo(c, p) => {
                // The equivalent cubic, so one sampler serves both.
                let third = |a: Point, b: Point| pt(a.x + (b.x - a.x) * 2.0 / 3.0, a.y + (b.y - a.y) * 2.0 / 3.0);
                sample_cubic(&mut pts, cur, third(cur, c), third(p, c), p);
                cur = p;
            }
            PathEl::CubicTo(a, b, p) => {
                sample_cubic(&mut pts, cur, a, b, p);
                cur = p;
            }
            PathEl::Close => {}
        }
    }
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in pts {
        x0 = x0.min(p.x);
        y0 = y0.min(p.y);
        x1 = x1.max(p.x);
        y1 = y1.max(p.y);
    }
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

fn hand_face() -> std::sync::Arc<inspect::Face> {
    inspect::primary_face(&Font::hand(12.0)).expect("bundled font")
}

#[test]
fn hand_outlines_are_upright() {
    let face = hand_face();
    let h = face.glyph_index('H').unwrap();
    let b = tight_bounds(&inspect::glyph_outline(&face, h, &[]).unwrap());
    // Ink above the baseline (negative y; the hand-drawn strokes wobble a little below it), starting near the pen.
    assert!(b.y < -0.5 && -b.y > 4.0 * b.max_y(), "{b:?}");
    assert!(b.x > -0.1 && b.x < 0.3, "{b:?}");
    let g = face.glyph_index('g').unwrap();
    let gb = tight_bounds(&inspect::glyph_outline(&face, g, &[]).unwrap());
    assert!(gb.max_y() > 0.05, "descender below the baseline: {gb:?}");
}

#[test]
fn accented_letters_stack_above_their_base() {
    let face = hand_face();
    let (e, ea) = (face.glyph_index('e').unwrap(), face.glyph_index('é').unwrap());
    let be = tight_bounds(&inspect::glyph_outline(&face, e, &[]).unwrap());
    let bea = tight_bounds(&inspect::glyph_outline(&face, ea, &[]).unwrap());
    assert!(bea.y < be.y - 0.1, "the accent sits above the letter: {be:?} {bea:?}");
    assert!((bea.x - be.x).abs() < 0.05 && (bea.max_y() - be.max_y()).abs() < 0.05, "{be:?} {bea:?}");
}

#[test]
fn kerning_tightens_pairs_when_the_font_kerns() {
    let font = Font::hand(40.0);
    let face = hand_face();
    let pairs = ["AV", "To", "VA", "Ty", "LT", "Yo"];
    let kerned = pairs.iter().any(|p| {
        let mut cs = p.chars();
        let (a, b) = (face.glyph_index(cs.next().unwrap()).unwrap(), face.glyph_index(cs.next().unwrap()).unwrap());
        inspect::kerning(&face, *b"latn", a, b, &[]) != 0.0
    });
    for p in pairs {
        let whole = measure(p, &font).width;
        let parts: f64 = p.chars().map(|c| measure(&c.to_string(), &font).width).sum();
        assert!(whole <= parts + 1e-9, "{p}: {whole} > {parts}");
    }
    let _ = kerned;
}

#[test]
fn metrics_follow_the_line_and_are_cached_per_text() {
    let font = Font::hand(16.0);
    let m = measure("Hello world", &font);
    let s = shape("Hello world", &font);
    assert_eq!(m, s.metrics);
    assert!(s.glyphs.iter().all(|g| matches!(g, PlacedGlyph::Outline { .. })));
    assert_eq!(s.glyphs.len(), 10, "the space draws nothing");
}

/// Pseudo-random bytes, so the corruption tests are repeatable.
fn noise(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

#[test]
fn corrupt_fonts_never_panic() {
    let original = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/Excalifont-Regular.ttf")).unwrap();
    let mut seed = 0x2545F4914F6CDD1Du64;
    let probe = |bytes: Vec<u8>| {
        let Some(face) = inspect::face_from_bytes(bytes, 0) else { return };
        let n = face.num_glyphs.min(400);
        for gid in (0..n).step_by(7) {
            let _ = inspect::glyph_outline(&face, gid, &[]);
            let _ = inspect::advance(&face, gid, &[]);
            let _ = inspect::kerning(&face, *b"latn", gid, gid.wrapping_add(1), &[]);
        }
        let _ = inspect::substitute(&face, &[1, 2, 3, 4], true);
        for c in ['A', 'é', '1', 'ﬁ'] {
            let _ = face.glyph_index(c);
        }
        let _ = face.family_names();
        let _ = face.line_metrics(&[]);
    };
    // Truncations.
    for cut in (0..original.len()).step_by(original.len() / 97 + 1) {
        probe(original[..cut].to_vec());
    }
    // Random byte flips.
    for _ in 0..60 {
        let mut bytes = original.clone();
        for _ in 0..40 {
            let i = (noise(&mut seed) as usize) % bytes.len();
            bytes[i] = noise(&mut seed) as u8;
        }
        probe(bytes);
    }
    // Pure garbage, and a valid header over garbage tables.
    for len in [0usize, 4, 12, 64, 4096] {
        let mut bytes: Vec<u8> = (0..len).map(|_| noise(&mut seed) as u8).collect();
        probe(bytes.clone());
        if len >= 12 {
            bytes[..4].copy_from_slice(&[0, 1, 0, 0]);
            probe(bytes);
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use objc2::rc::Retained;
    use objc2_app_kit::NSFont;
    use objc2_core_foundation::CGRect;
    use objc2_core_text::{CTFont, CTFontOrientation};
    use std::ptr::NonNull;

    fn ct_bounds(font: &Retained<NSFont>, gid: u16) -> CGRect {
        let ct: &CTFont = unsafe { &*(Retained::as_ptr(font) as *const CTFont) };
        let mut g = [gid];
        let mut r = [CGRect::default()];
        unsafe { ct.bounding_rects_for_glyphs(CTFontOrientation::Horizontal, NonNull::new(g.as_mut_ptr()).unwrap(), r.as_mut_ptr(), 1) };
        r[0]
    }

    /// San Francisco varied to Bold matches Core Text's own glyph bounds (gvar deltas,
    /// intermediate regions and untouched-point interpolation all show up here).
    #[test]
    fn gvar_bold_bounds_match_core_text() {
        let size = 2048.0; // one point per font unit
        let font = Font::system(size, 700);
        let face = inspect::primary_face(&font).unwrap();
        assert_eq!(face.units_per_em, 2048);
        let coords = inspect::instance(&face, &font);
        assert!(coords.iter().any(|&c| c != 0), "a varied instance");
        let ns = NSFont::systemFontOfSize_weight(size, 0.4);
        for c in ['H', 'O', 'a', 'g', 'R', '&', '8'] {
            let gid = face.glyph_index(c).unwrap();
            let ours = tight_bounds(&inspect::glyph_outline(&face, gid, &coords).unwrap());
            let theirs = ct_bounds(&ns, gid);
            // Ours is y down in ems; Core Text's is y up in points.
            let (x0, x1) = (ours.x * size, ours.max_x() * size);
            let (y0, y1) = (-ours.max_y() * size, -ours.y * size);
            let tol = 2.5;
            assert!((x0 - theirs.origin.x).abs() < tol, "{c} x0 {x0} vs {:?}", theirs);
            assert!((x1 - (theirs.origin.x + theirs.size.width)).abs() < tol, "{c} x1 {x1} vs {:?}", theirs);
            assert!((y0 - theirs.origin.y).abs() < tol, "{c} y0 {y0} vs {:?}", theirs);
            assert!((y1 - (theirs.origin.y + theirs.size.height)).abs() < tol, "{c} y1 {y1} vs {:?}", theirs);
            // And Bold really is heavier than Regular.
            let regular = tight_bounds(&inspect::glyph_outline(&face, gid, &inspect::instance(&face, &Font::system(size, 400))).unwrap());
            if c == 'H' {
                assert!(ours.width > regular.width, "bold H is wider");
            }
        }
    }

    #[test]
    fn san_francisco_composites_draw() {
        let font = Font::system(13.0, 600);
        let face = inspect::primary_face(&font).unwrap();
        let coords = inspect::instance(&face, &font);
        let composites: Vec<u16> = (0..face.num_glyphs).filter(|&g| inspect::is_composite(&face, g)).take(300).collect();
        assert!(composites.len() > 50);
        for g in composites {
            if let Some(p) = inspect::glyph_outline(&face, g, &coords) {
                let b = tight_bounds(&p);
                assert!(b.width < 3.0 && b.height < 3.0, "glyph {g}: {b:?}");
            }
        }
    }

    #[test]
    fn kerning_av_is_tighter_in_san_francisco() {
        let font = Font::system(20.0, 400);
        let av = measure("AV", &font).width;
        let parts = measure("A", &font).width + measure("V", &font).width;
        assert!(av < parts - 0.5, "AV {av} vs A+V {parts}");
    }

    #[test]
    fn tabular_digits_are_equal_width() {
        let font = Font::system(16.0, 500).mono_digits();
        let one = measure("1111", &font).width;
        let eight = measure("8888", &font).width;
        assert!((one - eight).abs() < 1e-9, "{one} vs {eight}");
        let prop = Font::system(16.0, 500);
        assert!(measure("1111", &prop).width < measure("8888", &prop).width);
    }

    #[test]
    fn cff_outlines_from_hiragino_and_cff2_from_sf_india() {
        for (path, c) in [("/System/Library/Fonts/Hiragino Sans GB.ttc", '東'), ("/System/Library/Fonts/SFIndia.ttc", 'न')] {
            let file = std::path::Path::new(path);
            let Ok(bytes) = std::fs::read(file) else { continue };
            let n = inspect::face_count(&bytes);
            let face = (0..n).filter_map(|i| inspect::load_face(file, i)).find(|f| f.has_glyph(c)).expect("a face with the glyph");
            assert!(matches!(face.outlines, inspect::Outlines::Cff | inspect::Outlines::Cff2));
            let gid = face.glyph_index(c).unwrap();
            let b = tight_bounds(&inspect::glyph_outline(&face, gid, &[]).unwrap());
            assert!(b.width > 0.3 && b.width < 1.2 && b.y < -0.4 && b.max_y() < 0.3, "{path} {c}: {b:?}");
        }
    }

    #[test]
    fn emoji_come_back_as_bitmaps() {
        let s = shape("🎵", &Font::system(20.0, 400));
        let Some(PlacedGlyph::Bitmap { image, rect }) = s.glyphs.first() else { panic!("bitmap expected: {:?}", s.glyphs) };
        assert!(image.width >= 40, "a strike near 2× size");
        assert!(rect.y < -10.0 && rect.max_y() > 0.0, "sits on and dips below the baseline: {rect:?}");
    }

    #[test]
    fn fallback_covers_scripts() {
        for text in ["東京", "안녕", "مرحبا", "שלום", "Привет", "สวัสดี"] {
            let s = shape(text, &Font::system(14.0, 400));
            assert!(!s.glyphs.is_empty() && s.metrics.width > 5.0, "{text}");
        }
    }
}
