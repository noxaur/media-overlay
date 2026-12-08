//! Prints Core Text's glyphs and advances for one string next to ours, to chase parity gaps.
//! `cargo run -p overlay-text --example glyphs -- "0:00 / 3:45" system 13 700 [mono]` (macOS only).

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
#[path = "parity.rs"]
#[allow(dead_code)]
mod parity;

#[cfg(target_os = "macos")]
fn main() {
    use objc2_core_foundation::{CFAttributedString, CFDictionary, CFRange, CFString, CFType};
    use objc2_core_text::{kCTFontAttributeName, CTFont, CTLine, CTRun};
    use overlay_draw::{Font, FontFamily};
    use std::ptr::NonNull;

    let args: Vec<String> = std::env::args().collect();
    let text = args.get(1).cloned().unwrap_or_else(|| "0:00 / 3:45".into());
    let family = match args.get(2).map(|s| s.as_str()) {
        Some("rounded") => FontFamily::Rounded,
        Some("hand") => FontFamily::Hand,
        _ => FontFamily::System,
    };
    let size: f64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(13.0);
    let weight: u16 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(400);
    let mono = args.iter().any(|a| a == "mono");
    let verbose_bounds = args.iter().any(|a| a == "bounds");
    let font = Font { family, size, weight, monospaced_digits: mono };
    parity::mac::register_hand();

    let ns = parity::mac::ns_font(&font);
    let ct = parity::mac::ct_font(&ns);
    let s = CFString::from_str(&text);
    let key: &CFString = unsafe { kCTFontAttributeName };
    let val: &CFType = ct.as_ref();
    let attrs = CFDictionary::<CFString, CFType>::from_slices(&[key], &[val]);
    let attributed = unsafe { CFAttributedString::new(None, Some(&s), Some(attrs.as_opaque())) }.unwrap();
    let line = unsafe { CTLine::with_attributed_string(&attributed) };
    let runs = unsafe { line.glyph_runs() };
    println!("Core Text:");
    for i in 0..runs.count() {
        let run = unsafe { &*(runs.value_at_index(i) as *const CTRun) };
        let n = unsafe { run.glyph_count() };
        let mut glyphs = vec![0u16; n as usize];
        let mut adv = vec![objc2_core_foundation::CGSize { width: 0.0, height: 0.0 }; n as usize];
        unsafe {
            run.glyphs(CFRange { location: 0, length: n }, NonNull::new(glyphs.as_mut_ptr()).unwrap());
            run.advances(CFRange { location: 0, length: n }, NonNull::new(adv.as_mut_ptr()).unwrap());
        }
        let attrs = unsafe { run.attributes() };
        let f = unsafe { attrs.value(key as *const CFString as *const std::ffi::c_void) } as *const CTFont;
        let name = unsafe { (*f).post_script_name() }.to_string();
        let (mut a, mut d, mut l) = (0.0, 0.0, 0.0);
        let w = unsafe { run.typographic_bounds(CFRange { location: 0, length: 0 }, &mut a, &mut d, &mut l) };
        println!("  run {name}: width {w:.3} ascent {a:.3} descent {d:.3} size {:.3}", unsafe { (*f).size() });
        for (g, a) in glyphs.iter().zip(&adv) {
            print!(" {g}:{:.3}", a.width);
        }
        println!();
        if verbose_bounds {
            let mut rects = vec![objc2_core_foundation::CGRect::default(); n as usize];
            unsafe {
                (*f).bounding_rects_for_glyphs(
                    objc2_core_text::CTFontOrientation::Horizontal,
                    NonNull::new(glyphs.as_mut_ptr()).unwrap(),
                    rects.as_mut_ptr(),
                    n,
                )
            };
            for r in &rects {
                print!(" bounds x {:.3} y(up) {:.3} w {:.3} h {:.3};", r.origin.x, r.origin.y, r.size.width, r.size.height);
            }
            println!();
        }
    }
    let (mut a, mut d, mut l) = (0.0, 0.0, 0.0);
    let w = unsafe { line.typographic_bounds(&mut a, &mut d, &mut l) };
    println!("  line: width {w:.3} ascent {a:.3} descent {d:.3}");

    println!("ours:");
    let shaped = overlay_text::shape(&text, &font);
    let mut last = None;
    for g in &shaped.glyphs {
        match g {
            overlay_text::PlacedGlyph::Outline { pen, .. } => {
                if let Some(l) = last {
                    print!(" {:.3}", pen.x - l);
                }
                last = Some(pen.x);
            }
            overlay_text::PlacedGlyph::Bitmap { rect, .. } => {
                print!(" [bitmap {:.3},{:.3} {:.3}x{:.3}]", rect.x, rect.y, rect.width, rect.height);
                last = Some(rect.x);
            }
        }
    }
    println!();
    println!("  line: {:?}", shaped.metrics);
    if let Some(face) = overlay_text::inspect::primary_face(&font) {
        let coords = overlay_text::inspect::instance(&face, &font);
        print!("  primary gids:");
        for c in text.chars() {
            if let Some(g) = face.glyph_index(c) {
                print!(" {g}:{:.3}", overlay_text::inspect::advance(&face, g, &coords) as f64 * size / face.units_per_em as f64);
            }
        }
        println!("  tracking {:.3} units", overlay_text::inspect::tracking(&face, size));
    }
}
