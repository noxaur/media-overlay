//! One OpenType face (inside a `.ttc` collection or a lone `.ttf`/`.otf`), read with fontations'
//! `read-fonts`: outlines (`glyf`, `CFF `, `CFF2`), variations (`fvar`, `avar`, `gvar`, `HVAR`,
//! `MVAR`), metrics, names and colour bitmaps (`sbix`, `CBDT`). The bytes stay in the (usually
//! memory-mapped) blob; a malformed font fails quietly instead of panicking.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use harfrust::{Direction, Feature, Script, ShapePlan};
use overlay_core::geom::pt;
use overlay_draw::Path;
use read_fonts::model::glyph::bitmap::{Origin, Pixels};
use read_fonts::model::glyph::outline::{DrawMemory, DrawOptions, PathSink};
use read_fonts::model::{self, NormalizedCoord, Variation};
use read_fonts::types::{GlyphId, NameId};
use read_fonts::{FileRef, FontRef, TableProvider};

use crate::blob::Blob;

pub type Tag = [u8; 4];

/// How the face stores its outlines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outlines {
    Glyf,
    Cff,
    Cff2,
    None,
}

/// A variation axis, in user-space values.
#[derive(Clone, Copy, Debug)]
pub struct Axis {
    pub tag: Tag,
    pub min: f32,
    pub default: f32,
    pub max: f32,
}

static NEXT_FACE_ID: AtomicU32 = AtomicU32::new(1);

/// A parsed font face. Cheap to share: the bytes stay in the blob.
pub struct Face {
    /// Unique per loaded face, for cache keys.
    pub id: u32,
    /// The face at its default location, made on first use (indexing installed fonts never needs it).
    model: OnceLock<model::Font>,
    blob: Arc<Blob>,
    index: u32,
    tables: Vec<Tag>,
    pub units_per_em: u16,
    pub num_glyphs: u16,
    pub outlines: Outlines,
    pub axes: Vec<Axis>,
    weight: u16,
    italic: bool,
    ps_name: OnceLock<Option<String>>,
    /// Varied instances by normalized coordinates, kept for the caches each one builds.
    instances: Mutex<HashMap<Vec<i16>, model::Font>>,
    /// HarfRust's shape plans, which are costly to make, by everything they depend on.
    plans: Mutex<HashMap<PlanKey, Arc<ShapePlan>>>,
}

type PlanKey = (Vec<i16>, Direction, Option<Script>, Vec<(u32, u32)>);

impl std::fmt::Debug for Face {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Face#{}({:?})", self.id, self.family_names().first())
    }
}

/// How many faces `data` holds: the collection's count, 1 for a single font, 0 when unrecognised.
pub fn face_count(data: &[u8]) -> u32 {
    match FileRef::new(data) {
        Ok(FileRef::Font(_)) => 1,
        Ok(FileRef::Collection(c)) => c.len().min(4096),
        Err(_) => 0,
    }
}

impl Face {
    /// Parses face `index` of `blob`. None when the data isn't a usable font.
    pub fn parse(blob: Arc<Blob>, index: u32) -> Option<Face> {
        let raw = FontRef::from_index(blob.bytes(), index).ok()?;
        let head = raw.head().ok()?;
        let units_per_em = head.units_per_em();
        if !(16..=16384).contains(&units_per_em) || raw.hhea().is_err() {
            return None;
        }
        let tables: Vec<Tag> = raw.table_directory().table_records().iter().map(|r| r.tag().into_bytes()).collect();
        let os2 = raw.os2().ok();
        let mac_style = head.mac_style().bits();
        let weight = os2.as_ref().map(|o| o.us_weight_class()).filter(|&w| w > 0).unwrap_or(if mac_style & 1 != 0 { 700 } else { 400 });
        let italic = os2.as_ref().is_some_and(|o| o.fs_selection().bits() & 1 != 0)
            || mac_style & 2 != 0
            || raw.post().is_ok_and(|p| p.italic_angle().to_f32() != 0.0);
        let num_glyphs = raw.maxp().map(|m| m.num_glyphs()).unwrap_or(0);
        let has = |t: &Tag| tables.contains(t);
        let outlines = if has(b"glyf") && has(b"loca") {
            Outlines::Glyf
        } else if has(b"CFF ") {
            Outlines::Cff
        } else if has(b"CFF2") {
            Outlines::Cff2
        } else {
            Outlines::None
        };
        let fvar_axes = raw.fvar().ok().and_then(|f| f.axes().ok());
        let axis = |a: &read_fonts::tables::fvar::VariationAxisRecord| Axis {
            tag: a.axis_tag().into_bytes(),
            min: a.min_value().to_f32(),
            default: a.default_value().to_f32(),
            max: a.max_value().to_f32(),
        };
        let axes = fvar_axes.map(|a| a.iter().map(axis).collect()).unwrap_or_default();
        Some(Face {
            id: NEXT_FACE_ID.fetch_add(1, Ordering::Relaxed),
            model: OnceLock::new(),
            blob,
            index,
            tables,
            units_per_em,
            num_glyphs,
            outlines,
            axes,
            weight,
            italic,
            ps_name: OnceLock::new(),
            instances: Mutex::default(),
            plans: Mutex::default(),
        })
    }

    pub fn from_static(bytes: &'static [u8], index: u32) -> Option<Face> {
        Face::parse(Arc::new(Blob::Static(bytes)), index)
    }

    /// The face at its default location; HarfRust shapes with the same model.
    pub(crate) fn font(&self) -> &model::Font {
        self.model.get_or_init(|| {
            let shared: Arc<dyn AsRef<[u8]> + Send + Sync> = self.blob.clone();
            // The model fails only where `FontRef::from_index` does, which `parse` already passed.
            model::Font::new(model::Blob::Shared(shared), self.index).expect("a face parse accepted")
        })
    }

    /// The raw tables, for the few `read-fonts` has no model for.
    fn raw(&self) -> Option<FontRef<'_>> {
        FontRef::from_index(self.blob.bytes(), self.index).ok()
    }

    pub fn has_table(&self, tag: &Tag) -> bool {
        self.tables.contains(tag)
    }

    /// The glyph for `c`, or None (glyph 0 counts as missing).
    pub fn glyph_index(&self, c: char) -> Option<u16> {
        let g = self.font().charmap().map_unicode(c)?.to_u32();
        (g != 0 && g < self.num_glyphs.max(1) as u32).then_some(g as u16)
    }

    pub fn has_glyph(&self, c: char) -> bool {
        self.glyph_index(c).is_some()
    }

    /// The face at a variation instance (normalized 2.14 coordinates; empty or all zero is the default).
    pub(crate) fn at(&self, coords: &[i16]) -> model::Font {
        if coords.iter().all(|&c| c == 0) {
            return self.font().clone();
        }
        let mut map = self.instances.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() >= 64 {
            map.clear();
        }
        let build = || self.font().instance_builder().normalized_coords(coords.iter().map(|&c| NormalizedCoord::from_bits(c))).build();
        map.entry(coords.to_vec()).or_insert_with(build).clone()
    }

    /// The shape plan for text in `direction` and `script` with `features`, on `font` (this face at `coords`).
    pub(crate) fn plan(&self, font: &model::Font, coords: &[i16], direction: Direction, script: Option<Script>, features: &[Feature]) -> Arc<ShapePlan> {
        let key: PlanKey = (coords.to_vec(), direction, script, features.iter().map(|f| (u32::from_be_bytes(f.tag.to_be_bytes()), f.value)).collect());
        let mut plans = self.plans.lock().unwrap_or_else(|e| e.into_inner());
        if plans.len() >= 64 {
            plans.clear();
        }
        plans.entry(key).or_insert_with(|| Arc::new(ShapePlan::new(font, direction, script, None, features))).clone()
    }

    /// Advance at a variation instance, in font units (`HVAR`, else `gvar`'s phantom points).
    pub fn varied_advance(&self, gid: u16, coords: &[i16]) -> f32 {
        self.at(coords).glyph_metrics().h_advance(GlyphId::new(gid as u32))
    }

    /// Normalized coordinates for user-space axis values (axes not listed stay at their default).
    pub fn coords_for(&self, values: &[(Tag, f32)]) -> Vec<i16> {
        let vars = values.iter().map(|&(t, v)| Variation::new(read_fonts::types::Tag::new(&t), v));
        self.font().instance_builder().variations(vars).build().normalized_coords().iter().map(|c| c.to_bits()).collect()
    }

    pub fn axis(&self, tag: &Tag) -> Option<&Axis> {
        self.axes.iter().find(|a| &a.tag == tag)
    }

    /// (ascent, descent) in font units, both positive: `hhea`, or the typo metrics when
    /// `USE_TYPO_METRICS` is set, adjusted by `MVAR` at `coords`.
    pub fn line_metrics(&self, coords: &[i16]) -> (f32, f32) {
        self.at(coords).metrics().h_line().map(|l| (l.ascender.to_f32(), -l.descender.to_f32())).unwrap_or_default()
    }

    pub fn weight_class(&self) -> u16 {
        self.weight
    }

    pub fn is_italic(&self) -> bool {
        self.italic
    }

    /// Family names (typographic family first, then legacy family), all languages, deduplicated.
    pub fn family_names(&self) -> Vec<String> {
        self.names(&[16, 1])
    }

    /// The PostScript name, when present.
    pub fn postscript_name(&self) -> Option<&str> {
        self.ps_name.get_or_init(|| self.names(&[6]).into_iter().next()).as_deref()
    }

    /// Every non-empty string for each of `ids` in turn, English first, deduplicated.
    pub fn names(&self, ids: &[u16]) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let Some(raw) = self.raw() else { return out };
        let table = model::name::Names::from_sfnt(&raw);
        for name in ids.iter().filter_map(|&id| table.get(NameId::new(id))) {
            for l in name.english_or_first().into_iter().chain(name.iter()) {
                let s: String = l.name().chars().collect();
                if !s.is_empty() && !out.contains(&s) {
                    out.push(s);
                }
            }
        }
        out
    }

    /// The glyph outline at 1 unit = 1 em, y down.
    pub(crate) fn outline(&self, gid: u16, coords: &[i16]) -> Option<Path> {
        let font = self.at(coords);
        let glyph = font.outline_glyphs().get(GlyphId::new(gid as u32))?;
        let mut sink = Sink { path: Path::new(), scale: 1.0 / self.units_per_em as f64 };
        glyph.draw(&DrawOptions::new(), DrawMemory::Scratch, &mut sink).ok()?;
        Some(sink.path)
    }

    /// Whether `gid` is a TrueType composite glyph.
    pub fn is_composite(&self, gid: u16) -> bool {
        (|| {
            let raw = self.raw()?;
            let glyph = raw.loca(None).ok()?.get_glyf(GlyphId::new(gid as u32), &raw.glyf().ok()?).ok()??;
            Some(matches!(glyph, read_fonts::tables::glyf::Glyph::Composite(_)))
        })()
        .unwrap_or(false)
    }

    /// Whether the face has colour bitmap glyphs (sbix or CBDT).
    pub fn has_bitmaps(&self) -> bool {
        self.has_table(b"sbix") || (self.has_table(b"CBDT") && self.has_table(b"CBLC"))
    }

    /// The colour bitmap for `gid` from the strike closest to `want` pixels per em (preferring
    /// larger strikes), falling back to other strikes that have the glyph.
    pub(crate) fn bitmap(&self, gid: u16, want: f64) -> Option<RawBitmap<'_>> {
        let score = |p: u16| if p as f64 >= want { p as f64 - want } else { (want - p as f64) * 4.0 };
        if self.has_table(b"sbix") {
            return self.sbix(gid, score);
        }
        let strikes = self.font().bitmap_strikes();
        let mut order: Vec<_> = strikes.iter().collect();
        order.sort_by(|a, b| score(a.ppem()).total_cmp(&score(b.ppem())));
        let g = order.into_iter().find_map(|s| s.get(GlyphId::new(gid as u32)))?;
        let Pixels::Png(data) = g.pixels() else { return None };
        // CBDT: the bearings are pixels to the image's top left corner.
        let (w, h) = (g.width() as f32, g.height() as f32);
        let bottom = g.inner_y_bearing() as f32 - if g.origin() == Origin::TopLeft { h } else { 0.0 };
        Some(RawBitmap { data, ppem: g.ppem(), left: g.inner_x_bearing() as f32, bottom, size: Some((w, h)) })
    }

    /// An `sbix` image, read from the table itself: the model leaves out JPEG and TIFF, and adds
    /// outline bearings that Core Text doesn't. A `dupe` record points at another glyph's image.
    fn sbix(&self, gid: u16, score: impl Fn(u16) -> f64) -> Option<RawBitmap<'_>> {
        let raw = FontRef::from_index(self.blob.bytes(), self.index).ok()?;
        let mut strikes: Vec<_> = raw.sbix().ok()?.strikes().iter().filter_map(Result::ok).collect();
        strikes.sort_by(|a, b| score(a.ppem()).total_cmp(&score(b.ppem())));
        strikes.into_iter().find_map(|strike| {
            let mut g = gid;
            for _ in 0..8 {
                let rec = strike.glyph_data(GlyphId::new(g as u32)).ok()??;
                match &rec.graphic_type().into_bytes() {
                    b"dupe" => g = u16::from_be_bytes(rec.data().get(..2)?.try_into().ok()?),
                    b"png " | b"jpg " | b"tiff" => {
                        let (left, bottom) = (rec.origin_offset_x() as f32, rec.origin_offset_y() as f32);
                        return Some(RawBitmap { data: rec.data(), ppem: strike.ppem(), left, bottom, size: None });
                    }
                    _ => return None,
                }
            }
            None
        })
    }

    /// The `trak` table's normal-track adjustment at `size` points, in font units per glyph.
    /// Sizes between entries interpolate linearly; sizes outside the table take the end values.
    pub fn tracking(&self, size: f64) -> f32 {
        (|| {
            let trak = self.raw()?.trak().ok()?;
            let data = trak.offset_data();
            let horiz = trak.horiz()?.ok()?;
            let n = horiz.n_sizes();
            // The normal track is 0; fonts without one use the track nearest to it (as Core Text does).
            let track = horiz.track_table().iter().min_by(|a, b| a.track().abs().cmp(&b.track().abs()))?;
            let sizes: Vec<f64> = horiz.size_table(data)?.iter().map(|s| s.get().to_f32() as f64).collect();
            let values: Vec<f64> = track.per_size_values(data, n)?.iter().map(|v| v.get() as f64).collect();
            let (first, last) = (*values.first()?, *values.last()?);
            if values.len() == 1 || size <= sizes[0] {
                return Some(first as f32);
            }
            if size >= sizes[sizes.len() - 1] {
                return Some(last as f32);
            }
            let i = (0..sizes.len() - 1).find(|&i| size <= sizes[i + 1])?;
            let (s0, s1, v0, v1) = (sizes[i], sizes[i + 1], values[i], values[i + 1]);
            Some(if s1 <= s0 { v0 } else { v0 + (v1 - v0) * (size - s0) / (s1 - s0) } as f32)
        })()
        .unwrap_or(0.0)
    }
}

/// A bitmap glyph's encoded image and where it sits, in pixels at `ppem` (y up from the baseline).
pub struct RawBitmap<'a> {
    pub data: &'a [u8],
    pub ppem: u16,
    /// Left edge and bottom edge relative to the pen on the baseline, pixels.
    pub left: f32,
    pub bottom: f32,
    /// Size in pixels when the format records it (CBDT); sbix takes it from the decoded image.
    pub size: Option<(f32, f32)>,
}

/// Builds an outline in ems, y down.
struct Sink {
    path: Path,
    scale: f64,
}

impl Sink {
    fn p(&self, x: f32, y: f32) -> overlay_core::geom::Point {
        pt(x as f64 * self.scale, -(y as f64) * self.scale)
    }
}

impl PathSink for Sink {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = self.p(x, y);
        self.path.move_to(p);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.p(x, y);
        self.path.line_to(p);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (c, p) = (self.p(cx, cy), self.p(x, y));
        self.path.quad_to(c, p);
    }
    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        let (a, b, p) = (self.p(ax, ay), self.p(bx, by), self.p(x, y));
        self.path.curve_to(a, b, p);
    }
    fn close(&mut self) {
        self.path.close();
    }
}
