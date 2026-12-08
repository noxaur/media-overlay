//! Finding fonts: the bundled hand-drawn face, the platform UI font, and per-character fallbacks.
//!
//! - macOS: San Francisco (`SFNS.ttf`, `SFNSRounded.ttf`), then an ordered list of system fonts
//!   that cover other scripts and emoji, then a sweep of every installed font.
//! - Linux: the desktop UI family (see [`crate::set_ui_family`]) looked up in an index of the font
//!   folders, then Noto families and Noto Color Emoji, then a sweep of every indexed font.
//!
//! Font files are memory-mapped and parsed once; faces are shared as `Arc<Face>`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use overlay_draw::{Font, FontFamily};

use crate::blob::Blob;
use crate::sfnt::{face_count, Face};

static HAND: &[u8] = include_bytes!("../../../assets/fonts/Excalifont-Regular.ttf");

/// The bundled Excalifont face.
pub fn hand() -> Option<Arc<Face>> {
    static FACE: OnceLock<Option<Arc<Face>>> = OnceLock::new();
    FACE.get_or_init(|| Face::from_static(HAND, 0).map(Arc::new)).clone()
}

/// Indexed metadata for one face in a font file.
#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub index: u32,
    pub families: Vec<String>,
    pub weight: u16,
    pub italic: bool,
    pub variable_weight: bool,
    pub color: bool,
}

#[derive(Default)]
struct Registry {
    blobs: HashMap<PathBuf, Option<Arc<Blob>>>,
    faces: HashMap<(PathBuf, u32), Option<Arc<Face>>>,
    index: Option<Arc<Vec<Entry>>>,
    /// (char, family, weight) → chosen fallback face.
    fallback: HashMap<(char, u8, u16), Option<Pick>>,
}

fn registry() -> &'static Mutex<Registry> {
    static R: OnceLock<Mutex<Registry>> = OnceLock::new();
    R.get_or_init(Default::default)
}

fn lock() -> std::sync::MutexGuard<'static, Registry> {
    registry().lock().unwrap_or_else(|e| e.into_inner())
}

impl Registry {
    fn blob(&mut self, path: &Path) -> Option<Arc<Blob>> {
        self.blobs.entry(path.to_path_buf()).or_insert_with(|| Blob::open(path).map(Arc::new)).clone()
    }

    fn face(&mut self, path: &Path, index: u32) -> Option<Arc<Face>> {
        let key = (path.to_path_buf(), index);
        if let Some(f) = self.faces.get(&key) {
            return f.clone();
        }
        let face = self.blob(path).and_then(|b| Face::parse(b, index)).map(Arc::new);
        self.faces.insert(key, face.clone());
        face
    }

    /// The face of a collection (or single font) whose weight is closest to `weight`, upright first.
    #[cfg(target_os = "macos")]
    fn face_by_weight(&mut self, path: &Path, weight: u16) -> Option<Arc<Face>> {
        let n = face_count(self.blob(path)?.bytes());
        let mut best: Option<(u32, Arc<Face>)> = None;
        for i in 0..n.min(64) {
            let Some(f) = self.face(path, i) else { continue };
            let score = weight_distance(f.weight_class(), weight) + if f.is_italic() { 10_000 } else { 0 };
            if best.as_ref().map(|b| score < b.0).unwrap_or(true) {
                best = Some((score, f));
            }
        }
        best.map(|b| b.1)
    }

    fn index(&mut self) -> Arc<Vec<Entry>> {
        if self.index.is_none() {
            let mut entries = Vec::new();
            for dir in font_dirs() {
                scan(&dir, 0, &mut entries);
            }
            self.index = Some(Arc::new(entries));
        }
        self.index.clone().unwrap_or_default()
    }
}

/// How far a face's weight is from the one wanted. Like Core Text, a medium or heavier request
/// prefers a bolder face over a lighter one (Medium text in a Regular/Bold family gets Bold).
fn weight_distance(have: u16, want: u16) -> u32 {
    let d = (have as i32 - want as i32).unsigned_abs();
    let lighter_for_bold = want >= 500 && have < want;
    let bolder_for_regular = want < 500 && have > want;
    d * 2 + if lighter_for_bold { 300 } else { 0 } + bolder_for_regular as u32
}

fn font_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut dirs = Vec::new();
    if cfg!(target_os = "macos") {
        dirs.push(PathBuf::from("/System/Library/Fonts"));
        dirs.push(PathBuf::from("/Library/Fonts"));
        if let Some(h) = &home {
            dirs.push(h.join("Library/Fonts"));
        }
    } else {
        if let Some(d) = std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()) {
            dirs.push(PathBuf::from(d).join("fonts"));
        }
        if let Some(h) = &home {
            dirs.push(h.join(".local/share/fonts"));
            dirs.push(h.join(".fonts"));
        }
        dirs.push(PathBuf::from("/usr/local/share/fonts"));
        dirs.push(PathBuf::from("/usr/share/fonts"));
    }
    dirs
}

fn is_font_file(p: &Path) -> bool {
    matches!(
        p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(),
        Some("ttf" | "otf" | "ttc" | "otc")
    )
}

fn scan(dir: &Path, depth: u32, out: &mut Vec<Entry>) {
    if depth > 6 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut paths: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            scan(&p, depth + 1, out);
        } else if is_font_file(&p) {
            index_file(&p, out);
        }
    }
}

fn index_file(path: &Path, out: &mut Vec<Entry>) {
    let Some(blob) = Blob::open(path).map(Arc::new) else { return };
    let n = face_count(blob.bytes()).min(64);
    for i in 0..n {
        let Some(f) = Face::parse(blob.clone(), i) else { continue };
        out.push(Entry {
            path: path.to_path_buf(),
            index: i,
            families: f.family_names(),
            weight: f.weight_class(),
            italic: f.is_italic(),
            variable_weight: f.axis(b"wght").is_some(),
            color: crate::bitmap::has_bitmaps(&f),
        });
    }
}

/// All indexed faces (built on first use).
pub fn index() -> Arc<Vec<Entry>> {
    lock().index()
}

fn family_key(f: &FontFamily) -> u8 {
    match f {
        FontFamily::System => 0,
        FontFamily::Rounded => 1,
        FontFamily::Hand => 2,
    }
}

// MARK: the platform UI face

fn ui_family() -> &'static Mutex<Option<String>> {
    static F: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    F.get_or_init(|| Mutex::new(None))
}

pub fn set_ui_family(family: &str) {
    let name = clean_family(family);
    *ui_family().lock().unwrap_or_else(|e| e.into_inner()) = (!name.is_empty()).then_some(name);
    lock().fallback.clear();
}

/// "Cantarell 11" → "Cantarell"; GTK font settings carry a size, and sometimes a style.
fn clean_family(s: &str) -> String {
    let mut words: Vec<&str> = s.split_whitespace().collect();
    while words.len() > 1 {
        let last = words[words.len() - 1].to_ascii_lowercase();
        let style = matches!(last.as_str(), "regular" | "book" | "normal" | "roman" | "medium" | "bold");
        if last.parse::<f64>().is_ok() || style {
            words.pop();
        } else {
            break;
        }
    }
    words.join(" ").trim_matches(['"', '\'', ',']).to_string()
}

#[cfg(target_os = "macos")]
const SF: &str = "/System/Library/Fonts/SFNS.ttf";
#[cfg(target_os = "macos")]
const SF_ROUNDED: &str = "/System/Library/Fonts/SFNSRounded.ttf";

/// Looks `family` up in the index and picks the face closest to `weight` (upright).
fn find_family(reg: &mut Registry, family: &str, weight: u16) -> Option<Arc<Face>> {
    let index = reg.index();
    let want = family.to_lowercase();
    let mut best: Option<(u32, &Entry)> = None;
    for e in index.iter().filter(|e| e.families.iter().any(|f| f.to_lowercase() == want)) {
        let w = if e.variable_weight { weight } else { e.weight };
        let score = weight_distance(w, weight) + if e.italic { 10_000 } else { 0 };
        if best.map(|b| score < b.0).unwrap_or(true) {
            best = Some((score, e));
        }
    }
    let (_, e) = best?;
    let (path, i) = (e.path.clone(), e.index);
    reg.face(&path, i)
}

/// The primary face for `font`.
pub fn primary(font: &Font) -> Option<Arc<Face>> {
    if font.family == FontFamily::Hand {
        if let Some(h) = hand() {
            return Some(h);
        }
    }
    let mut reg = lock();
    #[cfg(target_os = "macos")]
    {
        let path = if font.family == FontFamily::Rounded { SF_ROUNDED } else { SF };
        if let Some(f) = reg.face(Path::new(path), 0).or_else(|| reg.face(Path::new(SF), 0)) {
            return Some(f);
        }
    }
    let chosen = ui_family().lock().unwrap_or_else(|e| e.into_inner()).clone();
    let defaults = ["Inter", "Cantarell", "Noto Sans", "DejaVu Sans", "Liberation Sans"];
    let names: Vec<String> = chosen.into_iter().chain(defaults.iter().map(|s| s.to_string())).collect();
    for name in &names {
        if name.eq_ignore_ascii_case("sans") || name.eq_ignore_ascii_case("sans-serif") || name.eq_ignore_ascii_case("system-ui") {
            continue;
        }
        if let Some(f) = find_family(&mut reg, name, font.weight) {
            return Some(f);
        }
    }
    // Anything upright with Latin letters.
    let index = reg.index();
    for e in index.iter().filter(|e| !e.italic && !e.color) {
        if let Some(f) = reg.face(&e.path, e.index) {
            if f.has_glyph('a') && f.has_glyph('A') {
                return Some(f);
            }
        }
    }
    hand()
}

/// A fallback choice: the face that draws the glyph, and optionally another face whose advances
/// and line metrics the layout uses instead (for a system font whose outlines can't be read).
#[derive(Clone, Debug)]
pub struct Pick {
    pub face: Arc<Face>,
    pub metrics: Option<Arc<Face>>,
}

impl Pick {
    fn plain(face: Arc<Face>) -> Pick {
        Pick { face, metrics: None }
    }

    pub fn covers(&self, c: char) -> bool {
        self.face.has_glyph(c) && self.metrics.as_ref().is_none_or(|m| m.has_glyph(c))
    }
}

/// What a fallback depends on besides the character.
#[derive(Clone, Copy)]
struct Want {
    weight: u16,
    emoji_first: bool,
    /// Core Text's UI cascade (System and Rounded) rather than the generic one (Hand).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    ui: bool,
    /// At 20pt and up Core Text switches some UI fallbacks to their display cut.
    display: bool,
    /// SF Rounded: script fallbacks come in rounded cuts too.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    rounded: bool,
}

impl Registry {
    /// The face of a collection whose PostScript name starts with `prefix`, nearest to `weight`.
    #[cfg(target_os = "macos")]
    fn face_named(&mut self, path: &Path, prefix: &str, weight: u16) -> Option<Arc<Face>> {
        let n = face_count(self.blob(path)?.bytes());
        let mut best: Option<(u32, Arc<Face>)> = None;
        for i in 0..n.min(64) {
            let Some(f) = self.face(path, i) else { continue };
            if !f.postscript_name().is_some_and(|p| p.starts_with(prefix)) {
                continue;
            }
            let w = if f.axis(b"wght").is_some() { weight } else { f.weight_class() };
            let score = weight_distance(w, weight);
            if best.as_ref().map(|b| score < b.0).unwrap_or(true) {
                best = Some((score, f));
            }
        }
        best.map(|b| b.1)
    }
}

/// Ordered fallback candidates (before the full sweep), following Core Text's cascade lists:
/// the UI cascade for San Francisco, and the generic one for other fonts (the bundled Hand face).
#[cfg(target_os = "macos")]
fn fallback_candidates(reg: &mut Registry, want: Want) -> Vec<Pick> {
    let fonts = Path::new("/System/Library/Fonts");
    let weight = want.weight;
    let mut out: Vec<Pick> = Vec::new();
    let emoji_path = fonts.join("Apple Color Emoji.ttc");
    let emoji = if want.ui { reg.face_named(&emoji_path, ".AppleColorEmojiUI", 400) } else { None }
        .or_else(|| reg.face(&emoji_path, 0))
        .map(Pick::plain);
    if want.emoji_first {
        out.extend(emoji.clone());
    }
    // Hiragino Sans comes in one file per weight, W0 (thinnest) to W9.
    let hiragino_file = |w: u16, interface: bool| {
        // Core Text's picks: Hiragino Sans W3/W5/W6/W7 and the interface cut W4/W5/W5/W6
        // for CSS 400/500/600/700.
        let n = match (w, interface) {
            (0..=350, _) => 2,
            (351..=450, false) => 3,
            (351..=450, true) => 4,
            (451..=550, _) => 5,
            (551..=650, false) => 6,
            (551..=650, true) => 5,
            (651..=750, false) => 7,
            (651..=750, true) => 6,
            _ => 8,
        };
        fonts.join(format!("ヒラギノ角ゴシック W{n}.ttc"))
    };
    let hiragino = reg.face(&hiragino_file(weight, false), 0);
    let hiragino_gb = reg.face_by_weight(&fonts.join("Hiragino Sans GB.ttc"), weight);
    let korean_path = fonts.join("AppleSDGothicNeo.ttc");
    let pingfang_path =
        Path::new("/System/Library/PrivateFrameworks/FontServices.framework/Versions/A/Resources/Reserved/PingFangUI.ttc");

    if want.ui {
        for name in ["SFNS", "SFArabic", "SFHebrew", "SFArmenian", "SFGeorgian"] {
            let rounded = if want.rounded { reg.face(&fonts.join(format!("{name}Rounded.ttf")), 0) } else { None };
            out.extend(rounded.or_else(|| reg.face(&fonts.join(format!("{name}.ttf")), 0)).map(Pick::plain));
        }
        // Kana and CJK symbols.
        out.extend(reg.face_named(&fonts.join("CJKSymbolsFallback.ttc"), ".CJKSymbolsFallbackSC", weight).map(Pick::plain));
        // Han: Core Text lays out PingFang, whose outlines are in a private format; draw Hiragino
        // (Sans GB, the simplified design, then Sans) within PingFang's advances.
        let cut = if want.display { ".PingFangUIDisplaySC" } else { ".PingFangUITextSC" };
        if let Some(pf) = reg.face_named(pingfang_path, cut, weight) {
            for outline in [&hiragino_gb, &hiragino].into_iter().flatten() {
                out.push(Pick { face: outline.clone(), metrics: Some(pf.clone()) });
            }
        }
        out.extend(reg.face_named(&hiragino_file(weight, true), ".HiraKakuInterface", weight).map(Pick::plain));
        out.extend(reg.face_named(&korean_path, ".AppleSDGothicNeoI-", weight).map(Pick::plain));
        out.extend(reg.face_by_weight(&fonts.join("ThonburiUI.ttc"), weight).map(Pick::plain));
        // One face per Indic script.
        let india = fonts.join("SFIndia.ttc");
        let n = reg.blob(&india).map(|b| face_count(b.bytes())).unwrap_or(0);
        for i in 0..n.min(32) {
            out.extend(reg.face(&india, i).map(Pick::plain));
        }
    } else {
        for name in ["Helvetica.ttc", "LucidaGrande.ttc"] {
            out.extend(reg.face_by_weight(&fonts.join(name), weight).map(Pick::plain));
        }
        // Outside the UI cascade Core Text lays Han out in plain PingFang SC.
        if let Some(pf) = reg.face_named(pingfang_path, "PingFangSC-", weight) {
            for outline in [&hiragino_gb, &hiragino].into_iter().flatten() {
                out.push(Pick { face: outline.clone(), metrics: Some(pf.clone()) });
            }
        }
        out.extend(hiragino.clone().map(Pick::plain));
        out.extend(hiragino_gb.clone().map(Pick::plain));
        out.extend(reg.face_named(&korean_path, "AppleSDGothicNeo-", weight).map(Pick::plain));
        out.extend(reg.face_by_weight(&fonts.join("Supplemental/Thonburi.ttc"), weight).map(Pick::plain));
    }
    out.extend(hiragino.map(Pick::plain));
    out.extend(hiragino_gb.map(Pick::plain));
    for name in ["Kohinoor.ttc", "GeezaPro.ttc", "STHeiti Medium.ttc"] {
        out.extend(reg.face_by_weight(&fonts.join(name), weight).map(Pick::plain));
    }
    if !want.emoji_first {
        out.extend(emoji);
    }
    out.extend(reg.face(&fonts.join("Apple Symbols.ttf"), 0).map(Pick::plain));
    out.extend(reg.face(&fonts.join("Supplemental/Arial Unicode.ttf"), 0).map(Pick::plain));
    out
}

#[cfg(not(target_os = "macos"))]
fn fallback_candidates(reg: &mut Registry, want: Want) -> Vec<Pick> {
    let mut out = Vec::new();
    let emoji = find_family(reg, "Noto Color Emoji", 400).or_else(|| find_family(reg, "Twemoji", 400));
    if want.emoji_first {
        out.extend(emoji.clone());
    }
    for name in [
        "Noto Sans",
        "Noto Sans CJK JP",
        "Noto Sans JP",
        "Noto Sans CJK SC",
        "Noto Sans SC",
        "Noto Sans CJK KR",
        "Noto Sans KR",
        "Noto Sans Arabic",
        "Noto Sans Hebrew",
        "Noto Sans Devanagari",
        "Noto Sans Thai",
        "DejaVu Sans",
    ] {
        out.extend(find_family(reg, name, want.weight));
    }
    if !want.emoji_first {
        out.extend(emoji);
    }
    for name in ["Noto Sans Symbols", "Noto Sans Symbols 2", "Noto Sans Math", "Noto Music"] {
        out.extend(find_family(reg, name, 400));
    }
    out.into_iter().map(Pick::plain).collect()
}

/// A face that has a glyph for `c`, for text in `font` whose primary face lacks it.
pub fn fallback(c: char, font: &Font, emoji_first: bool) -> Option<Pick> {
    let want = Want {
        weight: font.weight,
        emoji_first,
        ui: font.family != FontFamily::Hand,
        display: font.size >= 20.0,
        rounded: font.family == FontFamily::Rounded,
    };
    let flags = family_key(&font.family) | if emoji_first { 0x80 } else { 0 } | if want.display { 0x40 } else { 0 };
    let key = (c, flags, font.weight);
    let mut reg = lock();
    if let Some(f) = reg.fallback.get(&key) {
        return f.clone();
    }
    let mut found = fallback_candidates(&mut reg, want).into_iter().find(|p| p.covers(c));
    if found.is_none() {
        // Sweep everything installed: upright text faces near the weight first.
        let index = reg.index();
        let mut order: Vec<&Entry> = index.iter().collect();
        order.sort_by_key(|e| (e.italic, !e.families.iter().any(|f| f.starts_with("Noto Sans")), weight_distance(e.weight, font.weight)));
        for e in order {
            if let Some(f) = reg.face(&e.path, e.index) {
                if f.has_glyph(c) {
                    found = Some(Pick::plain(f));
                    break;
                }
            }
        }
    }
    if reg.fallback.len() > 4096 {
        reg.fallback.clear();
    }
    reg.fallback.insert(key, found.clone());
    found
}

/// San Francisco on macOS (the face whose line metrics some UI fallbacks borrow).
pub fn system_face() -> Option<Arc<Face>> {
    primary(&Font::system(13.0, 400))
}

/// The weight to ask a variable San Francisco for, matching `NSFont.systemFont(ofSize:weight:)`
/// with the NSFontWeight overlay-cg uses per CSS weight. Read back from `CTFontCopyVariation`
/// (see examples/parity.rs); SF Rounded differs slightly.
pub fn sf_weight(css: u16, rounded: bool) -> f32 {
    const SF: [f32; 9] = [30.925, 110.725, 274.315, 400.0, 510.0, 590.0, 700.0, 860.0, 1000.0];
    const ROUNDED: [f32; 9] = [28.93, 112.72, 276.31, 400.0, 508.0, 590.8, 700.0, 858.4, 1000.0];
    let i = match css {
        0..=149 => 0,
        150..=249 => 1,
        250..=349 => 2,
        350..=449 => 3,
        450..=549 => 4,
        550..=649 => 5,
        650..=749 => 6,
        750..=849 => 7,
        _ => 8,
    };
    if rounded {
        ROUNDED[i]
    } else {
        SF[i]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn family_names_lose_sizes_and_styles() {
        assert_eq!(clean_family("Cantarell 11"), "Cantarell");
        assert_eq!(clean_family("Noto Sans Regular 10.5"), "Noto Sans");
        assert_eq!(clean_family("'Inter'"), "Inter");
    }

    #[test]
    fn hand_font_is_bundled() {
        let f = hand().expect("Excalifont parses");
        assert!(f.has_glyph('A'));
        assert!(f.family_names().iter().any(|n| n == "Excalifont"));
    }
}
