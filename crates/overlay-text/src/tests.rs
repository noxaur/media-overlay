//! Tests against the bundled font, which is present on every platform.

use super::*;

#[test]
fn empty_text_measures_zero() {
    assert_eq!(measure("", &Font::hand(14.0)), TextMetrics::default());
}

#[test]
fn hand_text_has_width_ascent_and_outlines() {
    let font = Font::hand(20.0);
    let m = measure("Hello", &font);
    assert!(m.width > 30.0 && m.width < 80.0, "{m:?}");
    assert!(m.ascent > 10.0 && m.descent > 2.0, "{m:?}");
    let s = shape("Hello", &font);
    assert_eq!(s.glyphs.len(), 5);
    // Glyphs sit on the baseline, ink mostly above it (negative y), pens increasing.
    let mut last = -1.0;
    for g in &s.glyphs {
        let PlacedGlyph::Outline { path, pen, size } = g else { panic!("outline expected") };
        assert_eq!(*size, 20.0);
        assert!(pen.x > last);
        last = pen.x;
        let b = path.bounds();
        assert!(b.y < -0.3 && b.max_y() < 0.2, "{b:?}");
    }
}

#[test]
fn width_scales_with_size() {
    let a = measure("Midnight City", &Font::hand(10.0)).width;
    let b = measure("Midnight City", &Font::hand(20.0)).width;
    assert!((b / a - 2.0).abs() < 0.01, "{a} {b}");
}

#[test]
fn shape_is_cached() {
    let f = Font::hand(13.0);
    assert!(Arc::ptr_eq(&shape("cache me", &f), &shape("cache me", &f)));
}

#[test]
fn ignorable_characters_take_no_space() {
    let f = Font::hand(16.0);
    assert_eq!(measure("ab", &f).width, measure("a\u{200D}b\u{FE0F}", &f).width);
}

#[test]
fn concurrent_shaping() {
    let threads: Vec<_> = (0..4)
        .map(|t| std::thread::spawn(move || (0..50).map(|i| measure(&format!("t{t} line {i}"), &Font::hand(12.0)).width).sum::<f64>()))
        .collect();
    for t in threads {
        assert!(t.join().unwrap() > 0.0);
    }
}
