//! Laying out one line: pick a face per character, split into runs, substitute and position
//! glyphs per run, then put the runs in visual order.
//!
//! The steps:
//! 1. Resolve bidi levels and mirror brackets in right-to-left text.
//! 2. Choose a face per character: the primary face, emoji fonts for emoji, then fallbacks.
//!    Combining marks stay in their base's face (moving the pair to a face that has both, or
//!    composing them as a last resort), and emoji sequence parts (joiners, skin tones, flags,
//!    keycaps) stay with the emoji face.
//! 3. Per run (same face and direction): GSUB (or `morx`), advances with `trak` tracking,
//!    GPOS kerning, and mark attachment.
//! 4. Order the runs and glyphs visually and give each glyph its pen position.

use std::sync::Arc;

use overlay_core::geom::{pt, Rect};
use overlay_draw::{Font, FontFamily, Image, Path, TextMetrics};

use crate::layout::{self, MASK_GLOBAL};
use crate::sfnt::Face;
use crate::unicode::{self, is_emoji_component, is_ignorable};
use crate::{bitmap, compose, fonts, gsub, instance, morx, PlacedGlyph, ShapedText};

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

/// A positioned glyph within its run.
struct Glyph {
    kind: Kind,
    advance: f64,
    /// Offset from the pen (points, y down).
    dx: f64,
    dy: f64,
    /// For marks: the glyph (index in the run) they sit on, and the offset from its origin.
    attach: Option<(usize, f64, f64)>,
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
        if let Some(p) = fonts::fallback(c, font, true).filter(|p| bitmap::has_bitmaps(&p.face)) {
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
        let (a, d, upem) = match fonts::system_face().filter(|_| borrows_system_metrics(face)) {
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
    for (i, &raw) in chars.iter().enumerate() {
        let level = levels[i];
        let c = if level % 2 == 1 { unicode::mirror(raw) } else { raw };
        // Emoji sequence parts stay with the emoji before them, so the font can ligate them.
        if let Some(prev) = slots.last().filter(|p| is_emoji_component(c) && bitmap::has_bitmaps(&p.face)) {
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
    let all_chars: Vec<char> = slots.iter().map(|s| s.c).collect();
    let forms = unicode::joining_forms(&all_chars);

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
        runs.push(shape_run(&slots[i..j], &forms[i..j], font, size, &mut metrics));
        i = j;
    }

    // Visual order: runs by level, glyphs reversed within right-to-left runs.
    let run_levels: Vec<u8> = runs.iter().map(|r| r.level).collect();
    let mut out = ShapedText::default();
    let mut pen = 0.0f64;
    for ri in unicode::visual_order(&run_levels) {
        let run = &runs[ri];
        let n = run.glyphs.len();
        let mut pos = vec![(0.0f64, 0.0f64); n];
        let order: Vec<usize> = if run.level % 2 == 1 { (0..n).rev().collect() } else { (0..n).collect() };
        for &k in &order {
            let g = &run.glyphs[k];
            if g.attach.is_none() {
                pos[k] = (pen + g.dx, g.dy);
                pen += g.advance;
            }
        }
        for k in 0..n {
            if let Some((base, ax, ay)) = run.glyphs[k].attach {
                let b = pos.get(base).copied().unwrap_or((pen, 0.0));
                pos[k] = (b.0 + ax, b.1 + ay);
            }
        }
        for (k, g) in run.glyphs.iter().enumerate() {
            match &g.kind {
                Kind::None => {}
                Kind::Outline(path) => out.glyphs.push(PlacedGlyph::Outline { path: path.clone(), pen: pt(pos[k].0, pos[k].1), size }),
                Kind::Bitmap(image, r) => out.glyphs.push(PlacedGlyph::Bitmap {
                    image: image.clone(),
                    rect: Rect { x: pos[k].0 + r.x, y: pos[k].1 + r.y, width: r.width, height: r.height },
                }),
            }
        }
    }
    out.metrics = TextMetrics { width: pen, ascent: metrics.ascent, descent: metrics.descent };
    out
}

fn shape_run(slots: &[Slot], forms: &[u32], font: &Font, size: f64, metrics: &mut LineMetrics) -> Run {
    let face = slots[0].face.clone();
    let donor = slots[0].metrics.clone();
    let level = slots[0].level;
    let rtl = level % 2 == 1;
    let coords = instance(&face, font);
    let layout = face.layout();
    let scale = size / face.units_per_em as f64;
    let color = bitmap::has_bitmaps(&face);
    let apple_emoji = is_apple_emoji(&face);
    let emoji_size = if apple_emoji { apple_emoji_size(size) } else { size };
    match &donor {
        Some(d) => metrics.grow(d, &instance(d, font), size),
        None if apple_emoji && !face.postscript_name().is_some_and(|n| n.starts_with('.')) => metrics.grow(&face, &coords, emoji_size),
        None => metrics.grow(&face, &coords, size),
    }

    let script = unicode::script_of(slots.iter().map(|s| s.c));
    let plan = layout.plan(&face, script, font.monospaced_digits);
    let mut buf: Vec<gsub::GlyphInfo> =
        slots.iter().enumerate().map(|(k, s)| gsub::GlyphInfo { gid: s.gid, cluster: k, mask: MASK_GLOBAL | forms[k] }).collect();
    if face.has_table(b"GSUB") {
        gsub::apply(&face, &plan.gsub, &mut buf);
    } else {
        morx::apply(&face, &mut buf, rtl);
    }
    let gids: Vec<u16> = buf.iter().map(|g| g.gid).collect();
    let source = |k: usize| slots.get(buf[k].cluster);
    // Joiners and selectors the font didn't ligate take no space and draw nothing.
    let hidden: Vec<bool> =
        (0..buf.len()).map(|k| source(k).is_some_and(|s| is_ignorable(s.c) && s.gid == gids[k])).collect();
    let marks: Vec<bool> = (0..buf.len()).map(|k| !hidden[k] && layout.is_mark(&face, gids[k])).collect();
    let tracking = layout::tracking(&face, size) as f64;

    let mut glyphs: Vec<Glyph> = gids
        .iter()
        .enumerate()
        .map(|(k, &g)| {
            let a = face.varied_advance(g, &coords) as f64;
            let advance = if hidden[k] || marks[k] {
                0.0
            } else if apple_emoji {
                // Core Text rounds bitmap emoji advances to whole points.
                (emoji_size * (a + tracking) / face.units_per_em as f64).round()
            } else {
                (a + tracking) * scale
            };
            Glyph { kind: Kind::None, advance, dx: 0.0, dy: 0.0, attach: None }
        })
        .collect();

    if let Some(d) = &donor {
        // Lay out with the metrics face's advances; centre our outline in each.
        let dcoords = instance(d, font);
        let dscale = size / d.units_per_em as f64;
        // Core Text tracks PingFang's UI cuts (names starting with '.') but not plain PingFang.
        let ui_cut = d.postscript_name().is_some_and(|n| n.starts_with('.'));
        let dtrack = if ui_cut { layout::tracking(d, size) as f64 } else { 0.0 };
        for (k, g) in glyphs.iter_mut().enumerate() {
            let Some(dg) = source(k).and_then(|s| d.glyph_index(s.c)) else { continue };
            if hidden[k] || marks[k] {
                continue;
            }
            let adv = (d.varied_advance(dg, &dcoords) as f64 + dtrack) * dscale;
            g.dx += (adv - g.advance) / 2.0;
            g.advance = adv;
        }
    } else if layout.has_kerning(&plan) && !color {
        let mut prev: Option<usize> = None;
        for k in 0..gids.len() {
            if marks[k] || hidden[k] {
                continue;
            }
            if let Some(p) = prev {
                let adj = layout.kern(&face, &plan, gids[p], gids[k], &coords);
                glyphs[p].advance += adj.advance1 as f64 * scale;
                glyphs[k].dx += adj.place2 as f64 * scale;
                glyphs[k].advance += adj.advance2 as f64 * scale;
                if adj.consumes_second {
                    prev = None;
                    continue;
                }
            }
            prev = Some(k);
        }
    }

    // Marks: anchor attachment from GPOS, else at the edge of the glyph before them where a
    // zero-width mark is designed to sit (its right edge in left-to-right text, left in right-to-left).
    let attachments = layout::mark_attachments(&face, &plan, &gids, &marks);
    for k in 0..glyphs.len() {
        if !marks[k] {
            continue;
        }
        glyphs[k].attach = match attachments[k] {
            Some((base, ax, ay)) => Some((base, ax as f64 * scale, -(ay as f64) * scale)),
            None => (0..k).rev().find(|&j| !marks[j]).map(|j| (j, if rtl { 0.0 } else { glyphs[j].advance }, 0.0)),
        };
    }

    for (k, &gid) in gids.iter().enumerate() {
        if hidden[k] {
            continue;
        }
        let advance = glyphs[k].advance;
        if color {
            if let Some((image, rect)) = bitmap_glyph(&face, gid, advance, size, apple_emoji) {
                glyphs[k].kind = Kind::Bitmap(image, rect);
                continue;
            }
        }
        if let Some(path) = crate::glyph_path(&face, gid, &coords) {
            glyphs[k].kind = Kind::Outline(path);
        }
    }
    Run { level, glyphs }
}

/// A colour bitmap glyph and its rect relative to the glyph origin; None when the face has no image.
fn bitmap_glyph(face: &Face, gid: u16, advance: f64, size: f64, apple_emoji: bool) -> Option<(Image, Rect)> {
    let draw_size = if apple_emoji { apple_emoji_size(size) } else { size };
    // Strikes are chosen for a 2× backing scale.
    let raw = bitmap::raw(face, gid, draw_size * 2.0)?;
    let key = (face.id, gid, raw.ppem);
    let image = {
        let mut cache = crate::bitmap_cache().lock().unwrap_or_else(|e| e.into_inner());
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
