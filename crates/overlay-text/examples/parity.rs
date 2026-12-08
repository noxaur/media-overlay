//! Compares `overlay_text::measure` with Core Text's `CTLine` typographic bounds, the way
//! `overlay-cg` builds its fonts (NSFont system fonts and the registered Excalifont).
//!
//! `cargo run -p overlay-text --example parity` (macOS only). Pass `-v` to print every row and the
//! variation Core Text picked for each San Francisco font, and `--extended` for more scripts
//! (Cyrillic, Greek, Hangul, kana, Arabic, Hebrew, Thai, Devanagari, emoji sequences) at all
//! nine weights.

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the parity check needs Core Text (macOS)");
}

#[cfg(target_os = "macos")]
fn main() {
    mac::run();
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

    pub fn ct_measure(text: &str, font: &Font) -> CtResult {
        let ns = ns_font(font);
        let ct = ct_font(&ns);
        let s = CFString::from_str(text);
        let key: &CFString = unsafe { kCTFontAttributeName };
        let val: &CFType = ct.as_ref();
        let attrs = CFDictionary::<CFString, CFType>::from_slices(&[key], &[val]);
        let attributed = unsafe { CFAttributedString::new(None, Some(&s), Some(attrs.as_opaque())) }.unwrap();
        let line: CFRetained<CTLine> = unsafe { CTLine::with_attributed_string(&attributed) };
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
}
