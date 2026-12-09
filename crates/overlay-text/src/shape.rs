//! Laying out one line: pick a face per character, split into runs, shape each run with
//! HarfRust, then put the runs in visual order.
//!
//! The steps:
//! 1. Resolve bidi levels.
//! 2. Choose a face per character: the primary face, emoji fonts for emoji, then fallbacks.
//!    Combining marks stay in their base's face (moving the pair to a face that has both, or
//!    composing them as a last resort), and emoji sequence parts (joiners, skin tones, flags,
//!    keycaps) stay with the emoji face.
//! 3. Per run (same face and direction): HarfRust substitutes (GSUB or `morx`, with Arabic
//!    joining and mirroring) and positions (GPOS kerning and marks); `trak` tracking on top.
//! 4. Order the runs visually and give each glyph its pen position.

use std::sync::Arc;

use harfrust::{Buffer, BufferFlags, Direction, Feature, ShapeOptions, ShaperFont, Tag};
use overlay_core::geom::{pt, Rect};
use overlay_draw::{Font, FontFamily, Image, Path, TextMetrics};

use crate::sfnt::Face;
use crate::unicode::{self, is_emoji_component, is_ignorable};
use crate::{compose, fonts, instance, PlacedGlyph, ShapedText};

/// One character's chosen face and glyph.
struct Slot {
    face: Arc<Face>,
    gid: u16,
    c: char,
    /// A face whose advances and line metrics stand in for `face`'s (see `fonts::Pick`).
    metrics: Option<Arc<Face>>,
    level: u8,
}

enum Kind {
    None,
    Outline(Arc<Path>),
    /// The image and its rect relative to the glyph origin on the baseline (points, y down).
    Bitmap(Image, Rect),
}

/// A positioned glyph within its run, in visual order.
struct Glyph {
    kind: Kind,
    advance: f64,
    /// Offset from the pen (points, y down).
    dx: f64,
    dy: f64,
}

struct Run {
    level: u8,
    glyphs: Vec<Glyph>,
}

fn pick_face(c: char, next: Option<char>, font: &Font, primary: &Arc<Face>, level: u8) -> Option<Slot> {
    let text_style = next == Some('\u{FE0E}');
    let emoji_style = !text_style && (next == Some('\u{FE0F}') || unicode::is_emoji_presentation(c));
    let slot = |p: fonts::Pick| p.face.glyph_index(c).map(|gid| Slot { face: p.face.clone(), gid, c, metrics: p.metrics.clone(), level });
    if emoji_style {
        if let Some(p) = fonts::fallback(c, font, true).filter(|p| p.face.has_bitmaps()) {
            if let Some(s) = slot(p) {
                return Some(s);
            }
        }
    }
    if let Some(gid) = primary.glyph_index(c) {
        return Some(Slot { face: primary.clone(), gid, c, metrics: None, level });
    }
    if font.family == FontFamily::Hand && !cfg!(target_os = "macos") {
        // Linux: the desktop UI font is the natural next choice for the hand-drawn face.
        let system = fonts::primary(&Font { family: FontFamily::System, ..font.clone() });
        if let Some(s) = system.and_then(|f| f.glyph_index(c).map(|gid| Slot { face: f, gid, c, metrics: None, level })) {
            return Some(s);
        }
    }
    fonts::fallback(c, font, false).and_then(slot)
}

/// Apple Color Emoji, which Core Text sets larger than the requested size at small sizes.
fn is_apple_emoji(face: &Face) -> bool {
    cfg!(target_os = "macos") && face.has_table(b"sbix") && face.postscript_name().is_some_and(|n| n.contains("AppleColorEmoji"))
}

/// The size Core Text draws Apple Color Emoji at for a `size` point font: 1.25× up to 16pt,
/// easing to 1× at 24pt (measured from CTLine runs and glyph bounds).
fn apple_emoji_size(size: f64) -> f64 {
    if size <= 16.0 {
        size * 1.25
    } else if size < 24.0 {
        20.0 + (size - 16.0) * 0.5
    } else {
        size
    }
}

/// How far below the baseline Core Text puts the bottom of an Apple emoji image.
fn apple_emoji_depth(size: f64) -> f64 {
    if size <= 16.0 {
        size * 0.25
    } else if size < 24.0 {
        4.0 - (size - 16.0) * 0.125
    } else {
        size * 0.125
    }
}

/// UI fallbacks whose line metrics Core Text reports as San Francisco's.
fn borrows_system_metrics(face: &Face) -> bool {
    cfg!(target_os = "macos")
        && face.postscript_name().is_some_and(|n| n.starts_with(".PingFangUIText") || n.starts_with(".CJKSymbolsFallback"))
}

/// Running maximum of the line's ascent and descent.
struct LineMetrics<'a> {
    font: &'a Font,
    ascent: f64,
    descent: f64,
}

impl LineMetrics<'_> {
    fn grow(&mut self, face: &Face, coords: &[i16], at: f64) {
        let (a, d, upem) = match borrows_system_metrics(face).then(fonts::system_face).flatten() {
            Some(sf) => {
                let (a, d) = sf.line_metrics(&instance(&sf, &Font { family: FontFamily::System, ..self.font.clone() }));
                (a, d, sf.units_per_em)
            }
            None => {
                let (a, d) = face.line_metrics(coords);
                (a, d, face.units_per_em)
            }
        };
        let s = at / upem as f64;
        self.ascent = self.ascent.max(a as f64 * s);
        self.descent = self.descent.max(d as f64 * s);
    }
}

pub(crate) fn shape_uncached(text: &str, font: &Font) -> ShapedText {
    let size = font.size.max(0.5);
    let Some(primary) = fonts::primary(font) else { return ShapedText::default() };
    let chars: Vec<char> = text.chars().collect();
    let levels = unicode::bidi_levels(&chars);

    let mut slots: Vec<Slot> = Vec::with_capacity(chars.len());
    for (i, &c) in chars.iter().enumerate() {
        let level = levels[i];
        // Emoji sequence parts stay with the emoji before them, so the font can ligate them.
        if let Some(prev) = slots.last().filter(|p| is_emoji_component(c) && p.face.has_bitmaps()) {
            if let Some(gid) = prev.face.glyph_index(c) {
                let face = prev.face.clone();
                slots.push(Slot { face, gid, c, metrics: None, level });
                continue;
            }
        }
        if is_ignorable(c) {
            continue;
        }
        // A combining mark belongs in its base's face, precomposed when that face has the
        // composed letter; when the face lacks the mark, the pair moves to a face with both
        // (as Core Text does), else to the precomposed letter wherever it is.
        if unicode::is_combining(c) {
            if let Some(prev) = slots.last_mut() {
                let composed = compose::compose(prev.c, c);
                if let Some(gid) = composed.and_then(|k| prev.face.glyph_index(k).map(|g| (k, g))).filter(|_| prev.face.has_glyph(c)) {
                    prev.c = gid.0;
                    prev.gid = gid.1;
                    continue;
                }
                if let Some(gid) = prev.face.glyph_index(c) {
                    let (face, metrics) = (prev.face.clone(), prev.metrics.clone());
                    slots.push(Slot { face, gid, c, metrics, level });
                    continue;
                }
                let other = fonts::fallback(c, font, false).filter(|p| p.covers(prev.c));
                if let (Some(p), Some(base_gid)) = (other.as_ref(), other.as_ref().and_then(|p| p.face.glyph_index(prev.c))) {
                    if let Some(gid) = p.face.glyph_index(c) {
                        prev.face = p.face.clone();
                        prev.metrics = p.metrics.clone();
                        prev.gid = base_gid;
                        slots.push(Slot { face: p.face.clone(), gid, c, metrics: p.metrics.clone(), level });
                        continue;
                    }
                }
                if let Some(composed) = composed {
                    if let Some(s) = pick_face(composed, chars.get(i + 1).copied(), font, &primary, level) {
                        *prev = s;
                        continue;
                    }
                }
            }
        }
        let slot = pick_face(c, chars.get(i + 1).copied(), font, &primary, level)
            .unwrap_or(Slot { face: primary.clone(), gid: 0, c, metrics: None, level });
        slots.push(slot);
    }

    let mut metrics = LineMetrics { font, ascent: 0.0, descent: 0.0 };
    if slots.is_empty() {
        metrics.grow(&primary, &instance(&primary, font), size);
    }

    let mut runs: Vec<Run> = Vec::new();
    let mut i = 0;
    while i < slots.len() {
        let first = &slots[i];
        let same = |s: &Slot| {
            Arc::ptr_eq(&s.face, &first.face)
                && s.metrics.as_ref().map(Arc::as_ptr) == first.metrics.as_ref().map(Arc::as_ptr)
                && s.level == first.level
        };
        let mut j = i;
        while j < slots.len() && same(&slots[j]) {
            j += 1;
        }
        runs.push(shape_run(&slots, i..j, font, size, &mut metrics));
        i = j;
    }

    // Visual order: runs by level (HarfRust already reversed the glyphs of right-to-left runs).
    let run_levels: Vec<u8> = runs.iter().map(|r| r.level).collect();
    let mut out = ShapedText::default();
    let mut pen = 0.0f64;
    for ri in unicode::visual_order(&run_levels) {
        for g in &runs[ri].glyphs {
            let (x, y) = (pen + g.dx, g.dy);
            pen += g.advance;
            match &g.kind {
                Kind::None => {}
                Kind::Outline(path) => out.glyphs.push(PlacedGlyph::Outline { path: path.clone(), pen: pt(x, y), size }),
                Kind::Bitmap(image, r) => out.glyphs.push(PlacedGlyph::Bitmap {
                    image: image.clone(),
                    rect: Rect { x: x + r.x, y: y + r.y, width: r.width, height: r.height },
                }),
            }
        }
    }
    out.metrics = TextMetrics { width: pen, ascent: metrics.ascent, descent: metrics.descent };
    out
}

/// Shapes `slots[range]`, the text around it given as context (so Arabic joins across a change of face).
fn shape_run(all: &[Slot], range: std::ops::Range<usize>, font: &Font, size: f64, metrics: &mut LineMetrics) -> Run {
    // Nearest first, as HarfRust takes pre-context. Marks are left out: joining looks through them,
    // and the context holds only five characters.
    let context = |s: &mut dyn Iterator<Item = &Slot>| s.map(|s| s.c).filter(|&c| !unicode::is_combining(c)).take(5).map(u32::from).collect::<Vec<u32>>();
    let (before, after) = (context(&mut all[..range.start].iter().rev()), context(&mut all[range.end..].iter()));
    let slots = &all[range];
    let face = slots[0].face.clone();
    let donor = slots[0].metrics.clone();
    let level = slots[0].level;
    let coords = instance(&face, font);
    let upem = face.units_per_em as f64;
    let color = face.has_bitmaps();
    let apple_emoji = is_apple_emoji(&face);
    let emoji_size = if apple_emoji { apple_emoji_size(size) } else { size };
    match &donor {
        Some(d) => metrics.grow(d, &instance(d, font), size),
        None if apple_emoji && !face.postscript_name().is_some_and(|n| n.starts_with('.')) => metrics.grow(&face, &coords, emoji_size),
        None => metrics.grow(&face, &coords, size),
    }

    let mut buf = Buffer::new();
    for (k, s) in slots.iter().enumerate() {
        buf.push(s.c as u32, k as u32);
    }
    buf.set_pre_context_codepoints(&before);
    buf.set_post_context_codepoints(&after);
    let rtl = level % 2 == 1;
    buf.set_direction(if rtl { Direction::RightToLeft } else { Direction::LeftToRight });
    // Joiners and selectors the font didn't ligate take no space and draw nothing.
    buf.set_flags(BufferFlags::REMOVE_DEFAULT_IGNORABLES);
    buf.guess_segment_properties();
    let mut features = Vec::new();
    if font.monospaced_digits {
        features.push(Feature::new(Tag::new(b"tnum"), 1, ..));
    }
    if color {
        features.push(Feature::new(Tag::new(b"kern"), 0, ..));
    }
    let varied = face.at(&coords);
    let plan = face.plan(&varied, &coords, buf.direction(), buf.script(), &features);
    let options = ShapeOptions::new().plan(Some(&plan)).point_size(Some(size as f32));
    if harfrust::shape(&ShaperFont::new(&varied), &mut buf, options).is_err() {
        return Run { level, glyphs: Vec::new() };
    }
    // HarfRust applies `trak` to fonts with a STAT table; the others are tracked here.
    let tracking = if face.has_table(b"STAT") { 0.0 } else { face.tracking(size) as f64 };
    let donor = donor.map(|d| {
        let dcoords = instance(&d, font);
        // Core Text tracks PingFang's UI cuts (names starting with '.') but not plain PingFang.
        let dtrack = if d.postscript_name().is_some_and(|n| n.starts_with('.')) { d.tracking(size) as f64 } else { 0.0 };
        (d, dcoords, dtrack)
    });

    let mut glyphs = Vec::with_capacity(buf.len());
    // How far the last base glyph's origin moved from where HarfRust put marks relative to it.
    let mut base_shift = 0.0;
    for (info, pos) in buf.glyph_infos().iter().zip(buf.glyph_positions()) {
        let gid = info.glyph_id as u16;
        // HarfRust gives marks no advance; they hang off the glyph before them by their offset.
        let mark = pos.x_advance == 0;
        let units = pos.x_advance as f64 + if mark { 0.0 } else { tracking };
        let mut g = Glyph {
            kind: Kind::None,
            // Core Text rounds bitmap emoji advances to whole points.
            advance: if apple_emoji && !mark { (emoji_size * units / upem).round() } else { units * size / upem },
            dx: pos.x_offset as f64 * size / upem,
            dy: -(pos.y_offset as f64) * size / upem,
        };
        // Lay out with the metrics face's advances; centre our outline in each.
        if let Some((d, dcoords, dtrack)) = donor.as_ref().filter(|_| !mark) {
            if let Some(dg) = slots.get(info.cluster as usize).and_then(|s| d.glyph_index(s.c)) {
                let adv = (d.varied_advance(dg, dcoords) as f64 + dtrack) * size / d.units_per_em as f64;
                g.dx += (adv - g.advance) / 2.0;
                g.advance = adv;
            }
        }
        // Tracking and metrics donors change a base's advance after HarfRust anchored its marks: in
        // left-to-right text the marks follow it, so they move back by what the base gained.
        if mark {
            g.dx += if rtl { 0.0 } else { base_shift };
        } else {
            base_shift = (pos.x_advance as f64 * size / upem - g.advance) + (g.dx - pos.x_offset as f64 * size / upem);
        }
        g.kind = match color.then(|| bitmap_glyph(&face, gid, g.advance, size, apple_emoji)).flatten() {
            Some((image, rect)) => Kind::Bitmap(image, rect),
            None => crate::glyph_path(&face, gid, &coords).map_or(Kind::None, Kind::Outline),
        };
        glyphs.push(g);
    }
    Run { level, glyphs }
}

/// A colour bitmap glyph and its rect relative to the glyph origin; None when the face has no image.
fn bitmap_glyph(face: &Face, gid: u16, advance: f64, size: f64, apple_emoji: bool) -> Option<(Image, Rect)> {
    let draw_size = if apple_emoji { apple_emoji_size(size) } else { size };
    // Strikes are chosen for a 2× backing scale.
    let raw = face.bitmap(gid, draw_size * 2.0)?;
    let key = (face.id, gid, raw.ppem);
    let image = {
        let mut cache = crate::BITMAPS.lock();
        match cache.get(&key) {
            Some(img) => img,
            None => {
                let img = Image::decode(raw.data);
                cache.insert(key, img.clone());
                img
            }
        }
    }?;
    let rect = if apple_emoji {
        // Square, centred in the advance, dropping below the baseline as Core Text draws it.
        let w = draw_size * image.width as f64 / image.height.max(1) as f64;
        Rect { x: (advance - w) / 2.0, y: apple_emoji_depth(size) - draw_size, width: w, height: draw_size }
    } else {
        let s = size / raw.ppem.max(1) as f64;
        let (w, h) = raw.size.map(|(w, h)| (w as f64, h as f64)).unwrap_or((image.width as f64, image.height as f64));
        Rect { x: raw.left as f64 * s, y: -(raw.bottom as f64 + h) * s, width: w * s, height: h * s }
    };
    Some((image, rect))
}
