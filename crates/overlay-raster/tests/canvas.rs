//! What the canvas promises, pixel by pixel: the same behaviour the Core Graphics and Cairo backends had.

use overlay_core::geom::{pt, Rect};
use overlay_draw::{
    even_stops, stop, BlendMode, Canvas, Color, FillRule, Font, Image, Paint, Path, Shadow, StrokeStyle, TextMetrics,
};
use overlay_raster::RasterCanvas;

/// Draws into a new canvas `size` points big at `scale`, and hands back its pixels.
fn render(size: (f64, f64), scale: f64, draw: impl FnOnce(&mut RasterCanvas)) -> Option<Image> {
    let mut c = RasterCanvas::new(size.0, size.1, scale);
    draw(&mut c);
    Some(c.into_image())
}


const RED: Color = Color::rgb(1.0, 0.0, 0.0);
const BLUE: Color = Color::rgb(0.0, 0.0, 1.0);

/// The pixel at (x, y) as straight 0...255 RGBA.
fn px(img: &Image, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * img.width + x) * 4) as usize;
    let p = &img.pixels[i..i + 4];
    let a = p[3] as u32;
    if a == 0 {
        return [0, 0, 0, 0];
    }
    [(p[0] as u32 * 255 / a) as u8, (p[1] as u32 * 255 / a) as u8, (p[2] as u32 * 255 / a) as u8, p[3]]
}

fn near(a: [u8; 4], b: [u8; 4], tol: i32) -> bool {
    a.iter().zip(b.iter()).all(|(x, y)| (*x as i32 - *y as i32).abs() <= tol)
}

fn square(x: f64, y: f64, s: f64) -> Path {
    Path::rect(Rect::new(x, y, s, s))
}

#[test]
fn fills_a_shape_and_leaves_the_rest_clear() {
    let img = render((20.0, 20.0), 1.0, |c| c.fill_path(&square(5.0, 5.0, 10.0), RED)).unwrap();
    assert_eq!(px(&img, 10, 10), [255, 0, 0, 255]);
    assert_eq!(px(&img, 2, 2), [0, 0, 0, 0]);
}

#[test]
fn transforms_apply_to_what_comes_after() {
    let img = render((20.0, 20.0), 1.0, |c| {
        c.translate(10.0, 0.0);
        c.fill_path(&square(0.0, 0.0, 5.0), RED);
    })
    .unwrap();
    assert_eq!(px(&img, 12, 2), [255, 0, 0, 255]);
    assert_eq!(px(&img, 2, 2), [0, 0, 0, 0]);
}

#[test]
fn scale_makes_more_pixels() {
    let img = render((10.0, 10.0), 2.0, |c| c.fill_path(&square(0.0, 0.0, 5.0), RED)).unwrap();
    assert_eq!((img.width, img.height), (20, 20));
    assert_eq!(px(&img, 9, 9), [255, 0, 0, 255]);
    assert_eq!(px(&img, 11, 11), [0, 0, 0, 0]);
}

#[test]
fn alpha_multiplies_and_restore_brings_it_back() {
    let img = render((30.0, 10.0), 1.0, |c| {
        c.save();
        c.set_alpha(0.5);
        c.set_alpha(0.5);
        c.fill_path(&square(0.0, 0.0, 10.0), RED);
        c.restore();
        c.fill_path(&square(20.0, 0.0, 10.0), RED);
    })
    .unwrap();
    assert!((px(&img, 5, 5)[3] as i32 - 64).abs() <= 1, "{:?}", px(&img, 5, 5));
    assert_eq!(px(&img, 25, 5)[3], 255);
}

#[test]
fn clips_hold_until_restored() {
    let img = render((20.0, 10.0), 1.0, |c| {
        c.save();
        c.clip(&square(0.0, 0.0, 10.0), FillRule::NonZero);
        c.fill_path(&square(0.0, 0.0, 20.0), RED);
        c.restore();
    })
    .unwrap();
    assert_eq!(px(&img, 5, 5), [255, 0, 0, 255]);
    assert_eq!(px(&img, 15, 5), [0, 0, 0, 0]);
}

#[test]
fn even_odd_makes_a_ring() {
    let img = render((40.0, 40.0), 1.0, |c| {
        c.fill(&Path::ring(pt(20.0, 20.0), 18.0, 0.5), FillRule::EvenOdd, &Paint::Solid(RED));
    })
    .unwrap();
    assert_eq!(px(&img, 20, 20), [0, 0, 0, 0]);
    assert_eq!(px(&img, 20, 5), [255, 0, 0, 255]);
}

#[test]
fn strokes_with_a_width() {
    let img = render((20.0, 20.0), 1.0, |c| {
        c.stroke(&Path::polyline(&[pt(2.0, 10.0), pt(18.0, 10.0)]), &StrokeStyle::new(4.0), &Paint::Solid(RED));
    })
    .unwrap();
    assert_eq!(px(&img, 10, 9), [255, 0, 0, 255]);
    assert_eq!(px(&img, 10, 5), [0, 0, 0, 0]);
}

#[test]
fn dashes_leave_gaps() {
    let mut style = StrokeStyle::new(4.0);
    style.dash = Some((vec![4.0, 4.0], 0.0));
    let img = render((40.0, 10.0), 1.0, |c| {
        c.stroke(&Path::polyline(&[pt(0.0, 5.0), pt(40.0, 5.0)]), &style, &Paint::Solid(RED));
    })
    .unwrap();
    assert_eq!(px(&img, 2, 5)[3], 255);
    assert_eq!(px(&img, 6, 5)[3], 0);
}

#[test]
fn linear_gradient_runs_end_to_end() {
    let paint = Paint::Linear { start: pt(0.0, 0.0), end: pt(100.0, 0.0), stops: even_stops(&[RED, BLUE]) };
    let img = render((100.0, 10.0), 1.0, |c| c.fill(&square(0.0, 0.0, 100.0).clone(), FillRule::NonZero, &paint)).unwrap();
    // The square is 100 wide, 100 tall; only the first 10 rows are in the image.
    assert!(near(px(&img, 1, 5), [253, 0, 2, 255], 6), "{:?}", px(&img, 1, 5));
    assert!(near(px(&img, 50, 5), [128, 0, 128, 255], 6), "{:?}", px(&img, 50, 5));
    assert!(near(px(&img, 98, 5), [3, 0, 252, 255], 6), "{:?}", px(&img, 98, 5));
}

#[test]
fn radial_gradient_fades_outward() {
    let paint = Paint::Radial { center: pt(20.0, 20.0), start_radius: 0.0, end_radius: 20.0, stops: even_stops(&[RED, BLUE]) };
    let img = render((40.0, 40.0), 1.0, |c| c.fill(&square(0.0, 0.0, 40.0), FillRule::NonZero, &paint)).unwrap();
    assert!(near(px(&img, 20, 20), [255, 0, 0, 255], 16));
    assert!(near(px(&img, 20, 38), [0, 0, 255, 255], 30), "{:?}", px(&img, 20, 38));
    // Past the end radius the last colour continues.
    assert!(near(px(&img, 1, 1), [0, 0, 255, 255], 2));
}

#[test]
fn conic_gradient_sweeps_clockwise_from_its_angle() {
    // Red at the start, blue halfway round, back to red.
    let stops = vec![stop(0.0, RED), stop(0.5, BLUE), stop(1.0, RED)];
    let paint = Paint::Conic { center: pt(50.0, 50.0), angle: 0.0, stops };
    let img = render((100.0, 100.0), 1.0, |c| c.fill(&square(0.0, 0.0, 100.0), FillRule::NonZero, &paint)).unwrap();
    // Just clockwise of +x (below it on screen) it is still red; at -x it is blue.
    assert!(near(px(&img, 90, 52), [250, 0, 5, 255], 12), "{:?}", px(&img, 90, 52));
    assert!(near(px(&img, 10, 49), [5, 0, 250, 255], 12), "{:?}", px(&img, 10, 49));
    // A quarter turn clockwise from +x is straight down: halfway between.
    assert!(near(px(&img, 50, 90), [128, 0, 128, 255], 12), "{:?}", px(&img, 50, 90));
    // Counter-clockwise a quarter turn is straight up: also halfway, from the other side.
    assert!(near(px(&img, 50, 10), [128, 0, 128, 255], 12), "{:?}", px(&img, 50, 10));
}

#[test]
fn conic_gradient_start_angle_turns_it() {
    let stops = vec![stop(0.0, RED), stop(0.5, RED), stop(0.5, BLUE), stop(1.0, BLUE)];
    // Starting straight down: the first half (red) covers the left side going clockwise from the bottom.
    let paint = Paint::Conic { center: pt(50.0, 50.0), angle: std::f64::consts::FRAC_PI_2, stops };
    let img = render((100.0, 100.0), 1.0, |c| c.fill(&square(0.0, 0.0, 100.0), FillRule::NonZero, &paint)).unwrap();
    assert!(near(px(&img, 10, 50), [255, 0, 0, 255], 4), "{:?}", px(&img, 10, 50));
    assert!(near(px(&img, 90, 50), [0, 0, 255, 255], 4), "{:?}", px(&img, 90, 50));
}

#[test]
fn conic_gradient_has_no_seams_and_covers_the_corners() {
    let paint = Paint::Conic { center: pt(10.0, 10.0), angle: 0.3, stops: even_stops(&[Color::WHITE, Color::WHITE]) };
    let img = render((120.0, 80.0), 1.0, |c| c.fill(&square(0.0, 0.0, 200.0), FillRule::NonZero, &paint)).unwrap();
    for (x, y) in [(119, 79), (0, 79), (119, 0), (60, 40), (11, 11), (9, 9)] {
        assert_eq!(px(&img, x, y), [255, 255, 255, 255], "at {x},{y}");
    }
}

#[test]
fn blend_modes_combine_colours() {
    let img = render((30.0, 10.0), 1.0, |c| {
        c.fill_path(&square(0.0, 0.0, 30.0), Color::rgb(0.5, 0.5, 0.5));
        c.save();
        c.set_blend_mode(BlendMode::Multiply);
        c.fill_path(&square(0.0, 0.0, 10.0), Color::rgb(0.5, 0.5, 0.5));
        c.set_blend_mode(BlendMode::PlusLighter);
        c.fill_path(&square(10.0, 0.0, 10.0), Color::rgb(0.25, 0.25, 0.25));
        c.restore();
    })
    .unwrap();
    assert!(near(px(&img, 5, 5), [64, 64, 64, 255], 2), "{:?}", px(&img, 5, 5));
    assert!(near(px(&img, 15, 5), [191, 191, 191, 255], 2), "{:?}", px(&img, 15, 5));
    assert!(near(px(&img, 25, 5), [128, 128, 128, 255], 2));
}

#[test]
fn destination_in_keeps_only_what_the_mask_covers() {
    let img = render((30.0, 10.0), 1.0, |c| {
        c.fill_path(&square(0.0, 0.0, 30.0), RED);
        c.save();
        c.set_blend_mode(BlendMode::DestinationIn);
        c.fill_path(&square(0.0, 0.0, 10.0), Color::BLACK);
        c.restore();
    })
    .unwrap();
    assert_eq!(px(&img, 5, 5), [255, 0, 0, 255]);
    assert_eq!(px(&img, 25, 5), [0, 0, 0, 0]);
}

#[test]
fn a_layer_blends_as_one_image() {
    // Two overlapping opaque squares at half opacity: where they overlap it is no darker than elsewhere.
    let img = render((30.0, 10.0), 1.0, |c| {
        c.begin_layer(0.5, BlendMode::Normal);
        c.fill_path(&square(0.0, 0.0, 20.0), RED);
        c.fill_path(&square(10.0, 0.0, 20.0), RED);
        c.end_layer();
    })
    .unwrap();
    for x in [5, 15, 25] {
        assert!((px(&img, x, 5)[3] as i32 - 128).abs() <= 1, "x={x} {:?}", px(&img, x, 5));
    }
}

#[test]
fn a_layer_starts_clean_and_gives_the_outer_state_back() {
    let img = render((30.0, 10.0), 1.0, |c| {
        c.set_alpha(0.5);
        c.begin_layer(1.0, BlendMode::Normal);
        // Inside the layer alpha starts at 1 again.
        c.fill_path(&square(0.0, 0.0, 10.0), RED);
        c.end_layer();
        // And afterwards the outer alpha is still there.
        c.fill_path(&square(20.0, 0.0, 10.0), RED);
    })
    .unwrap();
    assert!((px(&img, 5, 5)[3] as i32 - 128).abs() <= 1, "{:?}", px(&img, 5, 5));
    assert!((px(&img, 25, 5)[3] as i32 - 128).abs() <= 1);
}

#[test]
fn a_layer_keeps_its_transform_and_clip_from_outside() {
    let img = render((40.0, 20.0), 1.0, |c| {
        c.translate(20.0, 0.0);
        c.begin_layer(1.0, BlendMode::Normal);
        c.fill_path(&square(0.0, 0.0, 10.0), RED);
        c.end_layer();
        c.fill_path(&square(10.0, 10.0, 10.0), BLUE);
    })
    .unwrap();
    assert_eq!(px(&img, 25, 5), [255, 0, 0, 255]);
    assert_eq!(px(&img, 5, 5), [0, 0, 0, 0]);
    assert_eq!(px(&img, 35, 15), [0, 0, 255, 255]);
}

#[test]
fn layers_nest() {
    let img = render((20.0, 10.0), 1.0, |c| {
        c.begin_layer(0.5, BlendMode::Normal);
        c.begin_layer(0.5, BlendMode::Normal);
        c.fill_path(&square(0.0, 0.0, 10.0), RED);
        c.end_layer();
        c.end_layer();
    })
    .unwrap();
    assert!((px(&img, 5, 5)[3] as i32 - 64).abs() <= 1, "{:?}", px(&img, 5, 5));
}

#[test]
fn a_blur_spreads_a_shape_and_keeps_its_weight() {
    let sharp = render((80.0, 80.0), 1.0, |c| c.fill_path(&square(30.0, 30.0, 20.0), Color::BLACK)).unwrap();
    let soft = render((80.0, 80.0), 1.0, |c| c.fill_blurred(&square(30.0, 30.0, 20.0), Color::BLACK, 4.0)).unwrap();
    // Outside the square there is now some ink, and inside the edge is less than full.
    assert!(px(&soft, 26, 40)[3] > 10, "{:?}", px(&soft, 26, 40));
    assert!(px(&soft, 31, 40)[3] < 250);
    assert!(px(&soft, 40, 40)[3] > 240);
    let total = |i: &Image| i.pixels.as_chunks::<4>().0.iter().map(|p| p[3] as u64).sum::<u64>() as f64;
    assert!((total(&soft) / total(&sharp) - 1.0).abs() < 0.03, "{} vs {}", total(&soft), total(&sharp));
    // A Gaussian of sigma 4 is at half strength right at the edge.
    assert!((px(&soft, 30, 40)[3] as i32 - 128).abs() < 30, "{:?}", px(&soft, 30, 40));
}

#[test]
fn a_blur_scales_with_the_surface() {
    let one = render((80.0, 80.0), 1.0, |c| c.fill_blurred(&square(30.0, 30.0, 20.0), Color::BLACK, 4.0)).unwrap();
    let two = render((80.0, 80.0), 2.0, |c| c.fill_blurred(&square(30.0, 30.0, 20.0), Color::BLACK, 4.0)).unwrap();
    // The same point, one pixel and two pixels per point.
    let a = px(&one, 26, 40)[3] as i32;
    let b = px(&two, 52, 80)[3] as i32;
    assert!((a - b).abs() < 16, "{a} vs {b}");
}

#[test]
fn a_blurred_shape_is_not_cut_by_a_clip_beside_it() {
    let img = render((80.0, 40.0), 1.0, |c| {
        c.clip(&Path::rect(Rect::new(40.0, 0.0, 40.0, 40.0)), FillRule::NonZero);
        c.fill_blurred(&square(30.0, 10.0, 20.0), Color::BLACK, 3.0);
    })
    .unwrap();
    assert_eq!(px(&img, 20, 20)[3], 0);
    assert!(px(&img, 45, 20)[3] > 200);
    // Right at the clip edge the shape's far side still contributes.
    assert!(px(&img, 40, 20)[3] > 100, "{:?}", px(&img, 40, 20));
}

#[test]
fn a_shadow_lands_offset_and_the_shape_stays_on_top() {
    let img = render((80.0, 80.0), 1.0, |c| {
        c.set_shadow(Some(Shadow { offset: (10.0, 0.0), blur: 4.0, color: Color::rgb(0.0, 0.0, 1.0) }));
        c.fill_path(&square(10.0, 30.0, 20.0), RED);
    })
    .unwrap();
    assert_eq!(px(&img, 20, 40), [255, 0, 0, 255]);
    // The shadow shows to the right of the shape, in blue.
    let s = px(&img, 35, 40);
    assert!(s[3] > 150 && s[2] > 200 && s[0] < 40, "{s:?}");
    assert_eq!(px(&img, 70, 40)[3], 0);
}

#[test]
fn a_shadow_follows_the_blend_alpha() {
    let img = render((60.0, 60.0), 1.0, |c| {
        c.set_alpha(0.5);
        c.set_shadow(Some(Shadow { offset: (0.0, 15.0), blur: 2.0, color: Color::BLACK }));
        c.fill_path(&square(20.0, 10.0, 20.0), RED);
    })
    .unwrap();
    let s = px(&img, 30, 42);
    assert!((s[3] as i32 - 128).abs() < 20, "{s:?}");
}

#[test]
fn a_layer_casts_one_shadow_for_everything_in_it() {
    let img = render((80.0, 60.0), 1.0, |c| {
        c.set_shadow(Some(Shadow { offset: (0.0, 20.0), blur: 2.0, color: Color::BLACK }));
        c.begin_layer(1.0, BlendMode::Normal);
        c.fill_path(&square(10.0, 10.0, 20.0), RED);
        c.fill_path(&square(40.0, 10.0, 20.0), BLUE);
        c.end_layer();
    })
    .unwrap();
    assert_eq!(px(&img, 20, 20), [255, 0, 0, 255]);
    assert_eq!(px(&img, 50, 20), [0, 0, 255, 255]);
    assert!(px(&img, 20, 40)[3] > 200, "{:?}", px(&img, 20, 40));
    assert!(px(&img, 50, 40)[3] > 200);
    // Nothing inside the layer drew its own shadow on the first square.
    assert_eq!(px(&img, 35, 20)[3], 0);
}

#[test]
fn images_are_drawn_stretched_into_their_rectangle() {
    // 2x1: opaque red, then half-transparent blue (premultiplied).
    let image = Image::from_premultiplied(2, 1, vec![255, 0, 0, 255, 0, 0, 128, 128]);
    let img = render((40.0, 20.0), 1.0, |c| c.draw_image(&image, Rect::new(0.0, 0.0, 40.0, 20.0))).unwrap();
    assert!(near(px(&img, 5, 10), [255, 0, 0, 255], 2), "{:?}", px(&img, 5, 10));
    let right = px(&img, 35, 10);
    assert!(right[2] > 250 && (right[3] as i32 - 128).abs() <= 2, "{right:?}");
}

#[test]
fn text_has_a_width_that_grows_with_size() {
    let mut c = null_canvas();
    let small = c.measure_text("Hello", &Font::system(12.0, 400));
    let big = c.measure_text("Hello", &Font::system(24.0, 400));
    assert!(small.width > 10.0 && big.width > small.width * 1.6, "{small:?} {big:?}");
    assert!(small.ascent > 5.0 && small.descent > 0.0 && small.descent < small.ascent);
    assert_eq!(c.measure_text("", &Font::system(12.0, 400)), TextMetrics::default());
}

#[test]
fn text_draws_ink_from_its_baseline() {
    let font = Font::system(20.0, 700);
    let mut m = TextMetrics::default();
    let img = render((120.0, 40.0), 1.0, |c| {
        m = c.measure_text("Hxl", &font);
        c.draw_text("Hxl", &font, pt(4.0, 30.0), Color::BLACK);
    })
    .unwrap();
    let ink: Vec<(u32, u32)> = (0..img.height).flat_map(|y| (0..img.width).map(move |x| (x, y))).filter(|&(x, y)| px(&img, x, y)[3] > 128).collect();
    assert!(!ink.is_empty());
    let (top, bottom) = (ink.iter().map(|p| p.1).min().unwrap() as f64, ink.iter().map(|p| p.1).max().unwrap() as f64);
    // The letters sit on the baseline at y = 30 and reach up by about the font's cap height.
    assert!((bottom - 30.0).abs() <= 2.0, "bottom {bottom}");
    assert!(top < 30.0 - 0.5 * font.size && top > 30.0 - m.ascent - 1.0, "top {top} ascent {}", m.ascent);
}

#[test]
fn tabular_digits_are_all_one_width() {
        let mut c = null_canvas();
    let f = Font::system(16.0, 400).mono_digits();
    let a = c.measure_text("1111", &f).width;
    let b = c.measure_text("0000", &f).width;
    assert!((a - b).abs() < 0.01, "{a} vs {b}");
}

#[test]
fn fit_text_shrinks_then_truncates() {
    let mut c = null_canvas();
    let f = Font::system(16.0, 400);
    let long = "A very long title that will not fit in a small space at all";
    let (t, g) = overlay_draw::fit_text(&mut c, long, &f, 90.0, 0.8);
    assert!(t.ends_with('…') && g.size < 16.0 + 1e-9 && g.size >= 16.0 * 0.8 - 1e-9);
    assert!(c.measure_text(&t, &g).width <= 90.5);
}

#[test]
fn text_honours_alpha_and_blend() {
    let font = Font::system(24.0, 700);
    let img = render((60.0, 40.0), 1.0, |c| {
        c.set_alpha(0.5);
        c.draw_text("MM", &font, pt(2.0, 30.0), Color::BLACK);
    })
    .unwrap();
    let max = (0..img.height).flat_map(|y| (0..img.width).map(move |x| (x, y))).map(|(x, y)| px(&img, x, y)[3]).max().unwrap();
    assert!((max as i32 - 128).abs() <= 2, "{max}");
}

#[test]
fn the_hand_font_is_the_bundled_one() {
    // Excalifont ships with the app, so "Settings" measures the same on every platform, whatever system
    // fonts are installed (a system font standing in would measure differently).
    let mut c = null_canvas();
    let hand = c.measure_text("Settings", &Font::hand(20.0)).width;
    assert!((hand - 82.66).abs() < 0.01, "{hand}");
}

fn null_canvas() -> RasterCanvas {
    RasterCanvas::new(4.0, 4.0, 1.0)
}

/// With `MO_GALLERY=dir`, writes a sheet of everything the canvas can do, to look at.
#[test]
fn gallery() {
    let Some(dir) = std::env::var_os("MO_GALLERY") else { return };
    let img = render((420.0, 300.0), 2.0, |c| {
        c.fill_path(&Path::rect(Rect::new(0.0, 0.0, 420.0, 300.0)), Color::white(0.93, 1.0));
        let stops = even_stops(&[Color::hex(0xff3b30), Color::hex(0xffcc00), Color::hex(0x34c759), Color::hex(0x007aff), Color::hex(0xff3b30)]);
        c.fill(&Path::circle(pt(70.0, 70.0), 55.0), FillRule::NonZero, &Paint::Conic { center: pt(70.0, 70.0), angle: 0.0, stops });
        c.fill(
            &Path::ring(pt(70.0, 70.0), 20.0, 0.4),
            FillRule::EvenOdd,
            &Paint::Radial { center: pt(70.0, 70.0), start_radius: 8.0, end_radius: 20.0, stops: even_stops(&[Color::WHITE, Color::BLACK]) },
        );
        c.fill_blurred(&Path::circle(pt(200.0, 70.0), 30.0), Color::hex(0x5856d6), 8.0);
        c.save();
        c.set_shadow(Some(Shadow { offset: (4.0, 8.0), blur: 12.0, color: Color::BLACK.opacity(0.5) }));
        c.fill_path(&Path::rounded_rect(Rect::new(250.0, 30.0, 70.0, 70.0), 16.0, true), Color::WHITE);
        c.restore();
        c.begin_layer(0.6, BlendMode::Multiply);
        c.fill_path(&Path::circle(pt(70.0, 200.0), 30.0), Color::hex(0xff9500));
        c.fill_path(&Path::circle(pt(100.0, 200.0), 30.0), Color::hex(0x30b0c7));
        c.end_layer();
        c.stroke(&Path::polyline(&[pt(150.0, 180.0), pt(250.0, 230.0)]), &StrokeStyle::round(6.0), &Paint::Linear {
            start: pt(150.0, 0.0),
            end: pt(250.0, 0.0),
            stops: even_stops(&[RED, BLUE]),
        });
        c.draw_text("Now playing  0:42", &Font::system(16.0, 600), pt(20.0, 270.0), Color::BLACK);
        c.draw_text("Now playing  0:42", &Font::hand(22.0), pt(200.0, 270.0), Color::hex(0x333333));
    })
    .unwrap();
    img.write_png(&std::path::Path::new(&dir).join("canvas-gallery.png")).unwrap();
}

#[test]
fn clip_out_keeps_everything_but_the_shape() {
    let img = render((40.0, 20.0), 1.0, |c| {
        c.clip_out(&Path::circle(pt(10.0, 10.0), 6.0), FillRule::NonZero);
        c.fill_path(&square(0.0, 0.0, 40.0), RED);
    })
    .unwrap();
    assert_eq!(px(&img, 10, 10)[3], 0);
    assert_eq!(px(&img, 30, 10), [255, 0, 0, 255]);
    assert_eq!(px(&img, 1, 1), [255, 0, 0, 255]);
}

#[test]
fn masks_inside_masks_multiply() {
    let img = render((40.0, 40.0), 1.0, |c| {
        c.clip(&Path::circle(pt(20.0, 20.0), 15.0), FillRule::NonZero);
        c.clip_out(&Path::circle(pt(20.0, 20.0), 5.0), FillRule::NonZero);
        c.clip(&Path::circle(pt(10.0, 20.0), 9.0), FillRule::NonZero);
        c.fill_path(&square(0.0, 0.0, 40.0), RED);
    })
    .unwrap();
    // In all three: left of the hole, inside both circles.
    assert_eq!(px(&img, 10, 20), [255, 0, 0, 255]);
    // In the hole.
    assert_eq!(px(&img, 20, 20)[3], 0);
    // In the big circle but outside the small one.
    assert_eq!(px(&img, 30, 20)[3], 0);
    // Moved by whole pixels, the same shapes come out the same (the masks are reused).
    let moved = render((40.0, 40.0), 1.0, |c| {
        c.translate(3.0, 0.0);
        c.clip(&Path::circle(pt(20.0, 20.0), 15.0), FillRule::NonZero);
        c.clip_out(&Path::circle(pt(20.0, 20.0), 5.0), FillRule::NonZero);
        c.clip(&Path::circle(pt(10.0, 20.0), 9.0), FillRule::NonZero);
        c.fill_path(&square(-3.0, 0.0, 40.0), RED);
    })
    .unwrap();
    for y in 0..40 {
        for x in 0..30 {
            assert_eq!(px(&img, x, y), px(&moved, x + 3, y), "at {x},{y}");
        }
    }
}

/// The largest difference in any premultiplied channel between two renders.
fn max_diff(a: &Image, b: &Image) -> u8 {
    a.pixels.iter().zip(b.pixels.iter()).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0)
}

/// A small picture with soft and hard edges and a gradient, to compare drawn and stamped copies of.
fn picture(c: &mut dyn Canvas) {
    c.fill(&Path::ellipse(Rect::new(2.0, 3.0, 13.0, 9.0)), FillRule::NonZero, &Paint::Solid(RED.opacity(0.8)));
    c.fill(
        &square(6.0, 6.0, 8.0),
        FillRule::NonZero,
        &Paint::Linear { start: pt(6.0, 0.0), end: pt(14.0, 0.0), stops: even_stops(&[BLUE, Color::WHITE.opacity(0.5)]) },
    );
    c.fill_blurred(&square(4.0, 12.0, 4.0), Color::BLACK.opacity(0.6), 1.0);
}

#[test]
fn a_cached_picture_stamps_what_drawing_it_would() {
    let bounds = Rect::new(0.0, 0.0, 20.0, 20.0);
    // Whole-pixel places and places between pixels, each drawn three times (first, kept, stamped).
    for (x, y) in [(3.0, 4.0), (5.25, 2.5), (7.4375, 6.8125)] {
        let direct = render((32.0, 32.0), 2.0, |c| {
            c.translate(x, y);
            picture(c);
        })
        .unwrap();
        for round in 0..3 {
            let cached = render((32.0, 32.0), 2.0, |c| {
                c.translate(x, y);
                c.cached(42, bounds, &mut |c| picture(c));
            })
            .unwrap();
            // Between pixels the picture is resampled, which softens it by up to half a pixel's blend.
            let tol = if (x * 2.0).fract() == 0.0 && (y * 2.0).fract() == 0.0 { 3 } else { 140 };
            let d = max_diff(&direct, &cached);
            assert!(d <= tol, "at ({x}, {y}) round {round}: differs by {d}");
        }
    }
}

#[test]
fn a_cached_picture_goes_through_the_clip_and_alpha() {
    let bounds = Rect::new(0.0, 0.0, 20.0, 20.0);
    let draw = |c: &mut RasterCanvas, cached: bool| {
        // On whole pixels: along a soft clip edge a picture (clipped once, as a whole) is more exact than a
        // layer (each shape clipped as it is drawn, so the edge's coverage counts once per shape).
        c.clip(&Path::rect(Rect::new(4.0, 4.0, 9.0, 7.5)), FillRule::NonZero);
        c.set_alpha(0.5);
        if cached {
            c.cached(7, bounds, &mut |c| picture(c));
        } else {
            // A picture composites as one, like a layer.
            c.begin_layer(1.0, BlendMode::Normal);
            picture(c);
            c.end_layer();
        }
    };
    let direct = render((24.0, 24.0), 2.0, |c| draw(c, false)).unwrap();
    for _ in 0..3 {
        let cached = render((24.0, 24.0), 2.0, |c| draw(c, true)).unwrap();
        let d = max_diff(&direct, &cached);
        assert!(d <= 3, "{d}");
    }
}

#[test]
fn a_turned_image_samples_smoothly() {
    // A 2×2 image, black and white, stretched and turned: every pixel inside lands between the two.
    let img = Image::from_straight(2, 1, vec![0, 0, 0, 255, 255, 255, 255, 255]);
    let out = render((20.0, 20.0), 1.0, |c| {
        c.translate(10.0, 10.0);
        c.rotate(0.3);
        c.draw_image(&img, Rect::new(-8.0, -8.0, 16.0, 16.0));
    })
    .unwrap();
    let mid = px(&out, 10, 10);
    assert!(near(mid, [128, 128, 128, 255], 24), "{mid:?}");
    // From the black side to the white side, the grey only rises.
    let row: Vec<u8> = (4..16).map(|x| px(&out, x, 10)[0]).collect();
    assert!(row.windows(2).all(|w| w[1] as i32 + 1 >= w[0] as i32), "{row:?}");
}

#[test]
fn the_record_in_layers_matches_the_record_drawn_whole() {
    use overlay_draw::compose::{FlatCompositor, Transform3D};
    use overlay_draw::scene::vinyl::{draw_vinyl_assembly, draw_vinyl_layers, snapshot::SnapshotOptions, ASSEMBLY_SIZE};
    for picture in [false, true] {
        let o = SnapshotOptions { art: None, picture_disc: picture, ..Default::default() };
        let mut m = o.model();
        m.disc_angle = 0.7;
        let n = overlay_core::v3(0.04, -0.03, 0.998);
        let center = pt(ASSEMBLY_SIZE / 2.0, ASSEMBLY_SIZE / 2.0);
        let whole = render((ASSEMBLY_SIZE, ASSEMBLY_SIZE), 2.0, |c| draw_vinyl_assembly(c, &m, n, center)).unwrap();
        let layered = render((ASSEMBLY_SIZE, ASSEMBLY_SIZE), 2.0, |c| {
            let bounds = Rect::new(0.0, 0.0, ASSEMBLY_SIZE, ASSEMBLY_SIZE);
            draw_vinyl_layers(&mut FlatCompositor::new(c), &m, n, center, bounds, &Transform3D::IDENTITY, 1.0);
        })
        .unwrap();
        let (mut worst, mut off) = (0u8, 0usize);
        for (a, b) in whole.pixels.as_chunks::<4>().0.iter().zip(layered.pixels.as_chunks::<4>().0.iter()) {
            let d = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
            worst = worst.max(d);
            off += (d > 8) as usize;
        }
        // Turned by the layer instead of on the canvas, the print and label are sampled a little differently.
        let share = off as f64 / (whole.pixels.len() / 4) as f64;
        assert!(share < 0.002, "picture {picture}: {:.3}% of pixels off by more than 8 (worst {worst})", share * 100.0);
    }
}

#[test]
fn a_kept_shader_patch_is_not_reused_under_another_clip() {
    use overlay_draw::{CustomPaint, SpanShader};
    use std::rc::Rc;
    struct Flat;
    impl SpanShader for Flat {
        fn shade(&self, _: overlay_core::geom::Point, _: (f64, f64), out: &mut [[f32; 4]]) {
            out.fill([0.0, 0.5, 0.0, 0.5]);
        }
        fn key(&self) -> Option<u64> {
            Some(42)
        }
    }
    // Wider than a shape is kept whole, so its coverage is only what each canvas's clip lets through.
    let long = Path::rect(Rect::new(0.0, 0.0, 5000.0, 1.0));
    let paint = Paint::Custom(CustomPaint(Rc::new(Flat)));
    for w in [4.0, 8.0, 4.0] {
        let out = render((w, 1.0), 1.0, |c| c.fill(&long, FillRule::NonZero, &paint)).unwrap();
        for x in 0..w as u32 {
            assert!(near(px(&out, x, 0), [0, 255, 0, 128], 2), "{w}: {x}: {:?}", px(&out, x, 0));
        }
    }
}

#[test]
fn a_cached_picture_looks_the_same_the_first_time_under_a_soft_clip() {
    let bounds = Rect::new(0.0, 0.0, 20.0, 20.0);
    let draw = |c: &mut RasterCanvas| {
        // A clip edge half way through a pixel, and two opaque shapes over it.
        c.clip(&Path::rect(Rect::new(0.0, 0.0, 10.5, 20.0)), FillRule::NonZero);
        c.cached(11, bounds, &mut |c| {
            c.fill(&square(2.0, 2.0, 14.0), FillRule::NonZero, &Paint::Solid(RED));
            c.fill(&square(4.0, 4.0, 10.0), FillRule::NonZero, &Paint::Solid(BLUE));
        });
    };
    let first = render((20.0, 20.0), 1.0, draw).unwrap();
    for _ in 0..3 {
        let later = render((20.0, 20.0), 1.0, draw).unwrap();
        assert!(max_diff(&first, &later) <= 2, "{}", max_diff(&first, &later));
    }
}

#[test]
fn an_edge_crossing_the_clip_keeps_its_area() {
    // Too wide to keep whole, so the rasterizer clips it; the slanted left edge crosses the clip's side.
    let mut p = Path::new();
    p.move_to(pt(-1.0, 0.0)).line_to(pt(5000.0, 0.0)).line_to(pt(5000.0, 1.0)).line_to(pt(1.0, 1.0)).close();
    let out = render((4.0, 1.0), 1.0, |c| c.fill(&p, FillRule::NonZero, &Paint::Solid(Color::BLACK))).unwrap();
    // Pixel 0 is three quarters covered (the edge runs from x = -1 to 1 across it).
    let a = px(&out, 0, 0)[3];
    assert!((185..=197).contains(&a), "{a}");
    assert_eq!(px(&out, 1, 0)[3], 255);
}

#[test]
fn the_vinyl_surface_is_valid_premultiplied() {
    use overlay_draw::compose::{Compositor, LayerSpec, Transform3D};
    use overlay_draw::scene::vinyl::{draw_vinyl_layers, snapshot::SnapshotOptions, ASSEMBLY_SIZE};
    struct Surface;
    impl Compositor for Surface {
        fn layer(&mut self, spec: &LayerSpec, draw: &mut dyn FnMut(&mut dyn Canvas)) {
            if spec.id != "record-surface" {
                return;
            }
            let b = spec.bounds;
            let mut c = RasterCanvas::new(b.width.ceil(), b.height.ceil(), 2.0);
            c.translate(-b.x, -b.y);
            draw(&mut c);
            let img = c.into_image();
            let over = img.pixels.chunks(4).filter(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]).count();
            assert_eq!(over, 0, "pixels brighter than their coverage");
        }
    }
    for picture in [false, true] {
        let o = SnapshotOptions { art: None, picture_disc: picture, ..Default::default() };
        let m = o.model();
        let center = pt(ASSEMBLY_SIZE / 2.0, ASSEMBLY_SIZE / 2.0);
        let bounds = Rect::new(0.0, 0.0, ASSEMBLY_SIZE, ASSEMBLY_SIZE);
        draw_vinyl_layers(&mut Surface, &m, overlay_core::v3(0.03, -0.02, 1.0).normalized(), center, bounds, &Transform3D::IDENTITY, 1.0);
    }
}
