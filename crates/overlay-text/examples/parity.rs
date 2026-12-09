//! Compares `overlay_text::measure` with Core Text's `CTLine` typographic bounds, the way
//! `overlay-cg` builds its fonts (NSFont system fonts and the registered Excalifont).
//!
//! `cargo run -p overlay-text --example parity` (macOS only). Pass `-v` to print every row and the
//! variation Core Text picked for each San Francisco font, and `--extended` for more scripts
//! (Cyrillic, Greek, Hangul, kana, Arabic, Hebrew, Thai, Devanagari, emoji sequences) at all
//! nine weights.
//!
//! `cargo run -p overlay-text --example parity -- glyphs "0:00 / 3:45" system 13 700 [mono] [bounds]` prints
//! Core Text's glyphs and advances for one string next to ours, to chase parity gaps.

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the parity check needs Core Text (macOS)");
}

#[cfg(target_os = "macos")]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((cmd, rest)) if cmd == "glyphs" => mac::glyphs(rest),
        _ => mac::run(),
    }
}

#[cfg(target_os = "macos")]
#[allow(clippy::all)]
pub mod mac {
    use objc2::rc::Retained;
    use objc2_app_kit::{NSFont, NSFontDescriptor, NSFontDescriptorSystemDesignRounded};
    use objc2_core_foundation::{CFAttributedString, CFDictionary, CFRetained, CFString, CFType, CFURLPathStyle, CFURL};
    use objc2_core_text::{kCTFontAttributeName, CTFont, CTFontManagerRegisterFontsForURL, CTFontManagerScope, CTLine, CTRun};
    use objc2_foundation::NSString;
    use overlay_draw::{Font, FontFamily};

    /// The NSFontWeight overlay-cg asks for, per CSS weight.
    pub fn ns_weight(w: u16) -> f64 {
        match w {
            0..=149 => -0.8,
            150..=249 => -0.6,
            250..=349 => -0.4,
            350..=449 => 0.0,
            450..=549 => 0.23,
            550..=649 => 0.3,
            650..=749 => 0.4,
            750..=849 => 0.56,
            _ => 0.62,
        }
    }

    pub fn register_hand() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/Excalifont-Regular.ttf");
        let s = CFString::from_str(path);
        if let Some(url) = CFURL::with_file_system_path(None, Some(&s), CFURLPathStyle::CFURLPOSIXPathStyle, false) {
            unsafe { CTFontManagerRegisterFontsForURL(&url, CTFontManagerScope::Process, std::ptr::null_mut()) };
        }
    }

    pub fn ns_font(f: &Font) -> Retained<NSFont> {
        let size = f.size.max(0.5);
        let weight = ns_weight(f.weight);
        match f.family {
            FontFamily::Hand => NSFont::fontWithName_size(&NSString::from_str("Excalifont-Regular"), size).expect("Excalifont registered"),
            FontFamily::System | FontFamily::Rounded => {
                let base = if f.monospaced_digits {
                    NSFont::monospacedDigitSystemFontOfSize_weight(size, weight)
                } else {
                    NSFont::systemFontOfSize_weight(size, weight)
                };
                if f.family == FontFamily::Rounded {
                    let desc: Retained<NSFontDescriptor> = base.fontDescriptor();
                    if let Some(r) = desc.fontDescriptorWithDesign(unsafe { NSFontDescriptorSystemDesignRounded }) {
                        if let Some(font) = NSFont::fontWithDescriptor_size(&r, size) {
                            return font;
                        }
                    }
                }
                base
            }
        }
    }

    pub fn ct_font(f: &Retained<NSFont>) -> &CTFont {
        unsafe { &*(Retained::as_ptr(f) as *const CTFont) }
    }

    pub struct CtResult {
        pub width: f64,
        pub ascent: f64,
        pub descent: f64,
        pub runs: Vec<String>,
    }

    /// The `CTLine` Core Text lays `text` out as in `font`.
    pub fn ct_line(text: &str, font: &Font) -> CFRetained<CTLine> {
        let ns = ns_font(font);
        let ct = ct_font(&ns);
        let s = CFString::from_str(text);
        let key: &CFString = unsafe { kCTFontAttributeName };
        let val: &CFType = ct.as_ref();
        let attrs = CFDictionary::<CFString, CFType>::from_slices(&[key], &[val]);
        let attributed = unsafe { CFAttributedString::new(None, Some(&s), Some(attrs.as_opaque())) }.unwrap();
        unsafe { CTLine::with_attributed_string(&attributed) }
    }

    pub fn ct_measure(text: &str, font: &Font) -> CtResult {
        let key: &CFString = unsafe { kCTFontAttributeName };
        let line = ct_line(text, font);
        let (mut a, mut d, mut l) = (0.0, 0.0, 0.0);
        let width = unsafe { line.typographic_bounds(&mut a, &mut d, &mut l) };
        let runs = unsafe { line.glyph_runs() };
        let mut names = Vec::new();
        for i in 0..runs.count() {
            let run = unsafe { &*(runs.value_at_index(i) as *const CTRun) };
            let attrs = unsafe { run.attributes() };
            let f = unsafe { attrs.value(key as *const CFString as *const std::ffi::c_void) } as *const CTFont;
            if !f.is_null() {
                names.push(unsafe { (*f).post_script_name() }.to_string());
            }
        }
        CtResult { width, ascent: a, descent: d, runs: names }
    }

    /// Core Text's variation for the font, e.g. `{2003265652 = 510; 1869640570 = 13}`.
    pub fn ct_variation(font: &Font) -> String {
        let ns = ns_font(font);
        match unsafe { ct_font(&ns).variation() } {
            Some(v) => {
                let t: &CFType = v.as_ref();
                format!("{t:?}").replace('\n', " ")
            }
            None => "-".into(),
        }
    }

    pub fn run() {
        register_hand();
        let verbose = std::env::args().any(|a| a == "-v");
        let mut strings = vec!["Now Playing", "Midnight City", "0:00 / 3:45", "Ünïcödé", "東京", "🎵 Song"];
        let extended = std::env::args().any(|a| a == "--extended");
        if extended {
            strings.extend([
                "AV WA To. Ty", "office ffi fl", "Привет, мир", "Ελληνικά", "안녕하세요", "ひらがな カタカナ", "مرحبا بالعالم",
                "שלום", "สวัสดี", "नमस्ते", "e\u{301}te\u{301}", "👨\u{200D}👩\u{200D}👧", "🇳🇴 Norge", "©\u{FE0F} ™ ★ ♫", "Beyoncé — Halo (Remix)",
                "1:23:45 – 12%", "東京事変 - 群青日和",
            ]);
        }
        let sizes = [9.0, 11.0, 13.0, 15.0, 17.0, 20.0, 24.0, 28.0];
        let families = [FontFamily::System, FontFamily::Rounded, FontFamily::Hand];

        if verbose {
            for fam in [FontFamily::System, FontFamily::Rounded] {
                for w in [100u16, 200, 300, 400, 500, 600, 700, 800, 900] {
                    for s in [13.0] {
                        let f = Font { family: fam.clone(), size: s, weight: w, monospaced_digits: false };
                        let ours = overlay_text::inspect::primary_face(&f).map(|face| overlay_text::inspect::instance(&face, &f));
                        println!("{fam:?} w{w} {s}pt  CT {}  ours {:?}", ct_variation(&f), ours);
                    }
                }
            }
        }

        let mut worst = 0.0f64;
        let mut worst_row = String::new();
        let mut sum = 0.0;
        let mut n = 0;
        let (mut worst_a, mut worst_d) = (0.0f64, 0.0f64);
        let mut per_string: Vec<(String, f64)> = Vec::new();
        for text in strings {
            let mut string_worst = 0.0f64;
            for fam in &families {
                let all: &[u16] = if extended { &[100, 200, 300, 400, 500, 600, 700, 800, 900] } else { &[400, 500, 600, 700] };
                let weights: &[u16] = if *fam == FontFamily::Hand { &[400] } else { all };
                for &w in weights {
                    for mono in [false, true] {
                        if mono && (*fam == FontFamily::Hand || !text.chars().any(|c| c.is_ascii_digit())) {
                            continue;
                        }
                        for &size in &sizes {
                            let f = Font { family: fam.clone(), size, weight: w, monospaced_digits: mono };
                            let ct = ct_measure(text, &f);
                            let ours = overlay_text::measure(text, &f);
                            let err = (ours.width - ct.width) / ct.width;
                            let ea = (ours.ascent - ct.ascent) / ct.ascent;
                            let ed = (ours.descent - ct.descent) / ct.descent.max(1e-9);
                            sum += err.abs();
                            n += 1;
                            string_worst = string_worst.max(err.abs());
                            let row = format!(
                                "{text:14} {fam:?} w{w}{} {size:4}pt  width ct {:8.3} ours {:8.3} ({:+.2}%)  asc ct {:.3} ours {:.3}  desc ct {:.3} ours {:.3}  runs {:?}",
                                if mono { " tnum" } else { "" },
                                ct.width,
                                ours.width,
                                err * 100.0,
                                ct.ascent,
                                ours.ascent,
                                ct.descent,
                                ours.descent,
                                ct.runs
                            );
                            if verbose {
                                println!("{row}");
                            }
                            if err.abs() > worst {
                                worst = err.abs();
                                worst_row = row.clone();
                            }
                            worst_a = worst_a.max(ea.abs());
                            worst_d = worst_d.max(ed.abs());
                        }
                    }
                }
            }
            per_string.push((text.to_string(), string_worst));
        }
        println!("cases: {n}");
        for (s, w) in &per_string {
            println!("  max width error {:>6.2}%  {s}", w * 100.0);
        }
        println!("mean |width error| {:.3}%", sum / n as f64 * 100.0);
        println!("max  |width error| {:.3}%  in: {worst_row}", worst * 100.0);
        println!("max  |ascent error| {:.2}%  max |descent error| {:.2}%", worst_a * 100.0, worst_d * 100.0);
    }


    /// `args`: the text, then the family (`system`, `rounded`, `hand`), size, weight, and `mono` / `bounds` flags.
    pub fn glyphs(args: &[String]) {
        use objc2_core_foundation::{CGRect, CGSize, CFRange};
        use objc2_core_text::CTFontOrientation;
        use std::ptr::NonNull;

        let text = args.first().cloned().unwrap_or_else(|| "0:00 / 3:45".into());
        let family = match args.get(1).map(|s| s.as_str()) {
            Some("rounded") => FontFamily::Rounded,
            Some("hand") => FontFamily::Hand,
            _ => FontFamily::System,
        };
        let size: f64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(13.0);
        let weight: u16 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(400);
        let verbose_bounds = args.iter().any(|a| a == "bounds");
        let font = Font { family, size, weight, monospaced_digits: args.iter().any(|a| a == "mono") };
        register_hand();

        let key: &CFString = unsafe { kCTFontAttributeName };
        let line = ct_line(&text, &font);
        let runs = unsafe { line.glyph_runs() };
        println!("Core Text:");
        for i in 0..runs.count() {
            let run = unsafe { &*(runs.value_at_index(i) as *const CTRun) };
            let n = unsafe { run.glyph_count() };
            let mut glyphs = vec![0u16; n as usize];
            let mut adv = vec![CGSize { width: 0.0, height: 0.0 }; n as usize];
            let all = CFRange { location: 0, length: n };
            unsafe {
                run.glyphs(all, NonNull::new(glyphs.as_mut_ptr()).unwrap());
                run.advances(all, NonNull::new(adv.as_mut_ptr()).unwrap());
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
                let mut rects = vec![CGRect::default(); n as usize];
                unsafe {
                    (*f).bounding_rects_for_glyphs(
                        CTFontOrientation::Horizontal,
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
}
